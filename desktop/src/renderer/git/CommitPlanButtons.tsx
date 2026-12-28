// 고른 커밋으로 하는 일이다. 지금 바로 쓸 만한 것만 한 줄에 두고, 전부는 "선택한 커밋 작업" 창에 묶는다. 창은 닫혀 있어도
// 그려 둔다: 브랜치 라벨을 줄에 놓는 끌기(`GROUP_DROP`)와 원격 확인의 결과가 창 안의 `GroupPlanControls` 에 있다.
import { useLayoutEffect, useRef } from "react";

import { command } from "../../shared/commands";
import { t } from "../../shared/i18n";
import type { CommitActions, GitOperation } from "./gitOperations";
import { Choice, GroupPlanControls, PICK_LIMIT } from "./GroupPlanControls";
import { shortSha } from "./gitGraph";
import { SHOW_COMMIT_ACTIONS } from "./openCommitActions";
import "./commitActions.css";

interface Props {
  readonly cwd: string;
  readonly picks: readonly string[];
  readonly commit: string;
  readonly disabled: boolean;
  readonly selectedStash: boolean;
  readonly actions: CommitActions;
  plan(operation: GitOperation, branch: string | null): void;
}

export function CommitPlanButtons({ cwd, picks, commit, disabled, selectedStash, actions, plan }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const show = () => { if (!dialog.current?.open) dialog.current?.showModal(); };
  useLayoutEffect(() => {
    const onShow = (event: Event) => {
      event.preventDefault();
      show();
    };
    window.addEventListener(SHOW_COMMIT_ACTIONS, onShow);
    return () => window.removeEventListener(SHOW_COMMIT_ACTIONS, onShow);
  }, []);
  const choose = (operation: GitOperation, branch: string | null) => {
    dialog.current?.close();
    plan(operation, branch);
  };
  const { reset, checkoutCommit, checkoutBranches: [firstBranch], checkoutBranches } = actions;
  const cherryPick = () => choose({ kind: "cherry_pick", commits: picks }, null);
  const applyStash = () => choose({ kind: "stash_apply", source: commit }, null);
  const pickable = picks.length > 0 && picks.length <= PICK_LIMIT;
  return <>
    <div className="git-action-buttons">
      {pickable && <button type="button" disabled={disabled} onClick={cherryPick}>{t("git.pickCommits", { count: picks.length })}</button>}
      {firstBranch && <button type="button" disabled={disabled} onClick={() => choose(firstBranch.operation, null)}>{t("git.checkoutNamed", { branch: firstBranch.branch })}</button>}
      {selectedStash && <button type="button" disabled={disabled} onClick={applyStash}>{t("git.applyStash")}</button>}
      <button type="button" title={command("graph-actions").title} onClick={show} data-testid="git-actions-more">{t("git.otherActions")}</button>
    </div>
    <dialog className="dialog git-choices" aria-label={command("graph-actions").title} ref={dialog}>
      <header>
        <span><strong>{command("graph-actions").title}</strong> <code title={commit}>{shortSha(commit)}</code></span>
        <button type="button" onClick={() => dialog.current?.close()}>{t("common.close")}</button>
      </header>
      <div className="git-choices-body">
        <p className="muted">{t("git.planFirst")}</p>
        <section>
          <h3>{t("git.pickedCommits", { count: picks.length })}</h3>
          <Choice note={picks.length === 0 ? t("git.pickFirst") : pickable ? t("git.pickHint") : t("git.pickLimit", { count: PICK_LIMIT })}>
            <button type="button" disabled={disabled || !pickable} onClick={cherryPick} data-testid="git-action-cherry-pick">cherry-pick</button>
          </Choice>
        </section>
        {reset && (
          <section>
            <h3>{t("git.currentBranchIs", { branch: reset.branch })}</h3>
            <Choice note={t("git.mergeHint")}>
              <button type="button" disabled={disabled} onClick={() => choose({ kind: "merge", source: commit }, reset.branch)} data-testid="git-action-merge">merge</button>
            </Choice>
            <GroupPlanControls key={JSON.stringify([cwd, reset.branch])} cwd={cwd} branch={reset.branch} base={commit} picks={picks} disabled={disabled} plan={choose} />
            <Choice note={t("git.resetHint")}>
              <button type="button" data-danger disabled={disabled} onClick={() => choose(reset.operation, reset.branch)} data-testid="git-action-reset">{t("git.resetHere", { branch: reset.branch })}</button>
            </Choice>
          </section>
        )}
        <section>
          <h3>{t("git.worktree")}</h3>
          {checkoutBranches.map(({ operation, branch }) => (
            <Choice key={branch} note={t("git.checkoutHint")}>
              <button type="button" disabled={disabled} onClick={() => choose(operation, null)} data-testid="git-action-checkout-branch">{t("git.checkoutNamed", { branch })}</button>
            </Choice>
          ))}
          {checkoutCommit && (
            <Choice note={t("git.detachHint")}>
              <button type="button" disabled={disabled} onClick={() => choose(checkoutCommit, null)} data-testid="git-action-checkout-commit">{t("git.checkoutCommit")}</button>
            </Choice>
          )}
          <Choice note={t("git.stashHint")}>
            <button type="button" disabled={disabled} onClick={() => choose({ kind: "stash_save" }, null)} data-testid="git-action-stash">{t("git.saveStash")}</button>
          </Choice>
          {selectedStash && (
            <Choice note={t("git.applyStashHint")}>
              <button type="button" disabled={disabled} onClick={applyStash}>{t("git.applyStash")}</button>
            </Choice>
          )}
        </section>
        {actions.movableBranches.length > 0 && (
          <section>
            <h3>{t("git.otherBranch")}</h3>
            <Choice note={t("git.filesUnchanged")}>
              <select value="" disabled={disabled} aria-label={t("git.branchToMove")} data-testid="git-action-move"
                onChange={(event) => event.target.value && choose({ kind: "move_branch", branch: event.target.value, target: commit }, null)}>
                <option value="">{t("git.moveBranchHere")}</option>
                {actions.movableBranches.map((branch) => <option key={branch} value={branch}>{branch}</option>)}
              </select>
            </Choice>
          </section>
        )}
      </div>
    </dialog>
  </>;
}
