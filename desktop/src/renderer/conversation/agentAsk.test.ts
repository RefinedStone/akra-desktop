import { describe, expect, it } from "vitest";

import { agentAnswerMessage, askResultText } from "../../shared/agentAnswer";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { answeredAskIds, askFromItem, isAskItem } from "./agentAsk";
import { turnBlocks } from "./turnBlocks";

const schema = { type: "object", properties: { pick: { type: "string", enum: ["a", "b"] } }, required: ["pick"] };
function askItem(overrides: Partial<Extract<ThreadItem, { type: "mcpToolCall" }>> = {}) {
  return {
    type: "mcpToolCall", id: "call-1", server: "akra_desktop", tool: "ui_ask", status: "completed",
    arguments: { message: "어느 쪽?", schema },
    result: { content: [{ type: "text", text: JSON.stringify({ status: "done", result: askResultText("ask-1") }) }] },
    error: null, ...overrides,
  } as Extract<ThreadItem, { type: "mcpToolCall" }>;
}
const user = (id: string, text: string) => ({ type: "userMessage", id, content: [{ type: "text", text, text_elements: [] }] }) as unknown as ThreadItem;

describe("agent ask from history (plan 36 §5.7)", () => {
  it("draws only a completed ui_ask with a drawable schema and an ask_id", () => {
    expect(askFromItem(askItem())).toMatchObject({ askId: "ask-1", message: "어느 쪽?", fields: [{ name: "pick", input: "select" }] });
    expect(askFromItem(askItem({ status: "inProgress", result: null }))).toBeNull();
    expect(askFromItem(askItem({ arguments: { message: "x", schema: { type: "object", properties: { f: { type: "object" } } } } }))).toBeNull();
    expect(askFromItem(askItem({ result: { content: [{ type: "text", text: JSON.stringify({ status: "disabled", result: "off" }) }] } as never }))).toBeNull();
    expect(isAskItem(askItem({ server: "other" }))).toBe(false);
  });

  it("reads answered asks from later user messages", () => {
    const turns = [{ items: [askItem()] }, { items: [user("u1", "다른 말"), user("u2", agentAnswerMessage({ kind: "ask", id: "ask-1", values: { pick: "a" } }))] }];
    expect([...answeredAskIds(turns)]).toEqual(["ask-1"]);
    expect(answeredAskIds([{ items: [user("u3", agentAnswerMessage({ kind: "view", id: "ask-1", values: {} }))] }]).size).toBe(0);
  });

  it("puts the ask in its own block, outside the tool activity group", () => {
    const step = { type: "mcpToolCall", id: "s1", server: "akra_desktop", tool: "ui_snapshot", status: "completed", arguments: {}, result: null, error: null } as unknown as ThreadItem;
    expect(turnBlocks([step, askItem(), { ...step, id: "s2" }]).map((block) => block.type)).toEqual(["activity", "ask", "activity"]);
  });
});
