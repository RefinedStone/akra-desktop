// plan 52 의 고른 시안 C 이다: 설정 창에서 묶음을 찾아 가고, 긴 설명은 필요할 때만 읽는다.
// 항목과 단추는 제품의 것이다. 눌러 보면 이 시나리오 안에서 실제로 바뀐다.
// 열기: `npm run scenario -- 52-settings` · 찍기: `npm run scenario:capture -- 52-settings`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer, bridge, WORKSPACE } from "./core";
import { SettingsC } from "./variants/C";

/** 단계에서 고르는 묶음과 보여야 하는 항목이다. */
const stage = (name: string, group: string, row: string): ScenarioStage =>
  ({ name, steps: [{ click: "settings-open" }, { click: `settings-nav-${group}` }], expect: { testIds: [`settings-row-${row}`] } });

export const scenario: Scenario = {
  label: "plan 52 · 설정 창",
  ui: { homeCwd: WORKSPACE },
  stages: [stage("open", "screen", "theme"), stage("connect", "connect", "delegated-chat"), stage("extensions", "extensions", "akra.tech-blog")],
  answer,
  bridge,
  variants: [{ id: "C", label: "C · 창 전체", slots: { settings: SettingsC } }],
};
