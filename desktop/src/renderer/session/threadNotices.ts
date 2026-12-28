// Codex 가 스레드에 대해 알린 문제이다: 시작하지 못한 MCP 서버, 실패하거나 턴을 막은 hook, 경고, 바뀐 모델. 대화 기록에는 남지 않는다.
import { create } from "zustand";

import { t } from "../../shared/i18n";
import type { HookCompletedNotification } from "../../shared/protocol/generated/v2/HookCompletedNotification";
import type { McpServerStatusUpdatedNotification } from "../../shared/protocol/generated/v2/McpServerStatusUpdatedNotification";
import type { ModelReroutedNotification } from "../../shared/protocol/generated/v2/ModelReroutedNotification";
import type { WarningNotification } from "../../shared/protocol/generated/v2/WarningNotification";

export interface ThreadNotice {
  /** 같은 것을 다시 알리면 앞의 것을 바꾼다. */
  readonly key: string;
  readonly text: string;
  /** 시작하지 못한 MCP 서버의 이름이다. */
  readonly server?: string;
  /** Codex 가 준 까닭이다. 고치지 않고 보인다. */
  readonly detail?: string | undefined;
  /** 이 턴의 일이다. 닫아도 다음 턴에 같은 일이 생기면 다시 보인다. */
  readonly turnId?: string | undefined;
}

const DISMISSED = "akra:thread-notices:dismissed";
const DISMISSED_LIMIT = 100;

function savedDismissed(): readonly string[] {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(DISMISSED) ?? "[]");
    return Array.isArray(saved) ? saved.filter((id) => typeof id === "string") : [];
  } catch {
    return [];
  }
}

export const useThreadNotices = create<{ byThread: Readonly<Record<string, readonly ThreadNotice[]>>; dismissed: readonly string[] }>(() => ({ byThread: {}, dismissed: savedDismissed() }));

const MODEL = "model";

/** 까닭이 바뀌면 다른 알림이다. 닫은 뒤에도 다시 보인다. 저장하므로 원문이 아니라 해시(FNV-1a)를 쓴다. */
function noticeId({ key, text, detail, turnId }: ThreadNotice): string {
  let hash = 0x811c9dc5;
  for (const char of [key, text, detail, ...(turnId ? [turnId] : [])].join("\n")) hash = Math.imul(hash ^ char.codePointAt(0)!, 0x01000193) >>> 0;
  return hash.toString(16);
}

export function shownNotices(notices: readonly ThreadNotice[], dismissed: readonly string[]): ThreadNotice[] {
  return notices.filter((notice) => !dismissed.includes(noticeId(notice)));
}

function readNotice(method: string, params: unknown): { key: string; notice: ThreadNotice | null } | null {
  if (method === "mcpServer/startupStatus/updated") {
    const { name, environmentId, status, error, failureReason } = params as McpServerStatusUpdatedNotification;
    // 이름이 같은 서버를 환경마다 따로 등록할 수 있다.
    const key = `mcp:${environmentId ?? ""}:${name}`;
    const server = environmentId ? `${name} (${environmentId})` : name;
    if (status !== "failed") return { key, notice: null };
    const text = failureReason === "reauthenticationRequired"
      ? t("session.mcpLogin", { server, name })
      : t("session.mcpFailed", { server });
    return { key, notice: { key, text, server, detail: error ?? undefined } };
  }
  if (method === "hook/completed") {
    const { turnId, run: { eventName, displayOrder, sourcePath, status, entries } } = params as HookCompletedNotification;
    // 같은 hook 이 다음에 잘 돌면 지운다. `run.id` 는 도구 호출마다 다를 수 있다.
    const key = `hook:${eventName}:${displayOrder}:${sourcePath}`;
    // 도구나 턴의 끝을 막은 까닭은 모델이 받아서 대화에 남는다. 막힌 말은 대화에 남지 않는다.
    const stopped = status === "stopped" || (status === "blocked" && eventName === "userPromptSubmit");
    if (status !== "failed" && !stopped) return { key, notice: null };
    const values = { event: eventName[0]!.toUpperCase() + eventName.slice(1) };
    const reasons = entries.filter(({ kind }) => kind !== "context" && kind !== "warning").map(({ text }) => text);
    return { key, notice: { key, text: stopped ? t(eventName === "userPromptSubmit" ? "session.hookRefused" : "session.hookStopped", values) : t("session.hookFailed", values),
      detail: [...reasons, sourcePath].join("\n"), ...(stopped ? { turnId: turnId ?? undefined } : {}) } };
  }
  if (method === "warning") {
    const { message } = params as WarningNotification;
    return { key: `warning:${message}`, notice: { key: `warning:${message}`, text: message } };
  }
  if (method === "model/rerouted") {
    const { fromModel, toModel } = params as ModelReroutedNotification;
    return { key: MODEL, notice: { key: MODEL, text: t("session.modelChanged", { from: fromModel, to: toModel }) } };
  }
  // 모델 변경은 그 턴의 일이다. 다음 턴이 시작되면 지운다.
  if (method === "turn/started") return { key: MODEL, notice: null };
  return null;
}

/** 스레드의 문제를 알리는 알림이면 기록하고 true 를 준다. */
export function applyThreadNotice(threadId: string, method: string, params: unknown): boolean {
  const change = readNotice(method, params);
  if (!change) return false;
  useThreadNotices.setState((state) => {
    const { byThread } = state;
    const others = (byThread[threadId] ?? []).filter(({ key }) => key !== change.key);
    if (!change.notice && others.length === (byThread[threadId]?.length ?? 0)) return state;
    return { byThread: { ...byThread, [threadId]: !change.notice ? others : change.notice.turnId ? [change.notice, ...others] : [...others, change.notice] } };
  });
  return method !== "turn/started";
}

/** 닫은 알림은 까닭이 같으면 다른 스레드에서도, 앱을 다시 열어도 보이지 않는다. */
export function dismissNotices(notices: readonly ThreadNotice[]): void {
  const dismissed = [...new Set([...savedDismissed(), ...useThreadNotices.getState().dismissed, ...notices.map(noticeId)])].slice(-DISMISSED_LIMIT);
  useThreadNotices.setState({ dismissed });
  try { localStorage.setItem(DISMISSED, JSON.stringify(dismissed)); } catch { /* 이 창에서만 닫힌다. */ }
}

/** 접은 줄에 쓰는 한 문장이다. */
export function noticeSummary(notices: readonly ThreadNotice[]): string {
  const servers = notices.flatMap(({ server }) => server ?? []);
  const others = notices.filter(({ server }) => !server);
  // 막힌 말의 까닭은 다른 문제에 가리지 않는다. 맨 앞에 있다.
  if (servers.length === 0 || others[0]?.turnId) return others[0]!.text.split("\n")[0]! + (notices.length > 1 ? ` ${t("common.andMore", { count: notices.length - 1 })}` : "");
  return t("session.mcpUnavailable", { servers: servers.join(", ") }) + (others.length > 0 ? ` · ${t("session.warnings", { count: others.length })}` : "");
}
