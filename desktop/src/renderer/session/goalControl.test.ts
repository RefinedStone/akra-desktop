import { expect, it } from "vitest";
import { attentionNotices, canConfirmVerification, canDispatchGoal, goalPhaseLabel, parseGoalReadiness, progress, type Goal } from "./goalControl";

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
