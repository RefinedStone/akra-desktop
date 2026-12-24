import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, bridge, REPLY, WORKSPACE } from "./core";
import { IssueA } from "./variants/A";

const steps: readonly ScenarioStep[] = [{ click: "thread-entry" }, { click: "github-create-issue" }];
const stage = (name: string, testId: string) => ({ name, steps, expect: { testIds: [testId, "ni-close"], text: [REPLY] } });

export const scenario: Scenario = {
  label: "plan 55 · 새 이슈",
  ui: { homeCwd: WORKSPACE, panel: "work" },
  stages: [stage("write", "ni-write"), stage("check", "ni-write"), stage("ready", "ni-publish"), stage("lost", "ni-publish"), stage("unsure", "ni-unsure")],
  answer,
  bridge,
  variants: [{ id: "A", label: "A · 두 단계", slots: { "issue-create": IssueA } }],
};
