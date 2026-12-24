// plan 53 의 시안이다: 현황판에서 지금 내가 할 일을 바로 찾고 끝낸다.
// 열기: `npm run scenario -- 53-fleet-board` · 찍기: `npm run scenario:capture -- 53-fleet-board`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer, WORKSPACE } from "./core";
import { FleetA } from "./variants/A";
import { FleetB } from "./variants/B";
import { FleetC } from "./variants/C";

const stage = (name: string, text: string): ScenarioStage => ({ name, steps: [{ click: "fleet-open" }], expect: { testIds: ["c53", "thread-entry"], text: [text] } });

export const scenario: Scenario = {
  label: "plan 53 · 현황판",
  ui: { homeCwd: WORKSPACE },
  // 할 일이 많을 때, 저장소 하나가 답하지 않을 때, 할 일이 없을 때이다.
  stages: [stage("busy", "할 일 7개"), stage("partial", "할 일 4개"), stage("calm", "지금 할 일이 없습니다")],
  answer,
  variants: [
    { id: "A", label: "A · 할 일 한 목록", slots: { main: FleetA } },
    { id: "B", label: "B · 목록과 상세", slots: { main: FleetB } },
    { id: "C", label: "C · 저장소별 칸", slots: { main: FleetC } },
  ],
};
