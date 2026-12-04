import { EventEmitter } from "node:events";
import { expect, test, vi } from "vitest";

vi.mock("electron", () => ({}));
const { loadUntilDomReady } = await import("../src/main/delegatedChatPage");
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
