import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { ChatSessionService, type CdpPort, type PagePort } from "akra-tunnel-core/chat";
import { afterEach, beforeEach, expect, test, vi, type MockInstance } from "vitest";

import { DelegatedChatDriver } from "../src/main/delegatedChatDriver";

// A synthetic page with one ChatGPT tool approval card (plan 37 B9). No real page or account is used.
const href = "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc";
const account = "fixture-account";

function fixture(confirmApproval?: ConstructorParameters<typeof DelegatedChatDriver>[0]["confirmApproval"]) {
  const state = { card: "card-1" as string | undefined, cdp: false, staysAfterClick: false, manual: false, busy: false, beforeApproval: () => {} };
  const mouse: string[] = [];
  const choices: string[] = [];
  const cdp: CdpPort = {
    attach: () => {},
    isAttached: () => true,
    async sendCommand(method, params) {
      if (method !== "Input.dispatchMouseEvent") return {};
      mouse.push(String(params?.type));
      if (params?.type === "mouseReleased" && !state.staysAfterClick) state.card = undefined;
      return {};
    },
    on: () => undefined,
  };
  const page = (): PagePort => ({
    evaluate: (async (_fn: unknown, args: { action: string; cardId?: string; choice?: string }) => {
      if (args.action === "focus") return { ready: true };
      if (args.action === "send") return { clicked: true };
      if (args.action === "observe") {
        return state.card
          ? { phase: "blocked", reason: "approval", markerObserved: true, chatUrl: href,
            approval: { id: state.card, app: "Akra Tunnel", tool: "Run command" } }
          : { phase: "running", markerObserved: true, chatUrl: href };
      }
      if (args.action === "approve") {
        state.beforeApproval();
        choices.push(String(args.choice));
        if (state.busy) return { state: "busy" };
        return state.card === args.cardId ? { state: "ready", x: 10, y: 20 } : { state: "changed" };
      }
      throw new Error("Unexpected operation " + args.action);
    }) as PagePort["evaluate"],
    insertText: () => {},
    focus: () => {},
    load: async () => {},
    url: () => href,
    ...(state.cdp && { cdp }),
  });
  const driver = (home: string) => new DelegatedChatDriver({
    home,
    manual: () => state.manual,
    closePage: () => {},
    pageFor: page,
    pageStatus: async (expected) => ({ readiness: "ready", accountMatch: expected === account ? "match" : "mismatch" }),
    confirmApproval,
  });
  return { state, mouse, choices, driver };
}

const choose = (driver: DelegatedChatDriver, id: string, cardId: string, decision: "allow_once" | "deny" = "allow_once",
  expectedAccountId = account) => driver.dispatch("resolveApproval", id, undefined, { expectedAccountId, approval: { cardId, decision } });

let home: string;
let submit: MockInstance<ChatSessionService["submit"]>;
beforeEach(async () => {
  home = await mkdtemp(join(tmpdir(), "akra-chat-approval-"));
  submit = vi.spyOn(ChatSessionService.prototype, "submit");
});
afterEach(async () => {
  submit.mockRestore();
  vi.restoreAllMocks();
  await rm(home, { recursive: true, force: true });
});

/** Sends one fixture request and observes its approval card. */
async function blocked(driver: DelegatedChatDriver, id: string, state: { cdp: boolean }) {
  await driver.dispatch("submit", id, "Fixture");
  await vi.waitFor(() => assert.equal(submit.mock.results.at(-1)?.type, "return"));
  await submit.mock.results.at(-1)!.value;
  state.cdp = true;
  // The driver releases its send slot after the core returns.
  return vi.waitFor(async () => {
    const value = await driver.dispatch("observe", id) as { phase: string };
    assert.equal(value.phase, "blocked");
    return value;
  });
}

test("the observation reports the card and duplicate choices from several windows click it once", async () => {
  const { state, mouse, choices, driver: create } = fixture();
  const driver = create(home);
  try {
    expect(await blocked(driver, "job", state)).toMatchObject({
      phase: "blocked", reason: "chat_approval", approval: { id: "card-1", app: "Akra Tunnel", tool: "Run command" },
    });
    // A wrong account is refused before the choice is consumed.
    expect(await choose(driver, "job", "card-1", "allow_once", "other-account"))
      .toEqual({ clicked: false, reason: "chat_account_mismatch" });
    const results = await Promise.all([choose(driver, "job", "card-1"), choose(driver, "job", "card-1", "deny")]);
    expect(results[0]).toMatchObject({ clicked: true, observation: { phase: "working" } });
    expect(results[0]).not.toHaveProperty("reason");
    expect(results[1]).toEqual({ clicked: false, reason: "approval_repeated" });
    expect(mouse).toEqual(["mousePressed", "mouseReleased"]);
    expect(new Set(choices)).toEqual(new Set(["allow"]));
  } finally {
    await driver.close();
  }
});

test("a task-bound tool choice waits for native confirmation and stops if the user takes over", async () => {
  let confirm = () => false;
  const prompt = vi.fn(async () => confirm());
  const { state, mouse, driver: create } = fixture(prompt);
  const driver = create(home);
  try {
    await blocked(driver, "bound", state);
    const resolveBound = () => driver.dispatch("resolveApproval", "bound", undefined, {
      expectedAccountId: account,
      approval: { cardId: "card-1", decision: "allow_once" },
      nativeApproval: { app: "Fixture", tool: null, details: null, expiresAtMs: Date.now() + 15_000 },
    });
    expect(await resolveBound()).toMatchObject({ clicked: false, reason: "approval_cancelled" });
    expect(mouse).toEqual([]);
    confirm = () => { state.manual = true; return true; };
    expect(await resolveBound()).toMatchObject({ clicked: false, reason: "approval_cancelled" });
    expect(mouse).toEqual([]);
    state.manual = false;
    confirm = () => true;
    expect(await resolveBound()).toMatchObject({ clicked: true });
    expect(mouse).toEqual(["mousePressed", "mouseReleased"]);
    expect(prompt).toHaveBeenCalledTimes(3);
  } finally {
    await driver.close();
  }
});

test("native approval expires during page preparation before any click", async () => {
  let now = Date.now();
  const prompt = vi.fn(async () => true);
  const { state, mouse, driver: create } = fixture(prompt);
  const driver = create(home);
  try {
    await blocked(driver, "bound-expiry", state);
    const clock = vi.spyOn(Date, "now").mockImplementation(() => now);
    state.beforeApproval = () => { now += 11_000; };
    await expect(driver.dispatch("resolveApproval", "bound-expiry", undefined, {
      expectedAccountId: account,
      approval: { cardId: "card-1", decision: "allow_once" },
      nativeApproval: { app: "Fixture", tool: null, details: null, expiresAtMs: now + 10_000 },
    })).rejects.toThrow("chat_approval_expired");
    expect(prompt).toHaveBeenCalledTimes(1);
    expect(mouse).toEqual([]);
    clock.mockRestore();
  } finally {
    await driver.close();
  }
});

test("a choice after a stop request or after the decision window is refused without a click", async () => {
  const { state, mouse, driver: create } = fixture();
  const driver = create(home);
  try {
    await blocked(driver, "job", state);
    const now = Date.now();
    const clock = vi.spyOn(Date, "now").mockReturnValue(now + 61_000);
    expect(await choose(driver, "job", "card-1", "deny")).toMatchObject({ clicked: false, reason: "approval_timeout" });
    clock.mockRestore();
    // The page cannot stop a blocked turn, but the stop request still ends every choice for the request.
    await expect(driver.dispatch("stop", "job")).rejects.toThrow("chat_stop_unconfirmed");
    expect(await driver.dispatch("observe", "job")).toMatchObject({ approval: { id: "card-1" } });
    expect(await choose(driver, "job", "card-1")).toEqual({ clicked: false, reason: "approval_cancelled" });
    expect(mouse).toEqual([]);
  } finally {
    await driver.close();
  }
});

test("a stop that the page cannot confirm frees the page for the next job", async () => {
  for (const reason of ["chat_stop_unconfirmed", "chat_manual_action", "chat_send_in_progress"]) {
    const { state, driver: create } = fixture();
    const driver = create(home);
    try {
      const first = `${reason}-1`;
      let sent = () => {};
      if (reason === "chat_send_in_progress") {
        // The stop arrives while the driver prepares the send, for example during an upload.
        const running = { phase: "running", delivery: "progress_observed", recovery: "none", resumes: 0 };
        submit.mockImplementationOnce(() => new Promise((resolve) => { sent = () => resolve(running as Awaited<ReturnType<ChatSessionService["submit"]>>); }));
        await driver.dispatch("submit", first, "Fixture");
      } else await blocked(driver, first, state);
      state.manual = reason === "chat_manual_action";
      await expect(driver.dispatch("stop", first)).rejects.toThrow(reason);
      sent();
      state.manual = false;
      state.cdp = false;
      const second = `${reason}-2`;
      await driver.dispatch("submit", second, "Fixture");
      await vi.waitFor(async () => {
        await driver.dispatch("observe", second).catch(() => undefined);
        assert.ok(submit.mock.calls.some(([request]) => request.requestId === second));
      });
    } finally { await driver.close(); }
  }
});

test("failed Stop and manual Stop remain cancelled after driver restart and cache eviction", async () => {
  const { state, mouse, driver: create } = fixture();
  for (const manual of [false, true]) {
    const id = manual ? "manual" : "blocked";
    const first = create(home);
    try {
      state.manual = false;
      state.cdp = false;
      await blocked(first, id, state);
      state.manual = manual;
      await expect(first.dispatch("stop", id)).rejects.toThrow(manual ? "chat_manual_action" : "chat_stop_unconfirmed");
    } finally { await first.close(); }
    state.manual = false;
    const restarted = create(home);
    try {
      expect(await restarted.dispatch("observe", id)).toMatchObject({ approval: { id: "card-1" } });
      // Evict the in-memory stop key. The durable Core record must still refuse.
      for (let i = 0; i < 257; i++) {
        await expect(restarted.dispatch("stop", "missing-" + i)).rejects.toThrow("chat_stop_unconfirmed");
      }
      for (const decision of ["allow_once", "deny"] as const) {
        expect(await choose(restarted, id, "card-1", decision)).toMatchObject({ clicked: false, reason: "approval_cancelled" });
      }
      expect(mouse).toEqual([]);
    } finally { await restarted.close(); }
  }
}, 40_000);

test("a stop request while a choice waits for Stop to go prevents its click", async () => {
  const { state, mouse, choices, driver: create } = fixture();
  const driver = create(home);
  try {
    await blocked(driver, "job", state);
    state.busy = true;
    const choice = choose(driver, "job", "card-1");
    await vi.waitFor(() => assert.ok(choices.length > 0));
    const stopping = driver.dispatch("stop", "job");
    state.busy = false;
    await expect(choice).rejects.toThrow("chat_stop_requested");
    await expect(stopping).rejects.toThrow("chat_stop_unconfirmed");
    expect(await choose(driver, "job", "card-1")).toEqual({ clicked: false, reason: "approval_cancelled" });
    expect(mouse).toEqual([]);
  } finally {
    await driver.close();
  }
});

test("a replaced card or a reconnected driver never takes a stale choice or clicks a card twice", async () => {
  const { state, mouse, driver: create } = fixture();
  const first = create(home);
  try {
    await blocked(first, "job", state);
    state.card = "card-2";
    expect(await first.dispatch("observe", "job")).toMatchObject({ approval: { id: "card-2" } });
    expect(await choose(first, "job", "card-1")).toEqual({ clicked: false, reason: "approval_changed" });
    expect(mouse).toEqual([]);
    // The click lands but the card stays: the result is unknown and is never retried.
    state.staysAfterClick = true;
    expect(await choose(first, "job", "card-2")).toMatchObject({ clicked: true, reason: "approval_unconfirmed" });
    expect(await choose(first, "job", "card-2")).toEqual({ clicked: false, reason: "approval_repeated" });
  } finally {
    await first.close();
  }
  const second = create(home);
  try {
    // A new driver knows no card until it observes one; the core keeps the click journal.
    expect(await choose(second, "job", "card-2")).toEqual({ clicked: false, reason: "approval_changed" });
    expect(await second.dispatch("observe", "job")).toMatchObject({ approval: { id: "card-2" } });
    expect(await choose(second, "job", "card-2", "deny")).toMatchObject({ clicked: false, reason: "approval_repeated" });
    state.manual = true;
    expect(await choose(second, "job", "card-2")).toEqual({ clicked: false, reason: "approval_repeated" });
    expect(mouse).toEqual(["mousePressed", "mouseReleased"]);
  } finally {
    await second.close();
  }
}, 20_000);
