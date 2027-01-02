// plan 65 의 고른 시안이다: 프로젝트가 수백 개일 때 Akra 하나와 말한다. 맥락은 프로젝트의 것이고 봇은 빌려 쓴다.
// 열기: `npm run scenario -- 65-context` · 찍기: `npm run scenario:capture -- 65-context`
// 처음 단계에서 엔터를 계속 누르면 모든 흐름이 이어진다. 단계는 그 흐름의 한 순간이다.
import type { Scenario, StageExpect } from "../../src/renderer/scenario/scenarioBridge";
import { answer, STAGES, WORKSPACE, type StageName } from "./core";
import { MANY, type ManyStage } from "./many";
import { OneTalk, WithMap } from "./variants/C";

const TEXT: Record<StageName | ManyStage, readonly string[]> = {
  running: ["물음 두 개 받기"],
  questions: ["위에도 모아 보기"],
  together: ["정할 것 2개"],
  unknown: ["다른 창에서 답하기"],
  typing: ["입력하는 동안 별빛 서점의 일이 끝납니다."],
  twelve: ["달력을 인쇄한다"],
  start: [],
  ask: ["키캡 탐색 봇", "사흘 전 것이라 지금 다시 보고 있습니다."],
  borrow: ["말랭이 체험 개발 봇", "말랭이 체험 리서치 봇", "키캡에서 빌림"],
  recall: ["그때 일한 봇은 없지만 맥락은 남아 있음"],
  settle: ["하던 결제 일에도 바로 넣었습니다.", "체험비는 1인 3만 원"],
  rest: ["시험 결제로 확인했습니다.", "예약과 결제가 됨"],
  locked: ["이번만 빌려주기", "회사 급식 알리미는 잠긴 프로젝트입니다."],
  unsure: ["어느 프로젝트의 버튼인가요?"],
  stopped: ["결과가 와도 버립니다.", "멈췄는지 모름"],
};
const stages = (testId: string) => Object.fromEntries([...STAGES, ...MANY].map((name): [string, { steps: []; expect: StageExpect }] => [name, { steps: [], expect: { testIds: ["context-talk", testId, "context-input"], text: [...TEXT[name]] } }]));

export const scenario: Scenario = {
  label: "plan 65 · 맥락을 빌려주는 Akra",
  ui: { homeCwd: WORKSPACE },
  stages: [{ name: "start", expect: { testIds: ["context-input"] } }, ...[...STAGES.slice(1), ...MANY].map((name) => ({ name, expect: { testIds: ["context-input"] } }))],
  answer,
  variants: [
    { id: "C", label: "C · 대화와 따라오는 한 장", slots: { main: OneTalk }, stages: stages("context-sheet") },
    { id: "D", label: "C 에서 구조 보기를 연 모습", slots: { main: WithMap }, stages: stages("context-map") },
  ],
};
