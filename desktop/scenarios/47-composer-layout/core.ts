// plan 47 의 값 층이다 (plan 44 §5.2): 열린 대화 하나와 입력창이 이미 받는 값이다. 새 core 칸은 없다. 기존 앱은 `answer` 와
// 알림을 읽고, 시안은 `composerAt` 을 읽는다. 이 파일은 화면 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { ThreadTokenUsageUpdatedNotification } from "../../src/shared/protocol/generated/v2/ThreadTokenUsageUpdatedNotification";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";

export const WORKSPACE = "/work/shop-web";
export const THREAD_ID = "thr_composer_layout";
export const REPLY = "coupon.ts 의 할인 계산을 cart.ts 와 같은 함수로 옮겼습니다. 시험 12개가 통과했습니다.";
const T0 = Date.UTC(2026, 11, 23, 3, 0, 0) / 1000;

export interface Choice {
  readonly value: string;
  readonly hint: string;
}

/** `model/list` 가 주는 모델과 추론 수준이다. */
export const MODELS: readonly Choice[] = [
  { value: "gpt-6-luna", hint: "일상 작업" },
  { value: "gpt-6-astra", hint: "어려운 작업" },
];
export const EFFORTS: readonly Choice[] = [
  { value: "low", hint: "빠름" },
  { value: "medium", hint: "보통" },
  { value: "high", hint: "깊게" },
];
/** 앱이 아는 승인 정책과 sandbox 이다 (`nextTurnSettings.ts`). 앞의 값일수록 좁다. */
export const APPROVALS: readonly Choice[] = [
  { value: "신뢰하지 않은 명령 승인", hint: "untrusted" },
  { value: "요청 시 승인", hint: "on-request" },
  { value: "승인 요청 없음", hint: "never" },
];
export const SANDBOXES: readonly Choice[] = [
  { value: "읽기 전용", hint: "readOnly" },
  { value: "작업 폴더 쓰기", hint: "workspaceWrite" },
  { value: "전체 접근", hint: "dangerFullAccess" },
];

export interface TurnSettings {
  readonly model: string;
  readonly effort: string;
  readonly approval: string;
  readonly sandbox: string;
}

/** 대화의 지금 설정이다. 고른 값이 이것과 다르면 "다음 턴부터" 이다. */
export const CURRENT: TurnSettings = { model: "gpt-6-luna", effort: "low", approval: "신뢰하지 않은 명령 승인", sandbox: "읽기 전용" };
export const CONTEXT_PERCENT = 38;

export interface ComposerState {
  readonly draft: string;
  readonly settings: TurnSettings;
  /** 첨부한 파일의 줄 범위이다. */
  readonly files: readonly string[];
  /** 다음 턴에 같이 보낼 관련 문서이다. */
  readonly docs: readonly string[];
  readonly running: boolean;
  readonly queued: readonly string[];
}

export const DOCS = ["issue · #128 · v4", "document · docs/pricing.md · 4137fee4"] as const;

/** 단계: 쓰기, 설정 고르기, 자료 붙이기, 권한 넓히기, 턴 진행 중. */
export function composerAt(stage: string): ComposerState {
  const base: ComposerState = { draft: "", settings: CURRENT, files: [], docs: [], running: false, queued: [] };
  switch (stage) {
    case "settings":
      return { ...base, draft: "쿠폰이 두 개일 때의 시험도 추가해 줘." };
    case "attach":
      return { ...base, draft: "이 부분을 문서의 규칙대로 고쳐 줘.", files: ["cart.ts:6–12", "coupon.ts:1–20"], docs: DOCS };
    case "wider":
      return { ...base, draft: "고친 뒤에 시험을 돌려 줘.", settings: { ...CURRENT, effort: "medium", sandbox: "작업 폴더 쓰기" } };
    case "busy":
      return { ...base, running: true, queued: ["끝나면 변경 내용을 세 줄로 요약해 줘."] };
    default:
      return base;
  }
}

const turn = (id: string, ago: number, ask: string, reply: string): Turn => ({
  id, rootTurnId: null, itemsView: "full", status: "completed", error: null,
  startedAt: T0 - ago, completedAt: T0 - ago + 60, durationMs: 60_000,
  items: [
    { type: "userMessage", id: `${id}_u`, clientId: null, content: [{ type: "text", text: ask, text_elements: [] }] },
    { type: "agentMessage", id: `${id}_a`, text: reply, phase: null, moderation: null, memoryCitation: null, delivery: null, questions: null },
  ],
});
const TURNS: readonly Turn[] = [
  turn("turn_2", 300, "겹치는 계산을 하나로 합쳐 줘.", REPLY),
  turn("turn_1", 900, "장바구니 합계가 왜 틀리는지 찾아 줘.", "cart.ts 6행이 쿠폰을 두 번 뺍니다. coupon.ts 도 같은 계산을 따로 합니다."),
];

const THREAD: Thread = {
  id: THREAD_ID, sessionId: "ses_composer_layout", forkedFromId: null, parentThreadId: null, preview: "장바구니 합계",
  ephemeral: false, section: null, sectionEnteredAt: null, projectId: null, historyMode: "paginated", modelProvider: "openai",
  model: CURRENT.model, reasoningEffort: null, createdAt: T0 - 900, updatedAt: T0 - 240, recencyAt: null,
  status: { type: "idle" }, path: null, cwd: WORKSPACE, cliVersion: "0.0.0", originator: null, source: "appServer",
  threadSource: null, agentNickname: null, agentRole: null, gitInfo: null, name: "장바구니 합계 고치기", turns: [],
};

const MODEL_LIST = MODELS.map(({ value, hint }, index) => ({
  id: value, model: value, displayName: value, description: hint, hidden: false, isDefault: index === 0, defaultReasoningEffort: "low",
  supportedReasoningEfforts: EFFORTS.map((effort) => ({ reasoningEffort: effort.value, description: effort.hint })),
}));

const tokens = (totalTokens: number) => ({ totalTokens, inputTokens: totalTokens, cachedInputTokens: 0, cacheWriteInputTokens: 0, outputTokens: 0, reasoningOutputTokens: 0 });
export const TOKEN_USAGE: ThreadTokenUsageUpdatedNotification = {
  threadId: THREAD_ID, turnId: "turn_2", tokenUsage: { total: tokens(76_000), last: tokens(76_000), modelContextWindow: 200_000 },
};

export function answer(method: string): GatewayAnswer | undefined {
  if (method === "thread/list") return { result: { data: [THREAD], nextCursor: null, backwardsCursor: null } };
  if (method === "thread/resume" || method === "thread/read") {
    return {
      result: {
        thread: THREAD, model: CURRENT.model, modelProvider: "openai", serviceTier: null, cwd: WORKSPACE,
        approvalPolicy: "untrusted", sandbox: { type: "readOnly", networkAccess: false }, reasoningEffort: CURRENT.effort,
      },
    };
  }
  if (method === "thread/turns/list") return { result: { data: TURNS, nextCursor: null, backwardsCursor: null } };
  if (method === "model/list") return { result: { data: MODEL_LIST, nextCursor: null } };
  return undefined;
}
