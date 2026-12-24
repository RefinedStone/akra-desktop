// plan 56 의 고른 시안 A 이다: 결정을 맨 앞에 두고 작업 제어를 아래에 고정한다. 화면과 단추는 제품의 것이다.
// 열기: `npm run scenario -- 56-issue-panel` · 찍기: `npm run scenario:capture -- 56-issue-panel`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer, REPLY, WORKSPACE } from "./core";
import { IssuePanelA } from "./variants/A";
import { IssuePanelB } from "./variants/B";
import { IssuePanelC } from "./variants/C";

const stage = (name: string, clicks: readonly string[], testId: string): ScenarioStage =>
  ({ name, steps: ["thread-entry", ...clicks].map((click) => ({ click })), expect: { testIds: [testId], text: [REPLY] } });

export const scenario: Scenario = {
  label: "plan 56 · 이슈 패널",
  ui: { homeCwd: WORKSPACE, panel: "issues" },
  // 목록, 결정이 필요한 이슈, 실행 중인 이슈, 자동화 설정이다.
  stages: [stage("list", [], "issues-row"), stage("decide", ["issues-title"], "issue-decision-answer"),
    stage("progress", ["issues-title"], "issue-execution-state"), stage("settings", ["issues-policy-tab"], "issues-policy-setting")],
  answer,
  variants: [{ id: "A", label: "A · 결정 먼저", slots: { "issue-panel": IssuePanelA } },
    { id: "B", label: "B · 한 페이지에 접은 섹션", slots: { "issue-panel": IssuePanelB } },
    { id: "C", label: "C · 목록과 상세 나란히", slots: { "issue-panel": IssuePanelC },
      // 폭이 좁아 확인 단추가 화면 밖으로 밀린다. 그래서 카드까지만 기대한다.
      stages: { decide: { steps: [{ click: "thread-entry" }, { click: "issues-title" }], expect: { testIds: ["issue-decision-card"], text: [REPLY] } } } }],
};
