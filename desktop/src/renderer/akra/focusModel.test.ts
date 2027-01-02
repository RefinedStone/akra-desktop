import { describe, expect, it } from "vitest";
import type { Chunk, ProjectView, Question, WorkView } from "../../shared/akraWork";
import { awaitingPullReview, chunkProgress, currentBots, preferredWork, pullNumbers, runningWorks, shortLabel, technicalQuestion, technicalStatus, visibleWork, workTitle } from "./focusModel";

const question: Question = { id: "q", decisionId: null, text: "Where is the implementation?", options: [{ id: "one", label: "One" }] };
const project: ProjectView = { id: "p", generation: 3, name: "Project", state: "deciding", reason: "answer", workIds: ["job"] };
const chunk = (id: string, state: Chunk["state"], number: number | null = null): Chunk => ({
  id, title: "part", task: "task", needs: [], keeps: [], expectedLines: 1, model: null, revision: 1, state,
  note: null, attemptId: "build", pull: number === null ? null : { repositoryId: "R", number, headSha: "head" },
});
const job: WorkView = {
  dotRoom: null, bots: [], work: { id: "job", version: 1, project: "old", projectId: project,
    repository: null, goal: "work", check: null, revision: 1, stage: "doing", decisions: [], chunks: [],
    questions: [question], sheet: [], budget: { sendsLeft: 2, until: 1 } },
};

describe("V3 focus display", () => {
  it("only uses the exact optional classification and doesn't reinterpret wording or IDs from other work", () => {
    expect(technicalQuestion(job, question)).toBe(false);
    expect(technicalQuestion({ ...job, technicalQuestionIds: ["q2"] }, question)).toBe(false);
    expect(technicalQuestion({ ...job, technicalQuestionIds: ["q"] }, question)).toBe(true);
    expect(technicalStatus(job)).toBe("akra.focus.technicalDeferred");
    const sending: WorkView = { ...job, bots: [{ attemptId: "a", chunkId: null, engine: "dot", role: "research", state: "sending" }] };
    expect(technicalStatus(sending)).toBe("akra.focus.technicalDispatching");
    const running: WorkView = { ...sending, bots: [{ ...sending.bots![0]!, state: "thrown" }] };
    expect(technicalStatus(running)).toBe("akra.focus.technicalRunning");
    expect(technicalStatus({ ...running, work: { ...job.work, budget: { sendsLeft: 0, until: 1 } } })).toBe("akra.focus.budget");
    expect(runningWorks([sending])).toBe(0);
    expect(runningWorks([running])).toBe(1);
    expect(runningWorks([{ ...job, bots: undefined }])).toBeNull();
  });

  it("counts only live work with accepted attempts and prefers active older work over the latest finished work", () => {
    const old = { ...job, work: { ...job.work, projectId: undefined } };
    const done: WorkView = { ...old, work: { ...old.work, id: "done", stage: "done" } };
    expect(preferredWork([done, old])).toBe(old);
    expect(preferredWork([done])).toBe(done);
    const building = { ...job, work: { ...job.work, chunks: [chunk("c", "building")] } };
    const stale: WorkView = { ...building, bots: [{ attemptId: "wrong", chunkId: "c", role: "build", engine: "dot", state: "thrown" }] };
    expect(currentBots(stale)).toEqual([]);
    const current: WorkView = { ...stale, bots: [{ ...stale.bots![0]!, attemptId: "build" }] };
    expect(runningWorks([current, done])).toBe(1);
    expect(runningWorks([{ ...current, notStarted: true }])).toBe(0);
  });

  it("counts valid chunks, not dropped ones, and reports review wait without counting a stale candidate", () => {
    const checking = { ...job, work: { ...job.work, chunks: [chunk("m", "merged", 1), chunk("c", "checking", 2), chunk("drop", "dropped")] } };
    expect(chunkProgress(checking)).toEqual({ merged: 1, total: 2 });
    expect(pullNumbers(checking, null)).toEqual([1, 2]);
    expect(awaitingPullReview(checking, null)).toBe(true);
    expect(awaitingPullReview({ ...checking, bots: undefined }, null)).toBe(false);
    const reviewer: WorkView = { ...checking, bots: [{ attemptId: "different-review", chunkId: "c", role: "review", engine: "dot", state: "thrown" }] };
    expect(currentBots(reviewer)).toHaveLength(1);
    expect(awaitingPullReview(reviewer, null)).toBe(false);
    const derived = { ...checking, pastProjects: { c: ["locked"] } };
    expect(pullNumbers(derived, undefined)).toEqual([1]);
    expect(awaitingPullReview(derived, undefined)).toBe(false);
  });

  it("never reveals a hidden or mismatched project and leaves long original text untouched", () => {
    expect(visibleWork(job, project)).toBe(true);
    expect(visibleWork(job, { ...project, name: null })).toBe(false);
    expect(visibleWork(job, { ...project, reason: "unreadable" })).toBe(false);
    expect(visibleWork(job, { ...project, generation: 4 })).toBe(false);
    expect(visibleWork(job, { ...project, workIds: [] })).toBe(false);
    const old: WorkView = { ...job, work: { ...job.work, projectId: undefined, project: "(잠긴 프로젝트)", goal: "private title" } };
    expect(visibleWork(old)).toBe(false);
    expect(workTitle(old)).not.toContain("private");
    const raw = "   a   😀  " + "b".repeat(60);
    expect(shortLabel(raw, 8)).toBe("a 😀 bbb…");
    expect(raw).toContain("   a   ");
  });
});
