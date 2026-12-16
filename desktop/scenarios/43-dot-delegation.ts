// plan 43 dot 위임의 화면 시나리오이다 (plan 44 §7). 답은 plan 43 이 제안하는 모양이다: 실제 kernel 은 아직 보내지 않는다.
// 열기: `npm run scenario -- 43-dot-delegation` · 찍기: `npm run scenario:capture -- 43-dot-delegation`
import type { DotRoomDelegation } from "../src/shared/dotDelegation";
import { KERNEL_METHOD, type ChatBackendStatus, type Delegation, type KernelQuery, type MyTurn } from "../src/shared/kernel-protocol/generated";
import type { GatewayAnswer, Scenario } from "../src/renderer/scenario/scenarioBridge";

const WORKSPACE = "/work/akra";
const JOB = "dlg_7f3a9c21e4b0";
const SENT_AT = Date.UTC(2026, 11, 16, 3, 0, 0);
const at = (seconds: number) => SENT_AT + seconds * 1000;

/** plan 43 이 위임 기록에 더하는 `dot_room` 칸이다 (Proposed). */
type DotDelegationRecord = Delegation & { readonly dot_room?: DotRoomDelegation };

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

function query(query: KernelQuery, stage: string): GatewayAnswer | undefined {
  const record = RECORDS[stage];
  switch (query.type) {
    case "delegations":
      return { result: { type: "delegations", delegations: [record] } };
    case "delegation":
      return { result: { type: "delegation", delegation: query.id === JOB ? record : null } };
    case "delegation_result":
      return { result: { type: "delegation_result", text: stage === "result" && query.id === JOB ? RESULT : null } };
    case "delegation_backends":
      return { result: { type: "delegation_backends", chatgpt_chat: CHAT_OFF, dot_room: stage === "account-mismatch" ? DOT_MISMATCH : DOT_READY } };
    case "delegation_my_turn": {
      const items: MyTurn[] = stage === "account-mismatch" ? [{ id: JOB, reason: "dot_account_mismatch" }] : [];
      return { result: { type: "delegation_my_turn", items } };
    }
    default:
      return undefined;
  }
}

const open = [{ click: `delegation-job-${JOB}` }] as const;
// 결과 글은 진행 근거 아래에 있다. 그림 범위에 오게 스크롤한다.
const openResult = [...open, { scroll: "delegation-result" }] as const;

export const scenario: Scenario = {
  label: "plan 43 · dot 위임",
  ui: { panel: "delegation", homeCwd: WORKSPACE },
  stages: [
    { name: "sent", steps: open, expect: { testIds: ["dot-delegation"], text: ["실행 중 · dot", "아직 하위 작업이 보이지 않습니다."] } },
    { name: "parallel", steps: open, expect: { testIds: ["dot-subagents"], text: ["astra 6.3 · effort high", "astra 6.3 · effort xhigh"] } },
    { name: "result", steps: openResult, expect: { testIds: ["delegation-result", "dot-result-message"], text: ["+3%p · codex 5시간 창"] } },
    { name: "account-mismatch", steps: open, expect: { testIds: ["delegation-hint"], text: ["사용자 확인 필요 · dot", "보내지 않았습니다."] } },
  ],
  answer(method, params, stage) {
    return method === KERNEL_METHOD.query ? query((params as { query: KernelQuery }).query, stage) : undefined;
  },
  bridge: {
    "delegatedChat.state": { enabled: true, active: true, reason: null, revision: 1 },
    "delegatedChat.enabled": true,
  },
};
