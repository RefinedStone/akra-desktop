import { describe, expect, it } from "vitest";

import { questionReplyMessage } from "../../shared/questionReply";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { notedQuestions, openQuestions } from "./asyncQuestions";

const message = (id: string, questions: unknown = null) => ({ type: "agentMessage", id, text: id, phase: "final_answer", questions }) as unknown as ThreadItem;
const user = (text: string) => ({ type: "userMessage", id: text, clientId: null, content: [{ type: "text", text, text_elements: [] }] }) as unknown as ThreadItem;
const reply = (itemId: string) => user(questionReplyMessage([{ itemId, index: 0, question: "q", answer: "a" }]));

describe("notedQuestions", () => {
  it("follows the questions of a thread from its notifications", () => {
    const seen = (waiting: readonly string[], item: ThreadItem) => notedQuestions(waiting, "item/completed", { item });
    const asked = seen(seen(["ask-0"], message("ask-1", [{ title: "q", options: null }])), message("plain"));
    expect(asked).toEqual(["ask-0", "ask-1"]);
    expect(seen(asked, message("ask-1", [{ title: "q", options: null }]))).toBe(asked);
    expect(seen(asked, user("이것도 고치세요"))).toBe(asked);
    expect(seen(asked, reply("ask-0"))).toEqual(["ask-1"]);
    expect(notedQuestions(asked, "turn/completed", {})).toBe(asked);
    expect(notedQuestions(asked, "turn/started", {})).toEqual([]);
  });
});

describe("openQuestions", () => {
  const items = [user("일을 시작하세요"), message("ask-1", [{ title: "q", options: ["a"] }]), message("plain"), message("ask-2", [{ title: "q", options: null }])];

  it("keeps the questions without a reply, also after another message", () => {
    expect(openQuestions(items, []).map((item) => item.id)).toEqual(["ask-1", "ask-2"]);
    expect(openQuestions([...items, user("이것도 고치세요")], []).map((item) => item.id)).toEqual(["ask-1", "ask-2"]);
  });

  it("drops a question when its reply is recorded or on its way", () => {
    expect(openQuestions([...items, reply("ask-1")], []).map((item) => item.id)).toEqual(["ask-2"]);
    expect(openQuestions(items, [reply("ask-2")]).map((item) => item.id)).toEqual(["ask-1"]);
  });
});
