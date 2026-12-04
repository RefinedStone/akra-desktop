import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, describe, expect, it } from "vitest";

// @ts-expect-error -- plain ESM script without type declarations
import { jobFiles, readJobRecord, redact, renderMarkdown, summarize, turnPlan } from "../scripts/chatgpt-g2-runner.mjs";

type Row = Record<string, unknown>;
const row = (index: number, extra: Row = {}): Row => ({
  index, conversation: 1, newChat: index === 1, status: "completed", durationMs: 1000, agentMessage: true, success: true,
  threadStatuses: ["active", "idle"], duplicateSends: 0, handoffSeen: false, job: null, ...extra,
});
const meta = (extra: Row = {}) => ({ date: "2026-12-05", approvedOn: "2026-12-05", plannedTurns: 20, perThread: 5,
  desktopRestarts: 1, duplicateEvidence: "jobRecords", unattributedJobRecords: 0, ...extra });
const rows = (count: number, at: (index: number) => Row = () => ({})) => Array.from({ length: count }, (_, i) => row(i + 1, at(i + 1)));

describe("plan 37 G2 runner", () => {
  const roots: string[] = [];
  afterEach(() => roots.splice(0).forEach((root) => rmSync(root, { recursive: true, force: true })));

  it("plans new chats and continuations and mixes models", () => {
    const plan = turnPlan(20, 5);
    expect(plan.filter((step: Row) => step.newChat).map((step: Row) => step.index)).toEqual([1, 6, 11, 16]);
    expect(plan[19]).toMatchObject({ conversation: 4, model: "chatgpt-pro" });
    expect(new Set(plan.map((step: Row) => `${step.model}/${step.effort}`)).size).toBe(5);
  });

  it("removes URLs, IDs, and mail addresses", () => {
    expect(redact("see https://chatgpt.com/c/abc for chatgpt-turn-0123456789abcdef0123456789abcdef by a@b.com"))
      .toBe("see <url> for <id> by <email>");
    expect(redact("00000000-0000-4000-8000-000000000001 retry after 2026-12-05T00:00:00+00:00"))
      .toBe("<id> retry after 2026-12-05T00:00:00+00:00");
  });

  it("reads only the counted fields of a job record", () => {
    const home = mkdtempSync(join(tmpdir(), "g2-test-"));
    roots.push(home);
    mkdirSync(join(home, "chat-jobs-v1"));
    const file = createHash("sha256").update("turn-1").digest("hex") + ".json";
    writeFileSync(join(home, "chat-jobs-v1", file), JSON.stringify({
      requestId: "turn-1", delivery: "progress_observed", phase: "complete", evidence: "dom", recovery: "none", resumes: 1,
      chatUrl: "https://chatgpt.com/c/secret", result: "answer text", marker: "[akra-chat:x]", stayClicked: true,
      approvalHistory: [{ id: "a", seenAt: 1 }, { id: "b", seenAt: 2, clicked: true }],
    }));
    const record = readJobRecord(home, "turn-1");
    expect(record).toMatchObject({ delivery: "progress_observed", phase: "complete", resumes: 1, stayClicked: true, approvalCards: 2, approvalClicks: 1 });
    expect(JSON.stringify(record)).not.toMatch(/secret|answer text|akra-chat/);
    expect(readJobRecord(home, "turn-2")).toBeNull();
    expect([...jobFiles(home)]).toEqual([file]);
    expect(jobFiles(join(home, "missing")).size).toBe(0);
  });

  it("passes with 18 successes, no duplicates, and one recovery", () => {
    const summary = summarize(rows(20, (index) => ({
      ...(index > 18 && { status: "failed", success: false, agentMessage: false }),
      ...(index === 3 && { disconnect: "duringTurn", observedAfterRestart: true, sentBeforeDisconnect: true }),
    })), meta());
    expect(summary.pass).toBe(true);
    expect(summary.criteria.success.value).toBe(18);
    const markdown = renderMarkdown(summary);
    expect(markdown.split("\n").filter((line: string) => /^\| \d+ \| /.test(line))).toHaveLength(20);
    expect(markdown).toContain("판정: **통과**");
  });

  it("fails on a duplicate, a missing recovery, an approval click, or a short run", () => {
    const base = (at: (index: number) => Row) => summarize(rows(20, (index) => ({
      ...(index === 3 && { disconnect: "duringTurn", observedAfterRestart: true, sentBeforeDisconnect: true }), ...at(index),
    })), meta());
    expect(base((index) => (index === 5 ? { duplicateSends: 1 } : {})).criteria.duplicateSends.pass).toBe(false);
    expect(summarize(rows(20), meta({ unattributedJobRecords: 1 })).criteria.duplicateSends.pass).toBe(false);
    expect(base((index) => (index === 3 ? { success: false } : {})).criteria.recoveryAfterDisconnect.pass).toBe(false);
    expect(base((index) => (index === 3 ? { observedAfterRestart: false } : {})).criteria.recoveryAfterDisconnect.pass).toBe(false);
    expect(base((index) => (index === 3 ? { sentBeforeDisconnect: undefined } : {})).criteria.recoveryAfterDisconnect.pass).toBe(false);
    expect(base((index) => (index === 4 ? { job: { approvalCards: 1, approvalClicks: 1 } } : {})).pass).toBe(false);
    expect(summarize(rows(18, (index) => (index === 3 ? { disconnect: "duringTurn" } : {})), meta()).criteria.success.pass).toBe(false);
  });
});
