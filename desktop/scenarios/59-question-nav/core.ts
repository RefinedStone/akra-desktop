// plan 59 의 값 층이다: 턴 열네 개인 긴 대화이다. 새 core 칸은 없다. 값은 모두 지어낸 값이다.
// 이 파일은 화면 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { ThreadItem } from "../../src/shared/protocol/generated/v2/ThreadItem";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";

const WORKSPACE = "/work/shop-web";
// 목록에 지난 시간이 보인다. 언제 찍어도 같은 글이 되게 지금을 기준으로 쓴다.
const T0 = Math.floor(Date.now() / 1000);
/** 질문과 답의 문단 수이다. */
const TALK: readonly [ask: string, paragraphs: number][] = [
  ["결제 재시도 간격을 설정으로 옮겨 줘.", 5],
  ["실패한 요청이 왜 두 번 기록되는지 찾아 줘.", 9],
  ["그 중복을 없애고 시험을 더해 줘.", 4],
  ["시험이 느린 까닭을 알려 줘.", 12],
  ["느린 시험 세 개만 빠르게 고쳐 줘.", 6],
  ["배포 순서를 문서로 정리해 줘.", 14],
  ["문서에서 되돌리는 방법이 빠졌어. 더해 줘.", 3],
  ["환불 API 는 같은 문제가 없는지 봐 줘.", 10],
  ["환불 쪽도 같은 방법으로 고쳐 줘.", 5],
  ["설정 값이 틀리면 어떻게 되는지 확인해 줘.", 8],
  ["틀린 값이면 시작할 때 멈추게 해 줘.", 4],
  ["운영에서 쓰는 값은 어디에 적혀 있어?", 2],
  ["그 값을 바꿀 때 누가 확인해야 해?", 3],
  ["지금까지 바꾼 것을 서비스마다 정리해 줘.", 16],
];
export const LAST_ASK = TALK.at(-1)![0];
export const EARLY_ASK = TALK[7]![0];
export const LAST_LINE = "16번째 서비스에서 확인한 내용입니다.";

const paragraphs = (count: number) => Array.from({ length: count }, (_, index) =>
  `${index + 1}번째 서비스에서 확인한 내용입니다. 재시도 간격과 실패한 요청의 수를 함께 보고, 바꾼 값이 다른 서비스에 미치는 영향을 적습니다. 기본값은 전과 같습니다.`).join("\n\n");
const TURNS: Turn[] = TALK.map(([ask, count], index) => {
  const startedAt = T0 - (TALK.length - index) * 1_500;
  const items = [
    { type: "userMessage", id: `ask_${index}`, clientId: null, content: [{ type: "text", text: ask, text_elements: [] }] },
    { type: "agentMessage", id: `answer_${index}`, text: paragraphs(count), phase: "final_answer", moderation: null, memoryCitation: null, delivery: null, questions: null },
  ] as unknown as ThreadItem[];
  return { id: `turn_${index}`, rootTurnId: null, itemsView: "full", status: "completed", error: null, startedAt, completedAt: startedAt + 240, durationMs: 240_000, items };
});
const THREAD: Thread = {
  id: "thr_question_nav", sessionId: "ses_question_nav", forkedFromId: null, parentThreadId: null, preview: TALK[0]![0],
  ephemeral: false, section: null, sectionEnteredAt: null, projectId: null, historyMode: "paginated", modelProvider: "openai",
  model: "gpt-6-luna", reasoningEffort: null, createdAt: T0 - 22_000, updatedAt: T0 - 120, recencyAt: null,
  status: { type: "idle" }, path: null, cwd: WORKSPACE, cliVersion: "0.0.0", originator: null, source: "appServer",
  threadSource: null, agentNickname: null, agentRole: null, gitInfo: null, name: "결제 재시도", turns: [],
};

export function answer(method: string): GatewayAnswer | undefined {
  if (method === "thread/list") return { result: { data: [THREAD], nextCursor: null, backwardsCursor: null } };
  if (method === "thread/resume" || method === "thread/read") {
    return { result: { thread: THREAD, model: "gpt-6-luna", modelProvider: "openai", serviceTier: null, cwd: WORKSPACE,
      approvalPolicy: "untrusted", sandbox: { type: "readOnly", networkAccess: false }, reasoningEffort: "low" } };
  }
  if (method === "thread/turns/list") return { result: { data: [...TURNS].reverse(), nextCursor: null, backwardsCursor: null } };
  return undefined;
}
