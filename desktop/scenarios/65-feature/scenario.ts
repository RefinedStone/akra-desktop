// plan 65: 말 한마디로 일을 맡긴다. 오른쪽 한 장의 구성은 일마다 다르고, 필요 없으면 열리지 않는다. 다음 단계는 Akra 가 시킨다. 안에서 dot 을 쓰는 일은 보이지 않고, 기존 dot 방을 여는 단추만 있다.
// 열기: `npm run scenario -- 65-feature` · 찍기: `npm run scenario:capture -- 65-feature`
import type { GatewayAnswer, Scenario, StageExpect } from "../../src/renderer/scenario/scenarioBridge";
import { BASE_SCENARIO } from "../../src/renderer/scenario/baseScenario";
import { WORKSPACE } from "../65-context/core";
import { answerDots, ROOM } from "./core";
import { STAGES, type StageName } from "./sheet";
import { LiveSheet } from "./variants/C";
import { EngineSettings } from "./variants/C.settings";

const TEXT: Record<StageName, readonly string[]> = {
  start: [],
  plan: ["기획부터 하겠습니다."],
  ask: ["키캡 후기", "조사 중", "후기를 어디에 보일까요?"],
  split: ["만들 순서를 정하고 있습니다"],
  build: ["합침", "만드는 중"],
  again: ["예약을 취소한 사람도 쓸 수 있어서 고칩니다"],
  change: ["그것만 멈췄습니다.", "결정이 바뀌어 뺌"],
  done: ["정한 것 8개를 모두 지킵니다.", "이제 되는 것"],
  research: ["맞는 곳", "아직 모르는 것"],
  column: ["권하는 곳", "바비큐"],
  bug: ["왜 그랬나", "세 분께 84,000원을 돌려드릴까요?"],
  quick: ["11월 3일입니다."],
  engines: ["Akra 가 일을 맡기는 곳", "준비 중"],
};

/** 기존 dot 방을 열 수 있도록 원격 호스트 하나와 dot 하나가 있다. */
function answer(method: string, params: unknown): GatewayAnswer | undefined {
  if (method !== "akra/gateway/info") return answerDots(method);
  const base = BASE_SCENARIO.answer(method, params);
  return base && "result" in base ? { result: { ...(base.result as object), hosts: [{ id: ROOM.host }] } } : base;
}

export const scenario: Scenario = {
  label: "plan 65 · 일을 맡긴다",
  ui: { homeCwd: WORKSPACE },
  stages: [{ name: "start", expect: { testIds: ["feature-input"] } }, ...STAGES.slice(1).map((name) => ({ name, expect: { testIds: ["feature-input"] } }))],
  answer,
  bridge: { "dots.getEnabled": true, "dots.isSendAllowed": false },
  variants: [{ id: "C", label: "C · 일마다 다른 한 장", slots: { main: LiveSheet, settings: EngineSettings }, stages: Object.fromEntries(STAGES.map((name): [string, { steps: { click: string }[]; expect: StageExpect }] => [name, { steps: name === "engines" ? [{ click: "settings-open" }, { click: "settings-nav-chat" }] : [], expect: { testIds: name === "engines" ? ["engine-dot", "engine-codex", "engine-claude", "engine-tunnel", "engine-plan"] : name === "start" || name === "quick" ? ["feature-talk"] : ["feature-talk", "feature-sheet"], text: [...TEXT[name]] } }])) }],
};
