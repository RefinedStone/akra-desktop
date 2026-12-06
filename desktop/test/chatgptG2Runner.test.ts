import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { WebSocketServer } from "ws";
import { afterEach, describe, expect, it } from "vitest";

// @ts-expect-error -- plain ESM script without type declarations
import { continuity, DesktopProcess, desktopEnvironment, jobFiles, readJobRecord, redact, renderMarkdown, summarize, turnPlan, runG2, parseOptions, prepareOutputDirectory } from "../scripts/chatgpt-g2-runner.mjs";

type Row = Record<string, unknown>;
const goodJob = (extra: Row = {}) => ({
  delivery: "progress_observed", phase: "complete", evidence: "dom", recovery: "none", resumes: 0,
  mode: "continue", sendAttempts: 1, markerCount: 1, observationCount: 2, observedGeneration: 1,
  approvalCards: 0, approvalClicks: 0, ...extra,
});
const row = (index: number, extra: Row = {}): Row => ({
  index, conversation: Math.ceil(index / 5), newChat: (index - 1) % 5 === 0, status: "completed",
  durationMs: 1000, agentMessage: true, success: true, threadStatuses: ["active", "idle"],
  startCount: 1, identityVerified: true, continuityVerified: true, duplicateSends: 0, handoffSeen: false,
  job: goodJob(), ...extra,
});
const meta = (extra: Row = {}) => ({ date: "2026-12-05", approvedOn: "2026-12-05", plannedTurns: 20, perThread: 5,
  desktopRestarts: 1, duplicateEvidence: "jobRecords", unattributedJobRecords: 0, ...extra });
const rows = (at: (index: number) => Row = () => ({})) =>
  Array.from({ length: 20 }, (_, i) => row(i + 1, {
    ...(i === 2 && { disconnect: "duringTurn", observedAfterRestart: true, sentBeforeDisconnect: true }),
    ...at(i + 1),
  }));

describe("plan 37 G2 runner", () => {
  const roots: string[] = [];
  const makeRoot = () => {
    const root = mkdtempSync(join(tmpdir(), "g2-test-"));
    roots.push(root);
    return root;
  };
  afterEach(() => roots.splice(0).forEach(root => rmSync(root, { recursive: true, force: true })));

  it("plans 20 turns, 4 conversations and five model choices; short runs are smoke only", () => {
    const plan = turnPlan(20, 5);
    expect(plan.filter((step: Row) => step.newChat).map((step: Row) => step.index)).toEqual([1, 6, 11, 16]);
    expect(new Set(plan.map((step: Row) => `${step.model}/${step.effort}`)).size).toBe(5);
    const args = ["--endpoint", "fixture", "--approved-on", "2026-12-05", "--out", "fixture", "--turns", "1", "--per-thread", "1"];
    expect(() => parseOptions(args, {})).toThrow(/formal G2/);
    expect(parseOptions([...args, "--smoke"], {}).smoke).toBe(true);
    expect(summarize([row(1, { disconnect: "duringTurn", observedAfterRestart: true, sentBeforeDisconnect: true })],
      meta({ plannedTurns: 1, perThread: 1, smoke: true })).pass).toBe(false);
  });

  it("never passes raw error text or secret-like strings through", () => {
    expect(redact("C:/Users/fixture-user/private.json account acct_demo Bearer opaqueToken")).toBe("unclassified_error");
    expect(redact("rate_limited: token opaqueToken")).toBe("usage_limit");
    expect(redact("rpc_timeout")).toBe("rpc_timeout");
    expect(redact("model_unconfirmed")).toBe("model_unconfirmed");
    expect(redact("model_unavailable")).toBe("model_unavailable");
    expect(redact("model_unavailable private content")).toBe("unclassified_error");
    for (const reason of ["model_unconfirmed", "model_unavailable"]) {
      for (const summary of ["the ChatGPT page did not send the message", "the ChatGPT page reported a failure", "the ChatGPT page could not be recovered"]) {
        expect(redact(`${summary} (${reason})`)).toBe(reason);
        expect(redact(`${summary} (${reason}) private content`)).not.toBe(reason);
      }
      expect(redact(`the delegated ChatGPT page is not ready (${reason}). Nothing was sent.`)).toBe(reason);
    }
    expect(redact(undefined)).toBeUndefined();
  });

  it("validates records and drops identifiers, URLs, raw job fields and content", () => {
    const home = makeRoot();
    const dir = join(home, "chat-jobs-v1");
    mkdirSync(dir);
    const file = createHash("sha256").update("turn-1").digest("hex") + ".json";
    const record = {
      ...goodJob(), requestId: "turn-1", marker: "[akra-chat:00000000-0000-4000-8000-000000000001]",
      chatUrl: "https://chatgpt.com/c/00000000-0000-4000-8000-000000000002",
      result: "answer text", reason: "Bearer opaqueToken", stayClicked: true,
      approvalHistory: [{ id: "private-a" }, { id: "private-b", clicked: true }],
    };
    writeFileSync(join(dir, file), JSON.stringify(record));
    const read = readJobRecord(home, "turn-1");
    expect(read).toMatchObject({ delivery: "progress_observed", phase: "complete", markerCount: 1,
      reason: "unclassified_error", stayClicked: true, approvalCards: 2, approvalClicks: 1 });
    expect(JSON.stringify(read)).not.toMatch(/answer text|akra-chat|https:|private-a|opaqueToken|conversationKey|markerKey/);
    expect(read.conversationKey).toBeTruthy();
    for (const reason of ["model_unconfirmed", "model_unavailable"]) {
      writeFileSync(join(dir, file), JSON.stringify({ ...record, reason }));
      expect(readJobRecord(home, "turn-1").reason).toBe(reason);
    }
    expect(readJobRecord(home, "turn-2")).toBeNull();
    expect([...jobFiles(home)]).toEqual([file]);
    writeFileSync(join(dir, file), JSON.stringify({ ...record, delivery: "secret-account-id" }));
    expect(readJobRecord(home, "turn-1")).toEqual({ invalid: "job_evidence_invalid" });
    writeFileSync(join(dir, file), JSON.stringify({ ...record, requestId: "turn-2" }));
    expect(readJobRecord(home, "turn-1")).toEqual({ invalid: "requestId mismatch" });
  });

  it("accepts 18 successes only with all evidence and leaves manual review pending", () => {
    const summary = summarize(rows(index => index > 18 ? {
      status: "failed", success: false, agentMessage: false,
      job: goodJob({ delivery: "not_sent", phase: "failed", sendAttempts: 0, markerCount: 0, observationCount: 0 }),
    } : {}), meta());
    expect(summary.pass).toBe(true);
    expect(summary.criteria.success.value).toBe(18);
    expect(summary.gateStatus).toBe("manualReviewRequired");
    expect(renderMarkdown(summary)).toContain("수동 판정 필요");
  });

  it("fails closed on missing, corrupt, duplicate or unobserved evidence", () => {
    for (const job of [null, { invalid: "requestId mismatch" }]) {
      expect(summarize(rows(index => index === 3 ? {} : { job }), meta()).pass).toBe(false);
    }
    for (const extra of [
      { startCount: 0 }, { startCount: 2 }, { identityVerified: false }, { continuityVerified: false },
      { job: goodJob({ sendAttempts: 2 }) }, { job: goodJob({ markerCount: 2 }) },
      { job: goodJob({ observationCount: 0 }) }, { job: goodJob({ approvalClicks: 1, approvalCards: 1 }) },
    ]) expect(summarize(rows(index => index === 5 ? extra : {}), meta()).pass).toBe(false);
    expect(summarize(rows(), meta({ unattributedJobRecords: 1 })).pass).toBe(false);
    expect(summarize(rows(), meta({ stopped: "desktop_stop_unconfirmed" })).pass).toBe(false);
  });

  it("requires observed restart, not elapsed time or an old host observation", () => {
    for (const extra of [{ observedAfterRestart: undefined }, { observedAfterRestart: false }, { sentBeforeDisconnect: false }]) {
      expect(summarize(rows(index => index === 3 ? extra : {}), meta()).criteria.recoveryAfterDisconnect.pass).toBe(false);
    }
  });

  it("does not label a later New or a different conversation as a continuation", () => {
    const seen = new Set(["old"]);
    expect(continuity(row(2, { job: goodJob({ mode: "new", conversationKey: "different" }) }), undefined, seen)).toBe(false);
    expect(continuity(row(2, { job: goodJob({ conversationKey: "different" }) }), "old", seen)).toBe(false);
    expect(continuity(row(2, { job: goodJob({ conversationKey: "old" }) }), "old", seen)).toBe(true);
    expect(continuity(row(6, { job: goodJob({ mode: "new", conversationKey: "old" }) }), undefined, seen)).toBe(false);
  });

  it("rejects non-temp output or non-empty output before RPC", () => {
    const home = makeRoot();
    expect(prepareOutputDirectory(join(home, "out"))).toBeTruthy();
    writeFileSync(join(home, "out", "g2-result.json"), "old");
    expect(() => prepareOutputDirectory(join(home, "out"))).toThrow(/not_empty/);
    expect(() => prepareOutputDirectory(resolve(tmpdir(), "..", "invalid-output"))).toThrow(/under_temp/);
  });

  it("bounds a silent turn/start RPC, preserves partial result and never retries", async () => {
    const root = makeRoot();
    const endpoint = process.platform === "win32" ? String.raw`\\.\pipe\akra-g2-review-${process.pid}-${Date.now()}` : join(root, "fixture.sock");
    const server = createServer();
    const wss = new WebSocketServer({ server });
    const methods: string[] = [];
    wss.on("connection", ws => ws.on("message", data => {
      const message = JSON.parse(data.toString());
      methods.push(message.method);
      if (message.method === "turn/start" || message.id === undefined) return;
      const result = message.method === "thread/start" ? { thread: { id: "fixture-thread" } } : {};
      ws.send(JSON.stringify({ jsonrpc: "2.0", id: message.id, result }));
    }));
    try {
      await new Promise<void>((done, fail) => server.listen(endpoint, done).once("error", fail));
      const summary = await runG2({
        endpoint, approvedOn: "2026-12-05", out: join(root, "out"), turns: 1, perThread: 1, smoke: true,
        recoverTurn: 0, turnTimeoutMs: 20, rpcTimeoutMs: 1000, gapMs: 0, maxConsecutiveFailures: 1,
      });
      expect(methods.filter(method => method === "turn/start")).toHaveLength(1);
      expect(summary.rows[0]).toMatchObject({ status: "deliveryUnknown", deliveryUnknown: true, error: "rpc_timeout" });
      expect(summary.stopped).toBe("delivery_unknown");
      expect(summary.pass).toBe(false);
      expect(JSON.parse(readFileSync(join(root, "out", "g2-result.json"), "utf8")).rows).toHaveLength(1);
    } finally {
      for (const socket of wss.clients) socket.terminate();
      wss.close();
      server.close();
    }
  });

  it.each(["model_unconfirmed", "model_unavailable"])("preserves %s from the actual shim turn/completed message without job records", async reason => {
    const root = makeRoot();
    const endpoint = process.platform === "win32" ? String.raw`\\.\pipe\akra-g2-model-${process.pid}-${reason}-${Date.now()}` : join(root, "fixture.sock");
    const server = createServer();
    const wss = new WebSocketServer({ server });
    const threadId = "fixture-thread";
    const turnId = "fixture-turn";
    wss.on("connection", ws => ws.on("message", data => {
      const message = JSON.parse(data.toString());
      if (message.id === undefined) return;
      const result = message.method === "thread/start" ? { thread: { id: threadId } }
        : message.method === "model/list" ? { data: turnPlan(1, 1).filter((step: Row) => step.model).map((step: Row) => ({ id: step.model })) }
        : message.method === "turn/start" ? { turn: { id: turnId } } : {};
      ws.send(JSON.stringify({ jsonrpc: "2.0", id: message.id, result }));
      if (message.method === "turn/start") {
        for (const [method, turn] of [
          ["turn/started", { id: turnId, status: "inProgress" }],
          ["turn/completed", { id: turnId, status: "failed", error: { message: `the ChatGPT page did not send the message (${reason})` } }],
        ]) ws.send(JSON.stringify({ jsonrpc: "2.0", method, params: { threadId, turn } }));
      }
    }));
    try {
      await new Promise<void>((done, fail) => server.listen(endpoint, done).once("error", fail));
      const summary = await runG2({ endpoint, approvedOn: "2026-12-05", out: join(root, "out"),
        turns: 1, perThread: 1, smoke: true, recoverTurn: 0, turnTimeoutMs: 2000, rpcTimeoutMs: 1000,
        gapMs: 0, maxConsecutiveFailures: 1 });
      expect(summary.rows[0]).toMatchObject({ status: "failed", error: reason, success: false, startCount: 1 });
      expect(readFileSync(join(root, "out", "g2-result.md"), "utf8")).toContain(reason);
      expect(JSON.stringify(summary)).not.toContain("the ChatGPT page did not send the message");
    } finally {
      for (const socket of wss.clients) socket.terminate();
      wss.close();
      server.close();
    }
  });

  it("does not claim a restart when child spawn fails", async () => {
    const proc = new DesktopProcess([join(makeRoot(), "nonexistent.exe")], process.env);
    await expect(proc.start()).rejects.toThrow("desktop_spawn_failed");
    expect(proc.alive).toBe(false);
    expect(proc.restarts).toBe(0);
    await proc.stop();
  });

  it("gives the owned Desktop an empty CODEX_HOME and no record-read token path", () => {
    const env = desktopEnvironment({ CODEX_HOME: "real-home", AKRA_CHATS_CODEX_HOME: "real-home", KEEP: "1" },
      { endpoint: "pipe", out: "out", tunnelHome: "tunnel" }, "empty");
    expect(env).toMatchObject({ CODEX_HOME: "empty", AKRA_CHATS_CODEX_HOME: "", KEEP: "1", AKRA_TUNNEL_HOME: "tunnel" });
  });
});
