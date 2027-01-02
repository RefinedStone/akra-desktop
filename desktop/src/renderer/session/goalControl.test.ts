import { expect, it } from "vitest";
import { canDispatchGoal, parseGoalReadiness, blockedSendLabel, blockingGoal, attentionKey, attentionNotices, goalStatus, canConfirmVerification, canConfirmUnavailableFiles, goalPhaseLabel, progress, type Goal } from "./goalControl";

const goal: Goal = {
  id: "one", revision: 2, threadId: "thread", goal: "diff", phase: "running", reason: "working", backend: "chat", host: "win",
  tasks: Array.from({ length: 8 }, (_, i) => ({ id: String(i), title: "task", acceptanceCriteria: [], dependsOn: [] })),
  index: 3, resumes: 0, startedAt: 1, progressAt: 2, available: false, calls: 0, events: [],
};

it("counts verified tasks only", () => {
  expect(progress(goal)).toEqual({ total: 8, completed: 3, percent: 37.5 });
  expect(progress({ index: 0, tasks: [] }).percent).toBe(0);
});

it("emits once per reason and allows a later recurrence", () => {
  const blocked = { ...goal, phase: "blocked", reason: "waiting" } as const;
  const seen = new Set<string>();
  expect(attentionNotices([goal], seen)).toHaveLength(0);
  expect(attentionNotices([blocked], seen)).toHaveLength(1);
  expect(attentionNotices([{ ...blocked, revision: 9 }], seen)).toHaveLength(0);
  expect(attentionNotices([goal], seen)).toHaveLength(0);
  expect(attentionNotices([blocked], seen)).toHaveLength(0);
  expect(attentionNotices([{ ...blocked, events: [{ at: 8, message: "waiting" }] }], seen)).toHaveLength(1);
});

it("awaits automatic checks quietly and does not offer confirmation for unverified machine evidence", () => {
  const pending: Goal = {
    ...goal, phase: "verify", pendingEvidence: true,
    verification: { taskId: "3", status: "pending", attempt: 3, criteria: [{ index: 0, source: "githubCheck", status: "pending" }] },
  };
  const disconnect: Goal = {
    ...goal, phase: "uncertain", recovery: { state: "deliveryUnknown", nextAction: "observe", canStop: true },
  };
  expect(attentionNotices([pending, disconnect], new Set())).toHaveLength(0);
  expect(canConfirmVerification(pending)).toBe(false);
  expect(canConfirmVerification({ ...pending, pendingEvidence: false })).toBe(false);
  expect(attentionNotices([
    { ...disconnect, recovery: { state: "awaitingApproval", nextAction: "wait", canStop: true }, phase: "running" },
  ], new Set())).toEqual(["도구 승인 대기 · diff"]);
});

it("distinguishes a proven unsent attempt from an uncertain send", () => {
  expect(goalPhaseLabel({ phase: "uncertain", recovery: { state: "notSent", nextAction: "confirm", canStop: false } })).toBe("미전송 확인");
  expect(goalPhaseLabel({ phase: "uncertain" })).toBe("실행 여부 불명");
});

it("blocks unverified login and account states before goal writes", () => {
  for (const state of ["loginRequired", "accountMismatch", "accountUnverified", "driverUnavailable", "manual", "challenge", "toString", null]) {
    expect(canDispatchGoal(parseGoalReadiness({ state }))).toBe(false);
  }
  expect(canDispatchGoal(undefined)).toBe(false);
  expect(canDispatchGoal(parseGoalReadiness({ state: "ready" }))).toBe(true);
  expect(goalPhaseLabel({ phase:"uncertain", recovery:{ state:"loginRequired", nextAction:"confirm", canStop:false } })).toBe("ChatGPT 로그인 필요 · 미전송");
});

it("keeps actionable goals in Fleet after a one-time alert", () => {
  const waiting: Goal = { ...goal, phase: "verify", processUnconfirmed: true };
  const seen = new Set<string>();
  attentionNotices([waiting], seen);
  expect(attentionNotices([waiting], seen)).toHaveLength(0);
  expect(attentionKey(waiting)).toBeTruthy();
  expect(goalStatus(waiting)).toBe("외부 실행 종료 확인 필요");
  expect(attentionKey({ ...waiting, processUnconfirmed: false, pendingEvidence: true })).toBeNull();
  expect(attentionKey({ ...goal, phase: "done" })).toBeNull();
});

it("routes a manual send only to goals that hold its thread or the whole host", () => {
  const verify: Goal = { ...goal, phase: "verify", approved: true };
  expect(blockingGoal([verify], "other")).toBeUndefined();
  expect(blockingGoal([verify], goal.threadId)).toBe(verify);
  const held = { ...verify, processUnconfirmed: true };
  expect(blockingGoal([verify, held], "other")).toBe(held);
  expect(blockedSendLabel(held)).toBe("외부 실행 종료 확인 필요");
  const unknown: Goal = { ...goal, phase: "uncertain", hasActive: true };
  expect(blockedSendLabel(unknown)).toBe("기존 요청의 전송 여부 확인 필요");
  expect(blockedSendLabel({ ...unknown, canRetryNotSent: true })).toContain("재시도 가능");
  expect(blockingGoal([{ ...verify, turnBlock: { goalId: goal.id, reason: "verify", global: true,
    canCheck: true, canRetryNotSent: false } }], "other")?.id).toBe(goal.id);
});

it("requires current, complete evidence for machine criteria and allows human judgment", () => {
  const task = { id: "step", title: "result", dependsOn: [], acceptanceCriteria: ["file:result.txt", "looks right"] };
  const step: Goal = { ...goal, phase: "verify", tasks: [task], index: 0, planVersion: 3, sequence: 4 };
  const verification: NonNullable<Goal["verification"]> = {
    planVersion: 3, taskId: "step", attempt: 4, status: "unavailable",
    criteria: [{ index: 0, source: "workspaceFile", status: "passed" }, { index: 1, source: "userReview", status: "unavailable" }],
  };
  expect(canConfirmVerification(step)).toBe(false);
  expect(canConfirmVerification({ ...step, verification })).toBe(true);
  expect(canConfirmVerification({ ...step, verification, projectGate: "broken" })).toBe(false);
  for (const mismatch of [{ planVersion: 2 }, { taskId: "previous" }, { attempt: 3 }, { criteria: [] },
    { criteria: [verification.criteria[1]!, verification.criteria[1]!] }]) {
    expect(canConfirmVerification({ ...step, verification: { ...verification, ...mismatch } })).toBe(false);
  }
  expect(canConfirmVerification({ ...step, tasks: [{ ...task, acceptanceCriteria: ["looks right"] }] })).toBe(true);
});

it("offers a distinct manual file attestation, never a machine pass", () => {
  const step: Goal = { ...goal, approved: true, auto: false, phase: "verify", index: 0, planVersion: 3, sequence: 4,
    tasks: [{ id: "T1", title: "result", dependsOn: [], acceptanceCriteria: ["file:result.txt", "looks right"] }],
    verification: { planVersion: 3, taskId: "T1", attempt: 4, status: "unavailable",
      criteria: [{ index: 0, source: "workspaceFile", status: "unavailable" }, { index: 1, source: "userReview", status: "unavailable" }] } };
  expect(canConfirmVerification(step)).toBe(false);
  expect(canConfirmUnavailableFiles(step)).toBe(true);
  for (const extra of [{ auto: true }, { approved: false }, { hasActive: true }, { processUnconfirmed: true },
    { pendingEvidence: true }, { projectGate: "broken" as const }, { verification: null }]) {
    expect(canConfirmUnavailableFiles({ ...step, ...extra })).toBe(false);
  }
  for (const update of [{ attempt: 3 }, { planVersion: 2 }, { taskId: "other" }, { unresolvedFailures: [0] },
    ...(["failed", "pending"] as const).map(status => ({ criteria: [{ ...step.verification!.criteria[0]!, status }, step.verification!.criteria[1]!] }))]) {
    expect(canConfirmUnavailableFiles({ ...step, verification: { ...step.verification!, ...update } })).toBe(false);
  }
  for (const text of ["changes-only:src", "host-check:x:y", "ci-check:1:Tests", "file:", "file:../outside", "file:.git/config", "contains:result:"]) {
    expect(canConfirmUnavailableFiles({ ...step, tasks: [{ ...step.tasks[0]!, acceptanceCriteria: [text, "looks right"] }] })).toBe(false);
  }
});
