import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { PagePort } from "akra-tunnel-core/chat";
import { DelegatedChatDriver } from "../src/main/delegatedChatDriver";
import { afterEach, expect, test, vi } from "vitest";

import { GoalPageActivity, sampleGoalPage } from "../src/main/goalPageActivity";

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
  const draft = node("");
  vi.stubGlobal("location", { href: input.url });
  vi.stubGlobal("document", {
    querySelectorAll: (selector: string) => {
      if (selector.includes("user")) return users;
      if (selector.includes("assistant")) return [node("answer")];
      return [draft];
    },
  });
  expect(sampleGoalPage(input)).toEqual({ roomMatch: true, draft: false, length: 6 });
  draft.textContent = "private draft";
  expect(sampleGoalPage(input)).toEqual({ roomMatch: true, draft: true, length: 6 });
  expect(sampleGoalPage({ ...input, url: "different" }).roomMatch).toBe(false);
  users.push(node("manual message"));
  expect(sampleGoalPage(input).roomMatch).toBe(false);
  users.push(node("[fixture]"));
  expect(sampleGoalPage(input).roomMatch).toBe(false);
});

test("first managed turn reports activity and a new draft blocks the next send", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-managed-driver-"));
  const href = "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc";
  let url = "https://chatgpt.com/";
  let draft = false;
  let sends = 0;
  const driver = new DelegatedChatDriver({
    home, settleMs: 0, manual: () => false, closePage: () => {},
    pageStatus: async () => ({ readiness: "ready", accountMatch: "match" }),
    pageFor: () => ({
      evaluate: async (fn: unknown, args: { action: string }) => {
        if (fn === sampleGoalPage) return { roomMatch: true, draft, length: 6 };
        if (args.action === "focus") return { ready: true };
        if (args.action === "send") { sends++; url = href; return { clicked: true }; }
        if (args.action === "observe") return {
          phase: "complete", markerObserved: true, markerCount: 1, assistantProgress: true, chatUrl: href, result: "answer",
        };
        throw new Error("Unexpected operation");
      },
      insertText: () => {}, focus: () => {},
      load: async (next: string) => { url = next; },
      url: () => url,
    } as PagePort),
  });
  try {
    await driver.dispatch("submit", "goal-1", "first");
    await vi.waitFor(async () => {
      expect(await driver.dispatch("observe", "goal-1")).toMatchObject({
        phase: "complete", pageActivity: { observedAt: expect.any(Number), roomMatch: true, draft: false, progressAt: expect.any(Number) },
      });
    });
    draft = true;
    await driver.dispatch("submit", "goal-2", "second", {
      previousGoalTurn: "goal-1", expectedAccountId: "fixture", session: { mode: "continue", chatUrl: href },
    });
    await vi.waitFor(async () => {
      expect(await driver.dispatch("observe", "goal-2")).toMatchObject({
        phase: "blocked", reason: "chat_previous_turn_changed", delivery: "not_sent",
      });
    });
    expect(sends).toBe(1);
  } finally {
    await driver.close();
    await rm(home, { recursive: true, force: true });
  }
});
