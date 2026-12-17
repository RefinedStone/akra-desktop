// plan 43 dot 위임의 고른 시안 A 이다 (plan 44 §5.4, §7.2). 시안은 제품으로 옮겼다 (plan 43 P3): 시안 칸을 채우지 않고,
// 제품의 dot 줄과 대화 끝 카드가 `core.ts` 의 답을 읽는다. 시작 상태: ChatGPT 위임 꺼짐, dot 준비.
// 열기: `npm run scenario -- 43-dot-delegation` · 찍기: `npm run scenario:capture -- 43-dot-delegation`
import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, WORKSPACE } from "./core";

const STAGES = ["start", "sent", "parallel", "result", "account-mismatch"] as const;
type StageName = (typeof STAGES)[number];
const CONVERSATION = "이 변경에서 고칠 시험을 찾아 줘.";
const RESULT_BODY = "변경 파일 3개를 분석했고, 고칠 시험 2개를 찾았습니다.";
const open: readonly ScenarioStep[] = [{ click: "thread-entry" }];
const toEnd: readonly ScenarioStep[] = [...open, { scroll: "conversation" }];

/** 단계마다 기대 화면이다. 모든 단계에서 대화가 열리고 dot 줄이 보인다. */
const OWN: Record<StageName, { steps: readonly ScenarioStep[]; testIds?: string[]; text: string[] }> = {
  start: { steps: open, text: ["dot · akra-worker 준비됨", "대화의 마지막 요청을 dot 에 보냅니다."] },
  sent: { steps: toEnd, testIds: ["dot-card-a"], text: ["dot · akra-worker 준비됨", "dot 이 일하는 중"] },
  parallel: { steps: toEnd, testIds: ["dot-card-a"], text: ["끝나면 결과가 이 자리에 옵니다."] },
  result: { steps: toEnd, testIds: ["dot-card-a", "dot-continue"], text: ["결과 도착", RESULT_BODY, "계정 사용량 +3%p"] },
  "account-mismatch": {
    steps: toEnd, testIds: ["dot-card-a", "dot-cancel"], text: ["dot · 계정이 다름", "확인 필요", "맡김 · 보내지 않음", "지금 계정으로 보냅니다."],
  },
};

function stage(name: StageName) {
  const own = OWN[name];
  return { name, steps: own.steps, expect: { testIds: ["dot-entry", ...(own.testIds ?? [])], text: [CONVERSATION, ...own.text] } };
}

export const scenario: Scenario = {
  label: "plan 43 · dot 위임",
  ui: { homeCwd: WORKSPACE },
  stages: [stage("start"), stage("sent"), stage("parallel"), stage("result"), stage("account-mismatch")],
  answer,
};
