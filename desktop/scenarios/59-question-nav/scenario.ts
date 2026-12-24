// plan 59 의 시안이다: 긴 대화에서 지금 읽는 답의 질문을 알고, 앞의 질문으로 가는 방법을 고른다.
// 열기: `npm run scenario -- 59-question-nav` · 찍기: `npm run scenario:capture -- 59-question-nav`
import type { Scenario, ScenarioStep } from "../../src/renderer/scenario/scenarioBridge";
import { answer, EARLY_ASK, LAST_LINE } from "./core";
import { QuestionA } from "./variants/A";
import { QuestionB } from "./variants/B";
import { QuestionC } from "./variants/C";

const open: ScenarioStep = { click: "thread-entry" };

export const scenario: Scenario = {
  label: "plan 59 · 긴 대화의 질문",
  // 긴 답의 끝을 읽을 때와 질문의 목록을 열었을 때이다. 대화를 열면 마지막 답의 끝이 보인다.
  stages: [
    { name: "reading", steps: [open], expect: { testIds: ["c59"], text: [LAST_LINE] } },
    { name: "list", steps: [open, { click: "c59" }], expect: { testIds: ["c59"], text: [EARLY_ASK] } },
  ],
  answer,
  variants: [
    { id: "A", label: "A · 질문 줄", slots: { "question-nav": QuestionA } },
    { id: "B", label: "B · 오른쪽 눈금", slots: { "question-nav": QuestionB } },
    { id: "C", label: "C · 목록 단추", slots: { "question-nav": QuestionC } },
  ],
};
