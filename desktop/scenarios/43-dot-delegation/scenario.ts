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
/** 모든 단계에서 같은 대화를 연다. 시안의 화면은 시안마다 단계마다 따로 기대한다. */
const each = (expect: Record<(typeof STAGES)[number], { testIds?: string[]; text?: string[] }>, steps: readonly ScenarioStep[] = open) =>
  Object.fromEntries(STAGES.map((stage) => [stage, { steps, expect: expect[stage] }]));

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
      stages: each({
        start: { testIds: ["dot-entry"], text: ["대화의 마지막 요청을 dot 에 보냅니다."] },
        sent: { testIds: ["dot-card-a"], text: ["dot 이 일하는 중"] },
        parallel: { testIds: ["dot-card-a"], text: ["끝나면 결과가 이 자리에 옵니다."] },
        result: { testIds: ["dot-card-a"], text: ["결과 도착", "계정 사용량 +3%p"] },
        "account-mismatch": { testIds: ["dot-card-a"], text: ["보내지 않았습니다.", "다시 맡기기"] },
      }, [...open, { scroll: "conversation" }]),
    },
    {
      id: "B",
      label: "B · 보드",
      slots: { "top-bar": TopBarB, main: BoardOrMain },
      stages: each({
        start: { testIds: ["dot-board-b"], text: ["아직 맡긴 일이 없습니다."] },
        sent: { testIds: ["dot-board-job"], text: ["dot 이 일을 나누는 중입니다."] },
        parallel: { testIds: ["dot-board-detail"], text: ["변경 파일 분석", "astra 6.3 · xhigh"] },
        result: { testIds: ["dot-board-detail"], text: ["결과 도착", "계정 사용량 +3%p"] },
        "account-mismatch": { testIds: ["dot-board-job"], text: ["내 확인 필요", "보내지 않았습니다."] },
      }, [...open, { click: "dot-board-open" }]),
    },
    {
      id: "C",
      label: "C · 타임라인",
      slots: { "top-bar": TopBarC, "right-panel": Timeline },
      stages: each({
        start: { testIds: ["dot-timeline-c"], text: ["아직 맡긴 일이 없습니다."] },
        sent: { testIds: ["dot-timeline-event"], text: ["dot 이 받음"] },
        parallel: { testIds: ["dot-timeline-event"], text: ["시험 목록 정리 시작", "astra 6.3 · effort xhigh"] },
        result: { testIds: ["dot-timeline-event"], text: ["결과 도착", "계정 사용량 +3%p"] },
        "account-mismatch": { testIds: ["dot-timeline-event"], text: ["보내지 않음"] },
      }),
    },
  ],
};
