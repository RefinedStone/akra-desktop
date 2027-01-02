// 열린 스레드의 화면용 사본이다. 원본은 app-server 에 있다 (D-05).
// `thread/resume` 결과로 시작하고, 그 스레드의 `turn/*`, `item/*` 알림을 순서대로 반영한다. 모두 순수 함수이다.
import { turnErrorText } from "../session/goalText";
import { akraExecution, type AkraExecution } from "../session/akraExecution";
import { type TerminalState, turnRuns } from "../session/claudeTerminals";
import { threadDisplayTitle } from "../session/threadTitles";
import type { CodexErrorInfo } from "../../shared/protocol/generated/v2/CodexErrorInfo";
import type { Thread } from "../../shared/protocol/generated/v2/Thread";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import type { ThreadStatus } from "../../shared/protocol/generated/v2/ThreadStatus";
import type { ThreadTokenUsage } from "../../shared/protocol/generated/v2/ThreadTokenUsage";
import type { TurnError } from "../../shared/protocol/generated/v2/TurnError";
import type { Turn } from "../../shared/protocol/generated/v2/Turn";
import type { TurnPlanStep } from "../../shared/protocol/generated/v2/TurnPlanStep";

export interface TurnView {
  id: string;
  status: Turn["status"];
  errorMessage: string | null;
  /** 오류의 종류이다. 사람에게 다음 할 일을 말할 때 쓴다. */
  errorInfo?: CodexErrorInfo | null;
  /** app-server 가 끊긴 요청을 스스로 다시 보내는 중이다. 서버가 준 글이며, 턴이 나아가거나 끝나면 없다. */
  retrying?: string | null;
  items: ThreadItem[];
  /** `turn/diff/updated` 로 받은 이 턴의 전체 변경 (git 형식). 기록에는 없으므로 이전 턴은 null 이다. */
  diff: string | null;
  /** `turn/plan/updated` 로 받은 이 턴의 계획이다. 기록에는 없으므로 이전 턴은 null 이다. */
  plan: TurnPlanStep[] | null;
  /** 턴이 시작한 때이다 (Unix 초). */
  startedAt: number | null;
  /** 턴이 끝난 때이다 (Unix 초). */
  completedAt?: number | null;
  durationMs: number | null;
}

export interface Transcript {
  threadId: string;
  title: string;
  cwd: string;
  status: ThreadStatus | null;
  turns: TurnView[];
  /** 아직 읽지 않은 이전 턴의 `thread/turns/list` 커서이다. 없으면 처음 턴까지 다 읽었다. */
  olderTurnsCursor: string | null;
  /** `thread/tokenUsage/updated` 로 받은 마지막 사용량이다. 스레드를 연 뒤 턴이 없었으면 null 이다. */
  tokenUsage: ThreadTokenUsage | null;
  /** 기록이 너무 커서 턴마다 부탁과 답만 읽었다. */
  summaryOnly?: true;
  /** ChatGPT PoC thread 의 도구 실행 위치이다 (plan 38). 다른 thread 에는 없다. */
  execution?: AkraExecution;
}

interface Notification {
  method: string;
  params: unknown;
}

const DELTA_METHODS = new Set([
  "item/agentMessage/delta",
  "item/commandExecution/outputDelta",
  "item/plan/delta",
  "item/reasoning/summaryTextDelta",
]);

/** 이 스레드에 대한 알림인지 확인한다. threadId 가 없는 알림은 대화 상태와 관계없다. */
export function notificationThreadId(params: unknown): string | null {
  const threadId = (params as { threadId?: unknown } | null)?.threadId;
  return typeof threadId === "string" ? threadId : null;
}

/** `thread/start`, `thread/resume` 응답의 스레드로 화면 사본을 만든다. */
export function transcriptFromThread(thread: Thread): Transcript {
  const execution = akraExecution(thread);
  return {
    threadId: thread.id,
    title: threadDisplayTitle(thread.name, thread.preview),
    cwd: thread.cwd,
    status: thread.status,
    turns: thread.turns.map(turnView),
    olderTurnsCursor: null,
    tokenUsage: null,
    ...(execution ? { execution } : {}),
  };
}

/**
 * `thread/turns/list` 의 최신순 페이지를 앞쪽(이전 턴)에 붙인다. 이미 있는 턴은 건너뛴다.
 * 첫 페이지도 이 함수로 붙인다 (턴 없이 resume 한 뒤).
 */
export function prependOlderTurns(transcript: Transcript, newestFirst: readonly Turn[], nextCursor: string | null): Transcript {
  const known = new Set(transcript.turns.map((turn) => turn.id));
  const older = [...newestFirst]
    .reverse()
    .filter((turn) => !known.has(turn.id))
    .map(turnView);
  return { ...transcript, turns: [...older, ...transcript.turns], olderTurnsCursor: nextCursor };
}

/** 최신순 페이지로 마지막 턴을 바꾸고 새 턴을 뒤에 붙인다. 아는 마지막 턴이 페이지에 없으면 (되감기, 많은 새 턴) null 이다. */
export function appendNewerTurns(transcript: Transcript, newestFirst: readonly Turn[]): Transcript | null {
  const last = transcript.turns.at(-1);
  const at = newestFirst.findIndex((turn) => turn.id === last?.id);
  if (!last || at < 0) return null;
  const [same, ...newer] = newestFirst.slice(0, at + 1).reverse().map(turnView);
  return { ...transcript, turns: [...transcript.turns.slice(0, -1), { ...same!, diff: last.diff, plan: last.plan }, ...newer] };
}

/** 터미널에서 도는 턴은 기록에 끝난 것으로 있다. 화면에만 도는 것으로 그린다: 이 창의 턴이 아니라서 멈추거나 예약할 수 없다. */
export function turnsWithTerminal(turns: readonly TurnView[], terminal: TerminalState | undefined): readonly TurnView[] {
  const last = turns.at(-1);
  const end = last?.items.at(-1);
  // 백그라운드 명령만 남은 때에는 답이 이미 끝났다. 요약(`akraRecap`)도 끝난 뒤에만 적는다.
  const answered = (end?.type === "agentMessage" && end.phase === "final_answer") || (end as { type: string } | undefined)?.type === "akraRecap";
  if (!turnRuns(terminal) || last?.status !== "completed" || answered) return turns;
  return [...turns.slice(0, -1), { ...last, status: "inProgress" }];
}

/**
 * 다른 앱이 쓰는 대화에서 도는 턴이다. 이 접속의 app-server 는 자기가 돌리지 않는 턴을 `interrupted` 로 고쳐서 준다. 정말로 멈춘 턴에는
 * 걸린 시간이 있다. 화면에만 도는 것으로 그린다. shortcut: 그 앱이 죽었다가 같은 대화를 다시 열었으면 끝난 턴도 도는 것으로 보인다.
 */
export function turnsWithOtherWriter(turns: readonly TurnView[], writerElsewhere: boolean): readonly TurnView[] {
  const last = turns.at(-1);
  return writerElsewhere && last && runsElsewhere(last) ? [...turns.slice(0, -1), { ...last, status: "inProgress" }] : turns;
}

export function runsElsewhere(last: Pick<Turn, "status" | "durationMs"> | undefined): boolean {
  return last?.status === "interrupted" && last.durationMs === null;
}

function turnView(turn: Turn): TurnView {
  return {
    id: turn.id,
    status: turn.status,
    errorMessage: turnErrorText(turn.error),
    errorInfo: turn.error?.codexErrorInfo ?? null,
    items: [...turn.items],
    diff: null,
    plan: null,
    startedAt: turn.startedAt ?? null,
    completedAt: turn.completedAt ?? null,
    durationMs: turn.durationMs ?? null,
  };
}

export function isTurnInProgress(transcript: Transcript | null): boolean {
  return transcript?.turns.at(-1)?.status === "inProgress";
}

/** 턴이 시작하거나 끝나면 바뀐다. 그때 모델이 고친 파일을 다시 읽는다. */
export function turnMoment(transcript: Transcript | null): string {
  const last = transcript?.turns.at(-1);
  return `${last?.id} ${last?.status}`;
}

/** 마지막 요청이 쓴 토큰을 모델의 컨텍스트 크기로 나눈 값(%)이다. 크기를 모르면 null 이다. */
export function contextPercent(transcript: Transcript | null): number | null {
  const usage = transcript?.tokenUsage;
  if (!usage?.modelContextWindow) return null;
  return Math.min(100, Math.round((usage.last.totalTokens / usage.modelContextWindow) * 100));
}

/** 알림 여러 개를 순서대로 반영한다. 화면 프레임마다 한 번 부른다. */
export function applyNotifications(transcript: Transcript, notifications: readonly Notification[]): Transcript {
  return notifications.reduce(applyNotification, transcript);
}

export function applyNotification(transcript: Transcript, notification: Notification): Transcript {
  const params = notification.params as Record<string, unknown>;
  if (notificationThreadId(params) !== transcript.threadId) {
    return transcript;
  }
  switch (notification.method) {
    case "thread/status/changed":
      return { ...transcript, status: params.status as ThreadStatus };
    case "thread/name/updated":
      return typeof params.threadName === "string" && params.threadName ? { ...transcript, title: params.threadName } : transcript;
    case "turn/started":
    case "turn/completed":
      return upsertTurn(transcript, params.turn as Turn);
    case "item/started":
    case "item/completed":
      return upsertItem(transcript, params.turnId as string, params.item as ThreadItem);
    case "error":
      return params.willRetry === true
        ? updateTurn(transcript, params.turnId as string, (turn) => ({ ...turn, retrying: (params.error as TurnError).message }))
        : transcript;
    case "turn/plan/updated":
      return updateTurn(transcript, params.turnId as string, (turn) => ({ ...turn, plan: params.plan as TurnPlanStep[] }));
    case "thread/tokenUsage/updated":
      return { ...transcript, tokenUsage: params.tokenUsage as ThreadTokenUsage };
    case "turn/diff/updated":
      return updateTurn(transcript, params.turnId as string, (turn) => ({ ...turn, diff: String(params.diff ?? "") }));
    case "item/fileChange/patchUpdated":
      return updateItem(transcript, params.turnId as string, params.itemId as string, (item) =>
        item.type === "fileChange" ? { ...item, changes: params.changes as typeof item.changes } : item,
      );
    default:
      if (DELTA_METHODS.has(notification.method)) {
        return appendDelta(transcript, notification.method, params);
      }
      return transcript;
  }
}

function upsertTurn(transcript: Transcript, turn: Turn): Transcript {
  const index = transcript.turns.findIndex((existing) => existing.id === turn.id);
  if (index < 0) {
    return { ...transcript, turns: [...transcript.turns, turnView(turn)] };
  }
  const existing = transcript.turns[index]!;
  // turn/completed 의 items 는 비어 있을 수 있다. 그때는 알림으로 모은 아이템을 유지한다.
  const items = turn.items.length > 0 ? mergeItems(existing.items, turn.items) : existing.items;
  const updated: TurnView = {
    ...existing,
    status: turn.status,
    errorMessage: turnErrorText(turn.error),
    errorInfo: turn.error?.codexErrorInfo ?? null,
    retrying: null,
    items,
    startedAt: turn.startedAt ?? existing.startedAt,
    completedAt: turn.completedAt ?? existing.completedAt ?? null,
    durationMs: turn.durationMs ?? existing.durationMs,
  };
  return { ...transcript, turns: replaceAt(transcript.turns, index, updated) };
}

function mergeItems(current: ThreadItem[], incoming: ThreadItem[]): ThreadItem[] {
  const merged = [...current];
  for (const item of incoming) {
    const index = merged.findIndex((existing) => existing.id === item.id);
    if (index < 0) {
      merged.push(item);
    } else {
      merged[index] = item;
    }
  }
  return merged;
}

function upsertItem(transcript: Transcript, turnId: string, item: ThreadItem): Transcript {
  return updateTurn(transcript, turnId, (turn) => ({ ...turn, retrying: null, items: mergeItems(turn.items, [item]) }));
}

function appendDelta(transcript: Transcript, method: string, params: Record<string, unknown>): Transcript {
  const delta = String(params.delta ?? "");
  return updateItem(transcript, params.turnId as string, params.itemId as string, (item) =>
    withDelta(item, method, delta, params),
  );
}

function updateItem(
  transcript: Transcript,
  turnId: string,
  itemId: string,
  update: (item: ThreadItem) => ThreadItem,
): Transcript {
  return updateTurn(transcript, turnId, (turn) => {
    const index = turn.items.findIndex((item) => item.id === itemId);
    if (index < 0) {
      return turn;
    }
    return { ...turn, retrying: null, items: replaceAt(turn.items, index, update(turn.items[index]!)) };
  });
}

function withDelta(item: ThreadItem, method: string, delta: string, params: Record<string, unknown>): ThreadItem {
  if (method === "item/agentMessage/delta" && item.type === "agentMessage") {
    return { ...item, text: item.text + delta };
  }
  if (method === "item/commandExecution/outputDelta" && item.type === "commandExecution") {
    return { ...item, aggregatedOutput: (item.aggregatedOutput ?? "") + delta };
  }
  if (method === "item/plan/delta" && item.type === "plan") {
    return { ...item, text: item.text + delta };
  }
  if (method === "item/reasoning/summaryTextDelta" && item.type === "reasoning") {
    const index = typeof params.summaryIndex === "number" ? params.summaryIndex : item.summary.length - 1;
    const summary = [...item.summary];
    while (summary.length <= index) {
      summary.push("");
    }
    summary[index] = (summary[index] ?? "") + delta;
    return { ...item, summary };
  }
  return item;
}

function updateTurn(transcript: Transcript, turnId: string, update: (turn: TurnView) => TurnView): Transcript {
  const index = transcript.turns.findIndex((turn) => turn.id === turnId);
  if (index < 0) {
    return transcript;
  }
  return { ...transcript, turns: replaceAt(transcript.turns, index, update(transcript.turns[index]!)) };
}

function replaceAt<T>(values: readonly T[], index: number, value: T): T[] {
  const copy = [...values];
  copy[index] = value;
  return copy;
}
