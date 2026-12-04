import { expect, test, vi } from "vitest";

vi.mock("electron", async () => {
  const { EventEmitter } = await import("node:events");
  class FakeContents extends EventEmitter {
    destroyed = false;
    url = "";
    debugger = Object.assign(new EventEmitter(), {
      attached: false,
      attach(this: { attached: boolean }) { this.attached = true; },
      detach: vi.fn(function (this: { attached: boolean }) { this.attached = false; }),
      isAttached(this: { attached: boolean }) { return this.attached; },
    });
    isDestroyed() { return this.destroyed; }
    close() { this.destroyed = true; this.debugger.attached = false; }
    getURL() { return this.url; }
    async loadURL(url: string) { this.url = url; }
    focus() {}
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

test("closing the view leaves no debugger attached", () => {
  const window = new DelegatedChatWindow();
  const cdp = createDelegatedChatPage(window).cdp!;
  cdp.attach("1.3");
  expect(cdp.isAttached()).toBe(true);
  const contents = window.getContents() as unknown as { debugger: { detach: ReturnType<typeof vi.fn> } };
  window.close();
  expect(contents.debugger.detach).toHaveBeenCalledTimes(1);
  expect(cdp.isAttached()).toBe(false);
});

test("a manual handoff detaches the debugger before the person takes the view", async () => {
  const window = new DelegatedChatWindow();
  const cdp = createDelegatedChatPage(window).cdp!;
  cdp.attach("1.3");
  await window.openForManualUse();
  expect(cdp.isAttached()).toBe(false);
  expect(() => cdp.attach("1.3")).toThrow("chat_manual_action");
  window.close();
});
