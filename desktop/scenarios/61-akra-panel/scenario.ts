// plan 61 의 시안이다: Akra 패널에서 사람을 기다리는 것부터 보인다.
// 열기: `npm run scenario -- 61-akra-panel` · 찍기: `npm run scenario:capture -- 61-akra-panel`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer, REPLY, WORKSPACE } from "./core";
import { AkraPanelA } from "./variants/A";
import { AkraPanelB } from "./variants/B";
import { AkraPanelC } from "./variants/C";

const stage = (name: string): ScenarioStage => ({ name, steps: [{ click: "thread-entry" }], expect: { testIds: ["akra-variant"], text: [REPLY] } });

export const scenario: Scenario = {
  label: "plan 61 · Akra 패널",
  ui: { homeCwd: WORKSPACE, panel: "kernel" },
  // 확인할 것이 있을 때, 일만 돌 때, 병렬 실행을 끄고 일도 없을 때이다.
  stages: [stage("busy"), stage("calm"), stage("off")],
  answer,
  variants: [
    { id: "A", label: "A · 확인할 것 먼저", slots: { "kernel-panel": AkraPanelA } },
    { id: "B", label: "B · 탭 셋", slots: { "kernel-panel": AkraPanelB } },
    { id: "C", label: "C · 작업 카드", slots: { "kernel-panel": AkraPanelC } },
  ],
};
