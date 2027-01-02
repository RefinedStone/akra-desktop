// plan 58 의 고른 시안 A 이다: 답이 나온 턴에서 질문과 답 사이의 과정을 한 줄로 접는다. 화면과 단추는 제품의 것이다.
// 열기: `npm run scenario -- 58-finished-turn` · 찍기: `npm run scenario:capture -- 58-finished-turn`
import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, ANSWER_START, ASK, WORK } from "./core";
import { WorkA } from "./variants/A";

const open: ScenarioStep = { click: "thread-entry" };
// 대화를 열면 목록이 몇 프레임 동안 맨 아래로 맞춘다. 그 뒤에도 편 자리가 보이도록 여러 번 옮긴다.
const settle: readonly ScenarioStep[] = Array.from({ length: 8 }, () => ({ scroll: "turn-work" }));

export const scenario: Scenario = {
  label: "plan 58 · 끝난 턴",
  // 대화를 열었을 때와 과정을 폈을 때이다.
  stages: [
    { name: "finished", steps: [open], expect: { testIds: ["turn-work"], text: [ASK, ANSWER_START] } },
    { name: "opened", steps: [open, { click: "turn-work" }, ...settle], expect: { testIds: ["turn-work"], text: [WORK[0]!.say] } },
  ],
  answer,
  variants: [{ id: "A", label: "A · 한 줄", slots: { "turn-work": WorkA } }],
};
