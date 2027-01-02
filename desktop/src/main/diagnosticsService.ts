// 창마다 하나의 검토 사본을 보관한다. 오프라인에서도 동작하고 Gateway/RPC/업로드를 호출하지 않는다.
import { randomUUID } from "node:crypto";
import { renameSync } from "node:fs";
import { open, rm } from "node:fs/promises";
import { dirname, join } from "node:path";

import type { ConnectionState } from "../shared/bridge";
import type { DiagnosticPreview, DiagnosticSaveResult } from "../shared/diagnostics";
import { t } from "../shared/i18n";
import type { DiagnosticLogs } from "./diagnosticLogs";

const VERSION = /^(?:codex-cli )?v?(\d{1,6}\.\d{1,6}\.\d{1,6})(-(?:development|alpha|beta|rc)(?:\.\d{1,6})?)?$/;
const ERROR_CODES = new Set(["ENOENT", "ECONNREFUSED", "ECONNRESET", "EACCES", "EPERM", "ETIMEDOUT", "EPIPE", "ENOTFOUND"]);
const EXCLUDED = [t("main.diagNoConversation"), t("main.diagNoSecrets"), t("main.diagNoNames"), t("main.diagNoLogText")];

interface DiagnosticConnection {
  phase: ConnectionState["phase"] | "unobserved";
  endpointKind: "named_pipe" | "unix_socket" | "unavailable";
  errorCode: string | null;
  retryInMs: number | null;
}

export interface DiagnosticsOptions {
  desktopVersion: string;
  electronVersion: string;
  nodeVersion: string;
  platform: string;
  readLogs(): Promise<DiagnosticLogs>;
  now?: () => Date;
}

function version(value: unknown): string | null {
  const matched = typeof value === "string" ? VERSION.exec(value) : null;
  return matched ? matched[1]! + (matched[2] ?? "") : null;
}

class DiagnosticPreviewExpired extends Error {}

export class DiagnosticsService {
  private connection: DiagnosticConnection = { phase: "unobserved", endpointKind: "unavailable", errorCode: null, retryInMs: null };
  private previewValue: DiagnosticPreview | null = null;
  private generation = 0;
  private saving = false;

  constructor(private readonly options: DiagnosticsOptions) {}

  observe(state: ConnectionState): void {
    this.connection = {
      phase: state.phase,
      endpointKind: !state.endpoint ? "unavailable" : state.endpoint.startsWith("\\\\.\\pipe\\") ? "named_pipe" : "unix_socket",
      errorCode: state.detail ? ERROR_CODES.has(state.detail) ? state.detail : /^closed \d{4}$/.test(state.detail) ? state.detail : "detail_omitted" : null,
      retryInMs: Number.isFinite(state.retryInMs) && state.retryInMs! >= 0 && state.retryInMs! <= 30_000 ? state.retryInMs! : null,
    };
  }

  invalidate(): void { this.generation++; this.previewValue = null; }

  discard(id: unknown): void { if (this.previewValue?.id === id) this.invalidate(); }

  async preview(versions: unknown): Promise<DiagnosticPreview> {
    const generation = ++this.generation;
    this.previewValue = null;
    const connection = { ...this.connection };
    const supplied = versions && typeof versions === "object" ? versions as Record<string, unknown> : {};
    const gatewayVersion = version(supplied.gatewayVersion);
    const codexVersion = version(supplied.codexVersion);
    const logs = await this.options.readLogs();
    if (this.generation !== generation) throw new Error(t("main.diagChanged"));
    const id = randomUUID();
    const missing = [
      ...(!gatewayVersion ? [t("main.diagGatewayVersion")] : []),
      ...(!codexVersion ? [t("main.diagCodexVersion")] : []),
      ...(connection.phase === "unobserved" ? [t("main.diagConnection")] : []),
      ...(!connection.errorCode ? [t("main.diagErrorCode")] : []),
      ...(connection.errorCode === "detail_omitted" ? [t("main.diagErrorOmitted")] : []),
      ...(!logs.entries.some(entry => entry.correlationId) ? [t("main.diagRequestId")] : []),
      ...(logs.status === "absent" ? [t("main.diagTraceAbsent")] : []),
      ...(logs.status === "empty" ? [t("main.diagTraceEmpty")] : []),
      ...(logs.status === "unreadable" ? [t("main.diagTraceUnreadable")] : []),
    ];
    const collected = [t("main.diagVersions"), t("main.diagLocalConnection"), t("main.diagCopyId"), ...(logs.entries.length ? [t("main.diagTraceCount", { count: logs.entries.length })] : [])];
    const payload = {
      schemaVersion: 1, scenario: "local_gateway_connection", generatedAt: (this.options.now?.() ?? new Date()).toISOString(),
      diagnosticId: id, correlationScope: "local_export_only",
      versions: {
        desktop: version(this.options.desktopVersion), electron: version(this.options.electronVersion), node: version(this.options.nodeVersion),
        platform: ["win32", "darwin", "linux"].includes(this.options.platform) ? this.options.platform : "other",
        gateway: gatewayVersion, codex: codexVersion, gatewayVersionSource: "renderer_last_observed",
      },
      connection, logs, collected, excluded: EXCLUDED, missing,
      scope: t("main.diagScope"),
    };
    this.previewValue = { id, content: JSON.stringify(payload, null, 2) + "\n", collected, excluded: [...EXCLUDED], missing,
      logStatus: logs.status, offline: connection.phase !== "connected", truncated: logs.truncated };
    return structuredClone(this.previewValue);
  }

  async save(id: unknown, choosePath: () => Promise<string | null>, write: (path: string, content: string, isCurrent: () => boolean) => Promise<void> = writeDiagnosticFile): Promise<DiagnosticSaveResult> {
    const preview = this.previewValue;
    if (!preview || preview.id !== id) return { status: "failed", reason: "expired" };
    if (this.saving) return { status: "failed", reason: "busy" };
    this.saving = true;
    try {
      const path = await choosePath();
      if (!path) return { status: "cancelled" };
      if (this.previewValue !== preview) return { status: "failed", reason: "expired" };
      await write(path, preview.content, () => this.previewValue === preview);
      return { status: "saved" };
    } catch (error) { return { status: "failed", reason: error instanceof DiagnosticPreviewExpired ? "expired" : "write_failed" }; }
    finally { this.saving = false; }
  }
}

/** 검토한 UTF-8 바이트를 같은 디렉터리의 임시 파일에 쓴 뒤 원자적으로 교체한다. */
export async function writeDiagnosticFile(path: string, content: string, isCurrent: () => boolean = () => true): Promise<void> {
  const temporary = join(dirname(path), `.akra-diagnostic-${randomUUID()}.tmp`);
  try {
    const file = await open(temporary, "wx", 0o600);
    try { await file.writeFile(content, "utf8"); await file.sync(); } finally { await file.close(); }
    if (!isCurrent()) throw new DiagnosticPreviewExpired();
    // 검토 사본의 유효성 검사와 교체 사이에는 이벤트 루프로 돌아가지 않는다.
    renameSync(temporary, path);
  } finally { await rm(temporary, { force: true }).catch(() => undefined); }
}
