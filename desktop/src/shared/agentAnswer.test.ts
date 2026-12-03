import { describe, expect, it } from "vitest";

import { agentAnswerMessage, askIdFromResult, askResultText, parseAgentAnswer, viewIdFromResult, viewResultText } from "./agentAnswer";

describe("agent answer message (plan 36 §5.7)", () => {
  it("round-trips ask and view answers in one fixed JSON shape", () => {
    const ask = agentAnswerMessage({ kind: "ask", id: "a-1", values: { pick: "b", ok: true } });
    expect(JSON.parse(ask)).toEqual({ akra_answer: { ask_id: "a-1", values: { pick: "b", ok: true } } });
    expect(parseAgentAnswer(ask)).toEqual({ kind: "ask", id: "a-1", values: { pick: "b", ok: true } });
    expect(parseAgentAnswer(agentAnswerMessage({ kind: "view", id: "v_2", values: {} }))).toEqual({ kind: "view", id: "v_2", values: {} });
  });

  it("ignores ordinary messages and near misses", () => {
    expect(parseAgentAnswer("고마워")).toBeNull();
    expect(parseAgentAnswer('{"akra_answer":{"ask_id":"a","values":{}},"extra":1}')).toBeNull();
    expect(parseAgentAnswer('{"akra_answer":{"ask_id":"a","view_id":"b","values":{}}}')).toBeNull();
    expect(parseAgentAnswer('{"akra_answer":{"ask_id":"a b","values":{}}}')).toBeNull();
    expect(parseAgentAnswer('{"akra_answer":{"ask_id":"a","values":[]}}')).toBeNull();
    expect(parseAgentAnswer('{"akra_answer":')).toBeNull();
    expect(() => agentAnswerMessage({ kind: "ask", id: "", values: {} })).toThrow();
  });

  it("reads the ask_id back from the tool result text", () => {
    const id = "0f8e2a4c-1111-4222-8333-944455556666";
    expect(askIdFromResult(askResultText(id))).toBe(id);
    expect(askIdFromResult("window view=thread")).toBeNull();
    expect(viewIdFromResult(viewResultText(id))).toBe(id);
    expect(askIdFromResult(viewResultText(id))).toBeNull();
  });
});
