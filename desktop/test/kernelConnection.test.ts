// No model turns. Requests and store changes are the synchronization signals.
import { describe, expect, it } from "vitest";

import { EMPTY_KERNEL_VIEW, KernelConnection, type KernelView, type IssueConfirmationBridge } from "../src/renderer/kernel/kernelConnection";
import { JsonRpcClient } from "../src/renderer/rpc/jsonRpcClient";
import { taskEvidenceFixture } from "./fixtures/taskEvidence";
import { taskVerificationFixture } from "./fixtures/taskVerification";
import type { ConfirmTaskCriterionWaiverRequest, IssueConfirmationResponse } from "../src/shared/issueConfirmation";

interface Sent {
  id: number;
  method: string;
  params: { query?: { type: string }; command?: unknown; idempotency_key?: string };
}

const PLANNING = {
  type: "planning",
  status: "ready_with_task",
  queue_summary: "1 task",
  next_task: { rank: 1, task_id: "task-1", direction_title: "K3", title: "Ship K3-6", status: "in_progress", priority: 10 },
  active_tasks: [{ rank: 1, task_id: "task-1", direction_title: "K3", title: "Ship K3-6", status: "in_progress", priority: 10 }],
  proposed_tasks: [],
  skipped_tasks: [],
};

function defaultAnswer(type: string): unknown {
  switch (type) {
    case "thread_activity": return { type, threads: [] };
    case "auto_follow": return { type, max_turns: 3, paused: false };
    case "planning": return PLANNING;
    default: return { type: "parallel", enabled: false };
  }
}

function harness(confirmations: IssueConfirmationBridge = {}) {
  const sent: Sent[] = [];
  const listeners = new Set<() => void>();
  const changed = () => { for (const listener of listeners) listener(); };
  const client = new JsonRpcClient((text) => {
    const request: Sent = JSON.parse(text);
    sent.push(request);
    changed();
  });
  let view: KernelView = EMPTY_KERNEL_VIEW;
  const views: KernelView[] = [];
  const connection = new KernelConnection(client, {
    getKernel: () => view,
    setKernel: (next) => { view = next; views.push(next); changed(); },
  }, undefined, confirmations);
  const when = (condition: () => boolean) => {
    if (condition()) return Promise.resolve();
    return new Promise<void>((resolve, reject) => {
      const check = () => {
        if (!condition()) return;
        clearTimeout(timeout);
        listeners.delete(check);
        resolve();
      };
      const timeout = setTimeout(() => {
        listeners.delete(check);
        reject(new Error("Expected request or store change did not arrive"));
      }, 2_000);
      listeners.add(check);
    });
  };
  const reply = (request: Sent | undefined, result: unknown) => {
    if (!request) throw new Error("Request is missing");
    client.handleText(JSON.stringify({ jsonrpc: "2.0", id: request.id, result }));
  };
  const fail = (request: Sent | undefined, code: number, message: string) => {
    if (!request) throw new Error("Request is missing");
    client.handleText(JSON.stringify({ jsonrpc: "2.0", id: request.id, error: { code, message } }));
  };
  const requests = (method: string) => sent.filter((message) => message.method === method);
  const query = (type: string) => requests("akra/kernel/query").findLast((message) => message.params.query?.type === type);
  const attachAndAnswer = async (planning: unknown = PLANNING) => {
    const before = requests("akra/kernel/query").length;
    const commands = requests("akra/kernel/command").length;
    const queried = when(() => requests("akra/kernel/query").length === before + 4);
    reply(requests("akra/kernel/attach").at(-1), { client_id: "1", protocol_version: 1, kernel: "codex-exec-loop-abc" });
    await queried;
    const refreshed = when(() => requests("akra/kernel/command").length === commands + 1);
    for (const request of requests("akra/kernel/query").slice(before)) reply(request,
      request.params.query?.type === "planning" ? planning : defaultAnswer(request.params.query?.type ?? ""));
    await refreshed;
    reply(requests("akra/kernel/command").at(-1), { processed: true });
  };
  return { connection, reply, fail, requests, query, attachAndAnswer, when, views, view: () => view };
}

describe("kernel connection", () => {
  it("replaces malformed evidence with unavailable instead of retaining an earlier Pass", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    await h.attachAndAnswer();
    await attached;
    h.connection.handleEvent({ event: { ...PLANNING, revision: 7, task_evidence: taskEvidenceFixture() } });
    expect(h.view().planning?.task_evidence?.tasks[0]?.criteria[0]?.state).toBe("pass");
    const malformed = taskEvidenceFixture();
    malformed.evidence_revision = Number.MAX_SAFE_INTEGER + 1;
    h.connection.handleEvent({ event: { ...PLANNING, revision: 7, task_evidence: malformed } });
    expect(h.view().planning?.task_evidence).toEqual({ unavailable: "invalid", tasks: [], truncated: false });
    expect(h.view().planning?.queue_summary).toBe("1 task");
  });

  it("attaches and reads the view without keying the read command", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo/worktree");
    expect(h.requests("akra/kernel/attach")[0]?.params).toEqual({ workspace: "/repo/worktree", client_name: "akra-desktop" });
    expect(h.view().phase).toBe("attaching");
    await h.attachAndAnswer();
    await attached;
    expect(h.view()).toMatchObject({
      phase: "attached", kernel: "codex-exec-loop-abc", autoFollow: { max_turns: 3, paused: false },
      parallel: { enabled: false }, planning: { status: "ready_with_task", queue_summary: "1 task" },
    });
    expect(h.view().planning).not.toHaveProperty("type");
    expect(h.requests("akra/kernel/command").map((request) => request.params)).toEqual([{ command: { type: "refresh_planning" } }]);
  });

  it("keeps an event that arrived while the same query was in flight", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    const queried = h.when(() => h.requests("akra/kernel/query").length === 4);
    h.reply(h.requests("akra/kernel/attach")[0], { client_id: "1", protocol_version: 1, kernel: "repo" });
    await queried;
    const running = { thread_id: "thread-1", running: true, auto_follow_active: false };
    h.connection.handleEvent({ event: { type: "thread_activity", threads: [running] } });
    const refreshed = h.when(() => h.requests("akra/kernel/command").length === 1);
    for (const type of ["thread_activity", "auto_follow", "planning", "parallel"]) h.reply(h.query(type), defaultAnswer(type));
    await refreshed;
    h.reply(h.requests("akra/kernel/command")[0], { processed: true });
    await attached;
    expect(h.view().threads).toEqual([running]);
  });

  it("reads the whole view again after a resync", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    void h.connection.show("/repo");
    await h.attachAndAnswer();
    const before = h.requests("akra/kernel/query").length;
    h.connection.handleEvent({ event: { type: "resync" } });
    expect(h.requests("akra/kernel/query").length - before).toBe(4);
  });

  it("shows the cause that the server gives for a refused attach", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    h.fail(h.requests("akra/kernel/attach")[0], -32012, "`/repo` is an Akra parallel slot worktree");
    await attached;
    expect(h.view().phase).toBe("failed");
    expect(h.view().message).toBe("`/repo` is an Akra parallel slot worktree");
  });

  it("attaches again when a panel opens or refreshes after a failed attach, and then reads the attention list", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    const refuse = async (action: Promise<void>, count: number) => {
      expect(h.requests("akra/kernel/attach")).toHaveLength(count);
      h.fail(h.requests("akra/kernel/attach").at(-1), -32012, "the repository kernel runs in another process (pid 42)");
      await action;
      expect(h.view().phase).toBe("failed");
    };
    await refuse(h.connection.show("/repo", ["issue_attention"]), 1);
    // 위임 패널을 연다. 관심 영역의 비교에는 위임이 없지만 실패한 붙기는 다시 한다.
    await refuse(h.connection.show("/repo", ["delegation", "issue_attention"]), 2);
    const refreshed = h.connection.refresh();
    expect(h.requests("akra/kernel/attach")).toHaveLength(3);
    h.reply(h.requests("akra/kernel/attach").at(-1), { client_id: "1", protocol_version: 1, kernel: "codex-exec-loop-abc" });
    await refreshed;
    expect(h.view()).toMatchObject({ phase: "attached", kernel: "codex-exec-loop-abc", message: null });
    await h.when(() => h.query("attention") !== undefined);
    h.reply(h.query("attention"), { type: "attention", items: [] });
    await h.when(() => h.view().attentionItems !== null);
    // 붙은 뒤에는 개요를 보이지 않는 패널의 새로 고침이 커널 명령을 보내지 않는다.
    await h.connection.refresh();
    expect(h.requests("akra/kernel/attach")).toHaveLength(3);
    expect(h.requests("akra/kernel/command")).toHaveLength(0);
  });

  it("detaches when the panel closes and ignores later events", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    void h.connection.show("/repo");
    await h.attachAndAnswer();
    const closed = h.connection.show(null);
    h.connection.handleEvent({ event: { type: "auto_follow", max_turns: 9, paused: true } });
    expect(h.requests("akra/kernel/detach")).toHaveLength(1);
    h.reply(h.requests("akra/kernel/detach")[0], {});
    await closed;
    expect(h.view()).toEqual(EMPTY_KERNEL_VIEW);
  });

  it("reattaches and sends a keyless refresh after reconnection", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    void h.connection.show("/repo");
    await h.attachAndAnswer();
    h.connection.connectionChanged(false);
    expect(h.view()).toMatchObject({ phase: "idle", workspace: "/repo" });
    h.connection.connectionChanged(true);
    expect(h.requests("akra/kernel/attach")).toHaveLength(2);
    await h.attachAndAnswer();
    expect(h.view().phase).toBe("attached");
    expect(h.requests("akra/kernel/command").at(-1)?.params).toEqual({ command: { type: "refresh_planning" } });
  });

  it.each([
    ["codex-exec-loop-abc", { planning: { queue_summary: "1 task" } }],
    ["other-repo", { autoFollow: null, planning: null }],
  ])("retains prior state only for the same repository: %s", async (kernel, expected) => {
    const h = harness();
    h.connection.connectionChanged(true);
    void h.connection.show("/repo");
    await h.attachAndAnswer();
    void h.connection.show("/other");
    expect(h.view()).toMatchObject({
      phase: "attaching", workspace: "/other", kernel: "codex-exec-loop-abc", autoFollow: { max_turns: 3 },
    });
    const attached = h.when(() => h.view().phase === "attached");
    h.reply(h.requests("akra/kernel/attach").at(-1), { client_id: "2", protocol_version: 1, kernel });
    await attached;
    expect(h.view()).toMatchObject({ phase: "attached", kernel, ...expected });
  });

  it("stays attached when reading the view fails after attach", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    const queried = h.when(() => h.requests("akra/kernel/query").length === 4);
    h.reply(h.requests("akra/kernel/attach")[0], { client_id: "1", protocol_version: 1, kernel: "repo" });
    await queried;
    h.fail(h.query("planning"), -32013, "the kernel did not answer in time");
    for (const type of ["thread_activity", "auto_follow", "parallel"]) h.reply(h.query(type), defaultAnswer(type));
    await attached;
    expect(h.view().phase).toBe("attached");
    expect(h.view().message).toContain("did not answer in time");
  });

  it("reports a failed resync read", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    void h.connection.show("/repo");
    await h.attachAndAnswer();
    const before = h.requests("akra/kernel/query").length;
    const failed = h.when(() => h.view().message !== null);
    h.connection.handleEvent({ event: { type: "resync" } });
    for (const request of h.requests("akra/kernel/query").slice(before)) h.fail(request, -32012, "the kernel stopped");
    await failed;
    expect(h.view()).toMatchObject({ phase: "attached", message: expect.stringContaining("the kernel stopped") });
  });

  it("ignores a late attach answer for a folder the panel left", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    const first = h.connection.show("/first");
    void h.connection.show("/second");
    h.reply(h.requests("akra/kernel/attach")[0], { client_id: "1", protocol_version: 1, kernel: "first" });
    await first;
    expect(h.view()).toMatchObject({ phase: "attaching", workspace: "/second" });
    const attached = h.when(() => h.view().phase === "attached");
    h.reply(h.requests("akra/kernel/attach")[1], { client_id: "2", protocol_version: 1, kernel: "second" });
    await attached;
    expect(h.view()).toMatchObject({ phase: "attached", kernel: "second" });
  });
});


function planningWithEvidence(state: "pass" | "fail" = "pass", evidenceRevision = 4) {
  const evidence = taskEvidenceFixture();
  evidence.evidence_revision = evidenceRevision;
  const criterion = evidence.tasks[0]?.criteria[0];
  if (!criterion) throw new Error("Task evidence fixture must include a criterion");
  criterion.state = state;
  criterion.evidence.event_id = `criterion-evidence:fixture-${evidenceRevision}`;
  criterion.evidence.evidence_revision = evidenceRevision;
  criterion.evidence.evidence.status = state;
  return { ...PLANNING, revision: evidence.planning_revision, task_evidence: evidence };
}

function criterionRecorded(kind: "criterion_evidence_recorded" | "criterion_waived" | "task_verification_finished") {
  if (kind === "task_verification_finished") return { event: { type: "recorded", event: { kind, ...taskVerificationFixture().tasks[0]!.criteria[0]!.host_verification.receipt } } };
  const receipt = planningWithEvidence("fail", 5).task_evidence.tasks[0]?.criteria[0]?.evidence;
  if (!receipt) throw new Error("Task evidence fixture must include an evidence receipt");
  const record = kind === "criterion_evidence_recorded"
    ? { kind, ...receipt }
    : {
      kind, event_id: "criterion-waiver:fixture-5", evidence_revision: 5,
      waiver: {
        scope: receipt.evidence.scope, criterion_id: receipt.evidence.criterion_id,
        reason_digest: "a".repeat(64), by: "human", recorded_at: "2026-11-23T00:00:02Z",
      },
    };
  return { event: { type: "recorded", event: record } };
}

async function evidenceHarness() {
  const h = harness();
  h.connection.connectionChanged(true);
  const attached = h.connection.show("/repo");
  await h.attachAndAnswer(planningWithEvidence());
  await attached;
  return h;
}

describe("planning evidence freshness", () => {
  it("is stale before attach and current only after the planning query is accepted", async () => {
    const h = harness();
    expect(h.view().planningEvidenceFreshness).toBe("stale");
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    expect(h.view().planningEvidenceFreshness).toBe("stale");
    h.reply(h.requests("akra/kernel/attach")[0], { client_id: "1", protocol_version: 1, kernel: "repo" });
    await h.when(() => h.requests("akra/kernel/query").length === 4);
    expect(h.view().planningEvidenceFreshness).toBe("refreshing");
    for (const type of ["thread_activity", "auto_follow", "parallel"]) h.reply(h.query(type), defaultAnswer(type));
    await new Promise<void>((resolve) => queueMicrotask(resolve));
    expect(h.view().planningEvidenceFreshness).toBe("refreshing");
    h.reply(h.query("planning"), planningWithEvidence());
    await h.when(() => h.view().planningEvidenceFreshness === "current");
    expect(h.view().planning?.task_evidence?.evidence_revision).toBe(4);
    await h.when(() => h.requests("akra/kernel/command").length === 1);
    h.reply(h.requests("akra/kernel/command")[0], { processed: true });
    await attached;
  });


  it.each(["omitted", "null"] as const)(
    "restores criterion cards from a passive query after a native planning notification with %s evidence",
    async (shape) => {
      const h = await evidenceHarness();
      const snapshot = h.view().planning;
      const commands = h.requests("akra/kernel/command").length;
      h.connection.handleEvent({ event: { type: "resync" } });
      const before = h.requests("akra/kernel/query").length;
      h.reply(h.query("planning"), { ...planningWithEvidence(), queue_summary: "outdated Pass" });
      const changes = h.views.length;
      const notification = { ...PLANNING, revision: 8, queue_summary: "updated queue" };
      h.connection.handleEvent({ event: shape === "null" ? { ...notification, task_evidence: null } : notification });
      expect(h.view().planningEvidenceFreshness).toBe("refreshing");
      expect(h.view().planning).toBe(snapshot);
      await h.when(() => h.requests("akra/kernel/query").length === before + 4);
      expect(h.view().planning).toBe(snapshot);
      expect(h.views.slice(changes).every((view) => view.planningEvidenceFreshness !== "current")).toBe(true);
      const latest = planningWithEvidence("fail", 5);
      latest.revision = 8;
      latest.queue_summary = "updated queue";
      latest.task_evidence.planning_revision = 8;
      for (const request of h.requests("akra/kernel/query").slice(before)) h.reply(request,
        request.params.query?.type === "planning" ? latest : defaultAnswer(request.params.query?.type ?? ""));
      await h.when(() => h.view().planningEvidenceFreshness === "current");
      expect(h.view().planning).toMatchObject({
        revision: 8, queue_summary: "updated queue",
        task_evidence: { planning_revision: 8, evidence_revision: 5, tasks: [{ criteria: [{ state: "fail" }] }] },
      });
      await new Promise<void>((resolve) => queueMicrotask(resolve));
      expect(h.requests("akra/kernel/command")).toHaveLength(commands);
      expect(h.requests("akra/kernel/query")).toHaveLength(before + 4);
    },
  );

  it("accepts an old Gateway query without evidence as unsupported without another read", async () => {
    const h = await evidenceHarness();
    const before = h.requests("akra/kernel/query").length;
    h.connection.handleEvent({ event: { type: "resync" } });
    for (const request of h.requests("akra/kernel/query").slice(before)) h.reply(request,
      defaultAnswer(request.params.query?.type ?? ""));
    await h.when(() => h.view().planningEvidenceFreshness === "current");
    expect(h.view().planning).not.toHaveProperty("task_evidence");
    expect(h.view().planning?.queue_summary).toBe("1 task");
    await new Promise<void>((resolve) => queueMicrotask(resolve));
    expect(h.requests("akra/kernel/query")).toHaveLength(before + 4);
  });

  it("reads evidence after refresh_planning's native notification without sending another command", async () => {
    const h = await evidenceHarness();
    const before = h.requests("akra/kernel/query").length;
    const commands = h.requests("akra/kernel/command").length;
    const refreshed = h.connection.refresh();
    for (const request of h.requests("akra/kernel/query").slice(before)) h.reply(request,
      request.params.query?.type === "planning" ? planningWithEvidence() : defaultAnswer(request.params.query?.type ?? ""));
    await h.when(() => h.requests("akra/kernel/command").length === commands + 1);
    h.connection.handleEvent({ event: { ...PLANNING, revision: 7 } });
    expect(h.view().planningEvidenceFreshness).toBe("refreshing");
    expect(h.view().planning?.task_evidence?.tasks[0]?.criteria[0]?.state).toBe("pass");
    h.reply(h.requests("akra/kernel/command").at(-1), { processed: true });
    await refreshed;
    await h.when(() => h.requests("akra/kernel/query").length === before + 8);
    for (const request of h.requests("akra/kernel/query").slice(before + 4)) h.reply(request,
      request.params.query?.type === "planning" ? planningWithEvidence("fail", 5) : defaultAnswer(request.params.query?.type ?? ""));
    await h.when(() => h.view().planningEvidenceFreshness === "current");
    await new Promise<void>((resolve) => queueMicrotask(resolve));
    expect(h.view().planning?.task_evidence?.evidence_revision).toBe(5);
    expect(h.requests("akra/kernel/command")).toHaveLength(commands + 1);
    expect(h.requests("akra/kernel/command").at(-1)?.params).toEqual({ command: { type: "refresh_planning" } });
  });

  it.each([
    ["rejected", "success"], ["rejected", "failure"], ["accepted", "success"], ["accepted", "failure"],
  ] as const)(
    "settles a pending evidence query after a parallel command is %s: %s",
    async (commandOutcome, planningOutcome) => {
      const h = await evidenceHarness();
      const before = h.requests("akra/kernel/query").length;
      h.connection.handleEvent(criterionRecorded("criterion_evidence_recorded"));
      await h.when(() => h.requests("akra/kernel/query").length === before + 4);
      const planningRead = h.query("planning");
      const started = h.connection.setParallelEnabled(true);
      const command = h.requests("akra/kernel/command").at(-1);
      if (commandOutcome === "rejected") h.fail(command, -32012, "parallel command rejected");
      else {
        h.reply(command, { processed: true });
        await h.when(() => h.requests("akra/kernel/query").length === before + 5);
        h.reply(h.query("parallel"), { type: "parallel", enabled: true });
      }
      await started;
      expect(h.view().planningEvidenceFreshness).toBe("refreshing");
      if (planningOutcome === "success") {
        h.reply(planningRead, planningWithEvidence("fail", 5));
        await h.when(() => h.view().planningEvidenceFreshness === "current");
        expect(h.view().planning?.task_evidence?.evidence_revision).toBe(5);
      } else {
        h.fail(planningRead, -32012, "evidence query unavailable");
        await h.when(() => h.view().planningEvidenceFreshness === "stale");
        expect(h.view().planning?.task_evidence?.evidence_revision).toBe(4);
        expect(h.view().message).toContain("evidence query unavailable");
      }
      expect(h.requests("akra/kernel/command")).toHaveLength(2);
    },
  );

  it("marks the retained snapshot stale when its latest planning query fails", async () => {
    const h = await evidenceHarness();
    const snapshot = h.view().planning;
    h.connection.handleEvent({ event: { type: "resync" } });
    expect(h.view().planningEvidenceFreshness).toBe("refreshing");
    expect(h.view().planning).toBe(snapshot);
    h.fail(h.query("planning"), -32012, "evidence snapshot unavailable");
    await h.when(() => h.view().planningEvidenceFreshness === "stale");
    expect(h.view().planning).toBe(snapshot);
    expect(h.view().message).toContain("evidence snapshot unavailable");
    h.connection.handleEvent({ event: planningWithEvidence("fail", 5) });
    expect(h.view().planningEvidenceFreshness).toBe("current");
    expect(h.view().planning?.task_evidence?.evidence_revision).toBe(5);
  });

  it.each(["thread_activity", "auto_follow", "parallel"])(
    "keeps accepted planning current when the %s query fails",
    async (failedType) => {
      const h = await evidenceHarness();
      h.connection.handleEvent({ event: { type: "resync" } });
      h.reply(h.query("planning"), planningWithEvidence("fail", 5));
      await h.when(() => h.view().planning?.task_evidence?.evidence_revision === 5);
      h.fail(h.query(failedType), -32012, `${failedType} unavailable`);
      await h.when(() => h.view().message?.includes(`${failedType} unavailable`) === true);
      expect(h.view().planningEvidenceFreshness).toBe("current");
      expect(h.view().planning?.task_evidence?.tasks[0]?.criteria[0]?.state).toBe("fail");
    },
  );

  it("still marks a planning failure stale after another query already failed", async () => {
    const h = await evidenceHarness();
    h.connection.handleEvent({ event: { type: "resync" } });
    h.fail(h.query("thread_activity"), -32012, "threads unavailable first");
    await h.when(() => h.view().message?.includes("threads unavailable first") === true);
    expect(h.view().planningEvidenceFreshness).toBe("refreshing");
    h.fail(h.query("planning"), -32012, "planning unavailable later");
    await h.when(() => h.view().planningEvidenceFreshness === "stale");
    expect(h.view().message).toContain("planning unavailable later");
  });

  it.each(["criterion_evidence_recorded", "criterion_waived", "task_verification_finished"] as const)(
    "invalidates an already-resolved planning query synchronously on %s and coalesces reads",
    async (kind) => {
      const h = await evidenceHarness();
      const original = h.view().planning;
      const commands = h.requests("akra/kernel/command").length;
      h.connection.handleEvent({ event: { type: "resync" } });
      const before = h.requests("akra/kernel/query").length;
      // Resolve first: its continuation is queued before the receipt's refresh microtask.
      h.reply(h.query("planning"), { ...planningWithEvidence(), queue_summary: "outdated Pass" });
      const changes = h.views.length;
      h.connection.handleEvent(criterionRecorded(kind));
      h.connection.handleEvent(criterionRecorded("criterion_evidence_recorded"));
      h.connection.handleEvent(criterionRecorded("criterion_waived"));
      expect(h.view().planningEvidenceFreshness).toBe("refreshing");
      expect(h.view().planning).toBe(original);
      expect(h.requests("akra/kernel/query")).toHaveLength(before);
      await h.when(() => h.requests("akra/kernel/query").length === before + 4);
      expect(h.view().planning).toBe(original);
      expect(h.views.slice(changes).every((view) => view.planningEvidenceFreshness !== "current")).toBe(true);
      const read = h.requests("akra/kernel/query").slice(before);
      for (const request of read) h.reply(request, request.params.query?.type === "planning"
        ? planningWithEvidence("fail", 5) : defaultAnswer(request.params.query?.type ?? ""));
      await h.when(() => h.view().planningEvidenceFreshness === "current");
      await new Promise<void>((resolve) => queueMicrotask(resolve));
      expect(h.view().planning?.task_evidence?.tasks[0]?.criteria[0]?.state).toBe("fail");
      expect(h.requests("akra/kernel/query")).toHaveLength(before + 4);
      expect(h.requests("akra/kernel/command")).toHaveLength(commands);
      expect(h.requests("turn/start")).toHaveLength(0);
      expect(h.requests("turn/steer")).toHaveLength(0);
    },
  );

  it("ignores a planning failure queued before a recorded receipt and its refresh microtask", async () => {
    const h = await evidenceHarness();
    h.connection.handleEvent({ event: { type: "resync" } });
    const before = h.requests("akra/kernel/query").length;
    h.fail(h.query("planning"), -32012, "outdated planning failure");
    h.connection.handleEvent(criterionRecorded("criterion_evidence_recorded"));
    const changes = h.views.length;
    await h.when(() => h.requests("akra/kernel/query").length === before + 4);
    expect(h.views.slice(changes).every((view) => view.planningEvidenceFreshness !== "stale")).toBe(true);
    expect(h.view().message).toBeNull();
    expect(h.view().planningEvidenceFreshness).toBe("refreshing");
  });

  it.each([
    ["event", "success"], ["event", "failure"], ["query", "success"], ["query", "failure"],
  ] as const)("keeps a newer planning %s when an older query returns %s", async (source, outcome) => {
    const h = await evidenceHarness();
    h.connection.handleEvent({ event: { type: "resync" } });
    const oldRead = h.query("planning");
    if (source === "event") {
      h.connection.handleEvent({ event: planningWithEvidence("fail", 5) });
    } else {
      h.connection.handleEvent({ event: { type: "resync" } });
      h.reply(h.query("planning"), planningWithEvidence("fail", 5));
      await h.when(() => h.view().planning?.task_evidence?.evidence_revision === 5);
    }
    const current = h.view().planning;
    if (outcome === "success") h.reply(oldRead, planningWithEvidence());
    else h.fail(oldRead, -32012, "outdated planning failure");
    await new Promise<void>((resolve) => queueMicrotask(resolve));
    expect(h.view().planning).toBe(current);
    expect(h.view().planningEvidenceFreshness).toBe("current");
    expect(h.view().message).toBeNull();
  });

  it.each(["success", "failure"] as const)(
    "rejects an old planning %s after overview interest closes and reopens",
    async (outcome) => {
      const h = await evidenceHarness();
      h.connection.handleEvent({ event: { type: "resync" } });
      const oldRead = h.query("planning");
      await h.connection.show("/repo", ["delegation"]);
      expect(h.view().planningEvidenceFreshness).toBe("stale");
      const before = h.requests("akra/kernel/query").length;
      h.connection.handleEvent(criterionRecorded("criterion_evidence_recorded"));
      h.connection.handleEvent({ event: planningWithEvidence("fail", 5) });
      await new Promise<void>((resolve) => queueMicrotask(resolve));
      expect(h.requests("akra/kernel/query")).toHaveLength(before);
      expect(h.view().planningEvidenceFreshness).toBe("stale");
      expect(h.view().planning?.task_evidence?.evidence_revision).toBe(4);
      const reopened = h.connection.show("/repo", ["overview"]);
      expect(h.view().planningEvidenceFreshness).toBe("refreshing");
      if (outcome === "success") h.reply(oldRead, planningWithEvidence());
      else h.fail(oldRead, -32012, "closed overview failure");
      await new Promise<void>((resolve) => queueMicrotask(resolve));
      expect(h.view().planningEvidenceFreshness).toBe("refreshing");
      expect(h.view().message).toBeNull();
      const commands = h.requests("akra/kernel/command").length;
      for (const request of h.requests("akra/kernel/query").slice(before)) h.reply(request,
        request.params.query?.type === "planning" ? planningWithEvidence("fail", 5) : defaultAnswer(request.params.query?.type ?? ""));
      await h.when(() => h.requests("akra/kernel/command").length === commands + 1);
      h.reply(h.requests("akra/kernel/command").at(-1), { processed: true });
      await reopened;
      expect(h.view().planningEvidenceFreshness).toBe("current");
      expect(h.view().planning?.task_evidence?.evidence_revision).toBe(5);
    },
  );

  it.each([
    ["repository", "success"], ["repository", "failure"], ["reconnect", "success"], ["reconnect", "failure"],
  ] as const)("rejects a late planning response after %s: %s", async (transition, outcome) => {
    const h = await evidenceHarness();
    h.connection.handleEvent({ event: { type: "resync" } });
    const oldRead = h.query("planning");
    if (transition === "repository") {
      void h.connection.show("/other");
    } else {
      h.connection.connectionChanged(false);
      expect(h.view().planningEvidenceFreshness).toBe("stale");
      h.connection.connectionChanged(true);
    }
    expect(h.view().planningEvidenceFreshness).toBe("stale");
    expect(h.view().phase).toBe("attaching");
    const before = h.requests("akra/kernel/query").length;
    const commands = h.requests("akra/kernel/command").length;
    h.reply(h.requests("akra/kernel/attach").at(-1), {
      client_id: "2", protocol_version: 1, kernel: transition === "repository" ? "other-kernel" : "codex-exec-loop-abc",
    });
    await h.when(() => h.requests("akra/kernel/query").length === before + 4);
    expect(h.view().planningEvidenceFreshness).toBe("refreshing");
    for (const request of h.requests("akra/kernel/query").slice(before)) h.reply(request,
      request.params.query?.type === "planning" ? planningWithEvidence("fail", 5) : defaultAnswer(request.params.query?.type ?? ""));
    await h.when(() => h.requests("akra/kernel/command").length === commands + 1);
    h.reply(h.requests("akra/kernel/command").at(-1), { processed: true });
    const current = h.view().planning;
    if (outcome === "success") h.reply(oldRead, planningWithEvidence());
    else h.fail(oldRead, -32012, "previous connection failure");
    await new Promise<void>((resolve) => queueMicrotask(resolve));
    expect(h.view().planning).toBe(current);
    expect(h.view().planningEvidenceFreshness).toBe("current");
    expect(h.view().message).toBeNull();
    expect(h.view().workspace).toBe(transition === "repository" ? "/other" : "/repo");
  });

  it.each(["interest", "panel", "repository", "disconnect"] as const)(
    "cancels a queued receipt read when the %s changes",
    async (transition) => {
      const h = await evidenceHarness();
      const before = h.requests("akra/kernel/query").length;
      const commands = h.requests("akra/kernel/command").length;
      h.connection.handleEvent(criterionRecorded("criterion_waived"));
      expect(h.view().planningEvidenceFreshness).toBe("refreshing");
      if (transition === "interest") await h.connection.show("/repo", ["delegation"]);
      else if (transition === "panel") {
        const closed = h.connection.show(null);
        h.reply(h.requests("akra/kernel/detach").at(-1), { detached: true });
        await closed;
      } else if (transition === "repository") void h.connection.show("/other");
      else h.connection.connectionChanged(false);
      h.connection.handleEvent(criterionRecorded("criterion_evidence_recorded"));
      await new Promise<void>((resolve) => queueMicrotask(resolve));
      expect(h.requests("akra/kernel/query")).toHaveLength(before);
      expect(h.requests("akra/kernel/command")).toHaveLength(commands);
      expect(h.view().planningEvidenceFreshness).toBe("stale");
      if (transition === "panel") expect(h.view()).toEqual(EMPTY_KERNEL_VIEW);
    },
  );
});

describe("explicit parallel execution control", () => {
  it("only sends an explicit action, waits for state, and keeps newer events over a stale read", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    await h.attachAndAnswer();
    await attached;
    expect(h.requests("akra/kernel/command")).toHaveLength(1);

    const before = h.requests("akra/kernel/query").length;
    const started = h.connection.setParallelEnabled(true);
    const command = h.requests("akra/kernel/command").at(-1);
    expect(command?.params).toMatchObject({ command: { type: "enable_parallel" }, idempotency_key: expect.any(String) });
    expect(h.view().parallel?.enabled).toBe(false);
    expect(h.view().parallelControl.pending).toBe("enable");
    await h.connection.setParallelEnabled(false);
    expect(h.requests("akra/kernel/command")).toHaveLength(2);

    h.reply(command, { processed: true, operation: { op_id: 41, state: "accepted", next: { query: "history", after: 41 } } });
    await h.when(() => h.requests("akra/kernel/query").length === before + 1);
    expect(h.view().parallel?.enabled).toBe(false);
    expect(h.view().parallelControl.notice).toContain("접수");
    h.connection.handleEvent({ event: { type: "parallel", enabled: true, status: "ready" } });
    h.reply(h.query("parallel"), { type: "parallel", enabled: false, status: "old" });
    await started;
    expect(h.view().parallel).toMatchObject({ enabled: true, status: "ready" });
    expect(h.view().parallelControl).toMatchObject({ pending: null, error: null, uncertain: false });
  });

  it("shows a readiness failure after acceptance without claiming that execution started", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    await h.attachAndAnswer();
    await attached;
    const before = h.requests("akra/kernel/query").length;
    const started = h.connection.setParallelEnabled(true);
    h.reply(h.requests("akra/kernel/command").at(-1), { processed: true });
    await h.when(() => h.requests("akra/kernel/query").length === before + 1);
    h.reply(h.query("parallel"), { type: "parallel", enabled: false, status: "public repository requires parent opt-in" });
    await started;
    expect(h.view().parallel).toMatchObject({ enabled: false, status: "public repository requires parent opt-in" });
    expect(h.view().parallelControl.notice).toContain("접수");
    expect(h.requests("akra/kernel/command")).toHaveLength(2);
  });

  it.each([
    { processed: false, rejection: { reason: "kernel_unreachable", message: "runtime unavailable", next: [] } },
    { processed: true, failure: "stop failed" },
    { processed: false },
  ])("does not infer disabled state from a failed command: %j", async (response) => {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    await h.attachAndAnswer();
    await attached;
    h.connection.handleEvent({ event: { type: "parallel", enabled: true } });
    const stopped = h.connection.setParallelEnabled(false);
    h.reply(h.requests("akra/kernel/command").at(-1), response);
    await stopped;
    expect(h.view().parallel?.enabled).toBe(true);
    expect(h.view().parallelControl).toMatchObject({ pending: null, uncertain: true });
    expect(h.view().parallelControl.error).toContain("확인하지 못했습니다");
    await h.connection.setParallelEnabled(false);
    expect(h.requests("akra/kernel/command")).toHaveLength(2);
    h.connection.handleEvent({ event: { type: "parallel", enabled: false } });
    expect(h.view().parallelControl.uncertain).toBe(false);
    expect(h.view().parallelControl.error).toBeNull();
    expect(h.view().parallel?.enabled).toBe(false);
  });

  it("marks a lost state read as uncertain and never automatically repeats the accepted action", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    await h.attachAndAnswer();
    await attached;
    const before = h.requests("akra/kernel/query").length;
    const started = h.connection.setParallelEnabled(true);
    h.reply(h.requests("akra/kernel/command").at(-1), { processed: true });
    await h.when(() => h.requests("akra/kernel/query").length === before + 1);
    h.fail(h.query("parallel"), -32012, "state read interrupted");
    await started;
    expect(h.view().parallel?.enabled).toBe(false);
    expect(h.view().parallelControl).toMatchObject({ pending: null, uncertain: true });
    expect(h.view().parallelControl.error).toContain("state read interrupted");
    expect(h.requests("akra/kernel/command")).toHaveLength(2);
  });

  it("does not let an older overview clear uncertainty after a command is rejected out of order", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    await h.attachAndAnswer();
    await attached;
    const before = h.requests("akra/kernel/query").length;
    const refreshing = h.connection.refresh();
    const oldReads = h.requests("akra/kernel/query").slice(before);
    expect(oldReads).toHaveLength(4);

    const started = h.connection.setParallelEnabled(true);
    // The Gateway rejects a full request queue immediately, before older queued reads finish.
    h.fail(h.requests("akra/kernel/command").at(-1), -32012, "too many kernel requests are waiting");
    await started;
    expect(h.view().parallelControl.uncertain).toBe(true);
    for (const request of oldReads) h.reply(request, defaultAnswer(request.params.query?.type ?? ""));
    await h.when(() => h.requests("akra/kernel/command").length === 3);
    h.reply(h.requests("akra/kernel/command").at(-1), { processed: true });
    await refreshing;

    expect(h.view().parallel?.enabled).toBe(false);
    expect(h.view().parallelControl).toMatchObject({ pending: null, uncertain: true });
    expect(h.view().parallelControl.error).toContain("too many kernel requests are waiting");
    await h.connection.setParallelEnabled(true);
    expect(h.requests("akra/kernel/command")).toHaveLength(3);
  });

  it.each(["event", "resync"] as const)("ignores a late state-read failure after a newer %s confirms state", async (source) => {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    await h.attachAndAnswer();
    await attached;
    const before = h.requests("akra/kernel/query").length;
    const started = h.connection.setParallelEnabled(true);
    h.reply(h.requests("akra/kernel/command").at(-1), { processed: true });
    await h.when(() => h.requests("akra/kernel/query").length === before + 1);
    const commandRead = h.query("parallel");
    if (source === "event") {
      h.connection.handleEvent({ event: { type: "parallel", enabled: true, status: "ready" } });
    } else {
      h.connection.handleEvent({ event: { type: "resync" } });
      for (const request of h.requests("akra/kernel/query").slice(before + 1)) {
        h.reply(request, request.params.query?.type === "parallel"
          ? { type: "parallel", enabled: true, status: "ready" } : defaultAnswer(request.params.query?.type ?? ""));
      }
      await h.when(() => h.view().parallel?.enabled === true);
    }
    h.fail(commandRead, -32012, "outdated state read failed");
    await started;
    expect(h.view().parallel).toMatchObject({ enabled: true, status: "ready" });
    expect(h.view().parallelControl).toMatchObject({ pending: null, uncertain: false, error: null });
  });

  it("keeps state uncertain when resync supersedes the command read and then fails", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    await h.attachAndAnswer();
    await attached;
    const before = h.requests("akra/kernel/query").length;
    const started = h.connection.setParallelEnabled(true);
    h.reply(h.requests("akra/kernel/command").at(-1), { processed: true });
    await h.when(() => h.requests("akra/kernel/query").length === before + 1);
    const commandRead = h.query("parallel");
    h.connection.handleEvent({ event: { type: "resync" } });
    const resyncReads = h.requests("akra/kernel/query").slice(before + 1);
    expect(resyncReads).toHaveLength(4);
    for (const request of resyncReads) {
      if (request.params.query?.type === "parallel") h.fail(request, -32012, "resync state unavailable");
      else h.reply(request, defaultAnswer(request.params.query?.type ?? ""));
    }
    await h.when(() => h.view().message?.includes("resync state unavailable") === true);
    h.reply(commandRead, { type: "parallel", enabled: true });
    await started;
    expect(h.view().parallel?.enabled).toBe(false);
    expect(h.view().parallelControl).toMatchObject({ pending: null, uncertain: true });
    await h.connection.setParallelEnabled(true);
    expect(h.requests("akra/kernel/command")).toHaveLength(2);
    h.connection.handleEvent({ event: { type: "parallel", enabled: false, status: "entry blocked" } });
    expect(h.view().parallelControl.uncertain).toBe(false);
  });

  it("discards a command reply after changing repositories and does not replay it", async () => {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    await h.attachAndAnswer();
    await attached;
    const started = h.connection.setParallelEnabled(true);
    const command = h.requests("akra/kernel/command").at(-1);
    const changed = h.connection.show("/other-repo");
    h.reply(command, { processed: true });
    await started;
    expect(h.view().parallelControl).toMatchObject({ pending: null, notice: null, error: null });
    await h.attachAndAnswer();
    await changed;
    expect(h.view().parallel?.enabled).toBe(false);
    expect(h.requests("akra/kernel/command").filter((request) =>
      (request.params.command as { type: string })?.type === "enable_parallel")).toHaveLength(1);
  });
});

describe("host verification requests", () => {
  async function hostHarness() {
    const h = harness();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    const evidence = taskVerificationFixture();
    await h.attachAndAnswer({ ...PLANNING, revision: evidence.planning_revision, task_evidence: evidence });
    await attached;
    const scope = evidence.tasks[0]!.scope;
    const target = { task_id: scope.task_id, criterion_id: evidence.tasks[0]!.criteria[0]!.criterion.id,
      scope_id: scope.scope_id, expected_acceptance_revision: scope.acceptance_revision };
    return { ...h, target, evidence };
  }
  async function answerRefresh(h: Awaited<ReturnType<typeof hostHarness>>, before: number) {
    await h.when(() => h.requests("akra/kernel/query").length >= before + 4);
    for (const request of h.requests("akra/kernel/query").slice(before)) h.reply(request,
      request.params.query?.type === "planning" ? { ...PLANNING, revision: h.evidence.planning_revision, task_evidence: h.evidence }
        : defaultAnswer(request.params.query?.type ?? ""));
    await h.when(() => h.view().planningEvidenceFreshness === "current");
  }

  it("sends exact current coordinates once and keeps an accepted reservation separate from host completion", async () => {
    const h = await hostHarness();
    const before = h.requests("akra/kernel/command").length;
    const requested = h.connection.requestTaskVerification(h.target);
    await h.connection.requestTaskVerification(h.target);
    const command = h.requests("akra/kernel/command").at(-1)!;
    expect(h.requests("akra/kernel/command")).toHaveLength(before + 1);
    expect(command.params.command).toEqual({ type: "request_task_verification", ...h.target, request_id: command.params.idempotency_key });
    const reads = h.requests("akra/kernel/query").length;
    h.reply(command, { processed: true, result: { type: "task_verification_requested", attempt_id: "2".repeat(64), changed: true } });
    await requested;
    expect(Object.values(h.view().taskVerificationRequests)[0]?.status).toBe("accepted");
    expect(h.view().planningEvidenceFreshness).toBe("refreshing");
    expect(h.view().planning?.task_evidence?.tasks[0]?.criteria[0]?.host_verification?.attempt?.attempt_id).toBe("1".repeat(64));
    await answerRefresh(h, reads);
    await h.connection.requestTaskVerification(h.target);
    expect(h.requests("akra/kernel/command")).toHaveLength(before + 1);
    expect(h.requests("turn/start")).toHaveLength(0);
  });

  it("retries an unknown response with the same request and idempotency key after rereading", async () => {
    const h = await hostHarness();
    const requested = h.connection.requestTaskVerification(h.target);
    const first = h.requests("akra/kernel/command").at(-1)!;
    const reads = h.requests("akra/kernel/query").length;
    h.fail(first, -32000, "synthetic transport loss");
    await requested;
    expect(Object.values(h.view().taskVerificationRequests)[0]?.status).toBe("unknown");
    await answerRefresh(h, reads);
    const retried = h.connection.requestTaskVerification(h.target);
    const second = h.requests("akra/kernel/command").at(-1)!;
    expect(second.params).toEqual(first.params);
    const secondReads = h.requests("akra/kernel/query").length;
    h.reply(second, { processed: true, result: { type: "task_verification_requested", attempt_id: "1".repeat(64), changed: false } });
    await retried;
    await answerRefresh(h, secondReads);
  });

  it("leaves unknown on a real replay with no result and lets a follow-up verification start", async () => {
    const h = await hostHarness();
    const requested = h.connection.requestTaskVerification(h.target);
    const first = h.requests("akra/kernel/command").at(-1)!;
    const reads = h.requests("akra/kernel/query").length;
    h.fail(first, -32000, "synthetic transport loss");
    await requested;
    await answerRefresh(h, reads);
    expect(Object.values(h.view().taskVerificationRequests)[0]?.status).toBe("unknown");
    const rechecked = h.connection.requestTaskVerification(h.target);
    const replay = h.requests("akra/kernel/command").at(-1)!;
    expect(replay.params).toEqual(first.params);
    const rereads = h.requests("akra/kernel/query").length;
    // CommandResponse::replayed: receipt only, no result.
    h.reply(replay, { processed: true, operation: { op_id: 5, state: "accepted", next: { query: "operation", after: 5 }, replayed: true } });
    await rechecked;
    await answerRefresh(h, rereads);
    const request = Object.values(h.view().taskVerificationRequests)[0];
    expect(request?.status).toBe("replayed");
    expect(request?.requestId).toBe(first.params.idempotency_key);
    expect(request?.attemptId).toBeNull();
    void h.connection.requestTaskVerification(h.target);
    const followUp = h.requests("akra/kernel/command").at(-1)!;
    expect(followUp).not.toBe(replay);
    expect(followUp.params.idempotency_key).not.toBe(first.params.idempotency_key);
    expect(followUp.params.command).toEqual({ type: "request_task_verification", ...h.target, request_id: followUp.params.idempotency_key });
    expect(h.requests("turn/start")).toHaveLength(0);
  });

  it("rejects a stale rendered scope and does not replay a pending request on reconnect", async () => {
    const h = await hostHarness();
    const before = h.requests("akra/kernel/command").length;
    await h.connection.requestTaskVerification({ ...h.target, scope_id: "9".repeat(64) });
    expect(h.requests("akra/kernel/command")).toHaveLength(before);
    const requested = h.connection.requestTaskVerification(h.target);
    const first = h.requests("akra/kernel/command").at(-1)!;
    h.connection.connectionChanged(false);
    h.connection.connectionChanged(true);
    await h.attachAndAnswer({ ...PLANNING, revision: h.evidence.planning_revision, task_evidence: h.evidence });
    h.reply(first, { processed: true });
    await requested;
    expect(Object.values(h.view().taskVerificationRequests)[0]?.status).toBe("unknown");
    const sent = h.requests("akra/kernel/command").filter((request) => (request.params.command as { type?: string })?.type === "request_task_verification");
    expect(sent).toHaveLength(1);
  });
});

describe("native criterion waiver requests", () => {
  async function waiverHarness(confirmations: IssueConfirmationBridge) {
    const h = harness(confirmations);
    const evidence = taskEvidenceFixture();
    h.connection.connectionChanged(true);
    const attached = h.connection.show("/repo");
    await h.attachAndAnswer({ ...PLANNING, revision: evidence.planning_revision, task_evidence: evidence });
    await attached;
    const target = { task_id: "task-1", criterion_id: evidence.tasks[0]!.criteria[0]!.criterion.id,
      scope_id: evidence.tasks[0]!.scope.scope_id, expected_acceptance_revision: 3 };
    return { ...h, evidence, target };
  }
  async function refresh(h: Awaited<ReturnType<typeof waiverHarness>>, before: number) {
    await h.when(() => h.requests("akra/kernel/query").length >= before + 4);
    for (const request of h.requests("akra/kernel/query").slice(before)) h.reply(request,
      request.params.query?.type === "planning" ? { ...PLANNING, revision: h.evidence.planning_revision, task_evidence: h.evidence }
        : defaultAnswer(request.params.query?.type ?? ""));
    await h.when(() => h.view().planningEvidenceFreshness === "current");
  }

  it("requires a fresh scope and native confirmation; cancellation does not submit a raw waiver", async () => {
    const calls: unknown[] = [];
    let resolve!: (response: IssueConfirmationResponse) => void;
    const h = await waiverHarness({ confirmTaskCriterionWaiver: (request) => {
      calls.push(request);
      return new Promise((done) => { resolve = done; });
    } });
    await h.connection.waiveTaskCriterion({ ...h.target, expected_acceptance_revision: 2 }, "old");
    await h.connection.waiveTaskCriterion(h.target, " ");
    expect(calls).toHaveLength(0);
    const pending = h.connection.waiveTaskCriterion(h.target, "private fixture reason");
    expect(await h.connection.waiveTaskCriterion(h.target, "other")).toBe("rejected");
    expect(calls).toHaveLength(1);
    expect(JSON.stringify(h.view().taskCriterionWaiverRequests)).not.toContain("private fixture reason");
    const before = h.requests("akra/kernel/query").length;
    resolve({ cancelled: true });
    expect(await pending).toBe("cancelled");
    await refresh(h, before);
    expect(h.view().taskCriterionWaiverRequests).toEqual({});
    expect(h.requests("akra/kernel/command").some((request) => (request.params.command as { type?: string })?.type === "waive_criterion")).toBe(false);
  });

  it("preserves the exact reason and logical key on unknown-result recheck without claiming a waiver", async () => {
    const calls: ConfirmTaskCriterionWaiverRequest[] = [];
    const h = await waiverHarness({ confirmTaskCriterionWaiver: async (request) => {
      calls.push(structuredClone(request));
      return calls.length === 2 ? { cancelled: true } : { cancelled: false, outcome: "unknown" };
    } });
    const before = h.requests("akra/kernel/query").length;
    expect(await h.connection.waiveTaskCriterion(h.target, "original private reason")).toBe("unknown");
    await refresh(h, before);
    expect(h.view().planning?.task_evidence?.tasks[0]?.criteria[0]?.state).toBe("pass");
    const reread = h.requests("akra/kernel/query").length;
    expect(await h.connection.waiveTaskCriterion(h.target, "changed reason must not be sent")).toBe("unknown");
    await refresh(h, reread);
    expect(calls).toHaveLength(2);
    expect(calls[1]).toEqual(calls[0]);
    expect(calls[1]?.reason).toBe("original private reason");
    expect(Object.values(h.view().taskCriterionWaiverRequests)[0]?.status).toBe("unknown");
    expect(Object.values(h.view().taskCriterionWaiverRequests)[0]?.message).toContain("이전 면제 요청");
    const finalRead = h.requests("akra/kernel/query").length;
    expect(await h.connection.waiveTaskCriterion(h.target, "another changed reason")).toBe("unknown");
    await refresh(h, finalRead);
    expect(calls[2]).toEqual(calls[0]);
    expect(JSON.stringify(h.view())).not.toContain("original private reason");
  });

  it("keeps a disconnected native outcome unknown and rejects old coordinates after reconnect", async () => {
    let resolve!: (response: IssueConfirmationResponse) => void;
    let calls = 0;
    const h = await waiverHarness({ confirmTaskCriterionWaiver: () => {
      calls++;
      return new Promise((done) => { resolve = done; });
    } });
    const pending = h.connection.waiveTaskCriterion(h.target, "reason");
    h.connection.connectionChanged(false);
    h.connection.connectionChanged(true);
    await h.attachAndAnswer({ ...PLANNING, revision: h.evidence.planning_revision, task_evidence: h.evidence });
    resolve({ cancelled: false, response: { processed: true } });
    expect(await pending).toBe("unknown");
    expect(Object.values(h.view().taskCriterionWaiverRequests)[0]?.status).toBe("unknown");
    expect(calls).toBe(1);
    expect(await h.connection.waiveTaskCriterion({ ...h.target, scope_id: "b".repeat(64) }, "reason")).toBe("rejected");
    expect(calls).toBe(1);
  });
});
