// plan 61 의 고른 시안 A 이다: Akra 패널에서 사람을 기다리는 것부터 보인다.
// 열기: `npm run scenario -- 61-akra-panel` · 찍기: `npm run scenario:capture -- 61-akra-panel`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer, REPLY, WORKSPACE } from "./core";
import { AkraPanelA } from "./variants/A";

/** `text` 는 패널에 보여야 하는 글이다. */
const stage = (name: string, text: readonly string[], testId = "akra-look"): ScenarioStage =>
  ({ name, steps: [{ click: "thread-entry" }], expect: { testIds: [testId], text: [REPLY, ...text] } });

export const scenario: Scenario = {
  label: "plan 61 · Akra 패널",
  ui: { homeCwd: WORKSPACE, panel: "kernel" },
  // 확인할 것이 있을 때, 일만 돌 때, 확인할 것을 읽지 못했을 때, 병렬 실행을 끄고 일도 없을 때이다.
  stages: [
    stage("busy", ["완료 기준 3개 중 1개 실패", "작업이 답을 기다립니다", "작업자가 멈춤 · 시험 2개가 실패해서 멈췄습니다."]),
    stage("calm", ["다음 작업 3"], "akra-calm"), stage("unknown", ["확인할 것을 읽지 못했습니다. 새로 고침을 누르세요."], "akra-unknown"),
    stage("off", ["준비된 작업이 저절로 시작되지 않습니다"], "kernel-task"),
  ],
  answer,
  variants: [{ id: "A", label: "A · 확인할 것 먼저", slots: { "kernel-panel": AkraPanelA } }],
};
