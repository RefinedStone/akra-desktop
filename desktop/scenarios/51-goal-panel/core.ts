// plan 51 의 값 층이다 (plan 44 §5.2): ChatGPT 대화 하나와 그 대화의 목표이다. 새 core 칸은 없다. 이 파일은 화면 코드(`*.tsx`)를
// 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type { Goal, GoalTask } from "../../src/renderer/session/goalControl";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";
import { GENERATED_CODEX_VERSION } from "../../src/shared/protocol/version";

export const HOST = "chatgpt-poc";
export const WORKSPACE = "/work/shop-web";
const THREAD_ID = "thr_goal_panel";
const TITLE = "할인 계산 정리";
const REPLY = "coupon.ts 의 할인 계산을 discount.ts 로 옮겼습니다. cart.ts 는 새 함수를 부릅니다.";
const MINUTE = 60_000;

const task = (id: string, title: string, scope: string, deliverables: string[], acceptanceCriteria: string[], dependsOn: string[] = []): GoalTask =>
  ({ id, title, scope, deliverables, acceptanceCriteria, dependsOn });

const TASKS: GoalTask[] = [
  task("T1", "지금 할인 계산 조사", "src/cart.ts, src/coupon.ts", ["계산이 다른 경우의 목록"], ["겹치는 계산을 모두 적는다"]),
  task("T2", "지금 동작을 시험으로 고정", "test/cart.test.ts", ["시험 12개"], ["새 시험이 통과한다"], ["T1"]),
  task("T3", "할인 계산을 한 함수로 옮기기", "src/discount.ts", ["discount.ts"], ["cart.ts 와 coupon.ts 가 같은 함수를 쓴다", "시험 12개가 통과한다", "변경을 직접 읽고 확인한다"], ["T2"]),
  task("T4", "쿠폰이 겹칠 때의 순서 정하기", "src/discount.ts", ["순서 규칙과 시험"], ["규칙마다 시험이 있다"], ["T3"]),
  task("T5", "옛 계산 지우기", "src/cart.ts, src/coupon.ts", ["지운 코드"], ["쓰지 않는 함수가 없다"], ["T4"]),
];

/** 화면의 "몇 분 전" 이 자연스럽도록 연 때를 기준으로 잡는다. 한 번만 읽는다: 바뀌면 앱이 새 알림으로 본다. */
const now = Date.now();

function goalAt(stage: string): Goal {
  const event = (minutes: number, kind: NonNullable<Goal["events"][number]["kind"]>, message: string) => ({ at: now - minutes * MINUTE, kind, message });
  const base: Goal = {
    id: "goal_discount", revision: 4, threadId: THREAD_ID, goal: "장바구니와 쿠폰의 할인 계산을 하나로 합치기",
    phase: "running", reason: "", backend: HOST, host: "작업실 PC", tasks: TASKS, index: 2, resumes: 0, calls: 14, available: true,
    startedAt: now - 38 * MINUTE, progressAt: now - MINUTE, approved: true, canEditPlan: false,
    events: [event(38, "status", "계획 승인"), event(30, "verification", "T1 검증 통과"), event(12, "verification", "T2 검증 통과"), event(11, "send", "T3 전송")],
  };
  const observed = {
    toolReceipt: { state: "localAdvisory", observedAt: now - 20_000 }, toolAt: now - 25_000, responseAt: now - 20_000,
    answerProgressAt: now - 40_000, verifiedCheckpointAt: now - 12 * MINUTE,
  } satisfies Partial<Goal>;
  if (stage === "review") {
    return {
      ...base, revision: 1, phase: "review", reason: "계획을 확인하세요", index: 0, calls: 0, available: false, approved: false, canEditPlan: true,
      startedAt: now - 2 * MINUTE, events: [event(2, "status", "계획 작성 완료")],
    };
  }
  if (stage === "verify") {
    return {
      ...base, ...observed, revision: 5, phase: "verify", reason: "완료 기준 하나는 직접 확인해야 합니다", hasActive: false,
      report: REPLY + "\n시험 12개가 통과했습니다.",
      verification: {
        taskId: "T3", attempt: 1, status: "unavailable",
        criteria: [
          { index: 0, source: "workspaceFile", status: "passed" }, { index: 1, source: "hostVerification", status: "passed" },
          { index: 2, source: "userReview", status: "unavailable" },
        ],
      },
      events: [...base.events, event(1, "receipt", "T3 응답 수신")],
    };
  }
  if (stage === "blocked") {
    return {
      ...base, ...observed, revision: 7, phase: "blocked", reason: "사용자의 결정이 필요합니다", index: 3, hasActive: false,
      decisionQuestion: "정액 쿠폰과 정률 쿠폰이 함께 있으면 무엇을 먼저 계산합니까?",
      decisions: [{ taskId: "T3", choice: "원 단위 버림", reason: "지금 cart.ts 의 동작과 같습니다" }],
      events: [...base.events, event(4, "verification", "T3 검증 통과"), event(1, "status", "결정 요청")],
    };
  }
  return { ...base, ...observed, reason: "T3 실행 중", hasActive: true, toolRunning: true };
}

const T0 = Math.floor(now / 1000) - 3000;
const turn = (request: string, reply: string): Turn => ({
  id: "turn_1", rootTurnId: null, itemsView: "full", status: "completed", error: null, startedAt: T0, completedAt: T0 + 600, durationMs: 600_000,
  items: [
    { type: "userMessage", id: "item_u", clientId: null, content: [{ type: "text", text: request, text_elements: [] }] },
    { type: "agentMessage", id: "item_a", text: reply, phase: null, moderation: null, memoryCitation: null, delivery: null, questions: null },
  ],
});
/** 마지막 턴이다. 실행 중인 T3 의 답은 아직 없다. */
function turnAt(stage: string): Turn {
  if (stage === "review") return turn("장바구니와 쿠폰의 할인 계산을 하나로 합쳐 줘.", "계획을 5단계로 나누었습니다. 먼저 지금 동작을 시험으로 고정합니다.");
  if (stage === "running") return turn("T2: 지금 동작을 시험으로 고정", "시험 12개를 더했습니다. 모두 통과합니다.");
  return turn("T3: 할인 계산을 한 함수로 옮기기", REPLY);
}

const THREAD: Thread & { akraExecution: unknown } = {
  id: THREAD_ID, sessionId: "ses_goal_panel", forkedFromId: null, parentThreadId: null, preview: TITLE,
  ephemeral: false, section: null, sectionEnteredAt: null, projectId: null, historyMode: "paginated", modelProvider: "openai",
  model: "gpt-6-luna", reasoningEffort: null, createdAt: T0, updatedAt: T0 + 600, recencyAt: null,
  status: { type: "idle" }, path: null, cwd: WORKSPACE, cliVersion: "0.0.0", originator: null, source: "appServer",
  threadSource: null, agentNickname: null, agentRole: null, gitInfo: null, name: TITLE, turns: [],
  akraExecution: { recorded: true, toolHost: { id: "studio", label: "작업실 PC", location: "local" }, workspace: WORKSPACE },
};

export function answer(method: string, params: unknown, stage: string, host: string): GatewayAnswer | undefined {
  if (method === "akra/gateway/info") {
    return { result: { codexVersion: GENERATED_CODEX_VERSION, gatewayVersion: "0.0.0-scenario", startedAt: "2026-01-01T00:00:00Z", upstreamRestarts: 0, host, hosts: [{ id: "local" }, { id: HOST }] } };
  }
  if (host !== HOST) return undefined;
  if (method === "thread/list") return { result: { data: [THREAD], nextCursor: null, backwardsCursor: null } };
  if (method === "thread/resume" || method === "thread/read") {
    return { result: { thread: THREAD, model: THREAD.model, modelProvider: "openai", serviceTier: null, cwd: WORKSPACE } };
  }
  if (method === "thread/turns/list") return { result: { data: [turnAt(stage)], nextCursor: null, backwardsCursor: null } };
  if (method === "model/list") return { result: { data: [], nextCursor: null } };
  if (method === "toolHost/list") return { result: { data: [{ id: "studio", label: "작업실 PC", location: "local" }], defaultToolHost: "studio" } };
  if (method === "goal/readiness") return { result: { state: "ready" } };
  // 시안의 단추는 값을 바꾸지 않는다. 단계를 바꾸면 다음 상태가 보인다.
  if (method === "goal/control") return { result: { goals: [goalAt(stage)] } };
  return undefined;
}
