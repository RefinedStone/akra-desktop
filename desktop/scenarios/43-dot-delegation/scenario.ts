// plan 43 dot 위임의 시안이다 (plan 44 §5.4, §7.2). 시작 상태: ChatGPT 위임 꺼짐, dot 준비. 사용자가 열린 대화에서 일을 맡긴다.
// 열기: `npm run scenario -- 43-dot-delegation` · 찍기: `npm run scenario:capture -- 43-dot-delegation`
import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, WORKSPACE } from "./core";
import { ConversationCard, TopBarA } from "./variants/A";
import { BoardOrMain, TopBarB } from "./variants/B";
import { Timeline, TopBarC } from "./variants/C";

const STAGES = ["start", "sent", "parallel", "result", "account-mismatch"] as const;
const open: readonly ScenarioStep[] = [{ click: "thread-entry" }];
/** 단계의 공통 기대이다: 대화가 열리고 dot 줄이 보인다. */
function stage(name: (typeof STAGES)[number]) {
  return { name, steps: open, expect: { testIds: ["dot-entry"], text: ["이 변경에서 고칠 시험을 찾아 줘."] } };
}
const CONVERSATION = "이 변경에서 고칠 시험을 찾아 줘.";
const RESULT_BODY = "변경 파일 3개를 분석했고, 고칠 시험 2개를 찾았습니다.";
type StageName = (typeof STAGES)[number];
type Own = { testIds?: string[]; text?: string[] };

/**
 * 시안의 단계마다 기대 화면이다. 시안의 값은 단계의 기대를 덮으므로 공통 기대를 여기서 다시 넣는다: dot 줄과 그 상태 글, 결과
 * 단계의 결과 글, 그리고 대화가 보이는 시안(A, C)의 대화 글. B 는 보드가 본문을 덮으므로 대화 글을 보지 않는다.
 */
function each(conversation: boolean, own: Record<StageName, Own>, steps: readonly ScenarioStep[] = open) {
  return Object.fromEntries(STAGES.map((stage) => {
    const common = [
      stage === "account-mismatch" ? "dot · 계정이 다름" : "dot · akra-worker 준비됨",
      ...(conversation ? [CONVERSATION] : []),
      ...(stage === "result" ? [RESULT_BODY] : []),
    ];
    return [stage, { steps, expect: { testIds: ["dot-entry", ...(own[stage].testIds ?? [])], text: [...common, ...(own[stage].text ?? [])] } }];
  }));
}

export const scenario: Scenario = {
  label: "plan 43 · dot 위임",
  ui: { homeCwd: WORKSPACE },
  stages: [stage("start"), stage("sent"), stage("parallel"), stage("result"), stage("account-mismatch")],
  answer,
  variants: [
    {
      id: "A",
      label: "A · 대화 카드",
      slots: { "top-bar": TopBarA, "conversation-end": ConversationCard },
      stages: each(true, {
        start: { text: ["대화의 마지막 요청을 dot 에 보냅니다."] },
        sent: { testIds: ["dot-card-a"], text: ["dot 이 일하는 중"] },
        parallel: { testIds: ["dot-card-a"], text: ["끝나면 결과가 이 자리에 옵니다."] },
        result: { testIds: ["dot-card-a"], text: ["결과 도착", "계정 사용량 +3%p"] },
        "account-mismatch": { testIds: ["dot-card-a"], text: ["보내지 않았습니다.", "다시 맡기기", "맡김 · 보내지 않음"] },
      }, [...open, { scroll: "conversation" }]),
    },
    {
      id: "B",
      label: "B · 보드",
      slots: { "top-bar": TopBarB, main: BoardOrMain },
      stages: each(false, {
        start: { testIds: ["dot-board-b"], text: ["아직 맡긴 일이 없습니다."] },
        sent: { testIds: ["dot-board-job-running"], text: ["dot 이 일을 나누는 중입니다."] },
        parallel: { testIds: ["dot-board-job-running", "dot-board-detail"], text: ["변경 파일 분석", "astra 6.3 · xhigh"] },
        result: { testIds: ["dot-board-job-arrived", "dot-board-detail"], text: ["계정 사용량 +3%p"] },
        "account-mismatch": { testIds: ["dot-board-job-mine"], text: ["맡김 · 보내지 않음", "보내지 않았습니다."] },
      }, [...open, { click: "dot-board-open" }]),
    },
    {
      id: "C",
      label: "C · 타임라인",
      slots: { "top-bar": TopBarC, "right-panel": Timeline },
      stages: each(true, {
        start: { testIds: ["dot-timeline-c"], text: ["아직 맡긴 일이 없습니다."] },
        sent: { testIds: ["dot-timeline-event"], text: ["dot 이 받음"] },
        parallel: { testIds: ["dot-timeline-event"], text: ["시험 목록 정리 시작", "astra 6.3 · effort xhigh"] },
        result: { testIds: ["dot-timeline-event"], text: ["결과 도착", "계정 사용량 +3%p"] },
        "account-mismatch": { testIds: ["dot-timeline-event"], text: ["맡김 · 보내지 않음"] },
      }),
    },
  ],
};
