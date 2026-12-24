import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { PagePort } from "akra-tunnel-core/chat";
import { DelegatedChatDriver } from "../src/main/delegatedChatDriver";
import { afterEach, expect, test, vi } from "vitest";

import { GoalPageActivity, sampleGoalPage } from "../src/main/goalPageActivity";

/** 한 단계는 보통 0.3초이다. `vi.waitFor` 의 기본 1초는 다른 시험과 함께 도는 CI 에서 모자란다. */
const WAIT = { timeout: 5_000 };

afterEach(() => { vi.unstubAllGlobals(); });

test("plan40 activity advances only when the bound answer grows", () => {
  const activity = new GoalPageActivity();
  const sample = { roomMatch: true, draft: false, length: 12 };
  activity.record("mark", sample, 10);
  activity.record("mark", sample, 20);
  activity.record("mark", { ...sample, length: 3 }, 30);
  activity.record("mark", { ...sample, roomMatch: false, length: 99 }, 40);
  expect(activity.sample).toEqual({ observedAt: 40, roomMatch: false, draft: false, progressAt: 10 });
  activity.record("mark", { ...sample, length: 14 }, 50);
  expect(activity.sample).toEqual({ observedAt: 50, roomMatch: true, draft: false, progressAt: 50 });
});

test("plan40 probes only the latest unique marker and returns no draft or answer text", () => {
  const node = (textContent: string) => ({
    textContent, getBoundingClientRect: () => ({ width: 3, height: 2 }),
    contains: () => false, compareDocumentPosition: () => 4,
  });
  const input = { url: "https://chatgpt.com/c/synthetic", marker: "[fixture]" };
  const users = [node("[fixture]\n\nexample")];
  const draft = { ...node(""), querySelector: () => null };
  const alert = node("Usage limit reached");
  vi.stubGlobal("location", { href: input.url });
  vi.stubGlobal("document", {
    querySelectorAll: (selector: string) => {
      if (selector.includes('role="alert"')) return [alert];
      if (selector.includes("user")) return users;
      if (selector.includes("assistant")) return [node("answer")];
      return [draft];
    },
  });
  expect(sampleGoalPage(input)).toEqual({ roomMatch: true, draft: false, length: 6 });
  alert.textContent = "You've reached the maximum length for this conversation. Start a new chat.";
  expect(sampleGoalPage(input).roomLimit).toBe(true);
  alert.textContent = "Connection interrupted";
  draft.textContent = "private draft";
  expect(sampleGoalPage(input)).toEqual({ roomMatch: true, draft: true, length: 6 });
  expect(sampleGoalPage({ ...input, url: "different" }).roomMatch).toBe(false);
  users.push(node("manual message"));
  expect(sampleGoalPage(input).roomMatch).toBe(false);
  users.push(node("[fixture]"));
  expect(sampleGoalPage(input).roomMatch).toBe(false);
});

test.each([
  { slowRead: "observe", next: "draft" },
  { slowRead: "sample", next: "expired before send" },
  { slowRead: "sample", next: "expired after press" },
])("managed turns discard late $slowRead and handle $next", async ({ slowRead, next }) => {
  const home = await mkdtemp(join(tmpdir(), "akra-managed-driver-"));
  const href = "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc";
  let url = "https://chatgpt.com/";
  let now = Date.now();
  let expireRead = false;
  let answerLength = 0;
  let complete = false;
  let sends = 0;
  let presses = 0;
  let releases = 0;
  const afterPress = next === "expired after press";
  const clock = vi.spyOn(Date, "now").mockImplementation(() => now);
  const driver = new DelegatedChatDriver({
    home, settleMs: 0, manual: () => false, closePage: () => {},
    pageStatus: async () => ({ readiness: "ready", accountMatch: "match" }),
    pageFor: (id) => ({
      evaluate: async (fn: unknown, args: { action: string }) => {
        if (fn === sampleGoalPage) {
          if (expireRead && slowRead === "sample") now += 30_001;
          if (id === "goal-2" && (next === "expired before send" || presses > 0)) now += 30_001;
          return { roomMatch: true, draft: id === "goal-2" && next === "draft", length: answerLength };
        }
        if (args.action === "focus") return { ready: true };
        if (args.action === "prepare" || args.action === "confirm") return { point: { x: 1, y: 1 } };
        if (args.action === "send") { sends++; url = href; return { clicked: true }; }
        if (args.action === "observe") {
          if (id === "goal-2") return { phase: "unknown" };
          if (expireRead && slowRead === "observe") now += 30_001;
          return {
            phase: complete ? "complete" : "running", markerObserved: true, markerCount: 1,
            assistantProgress: answerLength > 0, chatUrl: href, ...(complete && { result: "answer" }),
          };
        }
        throw new Error("Unexpected operation");
      },
      insertText: () => {}, focus: () => {},
      load: async (next: string) => { url = next; },
      url: () => url,
      ...(id === "goal-2" && afterPress && { cdp: {
        attach: () => {}, isAttached: () => true,
        sendCommand: async (_method: string, { type }: { type: string }) => {
          if (type === "mousePressed") presses++;
          if (type === "mouseReleased") releases++;
        },
      } }),
    } as PagePort),
  });
  try {
    await driver.dispatch("submit", "goal-1", "first");
    await vi.waitFor(async () => {
      expect(await driver.dispatch("observe", "goal-1")).toMatchObject({
        phase: "working", pageActivity: { observedAt: now, roomMatch: true, draft: false },
      });
    }, WAIT);
    answerLength = 6;
    expireRead = true;
    expect(await driver.dispatch("observe", "goal-1")).not.toHaveProperty("pageActivity");
    expireRead = false;
    expect(await driver.dispatch("observe", "goal-1")).toMatchObject({
      pageActivity: { observedAt: now, progressAt: now, roomMatch: true, draft: false },
    });
    complete = true;
    expect(await driver.dispatch("observe", "goal-1")).toMatchObject({ phase: "complete" });
    await driver.dispatch("submit", "goal-2", "second", {
      previousGoalTurn: "goal-1", expectedAccountId: "fixture", session: { mode: "continue", chatUrl: href },
    });
    await vi.waitFor(async () => {
      expect(await driver.dispatch("observe", "goal-2")).toMatchObject(afterPress ? { delivery: "uncertain" } : {
        phase: "blocked", delivery: "not_sent",
        reason: next === "draft" ? "chat_previous_draft_present" : "chat_previous_turn_unknown",
      });
    }, WAIT);
    expect(sends).toBe(1);
    expect(presses).toBe(afterPress ? 1 : 0);
    expect(releases).toBe(0);
  } finally {
    clock.mockRestore();
    await driver.close();
    await rm(home, { recursive: true, force: true });
  }
});

test.each(["", "about:blank", "hydrating", "cold draft", "draft at focus", "different", "draft", "other turn"] as const)(
  "managed goal continuation restores only a blank page and verifies its prior marker: %s",
  async (scenario) => {
    const home = await mkdtemp(join(tmpdir(), "akra-goal-restore-"));
    const href = "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc";
    let url = "https://chatgpt.com/";
    let sends = 0;
    let priorReads = 0;
    let focuses = 0;
    const loads: string[] = [];
    const options = {
      home, settleMs: 0, manual: () => false, closePage: () => {},
      pageStatus: async () => ({ readiness: "ready" as const, accountMatch: "match" as const }),
      pageFor: (id: string) => ({
        evaluate: async (fn: unknown, args: { action: string }) => {
          if (fn === sampleGoalPage) {
            if (id === "goal-2" && scenario === "hydrating" && ++priorReads === 1) {
              return { roomMatch: false, draft: null, length: 0 };
            }
            return {
              roomMatch: url === href && !(id === "goal-2" && scenario === "other turn"),
              draft: id === "goal-2" && (scenario === "draft" || scenario === "cold draft"
                || (scenario === "draft at focus" && focuses > 0)),
              length: 6,
            };
          }
          if (args.action === "focus") return { ready: true };
          if (args.action === "send") { sends++; url = href; return { clicked: true }; }
          if (args.action === "observe") return {
            phase: "complete", markerObserved: true, markerCount: 1, assistantProgress: true,
            chatUrl: href, result: "answer",
          };
          throw new Error("Unexpected operation");
        },
        insertText: () => {},
        focus: () => {
          if (id !== "goal-2") return;
          focuses++;
          if (scenario === "hydrating" && priorReads < 2) throw new Error("renderer not ready");
        },
        load: async (next: string) => { loads.push(next); url = next; },
        url: () => url,
      } as PagePort),
    };
    let driver = new DelegatedChatDriver(options);
    try {
      await driver.dispatch("submit", "goal-1", "plan");
      await vi.waitFor(async () => {
        expect(await driver.dispatch("observe", "goal-1")).toMatchObject({ phase: "complete" });
      }, WAIT);
      await driver.close();
      url = scenario === "different" ? "https://chatgpt.com/c/87654321-1234-1234-1234-123456789abc"
        : scenario === "draft" || scenario === "other turn" ? href
          : scenario === "about:blank" ? scenario : "";
      loads.length = 0;
      driver = new DelegatedChatDriver(options);
      await driver.dispatch("submit", "goal-2", "approved task", {
        previousGoalTurn: "goal-1", expectedAccountId: "fixture", session: { mode: "continue", chatUrl: href },
      });
      const sendsAfterRestore = scenario === "" || scenario === "about:blank" || scenario === "hydrating";
      const hasDraft = scenario === "draft" || scenario === "cold draft" || scenario === "draft at focus";
      await vi.waitFor(async () => {
        expect(await driver.dispatch("observe", "goal-2")).toMatchObject(sendsAfterRestore
          ? { phase: "complete" }
          : { delivery: "not_sent", phase: "blocked", reason: hasDraft ? "chat_previous_draft_present" : "chat_previous_turn_changed" });
      }, WAIT);
      expect(loads).toEqual(sendsAfterRestore || scenario === "cold draft" || scenario === "draft at focus" ? [href] : []);
      expect(sends).toBe(sendsAfterRestore ? 2 : 1);
      if (scenario === "cold draft") expect(focuses).toBe(0);
    } finally {
      await driver.close();
      await rm(home, { recursive: true, force: true });
    }
  },
);
