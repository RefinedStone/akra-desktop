import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, bridge, REPLY, WORKSPACE } from "./core";
import { IssueA } from "./variants/A";
import { IssueB } from "./variants/B";
import { IssueC } from "./variants/C";
import { IssueNow } from "./variants/now";

const steps: readonly ScenarioStep[] = [{ click: "thread-entry" }, { click: "github-create-issue" }];
const stage = (name: string, testId: string) => ({ name, steps, expect: { testIds: [testId, "ni-close"], text: [REPLY] } });
const now = (testId: string) => ({ steps, expect: { testIds: [testId] } });

export const scenario: Scenario = {
  label: "plan 55 · 새 이슈",
  ui: { homeCwd: WORKSPACE, panel: "work" },
  stages: [stage("write", "ni-write"), stage("check", "ni-write"), stage("ready", "ni-publish"), stage("unsure", "ni-unsure")],
  answer,
  bridge,
  variants: [
    { id: "now", label: "지금", slots: { "issue-create": IssueNow }, stages: { write: now("issue-draft-body"), check: now("issue-draft-body"), ready: now("issue-draft-body"), unsure: now("issue-create-recheck") } },
    { id: "A", label: "A · 두 단계", slots: { "issue-create": IssueA } },
    { id: "B", label: "B · 한 장과 탭", slots: { "issue-create": IssueB } },
    { id: "C", label: "C · 넓은 창", slots: { "issue-create": IssueC } },
  ],
};
