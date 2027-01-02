// cd desktop && npm run scenario -- 66-akra-v4
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { snapshots, stages, type Stage } from "./core";
import { InConversation } from "./variants/A";
import { OnSheet } from "./variants/B";

function frame(name: Stage): ScenarioStage {
  return { name, expect: {
    text: [snapshots[name].title],
    testIds: ["v4-talk", "v4-sheet", ...(snapshots[name].decision ? ["v4-decide"] : [])],
  } };
}

export const scenario: Scenario = {
  label: "Akra V4 · 예시",
  ui: { homeCwd: "/work/sample" },
  bridge: {
    gitStatus: { ok: true, branch: "dev", files: [], truncated: false },
    gitBranchSummary: { ok: true, branch: "dev", remoteBranch: null, repository: null, base: null, commits: [], truncated: false, pullRequest: null, pullRequestError: null },
    codexAppKnows: false,
  },
  answer: (method) => method === "akra/project/status"
    ? { error: { code: -32601, message: "unsupported in this fixture" } } : undefined,
  stages: [frame(stages[0]), ...stages.slice(1).map(frame)],
  variants: [
    { id: "A", label: "A 대화", slots: { main: InConversation } },
    { id: "B", label: "B 한 장", slots: { main: OnSheet } },
  ],
};
