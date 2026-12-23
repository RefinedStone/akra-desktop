// plan 47 의 시안이다: 열린 대화의 입력창 위에 쌓인 줄(문맥 압축, 파일·행 첨부, 관련 문서, 다음 턴 설정)을 어디에 둘지 고른다.
// 사람이 시안 A (한 줄에 모두) 를 골랐다 (PR #3887). B 와 C 의 코드는 고른 뒤에 지웠다.
// 열기: `npm run scenario -- 47-composer-layout` · 찍기: `npm run scenario:capture -- 47-composer-layout`
import type { Scenario, ScenarioStep, StageExpect } from "../../src/renderer/scenario/scenarioBridge";
import { answer, REPLY, TOKEN_USAGE, WORKSPACE } from "./core";
import { ComposerA } from "./variants/A";

const STAGES = ["write", "settings", "attach", "wider", "busy"] as const;
type StageName = (typeof STAGES)[number];
const open: readonly ScenarioStep[] = [{ click: "thread-entry" }];

const stage = (name: StageName) => ({
  name, steps: open, expect: { testIds: ["composer-input"], text: [REPLY] },
  notifications: [{ method: "thread/tokenUsage/updated", params: TOKEN_USAGE }],
});

/** 단계에서 보여야 하는 것이다. */
function each(settings: string) {
  const own: Record<StageName, readonly string[]> = {
    write: [], settings: [settings], attach: ["c47-chips"], wider: ["c47-consent"], busy: ["c47-queue", "c47-queue-send"],
  };
  return Object.fromEntries(STAGES.map((name): [string, { steps: readonly ScenarioStep[]; expect: StageExpect }] =>
    [name, { steps: open, expect: { testIds: ["composer-input", "c47-send", ...own[name]], text: [REPLY] } }]));
}

export const scenario: Scenario = {
  label: "plan 47 · 입력창 정리",
  ui: { homeCwd: WORKSPACE },
  stages: [stage("write"), stage("settings"), stage("attach"), stage("wider"), stage("busy")],
  answer,
  variants: [
    { id: "A", label: "A · 한 줄에 모두", slots: { composer: ComposerA }, stages: each("c47-model-pop") },
  ],
};
