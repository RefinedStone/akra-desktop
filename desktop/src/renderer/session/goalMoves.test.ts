import { describe, expect, it } from "vitest";

import type { Goal } from "./goalControl";
import { goalMoves, planComplete, pullCriteria } from "./goalMoves";

const task = { id: "T1", title: "조사", scope: "src", deliverables: ["목록"], dependsOn: [], acceptanceCriteria: ["모두 적는다"] };
const goal: Goal = {
  id: "one", revision: 2, threadId: "thread", goal: "diff", phase: "running", reason: "", backend: "chat", host: "win", tasks: [task],
  index: 0, resumes: 0, startedAt: 1, progressAt: 2, available: false, calls: 0, events: [], approved: true, hasActive: true,
};
const at = (change: Partial<Goal>) => goalMoves({ ...goal, hasActive: false, ...change });

describe("goalMoves", () => {
  it("does not ask for anything while the goal runs, and keeps stop one click away", () => {
    expect(goalMoves(goal)).toEqual({ main: null, side: ["pause", "stop"], menu: ["auto", "check"] });
    expect(at({ phase: "queued" }).side).toEqual(["pause"]);
  });

  it("offers one main move per state", () => {
    expect(at({ phase: "review", approved: false })).toEqual({ main: "approve", side: ["edit"], menu: ["auto", "check", "cancel"] });
    expect(at({ phase: "verify" })).toEqual({ main: "confirm", side: ["rework"], menu: ["auto", "check", "linkPr", "publish", "cancel"] });
    expect(at({ phase: "blocked", decisionQuestion: "무엇을 먼저?" }).main).toBe("answer");
    expect(at({ phase: "blocked" }).main).toBe("resume");
    expect(at({ phase: "paused" }).main).toBe("resume");
    expect(at({ phase: "done" })).toEqual({ main: null, side: [], menu: ["publish"] });
    expect(at({ phase: "cancelled" })).toEqual({ main: null, side: [], menu: [] });
  });

  it("asks for the end of external processes before the result", () => {
    expect(at({ phase: "verify", processUnconfirmed: true })).toMatchObject({ main: "confirmProcesses", side: ["confirm", "rework"] });
    const ended: Partial<Goal> = { phase: "uncertain", hasActive: true, processUnconfirmed: true, recovery: { state: "ended", nextAction: "confirm", canStop: true } };
    expect(at(ended)).toMatchObject({ main: "confirmProcesses", side: ["check", "stop"] });
    expect(at({ ...ended, pendingEvidence: true }).main).toBeNull();
    expect(at({ ...ended, recovery: { state: "stalled", nextAction: "observe", canStop: false } })).toMatchObject({ main: null, side: ["check"] });
  });

  it("retries an unsent step and opens only a ChatGPT conversation", () => {
    const unsent: Partial<Goal> = { phase: "uncertain", canRetryNotSent: true };
    expect(at({ ...unsent, manualConversationUrl: "https://example.com/c/1" })).toMatchObject({ main: "retryNotSent", side: ["check"] });
  });

  it("does not resume while a pull request, a handoff or a question decides", () => {
    const pull = { taskId: "T1", nextCheckAt: 1, link: { repository: "a/b", number: 1, base: "dev", head: "c", mergeIndex: 0 } };
    expect(at({ phase: "blocked", pull }).main).toBeNull();
    expect(at({ phase: "blocked", handoff: { to: "x", stage: "unconfirmed" } }).main).toBeNull();
    expect(at({ phase: "blocked", tasks: [{ ...task, acceptanceCriteria: ["pr-merge:dev"] }] }).main).toBeNull();
    const checked = ["file:a.md", "changes-only:src", "사람이 확인한다"];
    expect(pullCriteria({ tasks: [{ ...task, acceptanceCriteria: checked }], index: 0 })?.merge.map(({ i }) => i)).toEqual([2]);
    expect(at({ phase: "paused", decisionQuestion: "?" }).main).toBeNull();
  });

  it("cancels only when nothing runs and no handoff is attaching", () => {
    expect(at({ phase: "paused", hasActive: true })).toMatchObject({ main: "resume", side: ["stop"], menu: ["auto", "check", "publish"] });
    expect(at({ phase: "blocked", handoff: { to: "x", stage: "attaching" } }).menu).not.toContain("cancel");
    expect(at({ phase: "stopped" }).menu).toContain("cancel");
  });

  it("offers automatic handoff only after automation is on", () => {
    expect(goalMoves({ ...goal, auto: true }).menu).toEqual(["auto", "autoHandoff", "check"]);
  });
});

it("needs every field of the remaining steps before approval", () => {
  expect(planComplete(goal)).toBe(true);
  expect(planComplete({ index: 0, tasks: [{ ...task, scope: " " }] })).toBe(false);
  expect(planComplete({ index: 1, tasks: [{ ...task, scope: "" }, task] })).toBe(true);
  expect(planComplete({ index: 1, tasks: [task] })).toBe(false);
});

it("keeps machine criteria out of both pull selectors without renumbering the rest", () => {
  const machine = ["file:a", "contains:a:b", "changes-only:src/", "host-check:t:c", "ci-check:6:Tests"];
  const withCriteria = (acceptanceCriteria: string[]) => ({ ...goal, tasks: [{ ...task, acceptanceCriteria }] });
  expect(at({ ...withCriteria(machine), phase: "blocked" }).menu).not.toContain("linkPr");
  const choices = pullCriteria(withCriteria([...machine, "merge", "pr-review:6"]));
  expect(choices?.merge.map(row => row.i)).toEqual([5]);
  expect(choices?.review.map(row => row.i)).toEqual([6]);
  expect(choices?.number).toBe("6");
  expect(pullCriteria(withCriteria(["pr-merge:6", "pr-review:7"]))).toBeNull();
  expect(pullCriteria(withCriteria(["pr-merge:6", "pr-merge:6"]))).toBeNull();
  expect(pullCriteria(withCriteria(["pr-review:6"]))).toBeNull();
});

it("keeps a dependent goal on hold through resume, confirmation and PR linking", () => {
  for (const projectGate of ["wait", "broken"] as const) {
    const held = at({ phase: "blocked", projectGate });
    expect(held.main).toBeNull();
    expect(held.menu).not.toContain("linkPr");
    expect(held.menu).toContain("cancel");
    expect(at({ phase: "verify", projectGate })).toMatchObject({ main: null, side: [] });
  }
});
