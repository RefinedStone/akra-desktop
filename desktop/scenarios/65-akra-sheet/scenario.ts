// B7 verification: the selected plan 65 design rendered by product components and A1's shared JSON.
import type { Scenario } from "../../src/renderer/scenario/scenarioBridge";
import { Fixture } from "./Fixture";

export const scenario: Scenario = {
  label: "B7 · Akra sheet",
  ui: { homeCwd: "/work/sample-booking" },
  stages: [
    { name: "off", expect: { testIds: ["new-folder-thread", "fleet-open"] } },
    ...["deciding", "feature", "research", "bug", "question"].map((name) => ({
      name, steps: [{ click: "akra-open" }],
      expect: { testIds: name === "question" ? ["akra-talk", "akra-input"] : ["akra-talk", "akra-sheet", "akra-input"] },
    })),
  ],
  answer: (method) => {
    if (method === "model/list") return { result: { data: [], nextCursor: null } };
    if (method === "config/read") return { result: { config: {}, origins: {}, layers: [] } };
    return undefined;
  },
  bridge: {
    gitStatus: { ok: true, branch: "dev", files: [], truncated: false },
    gitBranchSummary: { ok: true, branch: "dev", remoteBranch: null, repository: null, base: null, commits: [], truncated: false, pullRequest: null, pullRequestError: null },
    gitFetchedAt: null, codexAppKnows: false,
  },
  variants: [{ id: "product", label: "Product", slots: { main: Fixture } }],
};
