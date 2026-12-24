// Codex 가 스레드에 대해 알린 문제이다: 시작하지 못한 MCP 서버, 경고, 바뀐 모델. 대화 기록에는 남지 않는다.
import { create } from "zustand";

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
function noticeId({ key, text, detail }: ThreadNotice): string {
  let hash = 0x811c9dc5;
  for (const char of [key, text, detail].join("\n")) hash = Math.imul(hash ^ char.codePointAt(0)!, 0x01000193) >>> 0;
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
      ? `MCP 서버 ${server} 에 다시 로그인해야 합니다. 터미널에서 codex mcp login ${name} 을 실행하고 새 스레드를 시작하세요.`
      : `MCP 서버 ${server} 을(를) 시작하지 못했습니다. 이 스레드에서는 그 도구를 쓸 수 없습니다.`;
    return { key, notice: { key, text, server, detail: error ?? undefined } };
  }
  if (method === "warning") {
    const { message } = params as WarningNotification;
    return { key: `warning:${message}`, notice: { key: `warning:${message}`, text: message } };
  }
  if (method === "model/rerouted") {
    const { fromModel, toModel } = params as ModelReroutedNotification;
    return { key: MODEL, notice: { key: MODEL, text: `Codex 가 이 턴의 모델을 ${fromModel} 에서 ${toModel} 로 바꿨습니다.` } };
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
    return { byThread: { ...byThread, [threadId]: change.notice ? [...others, change.notice] : others } };
  });
  return method !== "turn/started";
}

/** 닫은 알림은 까닭이 같으면 다른 스레드에서도, 앱을 다시 열어도 보이지 않는다. */
export function dismissNotices(notices: readonly ThreadNotice[]): void {
  const dismissed = [...new Set([...useThreadNotices.getState().dismissed, ...notices.map(noticeId)])].slice(-DISMISSED_LIMIT);
  useThreadNotices.setState({ dismissed });
  try { localStorage.setItem(DISMISSED, JSON.stringify(dismissed)); } catch { /* 이 창에서만 닫힌다. */ }
}

/** 접은 줄에 쓰는 한 문장이다. */
export function noticeSummary(notices: readonly ThreadNotice[]): string {
  const servers = notices.flatMap(({ server }) => server ?? []);
  const others = notices.filter(({ server }) => !server);
  if (servers.length === 0) return others[0]!.text.split("\n")[0]! + (others.length > 1 ? ` 외 ${others.length - 1}개` : "");
  return `쓸 수 없는 MCP 서버: ${servers.join(", ")}${others.length > 0 ? ` · 경고 ${others.length}개` : ""}`;
}
