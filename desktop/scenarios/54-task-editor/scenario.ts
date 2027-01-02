// plan 54 의 고른 시안 A 이다: 작업을 목록에서 고르고 바로 고친다. 화면과 단추는 제품의 것이다.
// 열기: `npm run scenario -- 54-task-editor` · 찍기: `npm run scenario:capture -- 54-task-editor`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer, REPLY, WORKSPACE } from "./core";
import { TaskA } from "./variants/A";

const stage = (name: string, clicks: readonly string[], testId: string): ScenarioStage =>
  ({ name, steps: ["thread-entry", "kernel-edit-tasks", ...clicks].map((click) => ({ click })), expect: { testIds: [testId], text: [REPLY] } });

export const scenario: Scenario = {
  label: "plan 54 · 작업 편집",
  ui: { homeCwd: WORKSPACE, panel: "kernel" },
  // 처음 열었을 때, 작업을 고칠 때, 끝난 작업의 결과를 볼 때이다.
  stages: [stage("list", [], "task-editor-list"), stage("edit", ["task-editor-row"], "task-criterion"),
    stage("result", ["task-editor-closed", "task-editor-row", "task-editor-tab-result"], "task-evidence-criteria")],
  answer,
  variants: [{ id: "A", label: "A · 목록과 편집", slots: { "task-editor": TaskA } }],
};
