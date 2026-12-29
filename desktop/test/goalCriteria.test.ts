import { readFileSync } from "node:fs";
import { expect, it } from "vitest";
import { criterionPolicy } from "../src/renderer/session/goalCriterion";
import { canConfirmUnavailableFiles, canConfirmVerification, type Goal } from "../src/renderer/session/goalControl";
import { planComplete, pullCriteria } from "../src/renderer/session/goalMoves";

const cases = JSON.parse(readFileSync(new URL("../../tests/fixtures/goal_criteria.json", import.meta.url), "utf8"));

it("offers the same judgments, file attestations and PR slots as the goal host", () => {
  for (const row of cases) {
    const policy = criterionPolicy(row.text);
    expect(policy.source, row.text).toBe(row.source);
    expect(policy.valid, row.text).toBe(!row.invalid);
    const task = { id: "T1", title: "test", scope: "src", deliverables: ["result"], dependsOn: [], acceptanceCriteria: [row.text] };
    const goal: Goal = {
      id: "one", threadId: "t", goal: "test", phase: "verify", reason: "", approved: true, auto: false,
      backend: "chat", host: "test", index: 0, revision: 1, planVersion: 1, sequence: 2, tasks: [task],
      resumes: 0, startedAt: 0, progressAt: 1, available: false, calls: 0, events: [],
      verification: { taskId: task.id, planVersion: 1, attempt: 2, status: "unavailable",
        criteria: [{ index: 0, source: policy.source, status: "unavailable" }] },
    };
    expect(planComplete(goal), row.text).toBe(!row.invalid);
    expect(canConfirmVerification(goal), row.text).toBe(row.manual === "judgment");
    expect(canConfirmUnavailableFiles(goal), row.text).toBe(row.manual === "unavailableFile");
    const choices = pullCriteria({ index: 0, tasks: [{ ...task, acceptanceCriteria: [row.text, "merge"] }] });
    expect(choices?.merge.some(choice => choice.i === 0) ?? false, row.text).toBe(row.merge);
    expect(choices?.review.some(choice => choice.i === 0) ?? false, row.text).toBe(row.review);
  }
});
