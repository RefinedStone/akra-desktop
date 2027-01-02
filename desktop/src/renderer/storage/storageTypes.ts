import { kernelTextOf, t } from "../../shared/i18n";

export const STORAGE_EXTENSION = "akra.storage-analysis";
type ByteString = string;
export interface StorageVolume { id: string; label: string; root_path: string; kind: string; supported: boolean; capacity_bytes?: string | null; available_bytes?: string | null; }
interface StorageIssue { code: string; message: string; count: number; }
export interface StorageRatio { numerator_bytes: ByteString | null; denominator_bytes: ByteString | null; reason: string | null; provisional: boolean; }
export interface StorageNode {
  snapshot_id: string; revision: number; id: string; parent_id: string | null; name: string;
  kind: "directory" | "file" | "direct_files" | "shared_files";
  allocated_bytes: ByteString | null; known_allocated_bytes: ByteString; logical_bytes: ByteString;
  ratio: StorageRatio; state: "complete" | "partial" | "pending"; issues: StorageIssue[];
  protection: { code: string; detail: string; text?: { code: string; values: string[] }; observed_at: string | number }[];
  classification: { kind: string; evidence: string }[];
  allocation_owner_id?: string | null;
}
export interface StorageSnapshot {
  schema_version: number; id: string; revision: number; volume_id: string; root_node_id: string;
  state: "running" | "complete" | "partial" | "cancelled" | "failed" | "interrupted";
  started_at: string | number; finished_at: string | number | null; files_scanned: number; directories_scanned: number; issues: StorageIssue[];
}
export interface StoragePage<T = StorageNode> { snapshot_id: string; revision: number; items: T[]; total_count: number | null; next_cursor: string | null; }
export interface StorageHotspot { node: StorageNode; role: "folder" | "remainder"; reason: string; included_bytes: string; provisional: boolean; }
export interface StorageCleanupItem { node: StorageNode; path: string; repository: StorageNode | null; main_checkout: string | null; }
interface StorageCleanupGroup { items: StorageCleanupItem[]; total_count: number; total_bytes: string; provisional: boolean; }
/** 비울지 볼 폴더의 모음이다. 지워도 된다는 뜻이 아니다. */
export interface StorageCleanup { snapshot_id: string; revision: number; rebuildable: StorageCleanupGroup; worktrees: StorageCleanupGroup; large: StorageCleanupGroup; }
export interface ExtensionJob {
  id: string; extension: string; action: string;
  state: "queued" | "running" | "cancelling" | "completed" | "cancelled" | "failed" | "interrupted";
  generation: string | number; revision: number; sequence: number; progress: unknown;
  result: StorageSnapshot | null; error: string | null; cleanup: string;
  created_at_ms: number; updated_at_ms: number;
}
/** 분석 작업을 새것부터 나열한다. */
export function scanJobs(jobs: readonly ExtensionJob[]): ExtensionJob[] {
  return jobs.filter(job => job.extension === STORAGE_EXTENSION && job.action === "scan").sort((a, b) => b.created_at_ms - a.created_at_ms || b.sequence - a.sequence);
}
export interface SharePreview {
  id: string; snapshot_id: string; revision: number; node_id: string; thread_id: string;
  root: StorageNode; shared_fields: string[]; shared_field_codes?: string[]; expires_at_ms: number;
}
export interface StorageGrant {
  id: string; host_id: string; thread_id: string; snapshot_id: string; revision: number; root_node_id: string;
  expires_at_ms: number; reference: string; prompt: string;
}
export interface StorageEvidence {
  snapshot_id: string; revision: number; node_id: string; ancestors: StorageNode[]; node: StorageNode;
}
/** 합계 항목은 파일이 아니다. 그 이름은 종류로 정한다. 다른 이름은 디스크의 이름이다. */
export function nodeName({ kind, name }: Pick<StorageNode, "kind" | "name">): string {
  return kind === "direct_files" ? t("storage.directFiles") : kind === "shared_files" ? t("storage.sharedFiles") : name;
}
/** 옛 Gateway 와 모르는 code 는 받은 글을 보인다. */
export function evidenceText({ detail, text }: Pick<StorageNode["protection"][number], "detail" | "text">): string {
  if (!text) return detail;
  const [a = "", b = "", c = "", d = "", e = ""] = text.values;
  return kernelTextOf(`storageEvidence.${text.code}` as "storageEvidence.git_locks", detail, { a, b, c, d, e });
}
/** 모르는 code 는 받은 글을 보인다. */
export function issueText({ code, message }: Pick<StorageIssue, "code" | "message">): string {
  return kernelTextOf(`storageIssue.${code}` as "storageIssue.access_denied", message);
}
export function sharedFieldText(sent: string, code: string | undefined): string {
  return kernelTextOf(`storageShared.${code}` as "storageShared.names", sent);
}
export const jobLabels: Record<ExtensionJob["state"], string> = {
  queued: t("storage.queued"), running: t("storage.analyzing"), cancelling: t("storage.cancelling"), completed: t("storage.analyzed"),
  cancelled: t("common.cancelled"), failed: t("common.failed"), interrupted: t("storage.interrupted"),
};
export function isActiveJob(job: ExtensionJob | null): boolean {
  return !!job && ["queued", "running", "cancelling"].includes(job.state);
}
export const completenessLabels = { complete: t("storage.complete"), partial: t("storage.partial"), pending: t("storage.queued"), running: t("storage.checkingNow"), cancelled: t("storage.partial"), failed: t("storage.partial"), interrupted: t("storage.partial") } as const;
