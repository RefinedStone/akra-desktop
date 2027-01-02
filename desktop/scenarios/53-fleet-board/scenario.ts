// plan 53 의 고른 시안 A 이다: 현황판에서 지금 내가 할 일을 바로 찾고 끝낸다. 화면과 단추는 제품의 것이다.
// 열기: `npm run scenario -- 53-fleet-board` · 찍기: `npm run scenario:capture -- 53-fleet-board`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer, APPROVAL, WORKSPACE } from "./core";
import { FleetA } from "./variants/A";

const stage = (name: string, text: string, approval: boolean): ScenarioStage =>
  ({ name, notifications: approval ? [APPROVAL] : [], steps: [{ click: "fleet-open" }], expect: { testIds: ["fleet", "thread-entry"], text: [text] } });

export const scenario: Scenario = {
  label: "plan 53 · 현황판",
  ui: { homeCwd: WORKSPACE },
  // 할 일이 많을 때, 저장소 하나가 답하지 않을 때, 할 일이 없을 때이다.
  stages: [stage("busy", "할 일 7개", true), stage("partial", "할 일 4개", true), stage("calm", "지금 할 일이 없습니다", false)],
  answer,
  variants: [{ id: "A", label: "A · 할 일 한 목록", slots: { main: FleetA } }],
};
