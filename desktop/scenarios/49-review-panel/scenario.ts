// plan 49 의 시안이다: 변경 패널에서 diff 위에 있는 조작 줄을 줄인다.
// 열기: `npm run scenario -- 49-review-panel` · 찍기: `npm run scenario:capture -- 49-review-panel`
import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, fileDiff, GIT_STATUS, REPLY, SUMMARY, WORKSPACE } from "./core";
import { ReviewA } from "./variants/A";
import { ReviewB } from "./variants/B";
import { ReviewC } from "./variants/C";

const STAGES = ["open", "file", "options", "done"] as const;
type StageName = (typeof STAGES)[number];
const steps: readonly ScenarioStep[] = [{ click: "thread-entry" }];
const stage = (name: StageName) => ({ name, steps, expect: { testIds: ["right-panel"], text: [REPLY] } });

/** 단계에서 보여야 하는 것이다. */
function each(root: string, own: Record<StageName, readonly string[]>) {
  return Object.fromEntries(STAGES.map((name) => [name, { steps, expect: { testIds: [root, ...own[name]] } }]));
}

export const scenario: Scenario = {
  label: "plan 49 · 변경 패널",
  ui: { homeCwd: WORKSPACE, panel: "review" },
  stages: [stage("open"), stage("file"), stage("options"), stage("done")],
  answer,
  bridge: {
    gitStatus: GIT_STATUS, gitBranchSummary: SUMMARY,
    gitFileDiff: (_cwd, path) => fileDiff(path),
  },
  variants: [
    { id: "A", label: "A · 한 줄로 모으기", slots: { "review-panel": ReviewA },
      stages: each("c49-a", { open: ["c49-next"], file: ["c49-hunk"], options: ["c49-view-list"], done: ["branch-commits"] }) },
    { id: "B", label: "B · 목록과 파일 하나", slots: { "review-panel": ReviewB },
      stages: each("c49-b", { open: ["c49-next"], file: ["c49-hunk", "c49-seen-next"], options: ["c49-view-list"], done: ["branch-commits"] }) },
    { id: "C", label: "C · 이어 읽기", slots: { "review-panel": ReviewC },
      stages: each("c49-c", { open: ["c49-hunk", "c49-next"], file: ["c49-hunk"], options: ["c49-view-list"], done: ["branch-commits"] }) },
  ],
};
