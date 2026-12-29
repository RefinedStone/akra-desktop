// plan 65: 큰 일 하나를 맡긴다. 기획, 쪼개기, 개발, 검토는 전문 봇이 하고, Akra 는 영수증만 보고 다음 봇을 부른다.
// 열기: `npm run scenario -- 65-feature` · 찍기: `npm run scenario:capture -- 65-feature`
import type { Scenario, StageExpect } from "../../src/renderer/scenario/scenarioBridge";
import { answer, WORKSPACE } from "../65-context/core";
import { STAGES, type StageName } from "./core";
import { LivePlan } from "./variants/C";

const TEXT: Record<StageName, readonly string[]> = {
  start: [],
  plan: ["기획 봇에게 맡겼습니다."],
  ask: ["키캡 후기", "조사 중", "후기를 어디에 보일까요?"],
  split: ["기획을 읽고 PR 크기로 나눈다"],
  build: ["2번과 3번을 개발 봇에게"],
  fix: ["같은 조각을 개발 봇에게 돌려보냄", "고치는 중"],
  change: ["그것만 멈췄습니다.", "결정이 바뀌어 뺌"],
  done: ["정한 것 8개를 모두 지킵니다.", "합친 것이 기획 8개와 같음"],
};

export const scenario: Scenario = {
  label: "plan 65 · 큰 일을 맡긴다",
  ui: { homeCwd: WORKSPACE },
  stages: [{ name: "start", expect: { testIds: ["feature-input"] } }, ...STAGES.slice(1).map((name) => ({ name, expect: { testIds: ["feature-input"] } }))],
  answer,
  variants: [{ id: "C", label: "C · 살아 있는 기획 한 장", slots: { main: LivePlan }, stages: Object.fromEntries(STAGES.map((name): [string, { steps: []; expect: StageExpect }] => [name, { steps: [], expect: { testIds: ["feature-talk", "feature-plan"], text: [...TEXT[name]] } }])) }],
};
