// plan 65: 큰 일 하나를 맡긴다. Akra 가 사람 대신 dot 방에 말을 걸고, 저장소를 보고, 다음을 시킨다.
// 열기: `npm run scenario -- 65-feature` · 찍기: `npm run scenario:capture -- 65-feature`
import type { Scenario, StageExpect } from "../../src/renderer/scenario/scenarioBridge";
import { answer, WORKSPACE } from "../65-context/core";
import { STAGES, type StageName } from "./core";
import { LivePlan } from "./variants/C";

const TEXT: Record<StageName, readonly string[]> = {
  start: [],
  plan: ["dot 에게 기획을 맡겼습니다.", "정할 것을 모두 뽑아 주세요."],
  ask: ["키캡 후기", "조사 중", "후기를 어디에 보일까요?"],
  split: ["dot 이 기획을 PR 크기로 나눈다"],
  throw: ["2번과 3번을 dot 에게 던짐", "별점은 넣지 않습니다."],
  again: ["dot 에게 다시 말함", "조용함", "#42 봤습니다."],
  change: ["그것만 멈췄습니다.", "결정이 바뀌어 뺌"],
  takeover: ["두 번 조용해서 Codex 가 이어받음"],
  done: ["정한 것 8개를 모두 지킵니다."],
};

export const scenario: Scenario = {
  label: "plan 65 · 큰 일을 맡긴다",
  ui: { homeCwd: WORKSPACE },
  stages: [{ name: "start", expect: { testIds: ["feature-input"] } }, ...STAGES.slice(1).map((name) => ({ name, expect: { testIds: ["feature-input"] } }))],
  answer,
  variants: [{ id: "C", label: "C · 살아 있는 기획 한 장", slots: { main: LivePlan }, stages: Object.fromEntries(STAGES.map((name): [string, { steps: []; expect: StageExpect }] => [name, { steps: [], expect: { testIds: ["feature-talk", "feature-plan"], text: [...TEXT[name]] } }])) }],
};
