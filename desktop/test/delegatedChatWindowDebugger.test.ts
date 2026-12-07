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
    });
    isDestroyed() { return this.destroyed; }
    close() { this.destroyed = true; this.debugger.attached = false; }
    getURL() { return this.url; }
    async loadURL(url: string) { this.url = url; }
    focus() {}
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

test("closing the view leaves no debugger attached and tells the current listener", () => {
  const window = new DelegatedChatWindow();
  const cdp = createDelegatedChatPage(window).cdp!;
  cdp.attach("1.3");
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
  cdp.attach("1.3");
  const detached = vi.fn();
  cdp.on("detach", detached);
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
  page.cdp!.attach("1.3");
  debuggerOf(handoff).failDetach = true;
  await expect(handoff.openForManualUse()).rejects.toThrow("detach failed");
  expect(handoff.isManual).toBe(true);
  await expect(page.cdp!.sendCommand("Input.dispatchKeyEvent", {})).rejects.toThrow("chat_manual_action");

  const closing = new DelegatedChatWindow();
  const contents = closing.getContents();
  createDelegatedChatPage(closing).cdp!.attach("1.3");
  debuggerOf(closing).failDetach = true;
  expect(() => closing.close()).toThrow("detach failed");
  expect(contents.isDestroyed()).toBe(true);
  expect(closing.getContents()).not.toBe(contents);
});
