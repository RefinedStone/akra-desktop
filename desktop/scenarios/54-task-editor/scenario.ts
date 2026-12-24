import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, REPLY, WORKSPACE } from "./core";
import { TaskA } from "./variants/A";

const steps: readonly ScenarioStep[] = [{ click: "thread-entry" }, { click: "kernel-edit-tasks" }];
const stage = (name: string, testId: string) => ({ name, steps, expect: { testIds: [testId], text: [REPLY] } });

export const scenario: Scenario = {
  label: "plan 54 · 작업 편집",
  ui: { homeCwd: WORKSPACE, panel: "kernel" },
  stages: [stage("list", "te-list"), stage("edit", "te-form"), stage("result", "te-result")],
  answer,
  variants: [{ id: "A", label: "A · 목록과 편집", slots: { "task-editor": TaskA } }],
};
