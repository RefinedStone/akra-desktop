import { describe, expect, it, vi } from "vitest";

import { DelegatedChatController, delegatedChatEnvironmentAllowed } from "../src/main/delegatedChatController";
import type { DelegatedChatSettingsState } from "../src/shared/delegatedChatSettings";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

function fixture(options: Partial<ConstructorParameters<typeof DelegatedChatController>[0]> = {}) {
  const close = vi.fn(async () => {});
  const save = vi.fn<(enabled: boolean) => void>();
  const start = vi.fn(() => ({ close }));
  const changes: DelegatedChatSettingsState[] = [];
  const controller = new DelegatedChatController({
    preference: { enabled: false }, allowed: () => true, save, start,
    changed: state => changes.push(state), ...options,
  });
  return { controller, close, save, start, changes };
}

describe("delegated chat user permission", () => {
  it("leaves a new preference off without starting the sender", async () => {
    const f = fixture();
    expect(await f.controller.refresh()).toMatchObject({ enabled: false, active: false, reason: "disabled" });
    expect(f.start).not.toHaveBeenCalled();
  });

  it("persists permission before starting and fences synchronously before persisting off", async () => {
    const events: string[] = [];
    const f = fixture({
      save: enabled => { events.push("save:" + enabled); },
      start: () => { events.push("start"); return { close: async () => { events.push("fence"); } }; },
    });
    expect(await f.controller.setEnabled(true)).toMatchObject({ enabled: true, active: true, reason: null });
    const stopped = f.controller.setEnabled(false);
    expect(events).toEqual(["save:true", "start", "fence", "save:false"]);
    expect(f.controller.snapshot()).toMatchObject({ enabled: false, active: false });
    await stopped;
    expect(f.controller.snapshot().reason).toBe("disabled");
    expect(f.changes.map(state => state.revision)).toEqual([...f.changes.keys()].map(index => index + 1));
  });

  it("starts the ChatGPT driver without a local Tunnel installation", async () => {
    const f = fixture();
    expect(await f.controller.setEnabled(true)).toMatchObject({ enabled: true, active: true, reason: null });
    expect(f.start).toHaveBeenCalledTimes(1);
    expect(f.save).toHaveBeenCalledTimes(1);
  });

  it("keeps the sender inactive until it registers and ignores readiness after disabling", async () => {
    const ready = deferred<void>();
    const start = vi.fn(() => ({ ready: ready.promise, close: vi.fn(async () => {}) }));
    const f = fixture({ start });
    const first = f.controller.setEnabled(true);
    await vi.waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    expect(f.controller.snapshot()).toMatchObject({ enabled: true, active: false, reason: "starting" });
    await f.controller.setEnabled(false);
    ready.resolve();
    await first;
    expect(f.controller.snapshot()).toMatchObject({ enabled: false, active: false, reason: "disabled" });
    expect(start.mock.results[0]?.value.close).toHaveBeenCalledTimes(1);
  });

  it("fails closed when an enable cannot be saved", async () => {
    const f = fixture({ save: () => { throw new Error("read-only"); } });
    expect(await f.controller.setEnabled(true)).toMatchObject({ enabled: false, active: false, reason: "settings_save_failed" });
    expect(f.start).not.toHaveBeenCalled();
  });

  it("keeps off effective even if saving off fails, and exposes the persistence error", async () => {
    let writable = true;
    const f = fixture({ save: () => { if (!writable) throw new Error("disk full"); } });
    await f.controller.setEnabled(true);
    writable = false;
    const stopped = f.controller.setEnabled(false);
    expect(f.close).toHaveBeenCalledTimes(1);
    expect(f.controller.snapshot()).toMatchObject({ enabled: false, active: false, reason: "settings_save_failed" });
    await stopped;
    expect(await f.controller.refresh()).toMatchObject({ enabled: false, active: false, reason: "settings_save_failed" });
    expect(f.start).toHaveBeenCalledTimes(1);
  });

  it("invalidates a pending native confirmation when another window turns off", async () => {
    const f = fixture();
    const confirmationRevision = f.controller.snapshot().revision;
    await f.controller.setEnabled(false);
    await f.controller.setEnabled(true, confirmationRevision);
    expect(f.controller.snapshot().enabled).toBe(false);
    expect(f.start).not.toHaveBeenCalled();
    expect(f.save).not.toHaveBeenCalledWith(true);
  });

  it("waits for the previous driver and lease before re-enabling", async () => {
    const released = deferred<void>();
    const start = vi.fn(() => ({ close: () => released.promise }));
    const f = fixture({ start });
    await f.controller.setEnabled(true);
    const stopped = f.controller.setEnabled(false);
    const restarted = f.controller.setEnabled(true);
    await Promise.resolve();
    expect(f.controller.snapshot()).toMatchObject({ enabled: true, active: false, reason: "starting" });
    expect(start).toHaveBeenCalledTimes(1);
    released.resolve();
    await Promise.all([stopped, restarted]);
    expect(start).toHaveBeenCalledTimes(2);
    expect(f.controller.snapshot()).toMatchObject({ enabled: true, active: true, reason: null });
  });

  it("discards a pending start after an off/on sequence", async () => {
    const f = fixture();
    const first = f.controller.setEnabled(true);
    const stopped = f.controller.setEnabled(false);
    const second = f.controller.setEnabled(true);
    await Promise.all([first, stopped, second]);
    expect(f.start).toHaveBeenCalledTimes(1);
    expect(f.controller.snapshot().active).toBe(true);
  });

  it("coalesces concurrent refreshes into one host", async () => {
    const f = fixture({ preference: { enabled: true } });
    const first = f.controller.refresh();
    const second = f.controller.refresh();
    await Promise.all([first, second]);
    expect(f.start).toHaveBeenCalledTimes(1);
  });

  it("does not start after shutdown or overwrite the saved startup preference", async () => {
    const f = fixture({ preference: { enabled: true } });
    const starting = f.controller.refresh();
    await f.controller.close();
    await starting;
    await f.controller.setEnabled(true);
    expect(f.start).not.toHaveBeenCalled();
    expect(f.save).not.toHaveBeenCalled();
    expect(f.controller.snapshot().active).toBe(false);
  });

  it("retains the requested setting on startup failure and permits an explicit retry", async () => {
    let broken = true;
    const f = fixture({ start: () => {
      if (broken) throw new Error("worker failed");
      return { close: async () => {} };
    } });
    expect(await f.controller.setEnabled(true)).toMatchObject({ enabled: true, active: false, reason: "start_failed" });
    broken = false;
    expect(await f.controller.refresh()).toMatchObject({ enabled: true, active: true, reason: null });
  });

  it.each(["sync", "async"] as const)("does not replace a driver whose shutdown fails %s", async mode => {
    const start = vi.fn(() => ({ close: () => {
      if (mode === "sync") throw new Error("lease not released");
      return Promise.reject(new Error("lease not released"));
    } }));
    const f = fixture({ start });
    await f.controller.setEnabled(true);
    await f.controller.setEnabled(false);
    expect(await f.controller.setEnabled(true)).toMatchObject({ active: false, reason: "stop_failed" });
    expect(start).toHaveBeenCalledTimes(1);
  });

  it("keeps a migrated opt-in inactive in a restricted environment", async () => {
    const f = fixture({ preference: { enabled: true }, allowed: () => false });
    expect(await f.controller.refresh()).toMatchObject({ enabled: true, active: false, reason: "restricted_environment" });
    await f.controller.setEnabled(true);
    expect(f.start).not.toHaveBeenCalled();
    expect(f.save).not.toHaveBeenCalled();
    expect(await f.controller.setEnabled(false)).toMatchObject({ enabled: false, active: false });
  });
});

describe("delegated chat environment restrictions", () => {
  const normal = { blueprint: false, hidden: false, debugging: false, argv: [], execArgv: [] };
  it("accepts the normal bundled app without any opt-in environment variable", () => {
    expect(delegatedChatEnvironmentAllowed(normal)).toBe(true);
  });
  it.each([
    { blueprint: true }, { hidden: true }, { rendererUrl: "http://localhost:5173" }, { debugging: true },
    { argv: ["--remote-debugging-port=9222"] }, { execArgv: ["--inspect-brk"] }, { nodeOptions: "--inspect=9229" },
  ])("keeps existing restrictions: %j", changed => {
    expect(delegatedChatEnvironmentAllowed({ ...normal, ...changed })).toBe(false);
  });
});
