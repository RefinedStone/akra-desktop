// plan 51 의 시안이다: 목표 패널에서 지금 할 일 하나를 크게 보이고 나머지는 메뉴로 옮긴다. "지금" 은 비교할 제품의 화면이다.
// 열기: `npm run scenario -- 51-goal-panel` · 찍기: `npm run scenario:capture -- 51-goal-panel`
import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, HOST, WORKSPACE } from "./core";
import { GoalA } from "./variants/A";
import { GoalCardB, GoalLineB } from "./variants/B";
import { GoalLineC, GoalSideC } from "./variants/C";
import { GoalNow } from "./variants/now";

const STAGES = ["review", "running", "verify", "blocked"] as const;
type StageName = (typeof STAGES)[number];
const open: readonly ScenarioStep[] = [{ click: "remote-thread-entry" }];
const stage = (name: StageName) => ({ name, steps: open, expect: { testIds: ["goal-panel"] } });

/** 실행 중에는 사람이 정할 것이 없다. */
const each = (root: string) => Object.fromEntries(STAGES.map((name) =>
  [name, { steps: open, expect: { testIds: [root, name === "running" ? "c51-stop" : "c51-decision", "c51-menu"] } }]));

export const scenario: Scenario = {
  label: "plan 51 · 목표 패널",
  ui: { homeCwd: WORKSPACE, remoteWriteHosts: [HOST] },
  stages: [stage("review"), stage("running"), stage("verify"), stage("blocked")],
  answer,
  variants: [
    { id: "A", label: "A · 필요할 때 펼치기", slots: { "goal-panel": GoalA }, stages: each("c51-a") },
    { id: "B", label: "B · 대화 끝에서 묻기", slots: { "goal-panel": GoalLineB, "conversation-end": GoalCardB }, stages: each("c51-b") },
    { id: "C", label: "C · 옆 패널", slots: { "goal-panel": GoalLineC, "right-panel": GoalSideC }, stages: each("c51-c") },
    { id: "now", label: "지금", slots: { "goal-panel": GoalNow } },
  ],
};
