import { describe, expect, it } from "vitest";
import type { ProjectView, ReadResult, WorkView } from "../../shared/akraWork";
import { preparationWorkspaces } from "./watchPreparation";

function job(id: string, project: string, workspace: string | null, stage: WorkView["work"]["stage"], generation = 1): WorkView {
  return { dotRoom: null, work: { id, version: 1, project, projectId: { id: project, generation },
    repository: workspace === null ? null : { id: "R_" + project, workspace, baseBranch: "dev" },
    goal: id, check: null, revision: 1, stage, decisions: [], chunks: [], questions: [], sheet: [],
    budget: { sendsLeft: 2, until: 1 } } };
}

function snapshot(works: WorkView[]): ReadResult {
  const projects: ProjectView[] = [...new Set(works.map(v => v.work.project))].map(id => ({
    id, generation: 1, name: id, state: "idle", reason: null,
    workIds: works.filter(v => v.work.project === id).map(v => v.work.id),
  }));
  return { works, projects, said: [] };
}

describe("progress preparation workspaces", () => {
  it("uses distinct workspaces before the cap and prefers active work to newer completed work", () => {
    const read = snapshot([
      job("older-active", "a", "/a", "doing"), job("newer-active", "b", "/b", "checking"),
      job("older-done", "c", "/c", "done"), job("newer-done", "d", "/d", "done"),
      job("one", "current", "/current", "done"), job("two", "current", "/current", "done"),
      job("three", "current", "/current", "done"),
    ]);
    expect(preparationWorkspaces(read, "/current")).toEqual(["/current", "/b", "/a", "/d"]);
    expect(preparationWorkspaces(read, null)).toEqual(["/b", "/a", "/current"]);
    expect(read.works.map(view => view.work.id)).toEqual(["older-active", "newer-active", "older-done", "newer-done", "one", "two", "three"]);
  });

  it("keeps newest active distinct paths and recognizes slash-equivalent current Windows addresses without rewriting them", () => {
    const read = snapshot([
      job("a", "a", "C:/a", "doing"), job("b", "b", "C:/b", "deciding"),
      job("c", "c", "C:/c", "checking"), job("d", "d", "C:/d", "doing"),
      job("e", "d", "C:\\d", "doing"), job("here", "here", "C:/here", "doing"),
    ]);
    expect(preparationWorkspaces(read, "C:\\here")).toEqual(["C:\\here", "C:\\d", "C:/c", "C:/b"]);
  });

  it("does not assume a case or trailing-slash alias is equivalent to the saved Gateway address", () => {
    const read = snapshot([job("here", "here", "C:/here", "doing")]);
    expect(preparationWorkspaces(read, "c:\\HERE\\")).toEqual(["c:\\HERE\\", "C:/here"]);
  });

  it("never selects workspace data from hidden, unreadable, old-generation, unowned, stopped or legacy rows", () => {
    const legacy = job("legacy", "legacy", "/legacy", "doing");
    const read = snapshot([
      job("ok", "ok", "/ok", "doing"), job("stopped", "stopped", "/stopped", "stopped"),
      job("locked", "locked", "/locked", "doing"), job("unreadable", "unreadable", "/unreadable", "doing"),
      job("old", "old", "/old", "checking", 0), job("absent", "absent", "/absent", "doing"),
      job("unowned", "unowned", "/unowned", "doing"), job("no-repo", "no-repo", null, "doing"),
      { ...legacy, work: { ...legacy.work, projectId: undefined } },
    ]);
    const projects = read.projects!.filter(p => p.id !== "absent").map(p => {
      if (p.id === "locked") return { ...p, name: null };
      if (p.id === "unreadable") return { ...p, reason: "unreadable" as const };
      if (p.id === "unowned") return { ...p, workIds: [] };
      return p;
    });
    expect(preparationWorkspaces({ ...read, projects }, "/selected-with-no-work")).toEqual(["/selected-with-no-work", "/ok"]);
    expect(preparationWorkspaces({ ...read, projects: undefined }, "/selected-with-no-work")).toEqual([]);
    expect(preparationWorkspaces({ ...read, works: [] }, null)).toEqual([]);
  });
});
