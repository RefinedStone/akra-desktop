import { expect, it } from "vitest";
import { attentionNotices, progress, type Goal } from "./goalControl";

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
  expect(attentionNotices([blocked], seen)).toHaveLength(1);
});
