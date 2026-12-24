// plan 59 의 고른 시안 A 이다: 긴 대화에서 지금 읽는 답의 질문이 대화 위에 한 줄로 있다. 화면과 단추는 제품의 것이다.
// 열기: `npm run scenario -- 59-question-nav` · 찍기: `npm run scenario:capture -- 59-question-nav`
import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, EARLY_ASK, LAST_ASK, LAST_LINE } from "./core";
import { QuestionA } from "./variants/A";

const open: ScenarioStep = { click: "thread-entry" };
// 대화를 열면 목록이 몇 프레임 동안 맨 아래로 맞춘다. 그 뒤에 질문의 목록을 연다.
const settle: readonly ScenarioStep[] = Array.from({ length: 8 }, () => ({ scroll: "question-bar" }));

export const scenario: Scenario = {
  label: "plan 59 · 긴 대화의 질문",
  // 긴 답의 끝을 읽을 때와 질문의 목록을 열었을 때이다. 대화를 열면 마지막 답의 끝이 보인다.
  stages: [
    { name: "reading", steps: [open], expect: { testIds: ["question-bar"], text: [LAST_ASK, LAST_LINE] } },
    { name: "list", steps: [open, ...settle, { click: "question-list" }], expect: { testIds: ["question-list-list"], text: [EARLY_ASK] } },
  ],
  answer,
  variants: [{ id: "A", label: "A · 질문 줄", slots: { "question-nav": QuestionA } }],
};
