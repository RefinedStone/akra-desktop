// plan 55 의 고른 시안 A 이다: 섹션마다 쓰고, 공유본을 보고, 만든다. 화면과 단추는 제품의 것이다.
// 열기: `npm run scenario -- 55-new-issue` · 찍기: `npm run scenario:capture -- 55-new-issue`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer, bridge, REPLY, WORKSPACE } from "./core";
import { IssueA } from "./variants/A";

const stage = (name: string, clicks: readonly string[], testId: string): ScenarioStage =>
  ({ name, steps: ["thread-entry", "github-create-issue", ...clicks].map((click) => ({ click })), expect: { testIds: [testId, "issue-create-close"], text: [REPLY] } });

export const scenario: Scenario = {
  label: "plan 55 · 새 이슈",
  ui: { homeCwd: WORKSPACE, panel: "work" },
  // 처음 열었을 때, 고칠 것이 있을 때, 만들 수 있을 때, 만들기의 답을 잃을 때, 다시 열었는데 만든 결과를 모를 때이다.
  stages: [stage("write", [], "issue-create-write"), stage("check", ["issue-create-next"], "issue-create-write"), stage("ready", ["issue-create-next"], "issue-create-publish"),
    stage("lost", ["issue-create-next"], "issue-create-publish"), stage("unsure", [], "issue-create-recheck")],
  answer,
  bridge,
  variants: [{ id: "A", label: "A · 두 단계", slots: { "issue-create": IssueA } }],
};
