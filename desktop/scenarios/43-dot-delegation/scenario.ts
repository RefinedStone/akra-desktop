// plan 43 dot 위임의 일을 지금 제품으로 본다. plan 43 의 고른 시안 A (대화 위 dot 줄, 대화 끝 카드) 는 plan 45 의 고른
// 시안 B 로 바뀌었다: 입력창 옆의 "dot 에 보내기", 입력창 위의 일의 수, 옆 패널 "dot 일". 시안 칸을 채우지 않고 제품이
// `core.ts` 의 답을 읽는다. 시작 상태: ChatGPT 위임 꺼짐, dot 준비.
// 열기: `npm run scenario -- 43-dot-delegation` · 찍기: `npm run scenario:capture -- 43-dot-delegation`
import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, WORKSPACE } from "./core";

const STAGES = ["start", "sent", "parallel", "result", "account-mismatch"] as const;
type StageName = (typeof STAGES)[number];
const CONVERSATION = "이 변경에서 고칠 시험을 찾아 줘.";
const RESULT_BODY = "변경 파일 3개를 분석했고, 고칠 시험 2개를 찾았습니다.";
const open: readonly ScenarioStep[] = [{ click: "thread-entry" }];
/** 맡긴 일은 대화에 끼우지 않는다. 입력창 위 줄의 "dot 일 보기" 로 옆 패널을 연다. */
const toPanel: readonly ScenarioStep[] = [...open, { click: "dot-jobs-open" }];
const PANEL = ["dot-jobs-line", "dot-jobs-panel", "dot-job"];

/** 단계마다 기대 화면이다. 모든 단계에서 대화가 열리고 "dot 에 보내기" 가 보인다. */
const OWN: Record<StageName, { steps: readonly ScenarioStep[]; testIds?: string[]; text: string[] }> = {
  start: { steps: open, text: [] },
  sent: { steps: toPanel, testIds: PANEL, text: ["dot 일 1 · 진행 1", "dot 이 일하는 중"] },
  parallel: { steps: toPanel, testIds: PANEL, text: ["끝나면 결과가 여기에 옵니다."] },
  result: { steps: toPanel, testIds: [...PANEL, "dot-job-result", "dot-handoff"], text: ["dot 일 1 · 결과 1", "결과 도착", RESULT_BODY, "계정 사용량 +3%p"] },
  "account-mismatch": {
    steps: toPanel, testIds: [...PANEL, "dot-cancel"], text: ["dot 일 1 · 확인 1", "확인 필요", "맡김 · 보내지 않음", "지금 계정으로 보냅니다."],
  },
};

function stage(name: StageName) {
  const own = OWN[name];
  return { name, steps: own.steps, expect: { testIds: ["dot-send-menu", ...(own.testIds ?? [])], text: [CONVERSATION, ...own.text] } };
}

export const scenario: Scenario = {
  label: "plan 43 · dot 위임",
  ui: { homeCwd: WORKSPACE },
  stages: [stage("start"), stage("sent"), stage("parallel"), stage("result"), stage("account-mismatch")],
  answer,
};
