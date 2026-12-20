import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { acquireHostLease, ChatSessionService, type PagePort } from "akra-tunnel-core/chat";
import { expect, test as baseTest, vi } from "vitest";

import { DelegatedChatDriver } from "../src/main/delegatedChatDriver";

// Still a real second look, only shorter than the core's 2 s default (CI timed out at 5 s, run 48032298585).
const SETTLE_MS = 20;

const test = baseTest.extend<{ finishSubmission: (id: string) => Promise<void> }>({
  finishSubmission: async ({}, use) => {
    const submit = vi.spyOn(ChatSessionService.prototype, "submit");
    try {
      await use(async (id) => {
        // Wait for the call to start, not for the real filesystem writes to finish within a poll deadline.
        const { completion } = await vi.waitFor(() => {
          const index = submit.mock.calls.findIndex(([request]) => request.requestId === id);
          const result = submit.mock.results[index];
          assert.equal(result?.type, "return", `Core did not start submission ${id}`);
          return { completion: result.value };
        });
        await completion;
        // The driver's chained catch/finally releases its active submission after the core settles.
        await new Promise<void>((resolve) => setImmediate(resolve));
      });
    } finally {
      submit.mockRestore();
    }
  },
});

test("reports observed progress and collected text through the trusted job handler", async ({ finishSubmission }) => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-test-"));
  let phase = "running";
  const insertText = vi.fn();
  const driver = new DelegatedChatDriver({
    home,
    // The core's 2 s settle is real time; each completed observation here would spend it.
    settleMs: SETTLE_MS,
    manual: () => false,
    closePage: () => {},
    pageFor: () => ({
      evaluate: async (_fn: unknown, args: { action: string }) => {
        if (args.action === "focus") return { ready: true };
        if (args.action === "send") return { clicked: true };
        if (args.action === "observe") return { phase, markerObserved: true, assistantProgress: true, result: "Fixture answer" };
        throw new Error("Unexpected operation");
      },
      insertText,
      focus: () => {},
      load: async () => {},
      url: () => "https://chatgpt.com/",
    } as PagePort),
  });
  try {
    const report = vi.fn();
    await driver.dispatch("submit", "attempt", "Fixture prompt", undefined, report);
    await finishSubmission("attempt");
    expect(await driver.dispatch("observe", "attempt", undefined, undefined, report))
      .toMatchObject({ phase: "working", delivery: "observed" });
    expect(report).toHaveBeenCalledWith({ type: "checkpoint", message: "Assistant progress observed in the delegated chat." });
    phase = "complete";
    await driver.dispatch("observe", "attempt", undefined, undefined, report);
    expect(await driver.dispatch("readResult", "attempt", undefined, undefined, report)).toMatchObject({
      text: "Fixture answer", marker: expect.stringMatching(/^\[akra-chat:[a-f0-9-]{36}\]$/),
    });
    expect(report).toHaveBeenLastCalledWith({ type: "result", result: "Fixture answer" });
    expect(insertText).toHaveBeenCalledExactlyOnceWith(expect.stringMatching(/^\[akra-chat:[a-f0-9-]+\]\n\nFixture prompt$/));
  } finally {
    await driver.close();
    await rm(home, { recursive: true, force: true });
  }
});

test("the chat host serializes fresh sessions, supports manual pauses and cancels queued jobs", async ({ finishSubmission }) => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-test-"));
  const sends: string[] = [];
  let manual = false;
  const driver = new DelegatedChatDriver({
    home,
    settleMs: SETTLE_MS,
    manual: () => manual,
    closePage: () => {},
    pageFor(id) {
      const page = {
        evaluate: async (_fn: unknown, args: { action: string }) => {
          if (args.action === "focus") return { ready: true };
          if (args.action === "send") {
            sends.push(id);
            return { clicked: true };
          }
          if (args.action === "observe") return { phase: "complete", markerObserved: true, result: "fixture result" };
          throw new Error("Unexpected operation");
        },
        insertText: () => {},
        focus: () => {},
        load: async () => {},
        url: () => "https://chatgpt.com/",
      };
      return page as PagePort;
    },
  });
  try {
    const other = await acquireHostLease(home);
    try {
      expect(await driver.dispatch("status", "")).toMatchObject({ state: "unavailable", reason: "chat_host_busy" });
      await expect(driver.dispatch("submit", "busy", "Fixture")).rejects.toThrow("chat_host_busy");
      expect(sends).toEqual([]);
    } finally {
      await other?.release();
    }
    expect(await driver.dispatch("status", "")).toMatchObject({
      state: "ready", accountMatch: "unknown", tunnel: { host: true, readiness: "unknown", manual: false },
    });
    manual = true;
    expect(await driver.dispatch("submit", "blocked", "Fixture")).toMatchObject({ delivery: "sending", phase: "blocked" });
    expect(await driver.dispatch("submit", "blocked", "Fixture")).toMatchObject({ delivery: "sending", phase: "blocked" });
    expect(await driver.dispatch("observe", "blocked")).toMatchObject({ phase: "blocked" });
    expect(sends).toEqual([]);
    manual = false;
    expect(await driver.dispatch("observe", "blocked")).toMatchObject({ delivery: "sending" });
    await finishSubmission("blocked");
    expect(await driver.dispatch("observe", "blocked")).toMatchObject({ delivery: "observed", phase: "complete" });
    expect(await driver.dispatch("observe", "blocked")).toMatchObject({ phase: "complete" });
    expect(sends.splice(0)).toEqual(["blocked"]);
    expect(await driver.dispatch("submit", "first", "Fixture 1")).toEqual({ delivery: "sending", phase: "unknown" });
    expect(await driver.dispatch("submit", "second", "Fixture 2")).toEqual({ delivery: "sending", phase: "unknown" });
    expect(await driver.dispatch("submit", "cancelled", "Fixture 3")).toEqual({ delivery: "sending", phase: "unknown" });
    expect(await driver.dispatch("stop", "cancelled")).toEqual({});
    await finishSubmission("first");
    expect(await driver.dispatch("submit", "first", "Fixture 1")).toMatchObject({ delivery: "accepted" });
    expect(sends).toEqual(["first"]);
    manual = true;
    expect(await driver.dispatch("observe", "first")).toMatchObject({ delivery: "accepted", phase: "blocked" });
    manual = false;
    expect(await driver.dispatch("observe", "first")).toMatchObject({ delivery: "observed", phase: "complete" });
    expect(await driver.dispatch("readResult", "first")).toMatchObject({
      text: "fixture result", marker: expect.stringMatching(/^\[akra-chat:[a-f0-9-]{36}\]$/),
    });
    expect(await driver.dispatch("observe", "second")).toMatchObject({ delivery: "sending" });
    await finishSubmission("second");
    expect(await driver.dispatch("submit", "second", "Fixture 2")).toMatchObject({ delivery: "accepted" });
    expect(sends).toEqual(["first", "second"]);
  } finally {
    await driver.close();
    await rm(home, { recursive: true, force: true });
  }
});

test("continue requires a verified account and recovery never resends the text", async ({ finishSubmission }) => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-test-"));
  const href = "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc";
  let url = "https://chatgpt.com/";
  const navigate = vi.fn(async (destination: string) => { url = destination; });
  const send = vi.fn();
  const driver = new DelegatedChatDriver({
    home,
    manual: () => false,
    closePage: () => {},
    pageStatus: async (expectedId) => ({
      readiness: "ready",
      accountMatch: expectedId === "fixture-account" ? "match" : expectedId ? "mismatch" : "unknown",
    }),
    pageFor: () => ({
      evaluate: async (_fn: unknown, args: { action: string }) => {
        if (args.action === "focus") return { ready: true };
        if (args.action === "send") {
          send();
          return { clicked: true };
        }
        if (args.action === "observe") return { phase: "disconnected", markerObserved: true, chatUrl: href };
        throw new Error("Unexpected operation");
      },
      insertText: () => {},
      focus: () => {},
      load: navigate,
      url: () => url,
    } as PagePort),
  });
  const session = { mode: "continue", chatUrl: href } as const;
  try {
    expect(await driver.dispatch("status", "", undefined, { expectedAccountId: "other-account" })).toEqual({
      state: "ready", accountMatch: "mismatch", tunnel: { host: true, readiness: "ready", manual: false },
    });
    for (const [id, expectedAccountId, reason] of [
      ["wrong", "other-account", "chat_account_mismatch"],
      ["unknown", undefined, "chat_account_unknown"],
    ] as const) {
      await driver.dispatch("submit", id, "Fixture", { session, expectedAccountId });
      await vi.waitFor(async () => {
        expect(await driver.dispatch("observe", id)).toMatchObject({ delivery: "not_sent", phase: "blocked", reason });
      });
      // The denial is visible before the durable core write and active-slot cleanup complete.
      await finishSubmission(id);
    }
    expect(send).not.toHaveBeenCalled();
    expect(navigate).not.toHaveBeenCalled();
    const options = { session, expectedAccountId: "fixture-account", maxResumes: 2 };
    await driver.dispatch("submit", "matched", "Fixture", options);
    await finishSubmission("matched");
    expect(await driver.dispatch("submit", "matched", "Fixture", options)).toMatchObject({ delivery: "accepted" });
    expect(await driver.dispatch("observe", "matched")).toMatchObject({
      delivery: "observed", phase: "disconnected", recovery: "in_progress", resumes: 1, conversationUrl: href,
    });
    expect(await driver.dispatch("observe", "matched")).toMatchObject({ recovery: "exhausted", resumes: 2 });
    expect(await driver.dispatch("observe", "matched")).toMatchObject({ recovery: "exhausted", resumes: 2 });
    expect(send).toHaveBeenCalledTimes(1);
    expect(navigate.mock.calls).toEqual([[href], [href], [href]]);
  } finally {
    await driver.close();
    await rm(home, { recursive: true, force: true });
  }
});

test("a queued first turn verifies its bound account before it obtains a page", async ({ finishSubmission }) => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-bound-account-"));
  let manual = true;
  let account = "account-1";
  const pageFor = vi.fn((): PagePort => { throw new Error("unexpected page access"); });
  const driver = new DelegatedChatDriver({
    home, manual: () => manual, closePage: () => {}, pageFor,
    pageStatus: async expected => ({ readiness: "ready", accountMatch: account === expected ? "match" : "mismatch" }),
  });
  try {
    const options = { expectedAccountId: account, requireAccountMatch: true };
    expect(await driver.dispatch("status", "", undefined, options)).toMatchObject({ accountMatch: "match" });
    await driver.dispatch("submit", "bound-first", "Fixture", options);
    account = "account-2";
    manual = false;
    await vi.waitFor(async () => {
      expect(await driver.dispatch("observe", "bound-first")).toMatchObject({
        delivery: "not_sent", phase: "blocked", reason: "chat_account_mismatch",
      });
    });
    await finishSubmission("bound-first");
    expect(pageFor).not.toHaveBeenCalled();
  } finally {
    await driver.close();
    await rm(home, { recursive: true, force: true });
  }
});

test("a rate limit fails as rate_limited, holds the backend until retryAt and frees the page", async ({ finishSubmission }) => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-test-"));
  const sends: string[] = [];
  const driver = new DelegatedChatDriver({
    home,
    manual: () => false,
    closePage: () => {},
    pageFor: (id) => ({
      evaluate: async (_fn: unknown, args: { action: string }) => {
        if (args.action === "focus") return { ready: true };
        if (args.action === "send") {
          sends.push(id);
          return { clicked: true };
        }
        if (args.action === "observe") return { phase: "limited", reason: "rate_limited", markerObserved: true };
        throw new Error("Unexpected operation");
      },
      insertText: () => {},
      focus: () => {},
      load: async () => {},
      url: () => "https://chatgpt.com/",
    } as PagePort),
  });
  try {
    await driver.dispatch("submit", "limited", "Fixture");
    await finishSubmission("limited");
    const limited = await driver.dispatch("observe", "limited") as { retryAt: number };
    expect(limited).toMatchObject({ delivery: "observed", phase: "failed", reason: "rate_limited" });
    expect(limited.retryAt).toBeGreaterThan(Date.now() + 4 * 60_000);
    const status = await driver.dispatch("status", "") as { state: string; reason: string; retryAt: number };
    expect(status).toMatchObject({ state: "unavailable", reason: "rate_limited" });
    expect(status.retryAt).toBeGreaterThan(Date.now() + 4 * 60_000);
    // The limited job no longer holds the page. The next job reaches the core, which refuses it during the cooldown.
    await driver.dispatch("submit", "cooling", "Fixture");
    await finishSubmission("cooling");
    await vi.waitFor(async () => {
      expect(await driver.dispatch("observe", "cooling")).toMatchObject({ delivery: "not_sent", phase: "failed", reason: "rate_limited", retryAt: expect.any(Number) });
    });
    expect(sends).toEqual(["limited"]);
  } finally {
    await driver.close();
    await rm(home, { recursive: true, force: true });
  }
});

baseTest("the driver forwards the selected model and effort to the core", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-model-test-"));
  const submit = vi.spyOn(ChatSessionService.prototype, "submit").mockResolvedValue({
    requestId: "selected-model", delivery: "not_sent", phase: "failed",
    reason: "model_unavailable", evidence: "none", recovery: "none", resumes: 0,
  });
  const driver = new DelegatedChatDriver({
    home,
    manual: () => false,
    closePage: () => {},
    pageFor: () => { throw new Error("this forwarding fixture must not use a real page"); },
  });
  try {
    const model = "model-switcher-gpt-6-thinking";
    const connector = { name: "Akra Tunnel", appId: "connector_fixture" };
    await driver.dispatch("submit", "selected-model", "Fixture", { model, effort: 2, connector });
    await vi.waitFor(() => expect(submit).toHaveBeenCalledWith(expect.objectContaining({ requestId: "selected-model", model, effort: 2, connector })));
  } finally {
    await driver.close();
    submit.mockRestore();
    await rm(home, { recursive: true, force: true });
  }
});

test("images reach the core as files Desktop wrote, which are deleted once the send settles", async ({ finishSubmission }) => {
  const home = await mkdtemp(join(tmpdir(), "akra-chat-test-"));
  const submit = vi.mocked(ChatSessionService.prototype.submit);
  const driver = new DelegatedChatDriver({
    home,
    manual: () => false,
    closePage: () => {},
    // No CDP port: the core refuses the attachment before typing anything.
    pageFor: () => ({
      evaluate: async (_fn: unknown, args: { action: string }) => args.action === "focus" ? { ready: true } : { phase: "unknown" },
      insertText: () => { throw new Error("nothing is typed"); },
      focus: () => {},
      load: async () => {},
      url: () => "https://chatgpt.com/",
    } as PagePort),
  });
  try {
    await driver.dispatch("submit", "image", "Describe it", { attachments: [{ mimeType: "image/png", data: "iVBORw0KGgo=" }] });
    await finishSubmission("image");
    // The core checks each file before it keeps a record, so a settled not_sent result means the file was there.
    expect(await submit.mock.results.at(-1)!.value).toMatchObject({ delivery: "not_sent", reason: "attachment_unavailable" });
    const [file] = submit.mock.calls.at(-1)![0].attachments!;
    expect(file).toMatchObject({ mimeType: "image/png", path: expect.stringMatching(/akra-image-1-[0-9a-f]{12}\.png$/) });
    await vi.waitFor(() => expect(existsSync(file!.path)).toBe(false), { timeout: 1_000 });
  } finally {
    await driver.close();
    await rm(home, { force: true, recursive: true });
  }
});
