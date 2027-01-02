// PR 을 받는 브랜치나 브랜치 없는 커밋에서 일하고 있으면, 하던 일을 새 브랜치로 옮긴다. 커밋 칸 앞에 있다.
import { useState } from "react";

import type { AkraBridge } from "../../shared/bridge";
import { t } from "../../shared/i18n";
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
        toast([t("conversation.branchMoved", { branch: target }), result.restored ? t("conversation.branchRestored", { branch: branch! }) : restore && t("conversation.branchNotRestored", { branch: branch! }),
          result.warning && t("conversation.gitWarning", { warning: result.warning })].filter(Boolean).join(" "));
        return true;
      },
      (failure: unknown) => { setError(failure instanceof Error ? failure.message : String(failure)); return false; },
    ).then(onDone).finally(() => lock.setBusy(false));
  };
  return (
    <form className="work-form commit-form" data-testid="new-branch" onSubmit={(event) => { event.preventDefault(); if (ready) move(); }}>
      <p className="muted">{branch === null ? t("conversation.noBranch")
        : [t("conversation.protectedBranch", { branch }),
          hasUnpushedCommits && (restore ? t("conversation.movesAndRestores", { branch }) : t("conversation.movesCommits"))].filter(Boolean).join(" ")}</p>
      <div className="publish-buttons">
        <input aria-label={t("conversation.newBranchName")} placeholder={t("conversation.newBranchExample")} spellCheck={false} maxLength={200} value={name} readOnly={lock.busy}
          data-delivery-action="branch" onChange={(event) => { setName(event.target.value); setError(null); }} />
        <button type="submit" className="button" disabled={!ready}>{t("conversation.moveToNewBranch")}</button>
      </div>
      {error && <p className="error" role="alert">{error}</p>}
    </form>
  );
}
