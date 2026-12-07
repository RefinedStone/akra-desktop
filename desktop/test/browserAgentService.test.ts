import { afterEach, describe, expect, it, vi } from "vitest";
import { BrowserAgentService, type BrowserAgentHost } from "../src/main/browserAgentService";
import type { BrowserBrokerCall } from "../src/main/browserAgentTransport";
import type { BrowserToolResult } from "../src/shared/browserAgent";

function setup(uiWaitBudgetMs?: number) {
  let callbacks!: Parameters<ConstructorParameters<typeof BrowserAgentService>[1]>[0];
  let change!: Parameters<BrowserAgentHost["onViewChange"]>[0];
  const view = { generation: 1, visible: true, profileId: "default", url: "about:blank", title: "" };
  const result: BrowserToolResult = { content: [{ type: "text", text: "done" }] };
  const engine = { attached: true, execute: vi.fn(async () => result), dispose: vi.fn() };
  const broker = {
    start: vi.fn(async () => undefined),
    prepare: vi.fn(async (_bundles?: readonly string[]) => ({ registrationId: "r", sessionFile: "private-file" })),
    bind: vi.fn(async () => undefined), revoke: vi.fn(async () => undefined),
    answer: vi.fn(), fail: vi.fn(), close: vi.fn(async () => undefined),
  };
  // The setting is owned by main; renderer visibility is deliberately separate.
  let globalUi = { enabled: true, revision: 0 };
  const setGlobalUi = (enabled: boolean) => {
    if (enabled !== globalUi.enabled) globalUi = { enabled, revision: globalUi.revision + 1 };
  };
  const host: BrowserAgentHost = {
    command: "electron", args: ["browserMcp.js"], view: () => view,
    automation: () => engine, notify: vi.fn(),
    onViewChange: (listener) => { change = listener; return () => undefined; },
    lastFocused: vi.fn((owners: readonly number[]) => owners.at(-1) ?? null),
    uiPolicy: () => globalUi,
    ui: vi.fn(async () => ({ status: "done" as const, text: "window view=thread thread=t panel=none" })),
    uiChanged: vi.fn(),
    uiAsked: vi.fn(),
  };
  const service = new BrowserAgentService(host, (listeners) => { callbacks = listeners; return broker; }, uiWaitBudgetMs);
  const call = (tool: string, args: unknown = {}, threadId = "t") => {
    const frame: BrowserBrokerCall = { requestId: "q", registrationId: "r", threadId, tool, arguments: args };
    callbacks.onCall(frame);
  };
  const bind = async () => {
    await service.prepare(1);
    service.setActiveThread(1, "t");
    await service.bind(1, "r", "t");
  };
  return { service, broker, engine, view, host, call, bind, setGlobalUi, closeBroker: () => callbacks.onClosed(new Error("closed")), change: (kind: Parameters<typeof change>[1]) => change(1, kind) };
}

afterEach(() => vi.useRealTimers());
describe("BrowserAgentService", () => {
  it("does not revive a closed broker when a hidden view returns", async () => {
    const h = setup();
    await h.bind();
    h.closeBroker();
    h.change("hidden");
    h.change("shown");
    expect(h.service.status(1).phase).toBe("unavailable");
    expect(() => h.service.resume(1)).toThrow();
    await h.service.close();
  });
  it("allows a 45-second condition wait to finish after 35 seconds", async () => {
    vi.useFakeTimers();
    const h = setup();
    await h.bind();
    let finish!: (value: BrowserToolResult) => void;
    h.engine.execute.mockImplementation(() => new Promise(resolve => { finish = resolve; }));
    const answered = new Promise<void>(resolve => h.broker.answer.mockImplementation(() => resolve()));
    h.call("browser_wait", { text: "ready", timeoutMs: 45_000 });
    await vi.advanceTimersByTimeAsync(35_000);
    expect(h.broker.fail).not.toHaveBeenCalled();
    finish({ content: [{ type: "text", text: "ready" }] });
    await answered;
    await h.service.close();
  });
  it("rejects another window and thread without executing browser actions", async () => {
    const h = setup();
    await h.bind();
    await expect(h.service.release(2, "r")).rejects.toThrow();
    h.call("browser_click", { ref: "e1" }, "other");
    expect(h.broker.fail).toHaveBeenCalledWith("q", "not_authorized", expect.any(String));
    expect(h.engine.execute).not.toHaveBeenCalled();
    await h.service.close();
  });

  it("pauses on hide and requires explicit resume after the view returns", async () => {
    const h = setup();
    await h.bind();
    h.view.visible = false;
    h.change("hidden");
    expect(h.service.status(1).phase).toBe("paused");
    expect(h.engine.dispose).toHaveBeenCalledOnce();
    h.view.visible = true;
    h.change("shown");
    h.call("browser_snapshot");
    expect(h.broker.fail).toHaveBeenCalledWith("q", "paused", expect.any(String));
    h.service.resume(1);
    expect(h.service.status(1).phase).toBe("active");
    await h.service.close();
  });

  it("completes human handoff only after explicit resume", async () => {
    const h = setup();
    await h.bind();
    const answered = new Promise<void>((resolve) => h.broker.answer.mockImplementation(() => resolve()));
    h.call("browser_handoff", { reason: "Sign in manually" });
    expect(h.service.status(1).phase).toBe("handoff");
    expect(h.broker.answer).not.toHaveBeenCalled();
    h.service.resume(1);
    await answered;
    expect(h.service.status(1).phase).toBe("active");
    await h.service.close();
  });

  it("routes UI tools to the last focused window that shows the thread, without a browser view", async () => {
    const h = setup();
    h.view.visible = false;
    await expect(h.service.prepare(1)).rejects.toThrow();
    await h.service.prepare(1, ["ui"]);
    expect(h.broker.prepare).toHaveBeenLastCalledWith(["ui"]);
    await h.service.bind(1, "r", "t");
    const answered = () => new Promise<void>((resolve) => h.broker.answer.mockImplementationOnce(() => resolve()));
    let next = answered();
    h.call("ui_snapshot");
    await next;
    expect(h.host.ui).not.toHaveBeenCalled();
    expect(h.broker.answer).toHaveBeenLastCalledWith("q", { content: [{ type: "text", text: expect.stringContaining("not_visible") }], isError: true });
    h.service.setActiveThread(1, "t");
    h.service.setActiveThread(2, "t");
    h.service.setActiveThread(3, "other");
    next = answered();
    h.call("ui_open", { target: "akra:panel/review" });
    await next;
    expect(h.host.lastFocused).toHaveBeenLastCalledWith([1, 2]);
    expect(h.host.ui).toHaveBeenCalledWith(2, { threadId: "t", tool: "ui_open", arguments: { target: "akra:panel/review" } });
    expect(h.broker.answer).toHaveBeenLastCalledWith("q", { content: [{ type: "text", text: JSON.stringify({ status: "done", result: "window view=thread thread=t panel=none" }) }] });
    // 준비한 commit 버튼(plan 36 §5.5)은 실패가 아니다. 사람이 누를 차례이다.
    vi.mocked(h.host.ui).mockResolvedValueOnce({ status: "awaiting_user", text: "action task-editor/save is prepared" });
    next = answered();
    h.call("ui_invoke", { action: "task-editor/save" });
    await next;
    expect(h.broker.answer.mock.lastCall![1].isError).toBeUndefined();
    h.call("browser_status");
    expect(h.broker.fail).toHaveBeenCalledWith("q", "not_authorized", expect.any(String));
    expect(h.service.status(1).phase).toBe("idle");
    await h.service.close();
  });

  it("keeps the per-conversation off state in main for every window", async () => {
    const h = setup();
    expect(h.service.uiState("t")).toEqual({ threadId: "t", registered: false, enabled: false });
    expect(() => h.service.setUiEnabled("t", false)).toThrow();
    await h.service.prepare(1, ["ui"]);
    await h.service.bind(1, "r", "t");
    expect(h.host.uiChanged).toHaveBeenLastCalledWith({ threadId: "t", registered: true, enabled: true });
    expect(h.service.setUiEnabled("t", false)).toEqual({ threadId: "t", registered: true, enabled: false });
    expect(h.host.uiChanged).toHaveBeenLastCalledWith({ threadId: "t", registered: true, enabled: false });
    h.service.setActiveThread(2, "t");
    const answered = new Promise<void>((resolve) => h.broker.answer.mockImplementationOnce(() => resolve()));
    h.call("ui_open", { target: "akra:panel/review" });
    await answered;
    expect(h.host.ui).not.toHaveBeenCalled();
    expect(h.broker.answer).toHaveBeenLastCalledWith("q", { content: [{ type: "text", text: expect.stringContaining("disabled") }], isError: true });
    await h.service.release(1, "r");
    expect(h.host.uiChanged).toHaveBeenLastCalledWith({ threadId: "t", registered: false, enabled: false });
    await h.service.close();
  });

  it.each(["disable", "disable-enable", "global-disable", "global-disable-enable", "revoke-rebind", "window-aba", "turn-change"] as const)(
    "does not publish pending ui_wait data after %s", async (change) => {
      const h = setup();
      await h.service.prepare(1, ["ui"]);
      await h.service.bind(1, "r", "t");
      h.service.setActiveThread(2, "t");
      h.service.uiTurn("t", "turn-a");
      let finish!: (answer: Awaited<ReturnType<BrowserAgentHost["ui"]>>) => void;
      vi.mocked(h.host.ui).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
      const answered = new Promise<void>(resolve => h.broker.answer.mockImplementationOnce(() => resolve()));
      h.call("ui_wait", { timeout_ms: 10_000 });
      expect(h.host.ui).toHaveBeenCalledOnce();
      if (change === "disable" || change === "disable-enable") {
        h.service.setUiEnabled("t", false);
        if (change === "disable-enable") h.service.setUiEnabled("t", true);
      } else if (change === "global-disable" || change === "global-disable-enable") {
        h.setGlobalUi(false);
        if (change === "global-disable-enable") h.setGlobalUi(true);
      } else if (change === "revoke-rebind") {
        await h.service.release(1, "r");
        await h.service.prepare(1, ["ui"]);
        await h.service.bind(1, "r", "t");
      } else if (change === "window-aba") {
        h.service.setActiveThread(2, "other");
        h.service.setActiveThread(2, "t");
      } else {
        h.service.uiTurn("t", "turn-b");
      }
      finish({ status: "done", text: "event-after-revocation" });
      await answered;
      const result = h.broker.answer.mock.lastCall![1];
      expect(result.isError).toBe(true);
      expect(JSON.parse(result.content[0].text).status).toBe(
        change === "window-aba" || change === "turn-change" ? "not_visible" : "disabled");
      expect(result.content[0].text).not.toContain("event-after-revocation");
      await h.service.close();
    },
  );

  it.each([
    ["ui_snapshot", "disable", "disabled"],
    ["ui_snapshot", "disable-enable", "disabled"],
    ["ui_snapshot", "global-disable", "disabled"],
    ["ui_snapshot", "global-disable-enable", "disabled"],
    ["ui_snapshot", "revoke-rebind", "disabled"],
    ["ui_snapshot", "window-change", "not_visible"],
    ["ui_snapshot", "window-aba", "not_visible"],
    ["ui_snapshot", "window-close", "not_visible"],
    ["ui_snapshot", "broker-close", "disabled"],
    ["ui_snapshot", "service-close", "disabled"],
    ["ui_snapshot", "global-and-selection", "disabled"],
    ["ui_open", "global-disable-enable", "disabled"],
    ["ui_fill", "global-disable-enable", "disabled"],
    ["ui_invoke", "global-disable-enable", "disabled"],
  ] as const)("does not publish or retry pending %s after %s", async (tool, change, status) => {
    const h = setup();
    try {
      await h.service.prepare(1, ["ui"]);
      await h.service.bind(1, "r", "t");
      h.service.setActiveThread(2, "t");
      let finish!: (answer: Awaited<ReturnType<BrowserAgentHost["ui"]>>) => void;
      vi.mocked(h.host.ui).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
      const answered = new Promise<void>(resolve => h.broker.answer.mockImplementationOnce(() => resolve()));
      h.call(tool);
      expect(h.host.ui).toHaveBeenCalledExactlyOnceWith(2, { threadId: "t", tool, arguments: {} });
      expect(h.broker.answer).not.toHaveBeenCalled();
      if (change === "disable" || change === "disable-enable") {
        h.service.setUiEnabled("t", false);
        if (change === "disable-enable") h.service.setUiEnabled("t", true);
      } else if (change === "global-disable" || change === "global-disable-enable") {
        h.setGlobalUi(false);
        if (change === "global-disable-enable") h.setGlobalUi(true);
      } else if (change === "revoke-rebind") {
        await h.service.release(1, "r");
        await h.service.prepare(1, ["ui"]);
        await h.service.bind(1, "r", "t");
      } else if (change === "window-change" || change === "window-aba") {
        h.service.setActiveThread(2, "other");
        if (change === "window-aba") h.service.setActiveThread(2, "t");
      } else if (change === "window-close") {
        await h.service.releaseOwner(2);
      } else if (change === "broker-close") {
        h.closeBroker();
      } else if (change === "service-close") {
        await h.service.close();
      } else {
        h.setGlobalUi(false);
        h.service.setActiveThread(2, "other");
      }
      finish({ status: "done", text: "private-result-after-revocation" });
      await answered;
      expect(h.broker.answer).toHaveBeenCalledOnce();
      const result = h.broker.answer.mock.lastCall![1];
      expect(result.isError).toBe(true);
      expect(JSON.parse(result.content[0].text).status).toBe(status);
      expect(result.content[0].text).not.toContain("private-result-after-revocation");
      // The renderer may already have applied the action. It is never replayed.
      expect(h.host.ui).toHaveBeenCalledOnce();
    } finally { await h.service.close(); }
  });

  it.each([
    ["ui_snapshot", "done"],
    ["ui_open", "needs_user"],
    ["ui_fill", "done"],
    ["ui_invoke", "awaiting_user"],
  ] as const)("forwards %s once when only the ui_wait turn changes", async (tool, status) => {
    const h = setup();
    try {
      await h.service.prepare(1, ["ui"]);
      await h.service.bind(1, "r", "t");
      h.service.setActiveThread(2, "t");
      h.service.uiTurn("t", "turn-a");
      let finish!: (answer: Awaited<ReturnType<BrowserAgentHost["ui"]>>) => void;
      vi.mocked(h.host.ui).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
      const answered = new Promise<void>(resolve => h.broker.answer.mockImplementationOnce(() => resolve()));
      h.call(tool);
      expect(h.host.ui).toHaveBeenCalledOnce();
      expect(h.broker.answer).not.toHaveBeenCalled();
      h.service.uiTurn("t", "turn-b");
      finish({ status, text: "current-renderer-result" });
      await answered;
      expect(h.broker.answer).toHaveBeenCalledExactlyOnceWith("q", {
        content: [{ type: "text", text: JSON.stringify({ status, result: "current-renderer-result" }) }],
      });
      expect(h.host.ui).toHaveBeenCalledOnce();
    } finally { await h.service.close(); }
  });

  it.each([false, true])("blocks every UI tool after global opt-out (visible=%s), without revoking the registration", async visible => {
    const h = setup();
    try {
      await h.service.prepare(1, ["ui"]);
      await h.service.bind(1, "r", "t");
      if (visible) h.service.setActiveThread(2, "t");
      h.setGlobalUi(false);
      const ask = { message: "private question", schema: { type: "object", properties: { pick: { type: "boolean" } } } };
      const view = { view: { parts: [{ type: "text", markdown: "private view" }] } };
      for (const [tool, args] of [
        ["ui_ask", ask], ["ui_present", view], ["ui_snapshot", {}], ["ui_open", {}],
        ["ui_fill", {}], ["ui_invoke", {}], ["ui_wait", {}],
      ] as const) {
        h.call(tool, args);
        await vi.waitFor(() => expect(h.broker.answer).toHaveBeenCalled());
        const result = h.broker.answer.mock.lastCall![1];
        expect(result.isError).toBe(true);
        expect(JSON.parse(result.content[0].text).status).toBe("disabled");
        expect(result.content[0].text).not.toMatch(/ask_id=|view_id=|private question|private view/);
        h.broker.answer.mockClear();
      }
      expect(h.host.ui).not.toHaveBeenCalled();
      expect(h.host.uiAsked).not.toHaveBeenCalled();
      expect(h.service.uiState("t")).toEqual({ threadId: "t", registered: true, enabled: true });
      // Re-enabling global settings restores only an independently enabled conversation.
      h.service.setUiEnabled("t", false);
      h.setGlobalUi(true);
      h.call("ui_ask", ask);
      expect(JSON.parse(h.broker.answer.mock.lastCall![1].content[0].text).status).toBe("disabled");
      h.service.setUiEnabled("t", true);
      h.call("ui_present", view);
      expect(JSON.parse(h.broker.answer.mock.lastCall![1].content[0].text)).toMatchObject({ status: "done", result: expect.stringMatching(/^view_id=/) });
      expect(h.host.ui).not.toHaveBeenCalled();
    } finally { await h.service.close(); }
  });

  it("does not apply the screen-control global opt-out to browser-only tools", async () => {
    const h = setup();
    try {
      await h.bind();
      h.setGlobalUi(false);
      h.call("browser_status");
      expect(h.broker.answer).toHaveBeenCalledOnce();
      expect(h.broker.answer.mock.lastCall![1].isError).toBeUndefined();
    } finally { await h.service.close(); }
  });

  it("answers ui_ask at once with an ask_id and flags the thread only when no window shows it", async () => {
    const h = setup();
    await h.service.prepare(1, ["ui"]);
    await h.service.bind(1, "r", "t");
    const ask = { message: "어느 쪽?", schema: { type: "object", properties: { pick: { type: "boolean" } } } };
    h.call("ui_ask", ask);
    await vi.waitFor(() => expect(h.broker.answer).toHaveBeenCalledTimes(1));
    const first = JSON.parse(h.broker.answer.mock.calls[0]![1].content[0].text);
    expect(first.status).toBe("done");
    expect(first.result).toMatch(/^ask_id=[0-9a-f-]{36}. /);
    expect(h.broker.answer.mock.calls[0]![1].isError).toBeUndefined();
    expect(h.host.uiAsked).toHaveBeenCalledWith("t");
    expect(h.host.ui).not.toHaveBeenCalled();
    h.service.setActiveThread(1, "t");
    h.call("ui_ask", ask);
    await vi.waitFor(() => expect(h.broker.answer).toHaveBeenCalledTimes(2));
    expect(JSON.parse(h.broker.answer.mock.calls[1]![1].content[0].text).result).not.toBe(first.result);
    expect(h.host.uiAsked).toHaveBeenCalledTimes(1);
    expect(h.host.ui).not.toHaveBeenCalled();
    await h.service.close();
  });

  it("answers ui_present at once with a view_id without asking a window", async () => {
    const h = setup();
    await h.service.prepare(1, ["ui"]);
    await h.service.bind(1, "r", "t");
    h.call("ui_present", { view: { parts: [{ type: "text", markdown: "ok" }] } });
    await vi.waitFor(() => expect(h.broker.answer).toHaveBeenCalledTimes(1));
    const answer = JSON.parse(h.broker.answer.mock.calls[0]![1].content[0].text);
    expect(answer.status).toBe("done");
    expect(answer.result).toMatch(/^view_id=[0-9a-f-]{36}. /);
    expect(h.host.ui).not.toHaveBeenCalled();
    expect(h.host.uiAsked).not.toHaveBeenCalled();
    await h.service.close();
  });

  it("counts ui_wait against a per-turn budget in main and starts again on a new turn", async () => {
    const h = setup(1_000);
    await h.service.prepare(1, ["ui"]);
    await h.service.bind(1, "r", "t");
    h.service.setActiveThread(1, "t");
    h.service.uiTurn("t", "turn-1");
    let now = 0;
    vi.spyOn(Date, "now").mockImplementation(() => now);
    vi.mocked(h.host.ui).mockImplementation(async (_owner, request) => {
      now += Number(request.arguments.timeout_ms);
      return { status: "done", text: "{}" };
    });
    const wait = async (args: Record<string, unknown>) => {
      const answered = new Promise<void>((resolve) => h.broker.answer.mockImplementationOnce(() => resolve()));
      h.call("ui_wait", args);
      await answered;
    };
    await wait({ after: 0, timeout_ms: 700 });
    expect(h.host.ui).toHaveBeenLastCalledWith(1, { threadId: "t", tool: "ui_wait", arguments: { after: 0, timeout_ms: 700 } });
    await wait({});
    expect(h.host.ui).toHaveBeenLastCalledWith(1, { threadId: "t", tool: "ui_wait", arguments: { timeout_ms: 300 } });
    h.service.uiTurn("t", "turn-1");
    await wait({ timeout_ms: 10 });
    expect(h.host.ui).toHaveBeenCalledTimes(2);
    expect(h.broker.answer).toHaveBeenLastCalledWith("q", { content: [{ type: "text", text: expect.stringContaining("budget_exhausted") }], isError: true });
    h.service.uiTurn("t", "turn-2");
    await wait({ timeout_ms: 10 });
    expect(h.host.ui).toHaveBeenCalledTimes(3);
    expect(h.broker.answer).toHaveBeenLastCalledWith("q", { content: [{ type: "text", text: JSON.stringify({ status: "done", result: "{}" }) }] });
    vi.mocked(Date.now).mockRestore();
    await h.service.close();
  });

  it("rejects UI tools on a browser-only registration", async () => {
    const h = setup();
    await h.bind();
    h.call("ui_snapshot");
    expect(h.broker.fail).toHaveBeenCalledWith("q", "not_authorized", expect.any(String));
    expect(h.host.ui).not.toHaveBeenCalled();
    await h.service.close();
  });

  it("aborts pending work when the selected thread changes", async () => {
    const h = setup();
    await h.bind();
    let signal: AbortSignal | undefined;
    h.engine.execute.mockImplementation((_tool?: unknown, _args?: unknown, active?: AbortSignal) => {
      signal = active;
      return new Promise<BrowserToolResult>(() => undefined);
    });
    const failed = new Promise<void>((resolve) => h.broker.fail.mockImplementation(() => resolve()));
    h.call("browser_wait", { text: "ready" });
    h.service.setActiveThread(1, "other");
    await failed;
    expect(signal?.aborted).toBe(true);
    expect(h.broker.answer).not.toHaveBeenCalled();
    await h.service.close();
  });
});
