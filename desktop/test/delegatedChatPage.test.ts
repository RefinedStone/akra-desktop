import { EventEmitter } from "node:events";
import { expect, test, vi } from "vitest";

vi.mock("electron", () => ({}));
const { createDelegatedChatPage, detachDelegatedChatDebugger, loadUntilDomReady } = await import("../src/main/delegatedChatPage");
const url = "https://chatgpt.com/";

function fakeContents(load: Promise<void>) {
  const events = new EventEmitter();
  return Object.assign(events, {
    loadURL: vi.fn(() => { events.emit("did-start-navigation", {}, url, false, true); return load; }),
    getURL: () => url, isDestroyed: () => false,
  });
}
function assertClean(contents: EventEmitter) {
  expect(contents.eventNames()).toEqual([]);
}

test("a ChatGPT load that never finishes is usable at its committed dom-ready", async () => {
  const contents = fakeContents(new Promise(() => {}));
  const loaded = loadUntilDomReady(contents as never, url);
  contents.emit("did-navigate", {}, url);
  contents.emit("dom-ready");
  await expect(loaded).resolves.toBeUndefined();
  expect(contents.loadURL).toHaveBeenCalledWith(url);
  assertClean(contents);
});

test("a load that fails before dom-ready rejects and cleans listeners", async () => {
  const contents = fakeContents(Promise.reject(new Error("ERR_NAME_NOT_RESOLVED")));
  await expect(loadUntilDomReady(contents as never, url)).rejects.toThrow("ERR_NAME_NOT_RESOLVED");
  assertClean(contents);
});

test("a stalled load has a finite deadline; uncommitted dom-ready does not settle it", async () => {
  vi.useFakeTimers();
  try {
    const contents = fakeContents(new Promise(() => {}));
    const loaded = loadUntilDomReady(contents as never, url, { timeoutMs: 100 });
    const failure = expect(loaded).rejects.toThrow("chat_navigation_timeout");
    contents.emit("dom-ready");
    await vi.advanceTimersByTimeAsync(100);
    await failure;
    assertClean(contents);
  } finally { vi.useRealTimers(); }
});

test("manual handoff, destruction, and another navigation cancel the outstanding load", async () => {
  for (const event of ["manual", "destroyed", "render-process-gone", "navigation"]) {
    const contents = fakeContents(new Promise(() => {}));
    const controller = new AbortController();
    const loaded = loadUntilDomReady(contents as never, url, { signal: controller.signal });
    const failure = expect(loaded).rejects.toThrow("chat_navigation_cancelled");
    if (event === "manual") controller.abort();
    else if (event === "navigation") contents.emit("did-start-navigation", {}, "https://chatgpt.com/c/other", false, true);
    else contents.emit(event);
    await failure;
    assertClean(contents);
  }
});

test("a replacement load rejects the old request and waits for its own commit", async () => {
  const contents = fakeContents(new Promise(() => {}));
  const old = loadUntilDomReady(contents as never, url);
  const oldFailure = expect(old).rejects.toThrow("chat_navigation_cancelled");
  const fresh = loadUntilDomReady(contents as never, url);
  await oldFailure;
  contents.emit("did-navigate", {}, url);
  contents.emit("dom-ready");
  await expect(fresh).resolves.toBeUndefined();
  assertClean(contents);
});

function fakeDebugger() {
  const events = new EventEmitter();
  let attached = false;
  return Object.assign(events, {
    attach: vi.fn(() => { if (attached) throw new Error("already attached"); attached = true; }),
    detach: vi.fn(() => { attached = false; events.emit("detach", {}, "target closed"); }),
    isAttached: () => attached,
    sendCommand: vi.fn(async (_method: string, _params?: object) => ({})),
  });
}

function fakeChatWindow() {
  const debug = fakeDebugger();
  let destroyed = false;
  const contents = { debugger: debug, isDestroyed: () => destroyed, getURL: () => url };
  const window = { isManual: false, automationGeneration: 0, automationSignal: new AbortController().signal, getContents: () => contents };
  return { window, debug, destroy: () => { destroyed = true; } };
}

test("the view debugger attaches once, detaches, reattaches, and reports an outside detach", () => {
  const { window, debug } = fakeChatWindow();
  const cdp = createDelegatedChatPage(window as never).cdp!;
  cdp.attach("1.3");
  cdp.attach("1.3");
  expect(debug.attach).toHaveBeenCalledTimes(1);
  expect(cdp.isAttached()).toBe(true);
  const detached = vi.fn();
  cdp.on("detach", detached);
  detachDelegatedChatDebugger(window.getContents() as never);
  expect(detached).toHaveBeenCalledTimes(1);
  expect(cdp.isAttached()).toBe(false);
  cdp.attach("1.3");
  expect(cdp.isAttached()).toBe(true);
  debug.detach();
  expect(cdp.isAttached()).toBe(false);
  detachDelegatedChatDebugger(window.getContents() as never);
  expect(debug.detach).toHaveBeenCalledTimes(2);
});

test("only Input and Emulation commands reach the debugger", async () => {
  const { window, debug } = fakeChatWindow();
  const cdp = createDelegatedChatPage(window as never).cdp!;
  cdp.attach("1.3");
  await cdp.sendCommand("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter" });
  await cdp.sendCommand("Emulation.setFocusEmulationEnabled", { enabled: true });
  for (const method of ["Runtime.enable", "Network.enable", "Page.navigate", "Target.setAutoAttach", "Inputx.foo", "Input"]) {
    await expect(cdp.sendCommand(method, { text: "secret" })).rejects.toThrow("chat_cdp_denied");
  }
  expect(debug.sendCommand.mock.calls.map(([method]) => method)).toEqual(["Input.dispatchKeyEvent", "Emulation.setFocusEmulationEnabled"]);
});

test("the debugger refuses a manual handoff, a new automation generation, and a destroyed view", async () => {
  for (const change of ["manual", "generation", "destroyed"]) {
    const { window, debug, destroy } = fakeChatWindow();
    const cdp = createDelegatedChatPage(window as never).cdp!;
    cdp.attach("1.3");
    if (change === "manual") window.isManual = true;
    else if (change === "generation") window.automationGeneration++;
    else destroy();
    await expect(cdp.sendCommand("Input.dispatchKeyEvent", {})).rejects.toThrow("chat_manual_action");
    expect(() => cdp.attach("1.3")).toThrow("chat_manual_action");
    expect(debug.sendCommand).not.toHaveBeenCalled();
  }
});
