import { describe, expect, it } from "vitest";

import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { conversationMarkdown } from "./conversationMarkdown";

const asked = (id: string, text: string, more: object[] = []) => ({ type: "userMessage", id, content: [{ type: "text", text, text_elements: [] }, ...more] }) as unknown as ThreadItem;
const said = (id: string, text: string, phase: string | null = "final_answer") => ({ type: "agentMessage", id, text, phase }) as unknown as ThreadItem;
const run = { type: "commandExecution", id: "c", command: "ls", cwd: "/", processId: null, source: "agent", status: "completed", commandActions: [], aggregatedOutput: "secret", exitCode: 0, durationMs: 1 } as unknown as ThreadItem;

describe("conversationMarkdown", () => {
  it("질문과 답만 턴의 차례로 쓴다", () => {
    expect(conversationMarkdown("제목", [
      { items: [asked("u1", "첫 질문"), said("w", "살펴봅니다", "commentary"), run, said("a1", "## 답\n\n```\n  code\n```\n")] },
      { items: [asked("u2", "둘째"), asked("u3", "하나 더"), said("a2", "네")] },
    ])).toBe("# 제목\n\n**질문**\n\n첫 질문\n\n**답**\n\n## 답\n\n```\n  code\n```\n\n---\n\n**질문**\n\n둘째\n\n하나 더\n\n**답**\n\n네\n");
  });

  it("답이 없는 턴은 일하는 동안 쓴 글을 남기고, 말이 없는 턴은 뺀다", () => {
    expect(conversationMarkdown(null, [{ items: [said("w", "살펴봅니다", "commentary"), run] }, { items: [run] }])).toBe("**답**\n\n살펴봅니다\n");
    expect(conversationMarkdown(null, [{ items: [said("w", "살펴봅니다", "commentary"), { type: "plan", id: "p", text: "" }] }])).toBe("**답**\n\n살펴봅니다\n");
  });

  it("그림만 보낸 질문은 그 이름을 쓴다", () => {
    expect(conversationMarkdown(null, [{ items: [asked("u", "", [{ type: "localImage", path: "C:\\shots\\a.png" }])] }])).toMatch(/^\*\*질문\*\*\n\n\(.*a\.png.*\)\n$/);
  });
});
