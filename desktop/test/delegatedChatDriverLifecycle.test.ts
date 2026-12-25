import assert from "node:assert/strict";
import { lstat, mkdir, mkdtemp, rename, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import * as chat from "akra-tunnel-core/chat";
import type { PagePort } from "akra-tunnel-core/chat";
import { expect, test, vi, type MockInstance } from "vitest";

import { DelegatedChatDriver, type ChatPageStatus } from "../src/main/delegatedChatDriver";

vi.mock("akra-tunnel-core/chat", async (importOriginal) => {
  const original = await importOriginal<typeof import("akra-tunnel-core/chat")>();
  return { ...original, acquireHostLease: vi.fn(original.acquireHostLease) };
});

function pending<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((ready) => { resolve = ready; });
  return { promise, resolve };
}

function fixturePage(evaluate: (action: string) => Promise<unknown> = async (action) =>
  action === "focus" ? { ready: true } : action === "send" ? { clicked: true } : { phase: "complete", markerObserved: true }) {
  const insertText = vi.fn();
  const load = vi.fn(async () => {});
  const page: PagePort = {
    evaluate: async (_fn, args) => await evaluate((args as { action: string }).action) as never,
    insertText, load,
    focus: () => {},
    url: () => "https://chatgpt.com/",
  };
  return { page, insertText, load };
}

async function submissionAt(submit: MockInstance<typeof chat.ChatSessionService.prototype.submit>, index: number) {
  const { completion } = await vi.waitFor(() => {
    const result = submit.mock.results[index];
    assert.equal(result?.type, "return", "Core submission did not start");
    return { completion: result.value };
  });
  return completion;
}

test("closing during an account lookup blocks the pending continuation and is idempotent", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-close-"));
  const requested = pending<void>();
  const account = pending<ChatPageStatus>();
  const pageFor = vi.fn(() => fixturePage().page);
  const closePage = vi.fn();
  const driver = new DelegatedChatDriver({
    home, pageFor, closePage, manual: () => false,
    pageStatus: () => { requested.resolve(); return account.promise; },
  });
  try {
    await driver.dispatch("submit", "account-wait", "Fixture", {
      session: { mode: "continue", chatUrl: "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc" },
      expectedAccountId: "fixture-account",
    });
    await requested.promise;
    const closing = driver.close();
    expect(driver.close()).toBe(closing);
    account.resolve({ readiness: "ready", accountMatch: "match" });
    await closing;
    expect(pageFor).not.toHaveBeenCalled();
    expect(closePage).toHaveBeenCalledTimes(1);
    await expect(driver.dispatch("submit", "later", "Fixture")).rejects.toThrow("chat_driver_closed");
    expect(await driver.dispatch("status", "")).toEqual({ state: "unavailable", reason: "chat_driver_closed" });
  } finally {
    account.resolve({ readiness: "ready", accountMatch: "match" });
    await driver.close();
    await rm(home, { recursive: true, force: true });
  }
});

test("closing during readiness prevents text insertion, queued sends, and page reopening", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-close-"));
  const ready = pending<{ ready: boolean }>();
  const requested = pending<void>();
  const send = vi.fn();
  const fixture = fixturePage(async (action) => {
    if (action === "focus") { requested.resolve(); return ready.promise; }
    send();
    return { clicked: true };
  });
  const pageFor = vi.fn(() => fixture.page);
  const driver = new DelegatedChatDriver({ home, pageFor, closePage: () => {}, manual: () => false });
  try {
    await driver.dispatch("submit", "readiness-wait", "Fixture");
    await requested.promise;
    await driver.dispatch("submit", "queued", "Queued fixture");
    const closing = driver.close();
    ready.resolve({ ready: true });
    await closing;
    expect(fixture.insertText).not.toHaveBeenCalled();
    expect(send).not.toHaveBeenCalled();
    expect(pageFor).toHaveBeenCalledTimes(1);
    await expect(driver.dispatch("observe", "queued")).rejects.toThrow("chat_driver_closed");
    expect(pageFor).toHaveBeenCalledTimes(1);
  } finally {
    ready.resolve({ ready: true });
    await driver.close();
    await rm(home, { recursive: true, force: true });
  }
});

test("closing an in-flight send keeps its durable uncertainty and re-enabling never resends its ID", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-close-"));
  const sent = pending<void>();
  const accepted = pending<{ clicked: boolean }>();
  const send = vi.fn();
  const fixture = fixturePage(async (action) => {
    if (action === "focus") return { ready: true };
    send();
    sent.resolve();
    return accepted.promise;
  });
  const submit = vi.spyOn(chat.ChatSessionService.prototype, "submit");
  const options = {
    session: { mode: "continue" as const, chatUrl: "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc" },
    expectedAccountId: "fixture-account",
  };
  const driver = new DelegatedChatDriver({
    home, pageFor: () => fixture.page, closePage: () => {}, manual: () => false,
    pageStatus: async () => ({ readiness: "ready", accountMatch: "match" }),
  });
  let reopened: DelegatedChatDriver | undefined;
  try {
    await driver.dispatch("submit", "in-flight", "Fixture", options);
    await sent.promise;
    expect(await driver.dispatch("submit", "in-flight", "Fixture", options))
      .toEqual({ delivery: "sending", phase: "unknown" });
    expect(submit).toHaveBeenCalledTimes(1);
    const closing = driver.close();
    accepted.resolve({ clicked: true });
    await closing;
    expect(await submissionAt(submit, 0)).toMatchObject({ delivery: "send_uncertain" });
    await expect(driver.dispatch("observe", "in-flight")).rejects.toThrow("chat_driver_closed");
    const nextPage = vi.fn(() => fixture.page);
    reopened = new DelegatedChatDriver({
      home, pageFor: nextPage, closePage: () => {}, manual: () => false,
      tunnelStatus: async () => ({ install: "missing", connection: "unknown" }),
      pageStatus: async () => ({ readiness: "ready", accountMatch: "mismatch" }),
    });
    expect(await reopened.dispatch("submit", "in-flight", "Fixture", options)).toEqual({ delivery: "sending", phase: "unknown" });
    expect(await submissionAt(submit, 1)).toMatchObject({ delivery: "send_uncertain" });
    expect(await reopened.dispatch("submit", "in-flight", "Fixture", options)).toMatchObject({ delivery: "uncertain" });
    expect(nextPage).not.toHaveBeenCalled();
    expect(send).toHaveBeenCalledTimes(1);
    expect(fixture.insertText).toHaveBeenCalledTimes(1);
  } finally {
    accepted.resolve({ clicked: true });
    await driver.close();
    await reopened?.close();
    submit.mockRestore();
    await rm(home, { recursive: true, force: true });
  }
});

test.for(["missing", "invalid"] as const)("a %s local Tunnel install does not block the ChatGPT page driver", async (install) => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-remote-host-"));
  const fixture = fixturePage();
  const pageFor = vi.fn(() => fixture.page);
  const submit = vi.spyOn(chat.ChatSessionService.prototype, "submit");
  const driver = new DelegatedChatDriver({
    home, pageFor, closePage: () => {}, manual: () => false,
    tunnelStatus: async () => ({ install, connection: "unknown" }),
  });
  try {
    await driver.dispatch("submit", "remote-host", "Fixture");
    expect(await submissionAt(submit, 0)).toMatchObject({ delivery: "host_acknowledged" });
    expect(pageFor).toHaveBeenCalledTimes(1);
    expect(fixture.insertText).toHaveBeenCalledTimes(1);
  } finally {
    await driver.close();
    submit.mockRestore();
    await rm(home, { recursive: true, force: true });
  }
});

test("an offline control plane does not block a valid local chat host", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-install-"));
  const fixture = fixturePage();
  const submit = vi.spyOn(chat.ChatSessionService.prototype, "submit");
  const driver = new DelegatedChatDriver({
    home, pageFor: () => fixture.page, closePage: () => {}, manual: () => false,
    tunnelStatus: async () => ({ install: "ready", connection: "offline" }),
  });
  try {
    await driver.dispatch("submit", "local-host", "Fixture");
    expect(await submissionAt(submit, 0)).toMatchObject({ delivery: "host_acknowledged" });
    expect(fixture.insertText).toHaveBeenCalledTimes(1);
  } finally {
    await driver.close();
    submit.mockRestore();
    await rm(home, { recursive: true, force: true });
  }
});

test("closing during remote page acquisition prevents subsequent page actions", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-close-"));
  const requested = pending<void>();
  const page = pending<ReturnType<typeof fixturePage>["page"]>();
  const fixture = fixturePage();
  const pageFor = vi.fn(() => { requested.resolve(); return page.promise; });
  const driver = new DelegatedChatDriver({
    home, pageFor, closePage: () => {}, manual: () => false,
  });
  try {
    await driver.dispatch("submit", "page-acquisition", "Fixture");
    await requested.promise;
    const closing = driver.close();
    page.resolve(fixture.page);
    await closing;
    expect(pageFor).toHaveBeenCalledTimes(1);
    expect(fixture.insertText).not.toHaveBeenCalled();
  } finally {
    page.resolve(fixture.page);
    await driver.close();
    await rm(home, { recursive: true, force: true });
  }
});

test("a lease acquired after close is released before another host can start", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-lease-"));
  const acquired = pending<void>();
  const returned = pending<void>();
  const { acquireHostLease: acquire } = await vi.importActual<typeof import("akra-tunnel-core/chat")>("akra-tunnel-core/chat");
  const delayed = vi.mocked(chat.acquireHostLease).mockImplementationOnce(async (directory) => {
    const lease = await acquire(directory);
    acquired.resolve();
    await returned.promise;
    return lease;
  });
  const pageFor = vi.fn(() => fixturePage().page);
  const driver = new DelegatedChatDriver({ home, pageFor, closePage: () => {}, manual: () => false });
  try {
    const status = driver.dispatch("status", "");
    await acquired.promise;
    const closing = driver.close();
    returned.resolve();
    await closing;
    expect(await status).toEqual({ state: "unavailable", reason: "chat_driver_closed" });
    expect(pageFor).not.toHaveBeenCalled();
    const next = await acquire(home);
    expect(next).not.toBeNull();
    await next?.release();
  } finally {
    returned.resolve();
    await driver.close();
    delayed.mockReset().mockImplementation(acquire);
    await rm(home, { recursive: true, force: true });
  }
});

test("closing while observing prevents recovery navigation and preserves prior delivery", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-recovery-"));
  const requested = pending<void>();
  const observation = pending<{ phase: string; markerObserved: boolean; chatUrl: string }>();
  const href = "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc";
  const fixture = fixturePage(async (action) => {
    if (action === "focus") return { ready: true };
    if (action === "send") return { clicked: true };
    requested.resolve();
    return observation.promise;
  });
  fixture.page.url = () => href;
  const submit = vi.spyOn(chat.ChatSessionService.prototype, "submit");
  const driver = new DelegatedChatDriver({
    home, pageFor: () => fixture.page, closePage: () => {}, manual: () => false,
    pageStatus: async () => ({ readiness: "ready", accountMatch: "match" }),
  });
  try {
    await driver.dispatch("submit", "recovering", "Fixture", {
      session: { mode: "continue", chatUrl: href }, expectedAccountId: "fixture-account",
    });
    await submissionAt(submit, 0);
    const observing = driver.dispatch("observe", "recovering");
    await requested.promise;
    const closing = driver.close();
    observation.resolve({ phase: "disconnected", markerObserved: true, chatUrl: href });
    expect(await observing).toMatchObject({ delivery: "accepted", phase: "unreachable" });
    await closing;
    // The page is already on the conversation, so neither the send nor a recovery loads it.
    expect(fixture.load).not.toHaveBeenCalled();
    expect(fixture.insertText).toHaveBeenCalledTimes(1);
  } finally {
    observation.resolve({ phase: "disconnected", markerObserved: true, chatUrl: href });
    await driver.close();
    submit.mockRestore();
    await rm(home, { recursive: true, force: true });
  }
});

test("another host's lease never downgrades an existing job to not_sent", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-busy-"));
  const fixture = fixturePage();
  const submit = vi.spyOn(chat.ChatSessionService.prototype, "submit");
  const options = { home, pageFor: () => fixture.page, closePage: () => {}, manual: () => false };
  const owner = new DelegatedChatDriver(options);
  const competitor = new DelegatedChatDriver(options);
  try {
    await owner.dispatch("submit", "accepted", "Fixture");
    await submissionAt(submit, 0);
    expect(await competitor.dispatch("status", "")).toMatchObject({ state: "unavailable", reason: "chat_host_busy" });
    await expect(competitor.dispatch("observe", "accepted")).rejects.toThrow("chat_host_busy");
    await expect(competitor.dispatch("submit", "accepted", "Fixture")).rejects.toThrow("chat_host_busy");
    expect(fixture.insertText).toHaveBeenCalledTimes(1);
    await owner.close();
    expect(await competitor.dispatch("submit", "accepted", "Fixture")).toEqual({ delivery: "sending", phase: "unknown" });
    expect(await submissionAt(submit, 1)).toMatchObject({ delivery: "host_acknowledged" });
    expect(fixture.insertText).toHaveBeenCalledTimes(1);
  } finally {
    await owner.close();
    await competitor.close();
    submit.mockRestore();
    await rm(home, { recursive: true, force: true });
  }
});

test.for([false, true])("a restored ID waiting in a queue or manual page never claims not_sent (manual=%s)", async (manual) => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-pending-"));
  const fixture = fixturePage();
  const submit = vi.spyOn(chat.ChatSessionService.prototype, "submit");
  const options = { home, pageFor: () => fixture.page, closePage: () => {}, manual: () => false };
  const owner = new DelegatedChatDriver(options);
  const reopened = new DelegatedChatDriver({ ...options, manual: () => manual });
  try {
    await owner.dispatch("submit", "accepted", "Fixture");
    await submissionAt(submit, 0);
    await owner.close();
    if (!manual) {
      await reopened.dispatch("submit", "foreground", "Other fixture");
      await submissionAt(submit, 1);
    }
    expect(await reopened.dispatch("submit", "accepted", "Fixture")).toMatchObject({ delivery: "sending" });
    expect(await reopened.dispatch("observe", "accepted")).toMatchObject({ delivery: "sending" });
    for (let i = 0; i < 31; i++) await reopened.dispatch("submit", "queued-" + i, "Fixture");
    await expect(reopened.dispatch("submit", "overflow", "Fixture")).rejects.toThrow("chat_queue_full");
    expect(fixture.insertText).toHaveBeenCalledTimes(manual ? 1 : 2);
  } finally {
    await owner.close();
    await reopened.close();
    submit.mockRestore();
    await rm(home, { recursive: true, force: true });
  }
});

test("a restored observed request returns pending then its original evidence without replay", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-observed-"));
  const fixture = fixturePage(async (action) => action === "focus" ? { ready: true }
    : action === "send" ? { clicked: true } : { phase: "running", markerObserved: true, assistantProgress: true });
  const submit = vi.spyOn(chat.ChatSessionService.prototype, "submit");
  const options = { home, pageFor: () => fixture.page, closePage: () => {}, manual: () => false };
  const owner = new DelegatedChatDriver(options);
  const nextPage = vi.fn(() => fixture.page);
  const reopened = new DelegatedChatDriver({ ...options, pageFor: nextPage });
  try {
    await owner.dispatch("submit", "observed", "Fixture");
    await submissionAt(submit, 0);
    expect(await owner.dispatch("observe", "observed")).toMatchObject({ delivery: "observed" });
    await owner.close();
    expect(await reopened.dispatch("submit", "observed", "Fixture")).toEqual({ delivery: "sending", phase: "unknown" });
    expect(await submissionAt(submit, 1)).toMatchObject({ delivery: "progress_observed" });
    expect(await reopened.dispatch("submit", "observed", "Fixture")).toMatchObject({ delivery: "observed" });
    expect(nextPage).not.toHaveBeenCalled();
    expect(fixture.insertText).toHaveBeenCalledTimes(1);
  } finally {
    await owner.close();
    await reopened.close();
    submit.mockRestore();
    await rm(home, { recursive: true, force: true });
  }
});

test.for(["accepted", "observed"] as const)("manual takeover while restoring a %s request preserves its evidence", async (delivery) => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-manual-restore-"));
  const fixture = fixturePage(async (action) => action === "focus" ? { ready: true }
    : action === "send" ? { clicked: true } : { phase: "running", markerObserved: true, assistantProgress: true });
  const original = chat.ChatSessionService.prototype.submit;
  const submit = vi.spyOn(chat.ChatSessionService.prototype, "submit");
  const restoring = pending<void>();
  const release = pending<void>();
  const options = { home, pageFor: () => fixture.page, closePage: () => {}, manual: () => false };
  const owner = new DelegatedChatDriver(options);
  let manual = false;
  const nextPage = vi.fn(() => fixture.page);
  const reopened = new DelegatedChatDriver({ ...options, pageFor: nextPage, manual: () => manual });
  try {
    await owner.dispatch("submit", "restored", "Fixture");
    await submissionAt(submit, 0);
    if (delivery === "observed") {
      expect(await owner.dispatch("observe", "restored")).toMatchObject({ delivery });
    }
    await owner.close();
    submit.mockImplementationOnce(async function (this: chat.ChatSessionService, request) {
      const result = await original.call(this, request);
      restoring.resolve();
      await release.promise;
      return result;
    });
    expect(await reopened.dispatch("submit", "restored", "Fixture")).toEqual({ delivery: "sending", phase: "unknown" });
    await restoring.promise;
    manual = true;
    expect(await reopened.dispatch("observe", "restored")).toEqual({
      delivery: "sending", phase: "blocked", reason: "chat_manual_action",
    });
    release.resolve();
    await submissionAt(submit, 1);
    expect(await reopened.dispatch("observe", "restored")).toMatchObject({
      delivery, phase: "blocked", reason: "chat_manual_action",
    });
    expect(nextPage).not.toHaveBeenCalled();
    expect(fixture.insertText).toHaveBeenCalledTimes(1);
  } finally {
    release.resolve();
    await owner.close();
    await reopened.close();
    submit.mockRestore();
    await rm(home, { recursive: true, force: true });
  }
});

test("the driver page passes the view debugger through and fences it after close", async () => {
  const sendCommand = vi.fn(async () => ({}));
  const prepared = Promise.reject(new Error("view not prepared"));
  const attach = vi.fn(() => prepared);
  const page: PagePort = { ...fixturePage().page, cdp: { attach, isAttached: () => true, sendCommand, on: () => {} } };
  const driver = new DelegatedChatDriver({ home: "unused", pageFor: () => page, closePage: () => {}, manual: () => false });
  const wrapped = await (driver as unknown as { pageFor(id: string): Promise<PagePort> }).pageFor("cdp");
  // The core awaits the attach, so a view that could not be prepared stops before any input.
  await expect(wrapped.cdp!.attach("1.3")).rejects.toThrow("view not prepared");
  await wrapped.cdp!.sendCommand("Input.dispatchKeyEvent", { type: "keyDown" });
  expect(sendCommand).toHaveBeenCalledTimes(1);
  await driver.close();
  expect(() => wrapped.cdp!.attach("1.3")).toThrow("chat_driver_closed");
  await expect(wrapped.cdp!.sendCommand("Input.dispatchKeyEvent", {})).rejects.toThrow("chat_driver_closed");
  expect(attach).toHaveBeenCalledTimes(1);
  expect(sendCommand).toHaveBeenCalledTimes(1);
});

test("the launcher lease delays migration and the driver releases the selected home on close", async () => {
  const root = await mkdtemp(join(tmpdir(), "akra-chat-migrate-"));
  const home = join(root, "launcher");
  const destinationHome = join(root, "chat-host");
  const launcher = await chat.acquireHostLease(home);
  assert(launcher);
  const pageFor = vi.fn(() => fixturePage().page);
  const driver = new DelegatedChatDriver({
    home, migration: { destinationHome, renameNoReplace: rename }, pageFor, closePage: () => {}, manual: () => false,
  });
  try {
    expect(await driver.dispatch("status", "")).toMatchObject({ state: "unavailable", reason: "chat_launcher_busy" });
    await expect(driver.dispatch("submit", "waiting", "Fixture")).rejects.toThrow("chat_host_busy");
    expect(pageFor).not.toHaveBeenCalled();
    await launcher.release();
    expect(await driver.dispatch("status", "")).toMatchObject({ state: "ready" });
    expect((await lstat(join(destinationHome, "migration-v1.json"))).isFile()).toBe(true);
    expect(await chat.acquireHostLease(destinationHome)).toBeNull();
    const afterMigration = await chat.acquireHostLease(home);
    assert(afterMigration);
    await afterMigration.release();
    await driver.close();
    const afterClose = await chat.acquireHostLease(destinationHome);
    assert(afterClose);
    await afterClose.release();
  } finally {
    await launcher.release();
    await driver.close();
    await rm(root, { recursive: true, force: true });
  }
});

test("a broken chat home stops Desktop before it opens a page", async () => {
  const root = await mkdtemp(join(tmpdir(), "akra-chat-migrate-"));
  const destinationHome = join(root, "chat-host");
  await mkdir(join(destinationHome, "chat-jobs-v1"), { recursive: true });
  const pageFor = vi.fn(() => fixturePage().page);
  const driver = new DelegatedChatDriver({
    home: join(root, "launcher"),
    migration: { destinationHome, renameNoReplace: rename },
    pageFor, closePage: () => {}, manual: () => false,
  });
  try {
    expect(await driver.dispatch("status", "")).toMatchObject({ state: "unavailable", reason: "chat_home_migration_broken" });
    await expect(driver.dispatch("submit", "blocked", "Fixture")).rejects.toThrow("chat_home_migration_broken");
    expect(pageFor).not.toHaveBeenCalled();
  } finally {
    await driver.close();
    await rm(root, { recursive: true, force: true });
  }
});
