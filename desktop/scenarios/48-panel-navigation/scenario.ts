// plan 48 의 시안이다: 오른쪽 패널을 바꾸는 길과 위 막대의 도구를 하나로 정리한다.
// 열기: `npm run scenario -- 48-panel-navigation` · 찍기: `npm run scenario:capture -- 48-panel-navigation`
import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, GIT_STATUS, REPLY, WORKSPACE } from "./core";
import { TodayTabs, TodayTools } from "./shared";
import { TabsA, ToolsA } from "./variants/A";
import { RailB, TabsB, ToolsB } from "./variants/B";
import { TabsC, ToolsC } from "./variants/C";

const STAGES = ["closed", "review", "last", "switch"] as const;
type StageName = (typeof STAGES)[number];
const open: readonly ScenarioStep[] = [{ click: "thread-entry" }];

const stage = (name: StageName) => ({ name, steps: open, expect: { testIds: name === "closed" ? [] : ["right-panel"], text: [REPLY] } });

/** 시안마다 단계에서 보여야 하는 것이다. */
function each(own: Record<StageName, readonly string[]>) {
  return Object.fromEntries(STAGES.map((name) => [name, { steps: open, expect: { testIds: ["c48-review", ...own[name]], text: name === "closed" ? [REPLY] : [] } }]));
}

export const scenario: Scenario = {
  label: "plan 48 · 패널 이동",
  ui: { homeCwd: WORKSPACE },
  stages: [stage("closed"), stage("review"), stage("last"), stage("switch")],
  answer,
  bridge: { gitStatus: GIT_STATUS, gitBranchSummary: { ok: false, message: "시나리오에는 원격 저장소가 없습니다" } },
  variants: [
    { id: "A", label: "A · 이름 메뉴", slots: { "top-tools": ToolsA, "panel-tabs": TabsA },
      stages: each({ closed: ["c48-tools"], review: ["c48-name"], last: ["c48-name"], switch: ["c48-name-list"] }) },
    { id: "B", label: "B · 오른쪽 레일", slots: { "top-tools": ToolsB, "panel-tabs": TabsB, "right-panel": RailB },
      stages: each({ closed: ["c48-rail"], review: ["c48-rail"], last: ["c48-rail"], switch: ["c48-rail"] }) },
    { id: "C", label: "C · 들어가는 탭만", slots: { "top-tools": ToolsC, "panel-tabs": TabsC },
      stages: each({ closed: ["c48-tools"], review: ["c48-tabs"], last: ["c48-tabs"], switch: ["c48-more-list"] }) },
    { id: "now", label: "지금 화면 (비교용)", slots: { "top-tools": TodayTools, "panel-tabs": TodayTabs } },
  ],
};
