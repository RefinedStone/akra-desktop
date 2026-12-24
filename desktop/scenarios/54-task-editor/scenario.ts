import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, REPLY, WORKSPACE } from "./core";
import { TaskA } from "./variants/A";
import { TaskB } from "./variants/B";
import { TaskC } from "./variants/C";
import { TaskNow } from "./variants/now";

const steps: readonly ScenarioStep[] = [{ click: "thread-entry" }, { click: "kernel-edit-tasks" }];
const stage = (name: string, testId: string) => ({ name, steps, expect: { testIds: [testId], text: [REPLY] } });
const now = (testId: string) => ({ steps, expect: { testIds: [testId] } });

export const scenario: Scenario = {
  label: "plan 54 · 작업 편집",
  ui: { homeCwd: WORKSPACE, panel: "kernel" },
  stages: [stage("list", "te-list"), stage("edit", "te-form"), stage("result", "te-result")],
  answer,
  variants: [
    { id: "now", label: "지금", slots: { "task-editor": TaskNow }, stages: {
      list: now("task-editor-select"), edit: now("task-criterion"), result: { ...now("task-result-facts"), steps: [...steps, { scroll: "task-result-facts" }] },
    } },
    { id: "A", label: "A · 목록과 편집", slots: { "task-editor": TaskA } },
    { id: "B", label: "B · 옆 패널", slots: { "task-editor": TaskB } },
    { id: "C", label: "C · 창 전체 세 칸", slots: { "task-editor": TaskC } },
  ],
};
