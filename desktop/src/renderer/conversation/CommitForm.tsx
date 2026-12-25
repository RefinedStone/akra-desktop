// 변경 패널의 커밋 칸이다 (R10). 파일 목록과 push 사이에 있다. 무엇을 커밋하는지 단추가 말한다.
import { useState } from "react";

import type { AkraBridge, GitStatusResult } from "../../shared/bridge";
import { isConflictStatus, stageState } from "../../shared/gitChange";
import { toast } from "../session/uiStore";
import type { ActionLock } from "./BranchCommits";

type Loaded = Extract<GitStatusResult, { ok: true }>;

/** 쓰던 메시지이다. 패널을 닫거나 다른 대화를 보고 와도 남는다. 앱을 끄면 사라진다. */
const drafts = new Map<string, string>();

/** 충돌이 남았거나 브랜치가 없으면 터미널에서 먼저 정리해야 한다. */
export function canCommitHere({ branch, files }: Loaded): boolean {
  return branch !== null && !files.some((file) => isConflictStatus(file.status));
}

export function CommitForm({ cwd, status, git, lock, onChanged }: {
  cwd: string; /** 목록을 다시 읽는 동안에는 null 이다. */ status: Loaded | null;
  git: Pick<AkraBridge, "gitStageAll" | "gitCommit">; lock: ActionLock; onChanged(): void;
}) {
  const [message, setMessage] = useState(() => drafts.get(cwd) ?? "");
  const [error, setError] = useState<string | null>(null);
  // 다시 읽는 동안에도 칸을 그대로 둔다. 턴이 끝날 때마다 쓰던 자리를 잃으면 안 된다.
  const [shown, setShown] = useState(status);
  if (status && status !== shown) setShown(status);
  if (!shown || shown.files.length === 0 || !canCommitHere(shown)) return null;

  const staged = shown.files.filter((file) => stageState(file).staged).map((file) => file.path);
  const open = shown.files.filter((file) => stageState(file).unstaged && !file.directory).length;
  const write = (next: string) => {
    drafts.set(cwd, next);
    setMessage(next);
  };
  const run = async <T extends { ok: true }>(action: Promise<T | { ok: false; message: string }>, done: (result: T) => void) => {
    lock.setBusy(true);
    setError(null);
    try {
      const result = await action;
      if (result.ok) done(result);
      else setError(result.message);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      lock.setBusy(false);
      onChanged();
    }
  };
  const ready = !lock.busy && status !== null;
  const committable = ready && staged.length > 0 && message.trim().length > 0;
  const commit = () => committable && void run(git.gitCommit(cwd, message, staged), ({ shortSha }) => {
    write("");
    toast(`커밋했습니다 · ${shortSha}`);
  });
  return (
    <form className="work-form commit-form" data-testid="commit-form" onSubmit={(event) => { event.preventDefault(); commit(); }}>
      <textarea aria-label="커밋 메시지" placeholder="커밋 메시지" title="Ctrl+Enter (⌘Enter) 로 커밋" rows={2} value={message} readOnly={lock.busy} data-delivery-action="commit"
        onChange={(event) => write(event.target.value)}
        onKeyDown={(event) => { if (event.key !== "Enter" || !(event.ctrlKey || event.metaKey) || event.nativeEvent.isComposing) return;
          event.preventDefault(); commit(); }} />
      {error && <pre className="error" role="alert">{error}</pre>}
      <div className="publish-buttons">
        <button type="submit" className="button primary" disabled={!committable}>{staged.length > 0 ? `스테이지한 ${staged.length}개 커밋` : "커밋"}</button>
        {(open > 0 || staged.length > 0) && <button type="button" className="button" disabled={!ready} data-testid="git-stage-all"
          onClick={() => void run(git.gitStageAll(cwd, open > 0), ({ skipped }) => { if (skipped.length > 0) toast(`스테이지하지 않은 폴더: ${skipped.join(", ")}`); })}>
          {open > 0 ? `모두 스테이지 ${open}개` : "모두 스테이지 취소"}</button>}
      </div>
      {staged.length === 0 && <p className="muted">커밋할 파일을 먼저 스테이지하십시오.</p>}
    </form>
  );
}
