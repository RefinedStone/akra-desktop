// plan 58 의 시안이다: 답이 나온 턴에서 질문과 답 사이의 과정을 어떻게 줄일지 고른다.
// 열기: `npm run scenario -- 58-finished-turn` · 찍기: `npm run scenario:capture -- 58-finished-turn`
import type { Scenario, ScenarioStep, StageExpect } from "../../src/renderer/scenario/scenarioBridge";
import { answer, ANSWER_START, WORK } from "./core";
import { WorkA } from "./variants/A";
import { WorkB } from "./variants/B";
import { WorkC } from "./variants/C";

const open: ScenarioStep = { click: "thread-entry" };
// 대화를 열면 목록이 몇 프레임 동안 맨 아래로 맞춘다. 그 뒤에도 편 자리가 보이도록 여러 번 옮긴다.
const settle: readonly ScenarioStep[] = Array.from({ length: 8 }, () => ({ scroll: "c58" }));
/** `finished` 는 대화를 열었을 때, `opened` 는 과정을 폈을 때이다. */
const stages = (seen: string): Record<string, { steps: readonly ScenarioStep[]; expect: StageExpect }> => ({
  finished: { steps: [open], expect: { testIds: ["c58"], text: [ANSWER_START] } },
  opened: { steps: [open, { click: "c58" }, ...settle], expect: { testIds: ["c58"], text: [seen] } },
});

export const scenario: Scenario = {
  label: "plan 58 · 끝난 턴",
  stages: [
    { name: "finished", steps: [open], expect: { text: [ANSWER_START] } },
    { name: "opened", steps: [open], expect: { text: [ANSWER_START] } },
  ],
  answer,
  variants: [
    { id: "A", label: "A · 한 줄", slots: { "turn-work": WorkA }, stages: stages(WORK[0]!.say) },
    { id: "B", label: "B · 단계 목록", slots: { "turn-work": WorkB }, stages: stages(WORK[0]!.commands[0]!) },
    { id: "C", label: "C · 마지막 단계", slots: { "turn-work": WorkC }, stages: stages(WORK[0]!.say) },
  ],
};
