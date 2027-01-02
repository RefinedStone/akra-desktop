import { createHash } from "node:crypto";
import { EventEmitter } from "node:events";
import { existsSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";

import { acquireHostLease, ChatSessionService } from "akra-tunnel-core/chat";
import { expect, test, vi } from "vitest";

vi.mock("electron", () => ({}));
const { createDelegatedChatPage, detachDelegatedChatDebugger, loadUntilDomReady } = await import("../src/main/delegatedChatPage");
const { writeChatUploads } = await import("../src/main/chatUploads");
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

function fakeChatWindow(viewport = [1000, 780], page: Record<string, unknown> = { ready: false, phase: "unknown" }) {
  const debug = fakeDebugger();
  let destroyed = false;
  let current = url;
  const contents = {
    debugger: debug, isDestroyed: () => destroyed, getURL: () => current,
    enableDeviceEmulation: vi.fn(), insertText: vi.fn(),
    executeJavaScriptInIsolatedWorld: vi.fn(async (_world: number, [{ code }]: [{ code: string }]) => {
      if (code === "[innerWidth, innerHeight]") return viewport;
      if (code.includes("selectors")) return { viewport: { width: viewport[0], height: viewport[1] }, selectors: { send: { count: 0, visible: 0, enabled: 0 } } };
      return page;
    }),
  };
  const window = { isManual: false, automationGeneration: 0, automationSignal: new AbortController().signal, getContents: () => contents,
    enableAutomationEmulation: (_: unknown, params: object) => contents.enableDeviceEmulation(params) };
  return { window, debug, destroy: () => { destroyed = true; }, navigate: (next: string) => { current = next; } };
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

test("only Input, Emulation and the named upload commands reach the debugger", async () => {
  const { window, debug } = fakeChatWindow();
  const cdp = createDelegatedChatPage(window as never).cdp!;
  await cdp.attach("1.3");
  debug.sendCommand.mockClear();
  await cdp.sendCommand("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter" });
  await cdp.sendCommand("Emulation.setFocusEmulationEnabled", { enabled: true });
  await cdp.sendCommand("Network.enable", {});
  for (const method of ["Runtime.enable", "Network.getCookies", "Network.setRequestInterception", "DOM.setOuterHTML",
    "Page.navigate", "Target.setAutoAttach", "Inputx.foo", "Input"]) {
    await expect(cdp.sendCommand(method, { text: "secret" })).rejects.toThrow("chat_cdp_denied");
  }
  expect(debug.sendCommand.mock.calls.map(([method]) => method)).toEqual(["Input.dispatchKeyEvent", "Emulation.setFocusEmulationEnabled", "Network.enable"]);
});

test("the page uploads only files Desktop wrote for a running send", async () => {
  const { window, debug } = fakeChatWindow();
  const cdp = createDelegatedChatPage(window as never).cdp!;
  await cdp.attach("1.3");
  debug.sendCommand.mockClear();
  const uploads = await writeChatUploads([{ mimeType: "image/png", data: "iVBORw0KGgo=" }]);
  const [file] = uploads.files.map(({ path }) => path);
  expect(basename(file!)).toBe("akra-image-1-" + createHash("sha256").update(Buffer.from("iVBORw0KGgo=", "base64")).digest("hex").slice(0, 12) + ".png");
  for (const files of [[join(tmpdir(), "secret.png")], [file, join(tmpdir(), "secret.png")], [], "x"]) {
    await expect(cdp.sendCommand("DOM.setFileInputFiles", { nodeId: 1, files })).rejects.toThrow("chat_cdp_denied");
  }
  await cdp.sendCommand("DOM.setFileInputFiles", { nodeId: 1, files: [file] });
  await uploads.dispose();
  expect(existsSync(file!)).toBe(false);
  await expect(cdp.sendCommand("DOM.setFileInputFiles", { nodeId: 1, files: [file] })).rejects.toThrow("chat_cdp_denied");
  expect(debug.sendCommand.mock.calls.map(([method]) => method)).toEqual(["DOM.setFileInputFiles"]);
});

test("off removes only the listener it names", () => {
  const { window, debug } = fakeChatWindow();
  const cdp = createDelegatedChatPage(window as never).cdp!;
  const kept = vi.fn();
  const removed = vi.fn();
  cdp.on("message", kept);
  cdp.on("message", removed);
  cdp.off!("message", removed);
  cdp.off!("message", () => {});
  debug.emit("message", {}, "Network.responseReceived", {});
  expect(kept).toHaveBeenCalledTimes(1);
  expect(removed).not.toHaveBeenCalled();
  expect(debug.listenerCount("message")).toBe(1);
});

test("the debugger refuses a manual handoff, a new automation generation, and a destroyed view", async () => {
  for (const change of ["manual", "generation", "destroyed"]) {
    const { window, debug, destroy } = fakeChatWindow();
    const cdp = createDelegatedChatPage(window as never).cdp!;
    await cdp.attach("1.3");
    debug.sendCommand.mockClear();
    if (change === "manual") window.isManual = true;
    else if (change === "generation") window.automationGeneration++;
    else destroy();
    await expect(cdp.sendCommand("Input.dispatchKeyEvent", {})).rejects.toThrow("chat_manual_action");
    expect(() => cdp.attach("1.3")).toThrow("chat_manual_action");
    expect(debug.sendCommand).not.toHaveBeenCalled();
  }
});

test("Input needs the chat page; a page left on a sign-in provider gets no input", async () => {
  const { window, debug, navigate } = fakeChatWindow();
  const page = createDelegatedChatPage(window as never);
  await page.cdp!.attach("1.3");
  debug.sendCommand.mockClear();
  for (const outside of ["https://accounts.google.com/signin", "about:blank", "https://chatgpt.com.evil.example/"]) {
    navigate(outside);
    await expect(page.evaluate(() => 1, undefined)).rejects.toThrow("chat_page_unavailable");
    await expect(page.cdp!.sendCommand("Input.dispatchKeyEvent", { type: "keyDown" })).rejects.toThrow("chat_page_unavailable");
  }
  // Emulation sets up the view itself, so it does not need a loaded chat page.
  await page.cdp!.sendCommand("Emulation.setFocusEmulationEnabled", { enabled: true });
  expect(debug.sendCommand.mock.calls.map(([method]) => method)).toEqual(["Emulation.setFocusEmulationEnabled"]);
});

test("listeners follow the newest page and its generation, and never pile up", () => {
  const { window, debug } = fakeChatWindow();
  const old = createDelegatedChatPage(window as never).cdp!;
  const oldListener = vi.fn();
  old.on("detach", oldListener);
  const fresh = createDelegatedChatPage(window as never).cdp!;
  expect(debug.listenerCount("detach")).toBe(0);
  expect(() => old.on("detach", () => {})).toThrow("chat_manual_action");
  const freshListener = vi.fn();
  fresh.on("detach", freshListener);
  for (let job = 0; job < 5; job++) createDelegatedChatPage(window as never).cdp!.on("detach", () => {});
  expect(debug.listenerCount("detach")).toBe(1);
  debug.emit("detach", {}, "target closed");
  expect(oldListener).not.toHaveBeenCalled();
  expect(freshListener).not.toHaveBeenCalled();

  const current = createDelegatedChatPage(window as never).cdp!;
  const currentListener = vi.fn();
  current.on("detach", currentListener);
  window.automationGeneration++;
  debug.emit("detach", {}, "target closed");
  expect(currentListener).not.toHaveBeenCalled();
  expect(debug.listenerCount("detach")).toBe(0);
  expect(() => current.on("detach", () => {})).toThrow("chat_manual_action");
});

test("focus forces the hidden view size and turns on focus emulation", async () => {
  const { window, debug } = fakeChatWindow();
  const contents = window.getContents();
  await createDelegatedChatPage(window as never).focus();
  expect(contents.enableDeviceEmulation).toHaveBeenCalledWith(expect.objectContaining({
    viewSize: { width: 1000, height: 780 }, screenSize: { width: 1000, height: 780 }, scale: 1,
  }));
  expect(debug.isAttached()).toBe(true);
  expect(debug.sendCommand).toHaveBeenCalledWith("Emulation.setFocusEmulationEnabled", { enabled: true });
});

test("a replaced page port and a view in manual use are not prepared", async () => {
  const { window, debug } = fakeChatWindow();
  const contents = window.getContents();
  const old = createDelegatedChatPage(window as never);
  await old.focus();
  const page = createDelegatedChatPage(window as never);
  contents.enableDeviceEmulation.mockClear();
  debug.sendCommand.mockClear();
  await expect(old.focus()).rejects.toThrow("chat_manual_action");
  // A newer page, or a person, takes the view while the attach of a new focus is still pending.
  let current = page;
  for (const take of [() => { current = createDelegatedChatPage(window as never); }, () => { window.isManual = true; }]) {
    debug.detach();
    debug.sendCommand.mockClear();
    debug.sendCommand.mockImplementationOnce(async () => { take(); return {}; });
    await expect(current.focus()).rejects.toThrow("chat_manual_action");
    expect(debug.sendCommand).toHaveBeenCalledTimes(1);
  }
  expect(contents.enableDeviceEmulation).not.toHaveBeenCalled();
});

test("an approval click in a new Web Host has a prepared view, without a send before it", async () => {
  const { window, debug } = fakeChatWindow();
  const cdp = createDelegatedChatPage(window as never).cdp!;
  await cdp.attach("1.3");
  await cdp.sendCommand("Input.dispatchMouseEvent", { type: "mousePressed", x: 1, y: 1 });
  expect(window.getContents().enableDeviceEmulation).toHaveBeenCalledTimes(1);
  expect(debug.sendCommand.mock.calls.map(([method]) => method)).toEqual(["Emulation.setFocusEmulationEnabled", "Input.dispatchMouseEvent"]);
  // A manual handoff detaches the debugger. The next attach prepares the view again.
  detachDelegatedChatDebugger(window.getContents() as never);
  await cdp.attach("1.3");
  await cdp.attach("1.3");
  expect(window.getContents().enableDeviceEmulation).toHaveBeenCalledTimes(2);
});

test("a view that never loaded a page is prepared by its load, not by the debugger attach", async () => {
  const { window, navigate } = fakeChatWindow();
  const events = new EventEmitter();
  const contents = Object.assign(window.getContents(), {
    on: events.on.bind(events), off: events.off.bind(events),
    loadURL: async () => {
      events.emit("did-start-navigation", {}, url, false, true);
      navigate(url);
      events.emit("did-navigate", {}, url);
      events.emit("dom-ready");
    },
  });
  navigate("");
  const page = createDelegatedChatPage(window as never);
  await page.cdp!.attach("1.3");
  expect(contents.enableDeviceEmulation).not.toHaveBeenCalled();
  await page.load(url);
  expect(contents.enableDeviceEmulation).toHaveBeenCalledTimes(1);
});

test("a view smaller than 320x240 stops before the core sends, with a structural reason", async () => {
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  const home = await mkdtemp(join(tmpdir(), "akra-chat-view-"));
  const lease = await acquireHostLease(home);
  try {
    for (const viewport of [[319, 780], [1000, 239], [0, 0]]) {
      warn.mockClear();
      const { window } = fakeChatWindow(viewport, { ready: true });
      const contents = window.getContents();
      await expect(createDelegatedChatPage(window as never).focus()).rejects.toThrow("chat_view_too_small");
      const page = { ...createDelegatedChatPage(window as never), load: async () => {} };
      const service = new ChatSessionService({ home, lease, pageFor: () => page, readinessMs: 0 });
      const observation = await service.submit({ requestId: `small-${viewport.join("x")}`, session: { mode: "new" }, instruction: "secret prompt", maxResumes: 0 });
      expect(observation).toMatchObject({ delivery: "not_sent", phase: "load_failed", reason: "chat_view_too_small" });
      expect(contents.insertText).not.toHaveBeenCalled();
      const [label, line] = warn.mock.calls[0]!;
      expect(label).toBe("[akra] delegated chat diagnostic");
      expect(JSON.parse(line as string)).toMatchObject({ reason: "chat_view_too_small", terminal: true, viewport: { width: viewport[0], height: viewport[1] } });
      expect(line).not.toMatch(/secret|chatgpt\.com/);
    }
  } finally {
    await lease?.release();
    await rm(home, { recursive: true, force: true });
    warn.mockRestore();
  }
});

test("the core records a safe navigation reason without exposing the browser error", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-navigation-"));
  const lease = await acquireHostLease(home);
  try {
    const contents = Object.assign(fakeContents(Promise.resolve()), {
      debugger: fakeDebugger(),
      loadURL: async () => { throw new Error("ERR_FAILED: fixture-private-url"); },
    });
    const window = { isManual: false, automationGeneration: 0, automationSignal: new AbortController().signal,
      getContents: () => contents };
    const service = new ChatSessionService({ home, lease, pageFor: () => createDelegatedChatPage(window as never) });
    const observation = await service.submit({ requestId: "navigation", session: { mode: "new" }, instruction: "fixture", maxResumes: 0 });
    expect(observation).toMatchObject({ delivery: "not_sent", phase: "load_failed", reason: "chat_navigation_failed" });
    expect(JSON.stringify(observation)).not.toContain("fixture-private-url");
  } finally {
    await lease?.release();
    await rm(home, { recursive: true, force: true });
  }
});

test("readiness polling is a deduplicated observation, not a stop warning", async () => {
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  const debug = vi.spyOn(console, "debug").mockImplementation(() => {});
  try {
    const { window } = fakeChatWindow();
    const page = createDelegatedChatPage(window as never);
    await page.evaluate(() => null, {});
    await page.evaluate(() => null, {});
    expect(warn).not.toHaveBeenCalled();
    expect(debug).toHaveBeenCalledTimes(1);
    expect(debug.mock.calls[0]![0]).toBe("[akra] delegated chat observation");
    expect(JSON.parse(debug.mock.calls[0]![1] as string)).toMatchObject({ reason: "chat_not_ready", phase: "unknown", terminal: false });
  } finally { debug.mockRestore(); warn.mockRestore(); }
});

test("diagnostics deduplicate alternating reasons and phases for the lifetime of the page", async () => {
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  const debug = vi.spyOn(console, "debug").mockImplementation(() => {});
  try {
    const result = { ready: false, clicked: false, phase: "unknown" };
    const { window } = fakeChatWindow([1000, 780], result);
    const page = createDelegatedChatPage(window as never);
    await page.evaluate(() => null, {});
    result.phase = "streaming";
    await page.evaluate(() => null, {});
    result.phase = "unknown";
    await page.evaluate(() => null, {});
    expect(warn).not.toHaveBeenCalled();
    expect(debug.mock.calls.map(([, line]) => {
      const { reason, phase } = JSON.parse(line as string);
      return [reason, phase];
    })).toEqual([
      ["chat_not_ready", "unknown"],
      ["chat_send_not_clicked", "unknown"],
      ["chat_not_ready", "streaming"],
      ["chat_send_not_clicked", "streaming"],
    ]);
  } finally { debug.mockRestore(); warn.mockRestore(); }
});
