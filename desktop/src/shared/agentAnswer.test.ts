import { describe, expect, it } from "vitest";

import { agentAnswerMessage, askIdFromResult, askResultText, confirmAnswer, parseAgentAnswer, shownUserText, viewIdFromResult, viewResultText } from "./agentAnswer";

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

  it("treats an answer as sent only when a turn id came back", async () => {
    await expect(confirmAnswer(Promise.resolve("turn-1"))).resolves.toBeUndefined();
    // 세션이 없거나, 접수한 턴 id 가 없거나, 요청이 실패하면 카드가 다시 보낼 수 있게 실패로 다룬다.
    await expect(confirmAnswer(undefined)).rejects.toThrow(/접수를 확인하지 못했습니다/);
    await expect(confirmAnswer(Promise.resolve(undefined))).rejects.toThrow(/접수를 확인하지 못했습니다/);
    await expect(confirmAnswer(Promise.resolve(" "))).rejects.toThrow(/접수를 확인하지 못했습니다/);
    await expect(confirmAnswer(Promise.reject(new Error("Gateway 에 연결되어 있지 않습니다.")))).rejects.toThrow(/Gateway/);
  });

  it("reads the ask_id back from the tool result text", () => {
    const id = "0f8e2a4c-1111-4222-8333-944455556666";
    expect(askIdFromResult(askResultText(id))).toBe(id);
    expect(askIdFromResult("window view=thread")).toBeNull();
    expect(viewIdFromResult(viewResultText(id))).toBe(id);
    expect(askIdFromResult(viewResultText(id))).toBeNull();
  });
});

describe("shownUserText", () => {
  it("shows an answer as words and leaves every other text alone", () => {
    expect(shownUserText(agentAnswerMessage({ kind: "ask", id: "a-1", values: { target: "main", confirm: true, tags: ["x", "y"] } })))
      .toBe('카드에 답했습니다.\ntarget: main\nconfirm: 예\ntags: ["x","y"]');
    expect(shownUserText('{"akra_answer":')).toBe('{"akra_answer":');
  });
});
