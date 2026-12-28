// plan 62 의 시안 A, B, C 이다: 커밋 그래프에서 내 브랜치의 자리를 먼저 보인다.
// 열기: `npm run scenario -- 62-git-graph` · 찍기: `npm run scenario:capture -- 62-git-graph`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer, REPLY, WORKSPACE } from "./core";
import { GitGraphA } from "./variants/A";
import { GitGraphB } from "./variants/B";
import { GitGraphC } from "./variants/C";

const stage = (name: string, text: readonly string[]): ScenarioStage =>
  ({ name, steps: ["thread-entry", "tools-more", "git-graph-toggle"].map((click) => ({ click })), expect: { testIds: ["git-graph-panel"], text: [REPLY, ...text] } });

export const scenario: Scenario = {
  label: "plan 62 · 커밋 그래프",
  ui: { homeCwd: WORKSPACE },
  // 패널을 열었을 때, 커밋 하나를 볼 때, 합치다가 충돌했을 때, 저장소를 읽지 못했을 때이다.
  stages: [stage("list", ["fix/stock-lock"]), stage("commit", ["두 주문이 같은 재고를 읽고"]), stage("conflict", ["충돌 파일 2개"]), stage("failed", ["커밋을 읽지 못했습니다."])],
  answer,
  bridge: { gitMergedBranches: { ok: true, base: "origin/main", different: 1, branches: [] } },
  variants: [
    { id: "A", label: "A · 내 브랜치 먼저", slots: { "git-graph": GitGraphA } },
    { id: "B", label: "B · 커밋 펼치기", slots: { "git-graph": GitGraphB } },
    { id: "C", label: "C · 브랜치 목록 먼저", slots: { "git-graph": GitGraphC } },
  ],
};
