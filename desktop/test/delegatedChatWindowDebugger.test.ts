import { expect, test, vi } from "vitest";

vi.mock("electron", async () => {
  const { EventEmitter } = await import("node:events");
  class FakeContents extends EventEmitter {
    destroyed = false;
    url = "https://chatgpt.com/";
    debugger = Object.assign(new EventEmitter(), {
      attached: false,
      attach(this: { attached: boolean }) { this.attached = true; },
      failDetach: false,
      detach: vi.fn(function (this: import("node:events").EventEmitter & { attached: boolean; failDetach: boolean }) {
        if (this.failDetach) throw new Error("detach failed");
        this.attached = false;
        this.emit("detach", {}, "target closed");
      }),
      isAttached(this: { attached: boolean }) { return this.attached; },
      sendCommand: async () => ({}),
    });
    isDestroyed() { return this.destroyed; }
    close() { this.destroyed = true; this.debugger.attached = false; }
    getURL() { return this.url; }
    loading = false;
    isLoadingMainFrame() { return this.loading; }
    loadURL = vi.fn(async (url: string) => { this.url = url; });
    focus() {}
    enableDeviceEmulation = vi.fn();
    disableDeviceEmulation = vi.fn();
    setWindowOpenHandler() {}
  }
  class BaseWindow extends EventEmitter {
    contentView = { addChildView() {} };
    getContentBounds() { return { width: 1, height: 1 }; }
    show() {}
    hide() {}
    destroy() { this.emit("closed"); }
  }
  class WebContentsView {
    webContents = new FakeContents();
    setBounds() {}
  }
  const chatSession = {
    setPermissionCheckHandler() {}, setPermissionRequestHandler() {}, setDevicePermissionHandler() {},
    setDisplayMediaRequestHandler() {}, on() {},
  };
  return { BaseWindow, BrowserWindow: class {}, WebContentsView, session: { fromPartition: () => chatSession } };
});

const { DelegatedChatWindow } = await import("../src/main/delegatedChatWindow");
const { createDelegatedChatPage } = await import("../src/main/delegatedChatPage");

type FakeDebugger = { detach: ReturnType<typeof vi.fn>; failDetach: boolean };
const debuggerOf = (window: InstanceType<typeof DelegatedChatWindow>) =>
  (window.getContents() as unknown as { debugger: FakeDebugger }).debugger;

test("closing the view leaves no debugger attached and tells the current listener", async () => {
  const window = new DelegatedChatWindow();
  const cdp = createDelegatedChatPage(window).cdp!;
  await cdp.attach("1.3");
  const detached = vi.fn();
  cdp.on("detach", detached);
  expect(cdp.isAttached()).toBe(true);
  const contents = window.getContents() as unknown as { debugger: { detach: ReturnType<typeof vi.fn> } };
  window.close();
  expect(contents.debugger.detach).toHaveBeenCalledTimes(1);
  expect(cdp.isAttached()).toBe(false);
  expect(detached).toHaveBeenCalledTimes(1);
});

test("a manual handoff detaches the debugger before the person takes the view", async () => {
  const window = new DelegatedChatWindow();
  const cdp = createDelegatedChatPage(window).cdp!;
  await cdp.attach("1.3");
  const detached = vi.fn();
  cdp.on("detach", detached);
  window.enableAutomationEmulation(window.getContents(), { viewSize: { width: 1000, height: 780 }, screenSize: { width: 1000, height: 780 }, viewPosition: { x: 0, y: 0 }, screenPosition: "desktop", deviceScaleFactor: 0, scale: 1 });
  await window.openForManualUse();
  expect(cdp.isAttached()).toBe(false);
  expect((window.getContents() as unknown as { disableDeviceEmulation: ReturnType<typeof vi.fn> }).disableDeviceEmulation).toHaveBeenCalledTimes(1);
  expect(detached).toHaveBeenCalledTimes(1);
  expect(() => cdp.attach("1.3")).toThrow("chat_manual_action");
  window.close();
});

test("a failed detach still revokes automation and destroys the view, then reports the failure", async () => {
  const handoff = new DelegatedChatWindow();
  const page = createDelegatedChatPage(handoff);
  await page.cdp!.attach("1.3");
  debuggerOf(handoff).failDetach = true;
  await expect(handoff.openForManualUse()).rejects.toThrow("detach failed");
  expect(handoff.isManual).toBe(true);
  await expect(page.cdp!.sendCommand("Input.dispatchKeyEvent", {})).rejects.toThrow("chat_manual_action");

  const closing = new DelegatedChatWindow();
  const contents = closing.getContents();
  await createDelegatedChatPage(closing).cdp!.attach("1.3");
  debuggerOf(closing).failDetach = true;
  expect(() => closing.close()).toThrow("detach failed");
  expect(contents.isDestroyed()).toBe(true);
  expect(closing.getContents()).not.toBe(contents);
});

test.each([
  ["same", "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc", false, true, 0],
  ["another live document", "https://chatgpt.com/c/87654321-1234-1234-1234-123456789abc", false, false, 0],
  ["blank", "about:blank", false, true, 1],
  ["fresh empty", "", false, true, 1],
  ["navigation pending", "about:blank", true, false, 0],
] as const)("manual inspection preserves the live document: %s", async (_name, url, loading, opened, loads) => {
  const window = new DelegatedChatWindow();
  const contents = window.getContents() as unknown as {
    url: string; loading: boolean; loadURL: ReturnType<typeof vi.fn>;
  };
  contents.url = url;
  contents.loading = loading;
  const target = "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc";
  try {
    expect(await window.openForManualUse(target)).toBe(opened);
    expect(window.isManual).toBe(true);
    expect(contents.loadURL).toHaveBeenCalledTimes(loads);
    expect((contents as unknown as { disableDeviceEmulation: ReturnType<typeof vi.fn> }).disableDeviceEmulation).not.toHaveBeenCalled();
    expect(contents.url).toBe(loads ? target : url);
  } finally {
    window.close();
  }
});

test("a failed first load still reports the open window, and the next click loads the page again", async () => {
  const window = new DelegatedChatWindow();
  const contents = window.getContents() as unknown as import("node:events").EventEmitter & {
    url: string; loadURL: ReturnType<typeof vi.fn>;
  };
  contents.url = "about:blank";
  contents.loadURL.mockImplementationOnce(async (url: string) => {
    // Chromium commits its error page under the requested URL.
    contents.url = url;
    contents.emit("did-fail-load", {}, -106, "ERR_INTERNET_DISCONNECTED", url, true);
    throw new Error("ERR_INTERNET_DISCONNECTED");
  });
  try {
    expect(await window.openForManualUse()).toBe(true);
    expect(window.isManual).toBe(true);
    expect(await window.openForManualUse()).toBe(true);
    expect(contents.loadURL).toHaveBeenCalledTimes(2);
    contents.emit("did-navigate", {}, contents.url);
    await window.openForManualUse();
    expect(contents.loadURL).toHaveBeenCalledTimes(2);
  } finally {
    window.close();
  }
});

test("a slow first load does not hold the answer", async () => {
  const window = new DelegatedChatWindow();
  const contents = window.getContents() as unknown as { url: string; loadURL: ReturnType<typeof vi.fn> };
  contents.url = "";
  contents.loadURL.mockReturnValueOnce(new Promise(() => {}));
  try {
    expect(await window.openForManualUse()).toBe(true);
  } finally {
    window.close();
  }
});
