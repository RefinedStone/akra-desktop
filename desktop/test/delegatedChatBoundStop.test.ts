import { createHash } from "node:crypto";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import type { ChatBoundStopPermit, PagePort } from "akra-tunnel-core/chat";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { DelegatedChatDriver } from "../src/main/delegatedChatDriver";
import { stopWithAccount } from "../src/main/delegatedChatPage";
import { webHostId } from "../src/web-host/webHostId";

// A synthetic page. No real page, account or model is used (#3787).
const href = "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc";
const account = "fixture-account";
const hostId = "fixture-host";
const scopeOf = (id: string, extra: object = {}) => ({
  version: 1 as const, webHostId: hostId, accountFingerprint: createHash("sha256").update(account).digest("hex"),
  threadId: "thread-A", turnId: id, ...extra,
});

function fixture() {
  const state = {
    page: "running" as "running" | "approval" | "complete" | "unknown", probe: undefined as string | undefined, account, hasPage: true,
    takeover: new AbortController(), click: async (_permit: ChatBoundStopPermit): Promise<unknown> => {
      state.page = "complete";
      return { clicked: true };
    },
  };
  const insertText = vi.fn();
  const clicks: Array<{ accountId?: string; marker: string; expectedUrl: string }> = [];
  const prompts: AbortSignal[] = [];
  const driver = (home: string) => new DelegatedChatDriver({
    home, settleMs: 5, quietMs: 50, manual: () => false, closePage: () => {},
    pageStatus: async expected => ({ readiness: "ready", accountMatch: expected === state.account ? "match" : "mismatch" }),
    boundStop: { hostId, hasPage: () => state.hasPage, signal: () => state.takeover.signal },
    confirmApproval: (_request, _choice, signal) => new Promise(resolve => {
      prompts.push(signal);
      signal.addEventListener("abort", () => resolve(false), { once: true });
    }),
    pageFor: (_id, accountId): PagePort => ({
      evaluate: (async (_fn: unknown, args: { action: string }) => {
        state.hasPage = true;
        if (args.action === "focus") return { ready: true };
        if (args.action === "send") return { clicked: true };
        if (args.action === "boundStopProbe") return { state: state.probe ?? state.page };
        if (args.action === "observe") {
          const seen = { markerObserved: true, assistantProgress: true, chatUrl: href };
          return state.page === "approval"
            ? { ...seen, phase: "blocked", reason: "approval", approval: { id: "card-1", app: "Akra Tunnel" } }
            : { ...seen, phase: state.page, ...(state.page === "complete" && { result: "Fixture answer" }) };
        }
        throw new Error("Unexpected operation " + args.action);
      }) as PagePort["evaluate"],
      evaluateBoundStop: (async (_fn: unknown, args: { marker: string; expectedUrl: string }, permit: ChatBoundStopPermit) => {
        clicks.push({ accountId, marker: args.marker, expectedUrl: args.expectedUrl });
        return state.click(permit);
      }) as PagePort["evaluateBoundStop"],
      insertText, focus: () => {}, load: async () => {}, url: () => href,
    }),
  });
  return { state, insertText, clicks, prompts, driver };
}

const send = (driver: DelegatedChatDriver, id: string) => driver.dispatch("submit", id, "Fixture", {
  session: { mode: "new" }, expectedAccountId: account, requireAccountMatch: true, boundStopScope: scopeOf(id),
});
const observed = (driver: DelegatedChatDriver, id: string, expected: object) => vi.waitFor(async () =>
  expect(await driver.dispatch("observe", id)).toMatchObject(expected), { timeout: 4_000 });
const stop = (driver: DelegatedChatDriver, id: string, scope: object = {}, expiresIn = 10_000) =>
  driver.dispatch("stopBound", id, undefined, {
    expectedAccountId: account, boundStopScope: scopeOf(id, scope), stopExpiresAtMs: Date.now() + expiresIn,
  });

let home: string;
beforeEach(async () => { home = await mkdtemp(join(tmpdir(), "akra-bound-stop-")); });
afterEach(async () => {
  vi.unstubAllGlobals();
  await rm(home, { recursive: true, force: true });
});

test("only the exact scope stops the turn, one time, and nothing falls back to the unbound stop", async () => {
  const { state, clicks, driver: create } = fixture();
  const driver = create(home);
  try {
    await send(driver, "job");
    await observed(driver, "job", { phase: "working" });
    for (const wrong of [{ threadId: "thread-B" }, { webHostId: "other-host" }, { accountFingerprint: "a".repeat(64) }]) {
      expect(await stop(driver, "job", wrong)).toEqual({ state: "denied" });
    }
    expect(await stop(driver, "job", {}, -1)).toEqual({ state: "expired" });
    state.account = "other-account";
    expect(await stop(driver, "job")).toEqual({ state: "denied" });
    state.account = account;
    state.probe = "stale";
    expect(await stop(driver, "job")).toEqual({ state: "stale" });
    state.probe = undefined;
    await expect(driver.dispatch("stop", "job")).rejects.toThrow("CHAT_BOUND_STOP_REQUIRED");
    expect(clicks).toEqual([]);
    // A late repeat can overlap the first request.
    expect(await Promise.all([stop(driver, "job"), stop(driver, "job")])).toEqual([{ state: "stopped" }, { state: "replayed" }]);
    expect(clicks).toEqual([{ accountId: account, expectedUrl: href, marker: expect.stringMatching(/^\[akra-chat:/) }]);
    expect(await stop(driver, "job")).toEqual({ state: "replayed" });
    expect(clicks).toHaveLength(1);
    // The page is free for the next send.
    state.page = "running";
    await send(driver, "next");
    await observed(driver, "next", { phase: "working" });
  } finally {
    await driver.close();
  }
});

test.each([
  ["a lost answer", async (): Promise<unknown> => { throw new Error("fixture page is gone"); }],
  ["an accepted click", async (): Promise<unknown> => ({ clicked: true })],
])("%s is not a stop: no second click, and the next send waits for the end", async (_name, click) => {
  const { state, clicks, insertText, driver: create } = fixture();
  const driver = create(home);
  try {
    await send(driver, "job");
    await observed(driver, "job", { phase: "working" });
    state.click = click;
    expect(await stop(driver, "job", {}, 1_500)).toEqual({ state: "unconfirmed" });
    expect(await stop(driver, "job")).toEqual({ state: "replayed" });
    expect(clicks).toHaveLength(1);
    expect(await driver.dispatch("observe", "job")).toMatchObject({ phase: "working" });
    await send(driver, "next");
    await new Promise(resolve => setTimeout(resolve, 80));
    for (let look = 0; look < 3; look++) {
      expect(await driver.dispatch("observe", "next")).toEqual({ delivery: "sending", phase: "unknown" });
    }
    expect(insertText).toHaveBeenCalledTimes(1);
    state.page = "complete";
    await vi.waitFor(async () => {
      await driver.dispatch("observe", "next");
      expect(insertText).toHaveBeenCalledTimes(2);
    }, { timeout: 4_000 });
  } finally {
    await driver.close();
  }
});

test("a turn that shows no running after its stop does not hold the page for ever", async () => {
  const { state, insertText, driver: create } = fixture();
  const driver = create(home);
  try {
    await send(driver, "job");
    await observed(driver, "job", { phase: "working" });
    state.click = async () => { throw new Error("fixture page is gone"); };
    expect(await stop(driver, "job")).toEqual({ state: "unconfirmed" });
    state.page = "unknown";
    await send(driver, "next");
    expect(await driver.dispatch("observe", "next")).toEqual({ delivery: "sending", phase: "unknown" });
    expect(insertText).toHaveBeenCalledTimes(1);
    await vi.waitFor(async () => {
      await driver.dispatch("observe", "next");
      expect(insertText).toHaveBeenCalledTimes(2);
    }, { timeout: 4_000 });
  } finally {
    await driver.close();
  }
});

test("a person who takes the page during the stop ends its permit", async () => {
  const { state, driver: create } = fixture();
  const driver = create(home);
  try {
    await send(driver, "job");
    await observed(driver, "job", { phase: "working" });
    let ended = false;
    state.click = permit => new Promise(resolve => {
      permit.signal.addEventListener("abort", () => { ended = true; resolve({ clicked: false }); }, { once: true });
      state.takeover.abort();
    });
    expect(await stop(driver, "job")).toEqual({ state: "unconfirmed" });
    expect(ended).toBe(true);
  } finally {
    await driver.close();
  }
});

test("a refused stop leaves the turn alone, and the next send waits for its end", async () => {
  const { state, insertText, driver: create } = fixture();
  const driver = create(home);
  try {
    await send(driver, "job");
    await observed(driver, "job", { phase: "working" });
    state.probe = "stale";
    expect(await stop(driver, "job")).toEqual({ state: "stale" });
    await send(driver, "next");
    for (let look = 0; look < 3; look++) {
      expect(await driver.dispatch("observe", "next")).toEqual({ delivery: "sending", phase: "unknown" });
    }
    expect(insertText).toHaveBeenCalledTimes(1);
    state.page = "complete";
    await vi.waitFor(async () => {
      await driver.dispatch("observe", "next");
      expect(insertText).toHaveBeenCalledTimes(2);
    }, { timeout: 4_000 });
  } finally {
    await driver.close();
  }
});

test("a stop ends the open approval prompt of the turn and clicks nothing", async () => {
  const { state, clicks, prompts, driver: create } = fixture();
  const driver = create(home);
  try {
    await send(driver, "job");
    state.page = "approval";
    await observed(driver, "job", { phase: "blocked", reason: "chat_approval" });
    const choice = driver.dispatch("resolveApproval", "job", undefined, {
      expectedAccountId: account, approval: { cardId: "card-1", decision: "allow_once" },
      nativeApproval: { app: "Akra Tunnel", tool: null, details: null, expiresAtMs: Date.now() + 15_000 },
    });
    await vi.waitFor(() => expect(prompts).toHaveLength(1));
    expect(await stop(driver, "job", { threadId: "thread-B" })).toEqual({ state: "denied" });
    expect(prompts[0]!.aborted).toBe(false);
    expect(await stop(driver, "job")).toEqual({ state: "approval_cancelled" });
    expect(await choice).toEqual({ clicked: false, reason: "approval_cancelled" });
    expect(clicks).toEqual([]);
  } finally {
    await driver.close();
  }
});

test("a waiting send is dropped by its own scope only", async () => {
  const { insertText, driver: create } = fixture();
  const driver = create(home);
  try {
    await send(driver, "job");
    await observed(driver, "job", { phase: "working" });
    await send(driver, "next");
    expect(await stop(driver, "next", { threadId: "thread-B" })).toEqual({ state: "denied" });
    expect(await stop(driver, "next", {}, -1)).toEqual({ state: "expired" });
    expect(await stop(driver, "next")).toEqual({ state: "stopped" });
    expect(insertText).toHaveBeenCalledTimes(1);
  } finally {
    await driver.close();
  }
});

test("a send for another page account types nothing and says why", async () => {
  const { state, insertText, driver: create } = fixture();
  const driver = create(home);
  try {
    state.account = "other-account";
    await send(driver, "job");
    await observed(driver, "job", { delivery: "not_sent", reason: "chat_account_mismatch" });
    expect(insertText).not.toHaveBeenCalled();
  } finally {
    await driver.close();
  }
});

test("a turn from before a Web Host restart stops after an observation shows its page again", async () => {
  const { state, clicks, driver: create } = fixture();
  const first = create(home);
  await send(first, "job");
  await observed(first, "job", { phase: "working" });
  await first.close();
  state.hasPage = false;
  const second = create(home);
  try {
    expect(await stop(second, "job")).toEqual({ state: "stale" });
    await second.dispatch("observe", "job");
    expect(await stop(second, "job")).toEqual({ state: "stopped" });
    expect(clicks).toHaveLength(1);
  } finally {
    await second.close();
  }
});

test("the page clicks only while its own account, the permit and the deadline still hold", async () => {
  const click = vi.fn(() => ({ clicked: true }));
  const run = (accountId: unknown, extra: object = {}, ok = true) => {
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok, json: async () => ({ account: { id: accountId } }) })));
    return stopWithAccount(click, { args: {}, key: "key", accountId: account, expiresAtMs: Date.now() + 1_000, ...extra });
  };
  for (const refused of [run("other"), run(undefined), run(account, {}, false), run(account, { expiresAtMs: Date.now() })]) {
    expect(await refused).toEqual({ clicked: false });
  }
  vi.stubGlobal("akraRevokedStop", "key");
  expect(await run(account)).toEqual({ clicked: false });
  vi.stubGlobal("akraRevokedStop", "another key");
  expect(click).not.toHaveBeenCalled();
  expect(await run(account)).toEqual({ clicked: true });
});

test("a Web Host profile keeps its identity, and an unreadable one gets none", async () => {
  const path = join(home, "web-host-id");
  const id = webHostId(path);
  expect(id).toMatch(/^[a-f0-9-]{36}$/);
  expect(webHostId(path)).toBe(id);
  expect(webHostId(home)).toBeUndefined();
});
