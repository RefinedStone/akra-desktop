// PR 을 받는 브랜치나 브랜치 없는 커밋에서 일하고 있으면, 하던 일을 새 브랜치로 옮긴다. 커밋 칸 앞에 있다.
import { useState } from "react";

import type { AkraBridge } from "../../shared/bridge";
import { toast } from "../session/uiStore";
import type { ActionLock } from "./BranchCommits";
import type { LoadedSummary } from "./branchPublish";

export function NewBranch({ cwd, summary, git, lock, onDone }: {
  cwd: string; summary: LoadedSummary; git: Pick<AkraBridge, "gitNewBranch">; lock: ActionLock; onDone(moved: boolean): void;
}) {
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const { branch, headOid, hasUnpushedCommits, remoteAhead } = summary;
  if (!headOid) return null;
  const restore = branch !== null && hasUnpushedCommits === true && !remoteAhead;
  const ready = !lock.busy && name.trim().length > 0;
  const move = () => {
    const target = name.trim();
    lock.setBusy(true);
    setError(null);
    git.gitNewBranch(cwd, { name: target, from: branch, headOid, restore }).then(
      (result) => {
        if (!result.ok) { setError(result.message); return false; }
        toast(`${target} 브랜치로 옮겼습니다.${result.restored ? ` ${branch} 는 origin/${branch} 로 되돌렸습니다.` : restore ? ` ${branch} 는 되돌리지 않았습니다.` : ""}${
          result.warning ? ` git 의 경고: ${result.warning}` : ""}`);
        return true;
      },
      (failure: unknown) => { setError(failure instanceof Error ? failure.message : String(failure)); return false; },
    ).then(onDone).finally(() => lock.setBusy(false));
  };
  return (
    <form className="work-form commit-form" data-testid="new-branch" onSubmit={(event) => { event.preventDefault(); if (ready) move(); }}>
      <p className="muted">{branch === null ? "지금은 브랜치가 없습니다. 여기서 새 브랜치를 만들어야 커밋할 수 있습니다."
        : `${branch} 는 PR 을 받는 브랜치입니다. 하던 일을 새 브랜치로 옮기면 PR 을 만들 수 있습니다.${
          !hasUnpushedCommits ? "" : restore ? ` push 전 커밋도 옮기고, ${branch} 는 origin/${branch} 로 되돌립니다.` : " push 전 커밋도 옮깁니다."}`}</p>
      <div className="publish-buttons">
        <input aria-label="새 브랜치 이름" placeholder="새 브랜치 이름 (예: fix/login)" spellCheck={false} maxLength={200} value={name} readOnly={lock.busy}
          data-delivery-action="branch" onChange={(event) => { setName(event.target.value); setError(null); }} />
        <button type="submit" className="button" disabled={!ready}>새 브랜치로 옮기기</button>
      </div>
      {error && <p className="error" role="alert">{error}</p>}
    </form>
  );
}
