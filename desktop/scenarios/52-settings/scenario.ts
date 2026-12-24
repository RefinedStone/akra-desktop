// plan 52 의 시안이다: 설정 창에서 묶음을 찾아 가고, 긴 설명은 필요할 때만 읽는다.
// 항목과 단추는 제품의 것이다. 눌러 보면 이 시나리오 안에서 실제로 바뀐다.
// 열기: `npm run scenario -- 52-settings` · 찍기: `npm run scenario:capture -- 52-settings`
import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, bridge, WORKSPACE } from "./core";
import { SettingsA } from "./variants/A";
import { SettingsB } from "./variants/B";
import { SettingsC } from "./variants/C";

const steps: readonly ScenarioStep[] = [{ click: "settings-open" }];
/** 단계에서 보여야 하는 항목이다. */
const SHOWN = { open: "theme", connect: "delegated-chat", search: "notify-mode", extensions: "akra.tech-blog" } as const;
type StageName = keyof typeof SHOWN;
const STAGES = Object.keys(SHOWN) as StageName[];
const stage = (name: StageName) => ({ name, steps, expect: { testIds: ["settings"] } });
const each = (root: string) => Object.fromEntries(STAGES.map((name) => [name, { steps, expect: { testIds: [root, `c52-row-${SHOWN[name]}`] } }]));

export const scenario: Scenario = {
  label: "plan 52 · 설정 창",
  ui: { homeCwd: WORKSPACE },
  stages: [stage("open"), stage("connect"), stage("search"), stage("extensions")],
  answer,
  bridge,
  variants: [
    { id: "A", label: "A · 목차와 한 묶음", slots: { settings: SettingsA }, stages: each("c52-a") },
    { id: "B", label: "B · 한 줄씩", slots: { settings: SettingsB }, stages: each("c52-b") },
    { id: "C", label: "C · 창 전체", slots: { settings: SettingsC }, stages: each("c52-c") },
    { id: "now", label: "지금", slots: {}, stages: {
      connect: { steps: [...steps, { scroll: "settings-row-delegated-chat" }], expect: { testIds: ["settings-row-delegated-chat"] } },
      extensions: { steps: [...steps, { scroll: "settings-row-akra.tech-blog" }], expect: { testIds: ["settings-row-akra.tech-blog"] } },
    } },
  ],
};
