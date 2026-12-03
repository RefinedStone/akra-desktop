import { EventEmitter } from "node:events";
import { expect, test, vi } from "vitest";

vi.mock("electron", () => ({}));

const { loadUntilDomReady } = await import("../src/main/delegatedChatPage");

function fakeContents(load: Promise<void>) {
  const events = new EventEmitter();
  return Object.assign(events, { loadURL: vi.fn(() => load) });
}

test("a ChatGPT load that never finishes is usable at dom-ready", async () => {
  const contents = fakeContents(new Promise(() => {}));
  const loaded = loadUntilDomReady(contents as never, "https://chatgpt.com/");
  contents.emit("dom-ready");
  await expect(loaded).resolves.toBeUndefined();
  expect(contents.loadURL).toHaveBeenCalledWith("https://chatgpt.com/");
});

test("a load that fails before dom-ready rejects and leaves no listener", async () => {
  const contents = fakeContents(Promise.reject(new Error("ERR_NAME_NOT_RESOLVED")));
  await expect(loadUntilDomReady(contents as never, "https://chatgpt.com/")).rejects.toThrow("ERR_NAME_NOT_RESOLVED");
  expect(contents.listenerCount("dom-ready")).toBe(0);
});
