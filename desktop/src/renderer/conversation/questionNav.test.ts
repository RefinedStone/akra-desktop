import { describe, expect, it } from "vitest";

import { questionAt, questionsOf } from "./questionNav";
import type { TurnView } from "./transcript";

const turn = (...texts: string[]) => ({ id: "t", startedAt: 10, items: [
  ...texts.map((text, index) => ({ type: "userMessage", id: `ask-${index}`, content: text ? [{ type: "text", text, text_elements: [] }] : [{ type: "localImage", path: "/a.png" }] })),
  { type: "agentMessage", id: "say", text: "답" },
] }) as unknown as TurnView;

describe("questionsOf", () => {
  it("takes the first line of what the person asked in each turn", () => {
    expect(questionsOf([turn("\n  재시도 간격을 옮겨 줘  \n둘째 줄", "도중에 보낸 글"), turn("시험을 돌려 줘")])).toEqual([
      { index: 0, text: "재시도 간격을 옮겨 줘", askedAt: 10 },
      { index: 1, text: "시험을 돌려 줘", askedAt: 10 },
    ]);
  });

  it("leaves out a turn that no person started, and names one that has only an attachment", () => {
    expect(questionsOf([turn(), turn("")])).toEqual([{ index: 1, text: "글 없이 보낸 첨부", askedAt: 10 }]);
  });
});

describe("questionAt", () => {
  const questions = questionsOf([turn(), turn("첫째"), turn(), turn("둘째")]);
  it("is the question at or before the turn at the top of the view", () => {
    expect([0, 1, 2, 3].map((top) => questionAt(questions, top)?.text)).toEqual(["첫째", "첫째", "첫째", "둘째"]);
  });

  it("is the last question before the view is measured", () => {
    expect(questionAt(questions, -1)?.text).toBe("둘째");
    expect(questionAt([], -1)).toBeUndefined();
  });
});
