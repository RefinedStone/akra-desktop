import { useEffect, useState } from "react";

import type { GitChangedFile } from "../../shared/bridge";
import type { GitAccess } from "./WorkingTreeFile";

type Status = { readonly cwd: string; readonly files: readonly GitChangedFile[]; readonly truncated: boolean; readonly generation: number };
type Review = { readonly snapshotId: string; readonly generation: number };
type ReviewMarks = ReadonlyMap<string, Review>;
const EMPTY_MARKS: ReviewMarks = new Map();

export function useReviewedFiles(scope: string, status: Status | null, git: Pick<GitAccess, "gitFileDiff">) {
  const [workspaces, setWorkspaces] = useState<ReadonlyMap<string, ReviewMarks>>(() => new Map());
  const marks = workspaces.get(scope) ?? EMPTY_MARKS;

  useEffect(() => {
    if (status === null) return;
    const candidates = status.files.filter(file => {
      const review = marks.get(file.path);
      return review && review.generation !== status.generation && !file.directory;
    });
    const known = new Set(status.files.map(file => file.path));
    let active = true;

    // Recheck only files the user marked, one at a time. An unavailable snapshot does not count as reviewed.
    const reconcile = async () => {
      for (const file of candidates) {
        if (!active) return;
        const previous = marks.get(file.path);
        const source = file.untracked ? "untracked" : "head_worktree";
        const current = await git.gitFileDiff(status.cwd, file.path, file.untracked, source, true)
          .then(diff => diff.snapshot?.snapshotId ?? null, () => null);
        if (!active) return;
        setWorkspaces(workspaces => {
          const latest = workspaces.get(scope);
          if (!latest || latest.get(file.path) !== previous) return workspaces;
          const next = new Map(latest);
          if (current && current === previous?.snapshotId) next.set(file.path, { snapshotId: current, generation: status.generation });
          else next.delete(file.path);
          return new Map(workspaces).set(scope, next);
        });
      }
      if (!active || status.truncated || [...marks.keys()].every(path => known.has(path))) return;
      setWorkspaces(workspaces => {
        const latest = workspaces.get(scope);
        if (!latest) return workspaces;
        const next = new Map([...latest].filter(([path]) => known.has(path)));
        return new Map(workspaces).set(scope, next);
      });
    };
    void reconcile();
    return () => { active = false; };
  }, [scope, status, git]); // A new status generation revalidates the marks carried from the previous one.

  const reviewed = new Set(status === null ? [] : [...marks].filter(([, mark]) => mark.generation === status.generation).map(([path]) => path));
  const toggle = (path: string, snapshotId: string | null) => {
    if (status === null) return;
    setWorkspaces(workspaces => {
      const next = new Map(workspaces.get(scope));
      if (next.get(path)?.generation === status.generation) next.delete(path);
      else if (snapshotId) next.set(path, { snapshotId, generation: status.generation });
      else return workspaces;
      return new Map(workspaces).set(scope, next);
    });
  };
  return { reviewed, toggle };
}
