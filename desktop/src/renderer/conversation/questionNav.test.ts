import { describe, expect, it } from "vitest";

import { questionsOf } from "./questionNav";
import type { TurnView } from "./transcript";

const turn = (id: string, ...texts: string[]) => ({ id, startedAt: 10, items: texts.map((text, index) => ({ type: "userMessage", id: `${id}${index}`, content: [{ type: "text", text, text_elements: [] }] })) }) as unknown as TurnView;

describe("questionsOf", () => {
  it("takes the first line of what the person asked in each turn", () => {
    expect(questionsOf([turn("a", "\n  재시도 간격을 옮겨 줘  \n둘째 줄", "도중에 보낸 글"), turn("b", "시험을 돌려 줘")])).toEqual([
      { turnId: "a", text: "재시도 간격을 옮겨 줘", askedAt: 10 },
      { turnId: "b", text: "시험을 돌려 줘", askedAt: 10 },
    ]);
  });

  it("leaves out a turn without text", () => {
    expect(questionsOf([turn("a"), turn("b", "  ")])).toEqual([]);
  });
});
