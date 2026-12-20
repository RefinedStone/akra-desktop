// plan 45 의 core 값 층이다 (plan 44 §5.2). 대화의 보내기 칸에서 dot 에 보내고, dot 일의 모델과 effort 를 고른다. 기존 앱은
// `answer` 를 읽고, 시안은 `coreAt` 을 읽는다. 이 파일은 화면 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
//
// `Proposed` 가 붙은 타입은 plan 45 가 제안하는 core 칸이다. 아직 kernel 의 계약 타입에 없다 (plan 45 §5).
import { KERNEL_METHOD, type ChatBackendStatus, type Delegation, type DotBackendStatus, type KernelQuery } from "../../src/shared/kernel-protocol/generated";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";

export const WORKSPACE = "/work/akra";
export const THREAD_ID = "thr_dot_composer";
const T0 = Date.UTC(2026, 11, 17, 3, 0, 0);
const at = (seconds: number) => T0 + seconds * 1000;

/** Proposed: 사용자 정책이 허락한 dot 의 모델과 effort 이다 (`dot_backend` 의 새 칸). 첫 값이 기본값이다. */
export interface ProposedDotChoices {
  readonly models: readonly string[];
  readonly efforts: readonly string[];
  readonly defaultModel: string;
  readonly defaultEffort: string;
}

/**
 * Proposed: dot 일 하나가 보낸 글과 고른 값이다 (위임의 새 칸 `instruction_preview`, `dot_settings`). 대화의 일은 접수 때
 * 정한 `requested_backend` 와 `source_thread_id` 로 core 가 거른다 (plan 45 §5.4). 보내기 전의 일은 시도가 없으므로
 * `current_backend` 가 null 이다.
 */
export interface ProposedDotJob {
  readonly delegation: Delegation;
  readonly instruction: string;
  readonly model: string;
  readonly effort: string;
  /** `delegation_result` 이다. 아직 없으면 null 이다. */
  readonly result: string | null;
}

export interface DotComposerCore {
  readonly dot: DotBackendStatus;
  readonly choices: ProposedDotChoices;
  /** 이 대화에 묶인 dot 일이다. 오래된 것부터이다. */
  readonly jobs: readonly ProposedDotJob[];
  /** 보내기 칸에 쓰인 글이다 (화면 상태, core 아님). */
  readonly draft: string;
}

export const CHOICES: ProposedDotChoices = {
  models: ["gpt-6.3-astra", "gpt-6.3-astra-mini"],
  efforts: ["low", "medium", "high", "xhigh"],
  defaultModel: "gpt-6.3-astra",
  defaultEffort: "high",
};

const DOT_READY: DotBackendStatus = { state: "ready", reason: null, name: "akra-worker", circuit: "closed" };
const CHAT_OFF: ChatBackendStatus = { state: "unavailable", reason: "disabled" };

export const REQUEST_1 = "이 PR 의 변경 파일마다 위험한 곳을 찾아 줘. 파일마다 나누어서 봐도 돼.";
export const REQUEST_2 = "찾은 위험마다 시험 한 개씩 제안해 줘.";
export const RESULT_1 = "변경 파일 3개를 나누어 보았습니다.\n- store.rs: 거래 밖에서 상태를 읽습니다.\n- claim.rs: 마감 비교가 로컬 시계입니다.\n- live.rs: 끊긴 뒤 옛 값을 씁니다.";

const job = (id: string, created: number, rest: Partial<Delegation>): Delegation => ({
  id, caller: "akra-desktop", created_at: at(created), current_backend: "dot_room", outcome_unknown: false,
  source_thread_id: THREAD_ID, state: "running", delivery: "accepted", phase: "working", updated_at: at(created + 3),
  attempts: [], ...rest,
} as Delegation);

const RUNNING_1 = job("dlg_one", 60, { state: "running", delivery: "observed", phase: "working" });
const DONE_1 = job("dlg_one", 60, { state: "succeeded", delivery: "observed", phase: "complete", updated_at: at(150), dot_usage: { points: 0 } });
const QUEUED_2 = job("dlg_two", 90, { state: "queued", delivery: "not_sent", phase: "working", current_backend: null });
const RUNNING_2 = job("dlg_two", 90, { state: "running", delivery: "accepted", phase: "working", updated_at: at(152) });

export const FIRST = { instruction: REQUEST_1, model: "gpt-6.3-astra", effort: "xhigh" } as const;
export const SECOND = { instruction: REQUEST_2, model: "gpt-6.3-astra-mini", effort: "medium" } as const;

/** 보내기 칸의 고르기가 처음에 보일 값이다 (화면 상태). 두 번째 요청은 다른 값을 골라 둔다. */
export function pickedAt(stage: string): { model: string; effort: string } {
  return stage === "sent" ? SECOND : FIRST;
}

/** 시각을 `HH:MM` 으로 보인다 (UTC). */
export function clock(ms: number): string {
  return new Date(ms).toISOString().slice(11, 16);
}

/** 단계마다 core 가 주는 값이다. 단계: 쓰기, 값 고르기, 보냄, 줄에 섬, 결과, Codex 에 넘김. */
export function coreAt(stage: string): DotComposerCore {
  const base = { dot: DOT_READY, choices: CHOICES };
  switch (stage) {
    case "compose":
    case "pick":
      return { ...base, jobs: [], draft: REQUEST_1 };
    case "sent":
      // 입력창에는 두 번째 요청이 있다. 보내면 앞 일이 끝날 때까지 줄에 선다 (`queued`).
      return { ...base, jobs: [{ ...FIRST, delegation: RUNNING_1, result: null }], draft: REQUEST_2 };
    case "queued":
      return {
        ...base,
        jobs: [{ ...FIRST, delegation: RUNNING_1, result: null }, { ...SECOND, delegation: QUEUED_2, result: null }],
        draft: "",
      };
    case "result":
    case "handoff":
      return {
        ...base,
        jobs: [{ ...FIRST, delegation: DONE_1, result: RESULT_1 }, { ...SECOND, delegation: RUNNING_2, result: null }],
        draft: stage === "handoff" ? `> ${RESULT_1.split("\n").join("\n> ")}\n\n이 위험 중 claim.rs 부터 고쳐 줘.` : "",
      };
    default:
      return { ...base, jobs: [], draft: "" };
  }
}

function query(query: KernelQuery, stage: string): GatewayAnswer | undefined {
  const core = coreAt(stage);
  const delegations = core.jobs.map((item) => item.delegation);
  switch (query.type) {
    case "delegations":
      return { result: { type: "delegations", delegations } };
    case "delegation":
      return { result: { type: "delegation", delegation: delegations.find((item) => item.id === query.id) ?? null } };
    case "delegation_result":
      return { result: { type: "delegation_result", text: core.jobs.find((item) => item.delegation.id === query.id)?.result ?? null } };
    case "dot_backend":
      return { result: { type: "dot_backend", dot_room: core.dot } };
    case "delegation_backends":
      return { result: { type: "delegation_backends", chatgpt_chat: CHAT_OFF, dot_room: core.dot } };
    case "delegation_my_turn":
      return { result: { type: "delegation_my_turn", items: [] } };
    default:
      return undefined;
  }
}

/** Codex 와 나눈 앞의 대화이다. 기존 앱이 실제 대화 화면으로 그린다. */
const TURN: Turn = {
  id: "turn_1", rootTurnId: null, itemsView: "full", status: "completed", error: null,
  startedAt: T0 / 1000 - 300, completedAt: T0 / 1000 - 240, durationMs: 60_000,
  items: [
    { type: "userMessage", id: "item_u1", clientId: null, content: [{ type: "text", text: "이 PR 을 리뷰하려고 해. 변경 파일을 알려 줘.", text_elements: [] }] },
    { type: "agentMessage", id: "item_a1", text: "변경 파일은 store.rs, claim.rs, live.rs 세 개입니다.", phase: null, moderation: null, memoryCitation: null, delivery: null, questions: null },
  ],
};

export const THREAD: Thread = {
  id: THREAD_ID, sessionId: "ses_dot_composer", forkedFromId: null, parentThreadId: null, preview: "이 PR 을 리뷰하려고 해.",
  ephemeral: false, section: null, sectionEnteredAt: null, projectId: null, historyMode: "paginated", modelProvider: "openai",
  model: "gpt-5", reasoningEffort: null, createdAt: T0 / 1000 - 300, updatedAt: T0 / 1000 - 240, recencyAt: null,
  status: { type: "idle" }, path: null, cwd: WORKSPACE, cliVersion: "0.0.0", originator: null, source: "appServer",
  threadSource: null, agentNickname: null, agentRole: null, gitInfo: null, name: "PR 리뷰", turns: [],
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
