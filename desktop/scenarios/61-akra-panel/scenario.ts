// plan 61 의 시안이다: Akra 패널에서 사람을 기다리는 것부터 보인다.
// 열기: `npm run scenario -- 61-akra-panel` · 찍기: `npm run scenario:capture -- 61-akra-panel`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer, REPLY, WORKSPACE } from "./core";
import { AkraPanelA } from "./variants/A";
import { AkraPanelB } from "./variants/B";
import { AkraPanelC } from "./variants/C";

/** `text` 는 세 시안이 모두 보여야 하는 패널의 글이다. 숨긴 제품 패널에 없는 글만 적는다. */
const stage = (name: string, text: readonly string[], testId = "akra-variant"): ScenarioStage =>
  ({ name, steps: [{ click: "thread-entry" }], expect: { testIds: [testId], text: [REPLY, ...text] } });

export const scenario: Scenario = {
  label: "plan 61 · Akra 패널",
  ui: { homeCwd: WORKSPACE, panel: "kernel" },
  // 확인할 것이 있을 때, 일만 돌 때, 확인할 것을 읽지 못했을 때, 병렬 실행을 끄고 일도 없을 때이다.
  stages: [
    stage("busy", ["작업이 답을 기다립니다", "작업자가 멈춤 · 시험 2개가 실패해서 멈췄습니다."]),
    stage("calm", [], "akra-task"), stage("unknown", ["확인할 것을 읽지 못했습니다. 새로 고침을 누르세요."], "akra-unknown"),
    stage("off", [], "akra-task"),
  ],
  answer,
  variants: [
    { id: "A", label: "A · 확인할 것 먼저", slots: { "kernel-panel": AkraPanelA } },
    { id: "B", label: "B · 탭 셋", slots: { "kernel-panel": AkraPanelB } },
    { id: "C", label: "C · 작업 카드", slots: { "kernel-panel": AkraPanelC } },
  ],
};
