import { useEffect, useState } from "react";

import type { GitChangedFile } from "../../shared/bridge";
import { reviewedContent } from "./reviewedContent";
import type { GitAccess } from "./WorkingTreeFile";

type Status = { readonly cwd: string; readonly files: readonly GitChangedFile[]; readonly truncated: boolean; readonly generation: number };
type Review = { readonly content: string; readonly generation: number };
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

    // Recheck only files the user marked, one at a time. Content that cannot be read does not count as reviewed.
    const reconcile = async () => {
      for (const file of candidates) {
        if (!active) return;
        const previous = marks.get(file.path);
        const source = file.untracked ? "untracked" : "head_worktree";
        const current = await git.gitFileDiff(status.cwd, file.path, file.untracked, source, true)
          .then(reviewedContent, () => null);
        if (!active) return;
        setWorkspaces(workspaces => {
          const latest = workspaces.get(scope);
          if (!latest || latest.get(file.path) !== previous) return workspaces;
          const next = new Map(latest);
          if (current && current === previous?.content) next.set(file.path, { content: current, generation: status.generation });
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
  }, [scope, status, git, marks]); // Marks of an earlier generation are revalidated, also when one is added while a newer list is on the screen.

  // 다시 확인하는 동안에는 표시를 둔다. 지우면 파일 동작마다 "안 본 파일만" 목록과 다음 할 일이 바뀌었다가 돌아온다.
  const reviewed = new Set(status?.files.filter(file => marks.has(file.path)).map(file => file.path));
  /** `generation` 은 그 내용을 읽은 차례이다. 앞의 차례이면 지금 내용과 다시 비교한다. */
  const toggle = (path: string, content: string | null, generation: number) => {
    if (status === null) return;
    setWorkspaces(workspaces => {
      const next = new Map(workspaces.get(scope));
      if (next.has(path)) next.delete(path);
      else if (content) next.set(path, { content, generation });
      else return workspaces;
      return new Map(workspaces).set(scope, next);
    });
  };
  return { reviewed, toggle };
}
