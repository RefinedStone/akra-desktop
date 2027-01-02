// plan 62 의 고른 시안 A 이다: 커밋 그래프에서 내 브랜치의 자리를 먼저 보인다.
// 열기: `npm run scenario -- 62-git-graph` · 찍기: `npm run scenario:capture -- 62-git-graph`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer, branchSummary, REPLY, WORKSPACE } from "./core";
import { GitGraphA } from "./variants/A";

const stage = (name: string, text: readonly string[], then: readonly string[] = []): ScenarioStage =>
  ({ name, steps: ["thread-entry", "tools-more", "git-graph-toggle", ...then].map((click) => ({ click })), expect: { testIds: ["git-graph-panel"], text: [REPLY, ...text] } });

export const scenario: Scenario = {
  label: "plan 62 · 커밋 그래프",
  ui: { homeCwd: WORKSPACE },
  // 패널을 열었을 때, 커밋 하나를 볼 때, main 위로 옮기는 계획, 합치다가 충돌했을 때, 저장소를 읽지 못했을 때이다.
  stages: [stage("list", ["이 브랜치의 커밋 4개 (push 전 2개) · origin/main 의 새 커밋"]),
    // 첫 줄(치워 둔 변경)을 열고 아래 커밋으로 세 번 간다.
    stage("commit", ["두 주문이 같은 재고를 읽고"], ["git-graph-row", "git-commit-next", "git-commit-next", "git-commit-next"]),
    stage("plan", ["충돌 없이 적용할 수 있습니다."], ["git-branch-move"]),
    stage("conflict", ["충돌 파일 2개"]), stage("failed", ["커밋을 읽지 못했습니다."])],
  answer,
  bridge: { gitBranchSummary: branchSummary, gitFetchedAt: async () => Math.floor(Date.now() / 1000) - 25 * 60, gitMergedBranches: { ok: true, base: "origin/main", different: 1, branches: [] } },
  variants: [
    { id: "A", label: "A · 내 브랜치 먼저", slots: { "git-graph": GitGraphA } },
  ],
};
