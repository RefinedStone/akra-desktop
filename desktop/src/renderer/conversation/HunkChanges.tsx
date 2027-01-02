import { useEffect, useLayoutEffect, useRef, useState } from "react";

import type { AkraBridge } from "../../shared/bridge";
import type { GitHunkAction, GitHunkDiff } from "../../shared/gitHunks";
import { t } from "../../shared/i18n";
import { toast } from "../session/uiStore";
import type { ActionLock } from "./BranchCommits";
import { diffFileFromChange } from "./diff";
import { DiffBody } from "./DiffView";

type HunkState = { phase: "loading" } | { phase: "loaded"; diff: GitHunkDiff } | { phase: "failed"; message: string };
type HunkAccess = Pick<AkraBridge, "gitHunks" | "gitHunkAction">;

/** 전체 파일 변경과 구분해서, index 이후의 변경만 덩어리별로 조작한다. */
export function HunkChanges({
  cwd, path, revision, git, lock, onChanged,
}: {
  cwd: string;
  path: string;
  /** 목록을 읽은 차례이다. 바뀌면 남은 부분을 다시 읽는다. */
  revision: number;
  git: HunkAccess;
  lock: ActionLock;
  onChanged(): void;
}) {
  const [state, setState] = useState<HunkState>({ phase: "loading" });
  const list = useRef<HTMLDivElement>(null);
  /** 방금 끝낸 부분이다. 부분의 번호가 모두 바뀌므로 다시 읽을 때까지 누르지 않게 한다. */
  const [done, setDone] = useState(false);
  const finished = useRef<{ action: GitHunkAction; index: number } | null>(null);
  // 누른 단추가 사라진다. 그 자리의 다음 부분으로 가서 이어서 고르게 한다.
  useLayoutEffect(() => {
    const last = finished.current;
    if (!last || state.phase !== "loaded") return;
    finished.current = null;
    const buttons = list.current?.querySelectorAll<HTMLElement>(`[data-testid="git-hunk-${last.action}"]`);
    if (document.activeElement === document.body) buttons?.[Math.min(last.index, buttons.length - 1)]?.focus();
  }, [state]);
  useEffect(() => {
    let active = true;
    git.gitHunks(cwd, path).then(
      (diff) => { if (active) { setState({ phase: "loaded", diff }); setDone(false); } },
      (error: unknown) => { if (active) setState({ phase: "failed", message: error instanceof Error ? error.message : String(error) }); },
    );
    return () => { active = false; };
  }, [cwd, path, revision, git]);

  const run = (action: GitHunkAction, id: string, index: number) => {
    lock.setBusy(true);
    git.gitHunkAction(cwd, action, path, id).then(
      (result) => {
        if (result.ok) {
          finished.current = { action, index };
          setDone(true);
          onChanged();
        } else if (!result.cancelled) toast(result.message);
      },
      (error: unknown) => toast(error instanceof Error ? error.message : String(error)),
    ).finally(() => lock.setBusy(false));
  };

  if (state.phase === "loading") return <div className="muted diff-hint">{t("conversation.readingParts")}</div>;
  if (state.phase === "failed") return <div className="error diff-hint">{state.message}</div>;
  if (state.diff.hunks.length === 0) {
    return <div className="muted diff-hint">{state.diff.message ?? t("conversation.noUnstagedChanges")}</div>;
  }
  return (
    <div data-testid="git-hunks" ref={list}>
      <div className="muted diff-hint">{t("conversation.unstagedParts", { count: state.diff.hunks.length })}</div>
      {state.diff.hunks.map((hunk, index) => (
        <section key={hunk.id} data-testid="git-hunk">
          <header className="review-toolbar">
            <span className="muted">{t("conversation.part", { number: index + 1 })}</span>
            <span className="bar-spacer" />
            <button type="button" className="button" disabled={lock.busy || done} onClick={() => run("stage", hunk.id, index)} data-testid="git-hunk-stage">
              {t("conversation.stagePart")}
            </button>
            <button type="button" className="button" disabled={lock.busy || done} onClick={() => run("discard", hunk.id, index)} data-testid="git-hunk-discard">
              {t("conversation.discardPart")}
            </button>
          </header>
          <DiffBody file={diffFileFromChange({ path, kind: { type: "update", move_path: null }, diff: hunk.text })} />
        </section>
      ))}
    </div>
  );
}
