import { describe, expect, it } from "vitest";

import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { answerText, groupWork, turnBlocks } from "./turnBlocks";

const say = (id: string, phase: string | null) => ({ type: "agentMessage", id, text: id, phase }) as unknown as ThreadItem;
const run = (id: string) => ({ type: "commandExecution", id, command: "ls", status: "completed", commandActions: [] }) as unknown as ThreadItem;
const user = (id: string) => ({ type: "userMessage", id, content: [{ type: "text", text: id }] }) as unknown as ThreadItem;
const other = (type: string) => ({ type, id: type }) as unknown as ThreadItem;
/** 묶음은 안의 덩어리 종류로, 나머지는 id 로 적는다. */
const shown = (items: ThreadItem[], status: "completed" | "failed" | "inProgress" = "completed") =>
  groupWork({ status, items }, turnBlocks(items)).map((block) => (block.type === "work" ? block.blocks.map((each) => each.type) : block.id));

describe("groupWork", () => {
  it("puts the work before the answer in one group", () => {
    expect(shown([user("ask"), say("c1", "commentary"), run("r1"), run("r2"), other("contextCompaction"), say("c2", "commentary"), say("answer", "final_answer")]))
      .toEqual(["ask", ["agent", "activity", "other", "agent"], "answer"]);
  });

  it("keeps what the person sent and what the model did not mark as commentary", () => {
    expect(shown([user("ask"), say("c1", "commentary"), run("r1"), user("steer"), run("r2"), say("c2", "commentary"), say("unmarked", null), other("imageGeneration"), run("r3"), say("answer", "final_answer")]))
      .toEqual(["ask", ["agent", "activity"], "steer", ["activity", "agent"], "unmarked", "imageGeneration", "r3", "answer"]);
  });

  it("does not hide work when no answer is marked or the turn did not complete", () => {
    const items = [user("ask"), say("c1", "commentary"), run("r1")];
    expect(shown([...items, say("answer", null)])).toEqual(["ask", "c1", "r1", "answer"]);
    expect(shown([...items, say("answer", "final_answer")], "failed")).toEqual(["ask", "c1", "r1", "answer"]);
    expect(shown([...items, say("answer", "final_answer")], "inProgress")).toEqual(["ask", "c1", "r1", "answer"]);
  });
});

describe("answerText", () => {
  it("leaves out commentary, but not when there is nothing else", () => {
    expect(answerText([say("c1", "commentary"), run("r1"), say("partial", "partial_answer"), say("answer", "final_answer")])).toBe("partial\n\nanswer");
    expect(answerText([say("c1", "commentary"), say("c2", "commentary")])).toBe("c1\n\nc2");
    expect(answerText([say("a", null), say("b", null)])).toBe("a\n\nb");
  });
});
