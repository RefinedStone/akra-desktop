// plan 58 의 값 층이다: 단계 열두 개를 거쳐 답이 나온 턴 하나이다. 새 core 칸은 없다. 값은 모두 지어낸 값이다.
// 이 파일은 화면 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { ThreadItem } from "../../src/shared/protocol/generated/v2/ThreadItem";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";

const WORKSPACE = "/work/shop-web";
const T0 = Date.UTC(2026, 11, 25, 3, 0, 0) / 1000;
export const ASK = "결제 재시도 간격을 설정으로 옮겨 줘.";
export const ANSWER_START = "재시도 간격을 설정으로 옮겼습니다.";
const ANSWER = `${ANSWER_START}\n\n- \`retry.ts\` 와 \`worker.ts\` 가 \`payment.retryDelayMs\` 를 읽습니다.\n- 기본값은 전과 같은 30초입니다.\n- 단위 시험 214개가 통과했습니다.\n\n진짜 결제 서버에서는 확인하지 않았습니다.`;

/** 모델이 일하는 동안 쓴 글과 그 뒤에 실행한 명령이다. */
const STEPS: readonly [say: string, ...commands: string[]][] = [
  ["재시도 간격을 쓰는 곳을 먼저 찾습니다.", "rg -n retryDelay src", "sed -n 1,80p src/payment/retry.ts"],
  ["상수가 두 곳에 따로 있습니다. 값은 같습니다.", "sed -n 1,60p src/payment/worker.ts"],
  ["설정을 읽는 함수가 이미 있습니다. 그것을 씁니다.", "rg -n loadConfig src", "sed -n 1,40p src/config.ts"],
  ["설정의 형식에 새 값을 더합니다.", "npm run check"],
  ["형식 검사가 한 곳에서 실패합니다. 시험의 가짜 설정에 값이 없습니다.", "rg -n fakeConfig test"],
  ["가짜 설정에 기본값을 넣습니다.", "npm run check"],
  ["형식 검사가 통과했습니다. 이제 두 파일이 설정을 읽게 바꿉니다.", "npm run check"],
  ["단위 시험을 돌립니다.", "npm test"],
  ["시험 두 개가 상수를 직접 읽습니다. 설정을 읽게 고칩니다.", "rg -n RETRY_DELAY test", "npm test"],
  ["모두 통과했습니다. 문서의 설정 표를 고칩니다.", "rg -n 재시도 docs"],
  ["표에 새 값을 더했습니다. 링크를 확인합니다.", "npm run docs:check"],
  ["마지막으로 전체 시험을 한 번 더 돌립니다.", "npm test", "git diff --stat"],
];
export const WORK = STEPS.map(([say, ...commands]) => ({ say, commands }));
export const COMMAND_COUNT = WORK.reduce((sum, { commands }) => sum + commands.length, 0);

const say = (id: string, text: string, phase: "commentary" | "final_answer"): ThreadItem =>
  ({ type: "agentMessage", id, text, phase, moderation: null, memoryCitation: null, delivery: null, questions: null });
const items: ThreadItem[] = [
  { type: "userMessage", id: "ask", clientId: null, content: [{ type: "text", text: ASK, text_elements: [] }] },
  ...WORK.flatMap(({ say: text, commands }, step) => [
    say(`say_${step}`, text, "commentary"),
    ...commands.map((command, index) => ({
      type: "commandExecution", id: `run_${step}_${index}`, command, cwd: WORKSPACE, processId: null, source: "agent", status: step === 4 - 1 ? "failed" : "completed",
      commandActions: [], aggregatedOutput: "", exitCode: step === 4 - 1 ? 1 : 0, durationMs: 1_200,
    }) as unknown as ThreadItem),
  ]),
  say("answer", ANSWER, "final_answer"),
];
const TURN: Turn = { id: "turn_1", rootTurnId: null, itemsView: "full", status: "completed", error: null, startedAt: T0 - 900, completedAt: T0 - 120, durationMs: 780_000, items };
const THREAD: Thread = {
  id: "thr_finished_turn", sessionId: "ses_finished_turn", forkedFromId: null, parentThreadId: null, preview: ASK,
  ephemeral: false, section: null, sectionEnteredAt: null, projectId: null, historyMode: "paginated", modelProvider: "openai",
  model: "gpt-6-luna", reasoningEffort: null, createdAt: T0 - 900, updatedAt: T0 - 120, recencyAt: null,
  status: { type: "idle" }, path: null, cwd: WORKSPACE, cliVersion: "0.0.0", originator: null, source: "appServer",
  threadSource: null, agentNickname: null, agentRole: null, gitInfo: null, name: "결제 재시도 간격", turns: [],
};

export function answer(method: string): GatewayAnswer | undefined {
  if (method === "thread/list") return { result: { data: [THREAD], nextCursor: null, backwardsCursor: null } };
  if (method === "thread/resume" || method === "thread/read") {
    return { result: { thread: THREAD, model: "gpt-6-luna", modelProvider: "openai", serviceTier: null, cwd: WORKSPACE,
      approvalPolicy: "untrusted", sandbox: { type: "readOnly", networkAccess: false }, reasoningEffort: "low" } };
  }
  if (method === "thread/turns/list") return { result: { data: [TURN], nextCursor: null, backwardsCursor: null } };
  return undefined;
}
