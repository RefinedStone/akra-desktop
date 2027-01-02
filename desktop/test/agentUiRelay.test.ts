import { afterEach, describe, expect, it, vi } from "vitest";
import { AgentUiRelay, MAX_ANSWER_CHARS, UI_CALL_DEADLINE_MS } from "../src/main/agentUiRelay";
import type { UiCallRequest } from "../src/shared/agentUi";

afterEach(() => vi.useRealTimers());

describe("AgentUiRelay", () => {
  it("accepts the answer only from the window that got the call", async () => {
    const sent: { owner: number; request: UiCallRequest }[] = [];
    const relay = new AgentUiRelay((owner, request) => { sent.push({ owner, request }); return true; });
    const pending = relay.call(7, { threadId: "t", tool: "ui_snapshot", arguments: {} });
    expect(relay.pendingThreads(7)).toEqual(["t"]);
    expect(relay.pendingThreads(8)).toEqual([]);
    expect(relay.pendingThreads(8, thread => thread === "t")).toEqual(["t"]);
    const callId = sent[0]!.request.callId;
    relay.answer(8, callId, { status: "done", text: "foreign" });
    relay.answer(7, "unknown", { status: "done", text: "unknown" });
    relay.answer(7, callId, { status: "done", text: "window view=thread thread=t panel=none" });
    expect(await pending).toEqual({ status: "done", text: "window view=thread thread=t panel=none" });
    expect(relay.pendingThreads(7)).toEqual([]);
  });

  it("fails closed on a closed window, a bad answer, a dropped owner, and the deadline", async () => {
    vi.useFakeTimers();
    expect(await new AgentUiRelay(() => false).call(1, { threadId: "t", tool: "ui_snapshot", arguments: {} }))
      .toMatchObject({ status: "not_visible" });
    let callId = "";
    const relay = new AgentUiRelay((_owner, request) => { callId = request.callId; return true; });
    const bad = relay.call(1, { threadId: "t", tool: "ui_snapshot", arguments: {} });
    relay.answer(1, callId, { status: "granted", text: "x" });
    expect(await bad).toMatchObject({ status: "denied" });
    // 기다리기 예산은 main 만 센다. 창이 낸 budget_exhausted 는 받지 않는다.
    const budget = relay.call(1, { threadId: "t", tool: "ui_wait", arguments: {} });
    relay.answer(1, callId, { status: "budget_exhausted", text: "x" });
    expect(await budget).toMatchObject({ status: "denied" });
    // 수집기 시험(collector.test.ts 의 RELAY_LIMIT)이 이 값을 기준으로 예산을 확인한다.
    expect(MAX_ANSWER_CHARS).toBe(65_536);
    const atLimit = relay.call(1, { threadId: "t", tool: "ui_snapshot", arguments: {} });
    relay.answer(1, callId, { status: "done", text: "x".repeat(MAX_ANSWER_CHARS) });
    expect(await atLimit).toMatchObject({ status: "done" });
    const tooLarge = relay.call(1, { threadId: "t", tool: "ui_snapshot", arguments: {} });
    relay.answer(1, callId, { status: "done", text: "x".repeat(MAX_ANSWER_CHARS + 1) });
    expect(await tooLarge).toEqual({ status: "too_large", text: expect.stringContaining("offset") });
    const dropped = relay.call(1, { threadId: "t", tool: "ui_snapshot", arguments: {} });
    relay.dropOwner(1);
    expect(await dropped).toMatchObject({ status: "not_visible" });
    const late = relay.call(1, { threadId: "t", tool: "ui_snapshot", arguments: {} });
    await vi.advanceTimersByTimeAsync(UI_CALL_DEADLINE_MS);
    expect(await late).toMatchObject({ status: "not_visible" });
  });

  it("tells the window when it stops waiting, so a late window does not act", () => {
    vi.useFakeTimers({ now: 5_000 });
    const sent: UiCallRequest[] = [];
    void new AgentUiRelay((_owner, request) => { sent.push(request); return true; })
      .call(1, { threadId: "t", tool: "ui_open", arguments: { target: "akra:panel/review" } });
    expect(sent[0]!.deadline).toBe(5_000 + UI_CALL_DEADLINE_MS);
  });
});
