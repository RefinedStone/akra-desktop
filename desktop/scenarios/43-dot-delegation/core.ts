// plan 43 dot 위임 시안의 core 값 층이다 (plan 44 §5.2). 답은 plan 43 이 제안하는 모양이다: 실제 kernel 은 아직 보내지 않는다.
// 기존 앱은 `answer` 로 이 값을 읽고, 시안은 `coreAt` 으로 같은 값을 읽는다. 시안에 없는 값이 필요하면 여기의 타입을 먼저 고친다.
// 이 파일은 시안(`*.tsx`)을 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { DotRoomDelegation } from "../../src/shared/dotDelegation";
import { KERNEL_METHOD, type ChatBackendStatus, type Delegation, type KernelQuery, type MyTurn } from "../../src/shared/kernel-protocol/generated";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";

export const WORKSPACE = "/work/akra";
export const JOB = "dlg_7f3a9c21e4b0";
const SENT_AT = Date.UTC(2026, 11, 16, 3, 0, 0);
const at = (seconds: number) => SENT_AT + seconds * 1000;

/** 화면의 시각이다. 그림이 기계마다 같도록 서울 시각으로 고정한다. */
export function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString("ko-KR", { hour: "2-digit", minute: "2-digit", hour12: false, timeZone: "Asia/Seoul" });
}

/** plan 43 이 위임 기록에 더하는 `dot_room` 칸이다 (Proposed). */
export type DotDelegationRecord = Delegation & { readonly dot_room?: DotRoomDelegation };

const subagent = (index: number, title: string, effort: string, ended: number | null) => ({
  thread_id: `thr_sub_${index}`,
  title,
  model: "astra 6.3",
  effort,
  state: ended === null ? "running" : "completed",
  started_at: at(18 + index * 2),
  ended_at: ended,
}) as const;

const base = {
  id: JOB,
  caller: "desktop",
  created_at: SENT_AT,
  current_backend: "dot_room",
  outcome_unknown: false,
} as const;

/** 시도의 관찰 기록이다. 관찰은 한 번 정하고, 단계는 앞에서부터 몇 개를 보인다. 뒤 단계가 앞 관찰을 바꾸지 않는다. */
export const OBSERVATIONS = [
  { source: "coordinator", at: at(5), delivery: "accepted", phase: "working" },
  { source: "coordinator", at: at(40), delivery: "observed", phase: "working" },
  { source: "coordinator", at: at(190), delivery: "observed", phase: "complete" },
] as const;

/** 관찰 `count` 개까지 본 시도이다. 시도의 상태는 마지막 관찰의 상태이다. */
function attempt(count: 1 | 2 | 3) {
  const seen = OBSERVATIONS.slice(0, count);
  const last = seen[seen.length - 1]!;
  return { id: "att_1", backend: "dot_room", backend_kind: "dot_room", delivery: last.delivery, phase: last.phase, observations: seen };
}

const RECORDS: Record<string, DotDelegationRecord> = {
  sent: {
    ...base, state: "running", delivery: "accepted", phase: "working", updated_at: at(5),
    attempts: [attempt(1)],
    dot_room: { dot_name: "akra-worker", subagents: [], result_message_id: null, usage_change: null },
  },
  parallel: {
    ...base, state: "running", delivery: "observed", phase: "working", updated_at: at(40),
    attempts: [attempt(2)],
    dot_room: {
      dot_name: "akra-worker",
      subagents: [subagent(1, "변경 파일 분석", "high", null), subagent(2, "시험 목록 정리", "xhigh", null)],
      result_message_id: null,
      usage_change: null,
    },
  },
  result: {
    ...base, state: "succeeded", delivery: "observed", phase: "complete", updated_at: at(190),
    attempts: [attempt(3)],
    dot_room: {
      dot_name: "akra-worker",
      subagents: [subagent(1, "변경 파일 분석", "high", at(150)), subagent(2, "시험 목록 정리", "xhigh", at(172))],
      result_message_id: "msg_9b2e41",
      usage_change: { kind: "measured", limit_id: "codex", window_minutes: 300, before_percent: 12, after_percent: 15 },
    },
  },
  "account-mismatch": {
    ...base, state: "awaiting_human", reason: "dot_account_mismatch", delivery: "not_sent", phase: "blocked", updated_at: at(1),
    attempts: [],
    dot_room: { dot_name: "akra-worker", subagents: [], result_message_id: null, usage_change: null },
  },
};

const RESULT = "하위 작업 2개가 끝났습니다. 변경 파일 3개를 분석했고, 고칠 시험 2개를 찾았습니다.";
const CHAT_OFF: ChatBackendStatus = { state: "unavailable", reason: "disabled" };
const DOT_READY = { state: "ready", account_match: "match" } as const;
const DOT_MISMATCH = { state: "unavailable", account_match: "mismatch", reason: "dot_account_mismatch" } as const;

/** 단계마다 core 가 주는 값이다. 시안은 이 값만 읽는다. */
export interface DotCore {
  /** 이 대화에서 맡긴 일이다. 아직 맡기지 않았으면 null 이다. */
  readonly delegation: DotDelegationRecord | null;
  /** 결과 글이다 (`delegation_result`). 아직 없으면 null 이다. */
  readonly result: string | null;
  /** dot 백엔드의 상태이다 (`delegation_backends`). ChatGPT 위임은 꺼져 있다. */
  readonly dot: typeof DOT_READY | typeof DOT_MISMATCH;
  /** 내 차례 목록이다 (`delegation_my_turn`). */
  readonly myTurn: readonly MyTurn[];
}

export function coreAt(stage: string): DotCore {
  const delegation = RECORDS[stage] ?? null;
  return {
    delegation,
    result: stage === "result" ? RESULT : null,
    dot: stage === "account-mismatch" ? DOT_MISMATCH : DOT_READY,
    myTurn: stage === "account-mismatch" ? [{ id: JOB, reason: "dot_account_mismatch" }] : [],
  };
}

function query(query: KernelQuery, stage: string): GatewayAnswer | undefined {
  const core = coreAt(stage);
  switch (query.type) {
    case "delegations":
      return { result: { type: "delegations", delegations: core.delegation ? [core.delegation] : [] } };
    case "delegation":
      return { result: { type: "delegation", delegation: query.id === JOB ? core.delegation : null } };
    case "delegation_result":
      return { result: { type: "delegation_result", text: query.id === JOB ? core.result : null } };
    case "delegation_backends":
      return { result: { type: "delegation_backends", chatgpt_chat: CHAT_OFF, dot_room: core.dot } };
    case "delegation_my_turn":
      return { result: { type: "delegation_my_turn", items: core.myTurn } };
    default:
      return undefined;
  }
}

/** 사용자가 dot 에 맡길 일을 말한 대화이다. 기존 앱이 실제 대화 화면으로 그린다. */
const TURN: Turn = {
  id: "turn_1", rootTurnId: null, itemsView: "full", status: "completed", error: null,
  startedAt: SENT_AT / 1000 - 120, completedAt: SENT_AT / 1000 - 90, durationMs: 30_000,
  items: [
    { type: "userMessage", id: "item_u1", clientId: null, content: [{ type: "text", text: "이 변경에서 고칠 시험을 찾아 줘. 변경 파일 분석과 시험 목록 정리는 나누어서 해도 돼.", text_elements: [] }] },
    { type: "agentMessage", id: "item_a1", text: "두 일은 서로 기다리지 않으므로 나누어 할 수 있습니다. 변경 파일은 3개입니다.", phase: null, moderation: null, memoryCitation: null, delivery: null, questions: null },
  ],
};

export const THREAD: Thread = {
  id: "thr_main", sessionId: "ses_main", forkedFromId: null, parentThreadId: null, preview: "이 변경에서 고칠 시험을 찾아 줘.",
  ephemeral: false, section: null, sectionEnteredAt: null, projectId: null, historyMode: "paginated", modelProvider: "openai",
  model: "gpt-5", reasoningEffort: null, createdAt: SENT_AT / 1000 - 120, updatedAt: SENT_AT / 1000 - 90, recencyAt: null,
  status: { type: "idle" }, path: null, cwd: WORKSPACE, cliVersion: "0.0.0", originator: null, source: "appServer",
  threadSource: null, agentNickname: null, agentRole: null, gitInfo: null, name: "시험 정리", turns: [],
};

/** 기존 앱이 부르는 것의 답이다: 대화 목록과 그 대화, 그리고 위임 query. */
export function answer(method: string, params: unknown, stage: string): GatewayAnswer | undefined {
  if (method === KERNEL_METHOD.query) return query((params as { query: KernelQuery }).query, stage);
  if (method === "thread/list") return { result: { data: [THREAD], nextCursor: null, backwardsCursor: null } };
  if (method === "thread/resume" || method === "thread/read") {
    return { result: { thread: THREAD, model: "gpt-5", modelProvider: "openai", serviceTier: null, cwd: WORKSPACE } };
  }
  if (method === "thread/turns/list") return { result: { data: [TURN], nextCursor: null, backwardsCursor: null } };
  return undefined;
}

/** 보낸 때의 글이다. 보내지 않은 위임(`not_sent`)은 맡긴 때를 보낸 때로 쓰지 않는다. */
export function sentText(record: DotDelegationRecord): string {
  return record.delivery === "not_sent" ? `${clock(record.created_at)} 맡김 · 보내지 않음` : `${clock(record.created_at)} 보냄`;
}

/** 계정 사용량 변화의 글이다. 잴 수 없으면 그렇다고 쓴다 (plan 43 §5.5). */
export function usageText(record: DotDelegationRecord | null): string | null {
  const change = record?.dot_room?.usage_change;
  if (!change) return null;
  if (change.kind === "unknown") return "계정 사용량 변화를 잴 수 없었습니다";
  const hours = change.window_minutes / 60;
  return `계정 사용량 +${change.after_percent - change.before_percent}%p (${change.limit_id} ${hours}시간 창 ${change.before_percent}% → ${change.after_percent}%)`;
}
