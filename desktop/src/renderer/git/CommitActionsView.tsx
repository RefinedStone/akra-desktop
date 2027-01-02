// 고른 커밋으로 하는 일이다 (plan 62). 지금 쓸 만한 것은 단추이고 나머지는 "다른 작업" 메뉴이다. 누르면 계획을 먼저 보인다. 순서와
// 원격을 정해 옮기는 창은 닫혀 있어도 그려 둔다: 브랜치 라벨을 줄에 놓는 끌기(`GROUP_DROP`)를 그 안의 `GroupPlanControls` 가 받는다.
import { useEffect, useMemo, useRef } from "react";

import { t } from "../../shared/i18n";
import { copyText } from "../conversation/copyText";
import { MenuItem, PopMenu } from "../design/PopMenu";
import { commitsToMove, inHistoryOf } from "./branchDistance";
import { type GitGraphRow, type LoadedGitGraph, shortSha } from "./gitGraph";
import { commitActions, type GitOperation, PICK_LIMIT } from "./gitOperations";
import { GroupPlanControls } from "./GroupPlanControls";
import { SHOW_COMMIT_ACTIONS } from "./openCommitActions";
import type { GitPlan } from "./useGitPlan";
import "./commitActions.css";

interface Props {
  cwd: string;
  graph: LoadedGitGraph;
  /** 거리를 셀 줄이다. 숨긴 줄이 있으면 비어 있다. */
  history: readonly GitGraphRow[];
  commit: string;
  /** "여러 개 고르기" 로 고른 커밋이다. 옮기기와 가져오기가 이것을 쓴다. */
  picks: readonly string[];
  disabled: boolean;
  /** 계획을 읽는 동안 가린다. 확인한 원격은 남는다. */
  hidden: boolean;
  ask: GitPlan["ask"];
}

export function CommitActionsView({ cwd, graph: { refs, rows, head, worktrees }, history, commit, picks, disabled, hidden, ask }: Props) {
  const tools = useRef<HTMLDivElement>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  const actions = useMemo(() => commitActions(commit, refs, head, worktrees), [commit, refs, head, worktrees]);
  const mine = useMemo(() => inHistoryOf(history, commit, head), [history, commit, head]);
  const move = useMemo(() => commitsToMove(picks.length > 0 ? rows : history, head ?? "", commit, picks), [rows, history, head, commit, picks]);
  useEffect(() => {
    const show = (event: Event) => {
      event.preventDefault();
      tools.current?.querySelector<HTMLElement>('[data-testid="git-actions-more"]')?.click();
    };
    window.addEventListener(SHOW_COMMIT_ACTIONS, show);
    return () => window.removeEventListener(SHOW_COMMIT_ACTIONS, show);
  }, []);

  const { reset, checkoutBranches, checkoutCommit, movableBranches } = actions;
  const stash = refs.some((ref) => ref.kind === "stash" && ref.target === commit);
  const merges = (rows.find((row) => row.id === commit)?.parents.length ?? 0) > 1;
  const where = reset?.branch ?? t("git.thisPlace");
  const plan = (operation: GitOperation, title: string) => () => { dialog.current?.close(); ask("commit", operation, title); };
  const moveTitle = picks.length > 0 ? t("git.pickedOnto", { count: picks.length }) : t("git.ownOnto");
  const resetPlan = reset && plan(reset.operation, t("git.resetTitle", { branch: where }));
  return (
    <div className="git-buttons" ref={tools} hidden={hidden} data-testid="git-commit-tools">
      {picks.length > 0 && picks.length <= PICK_LIMIT && <button type="button" disabled={disabled} onClick={plan({ kind: "cherry_pick", commits: picks }, t("git.pickTitle", { branch: where, count: picks.length }))}>{t("git.pickCommits", { count: picks.length })}</button>}
      {stash && <button type="button" disabled={disabled} onClick={plan({ kind: "stash_apply", source: commit }, t("git.bringBackTitle"))}>{t("git.bringBack")}</button>}
      {!stash && !mine && !merges && head !== null && <button type="button" disabled={disabled} onClick={plan({ kind: "cherry_pick", commits: [commit] }, t("git.pickOneTitle", { branch: where }))} data-testid="git-action-cherry-pick">{t("git.pickOne")}</button>}
      {!stash && !mine && reset && <button type="button" disabled={disabled} onClick={plan({ kind: "merge", source: commit }, t("git.mergeHereTitle", { branch: where }))} data-testid="git-action-merge">{t("git.mergeHere")}</button>}
      {checkoutBranches.map(({ operation, branch }) => <button key={branch} type="button" disabled={disabled} onClick={plan(operation, t("git.checkoutNamed", { branch }))} data-testid="git-action-checkout-branch">{t("git.checkoutNamed", { branch })}</button>)}
      <PopMenu name={t("git.otherActions")} label icon="more" testId="git-actions-more">{(close) => <>
        <MenuItem onClick={() => { close(); copyText(commit, t("git.shaCopied")); }}>{t("git.copySha")}</MenuItem>
        {checkoutCommit && <MenuItem disabled={disabled} testId="git-action-checkout-commit" onClick={() => { close(); plan(checkoutCommit, t("git.viewFilesTitle"))(); }}>{t("git.viewFiles")}</MenuItem>}
        {reset && "commits" in move && <MenuItem disabled={disabled} testId="git-action-move" onClick={() => { close(); plan({ kind: "realign", base: commit, commits: move.commits }, `${where} · ${moveTitle}`)(); }}>{moveTitle}</MenuItem>}
        {reset && <MenuItem disabled={disabled} testId="git-action-arrange" onClick={() => { close(); dialog.current?.showModal(); }}>{t("git.arrange")}</MenuItem>}
        {movableBranches.map((branch) => <MenuItem key={branch} disabled={disabled} onClick={() => { close(); plan({ kind: "move_branch", branch, target: commit }, t("git.moveBranchHere", { branch }))(); }}>{t("git.moveBranchHere", { branch })}</MenuItem>)}
        {/* 커밋을 버릴 수 있는 일은 맨 뒤에 둔다. */}
        {resetPlan && <MenuItem disabled={disabled} testId="git-action-reset" onClick={() => { close(); resetPlan(); }}>{t("git.resetHere", { branch: where })}</MenuItem>}
      </>}</PopMenu>
      {reset && (
        <dialog className="dialog git-choices" aria-label={t("git.ontoThis")} ref={dialog}>
          <header>
            <span><strong>{t("git.ontoThis")}</strong> {reset.branch} · <code title={commit}>{shortSha(commit)}</code></span>
            <button type="button" onClick={() => dialog.current?.close()}>{t("common.close")}</button>
          </header>
          <div className="git-choices-body">
            <p className="muted">{t("git.planFirst")}</p>
            <GroupPlanControls key={JSON.stringify([cwd, reset.branch, move])} cwd={cwd} branch={reset.branch} base={commit} move={move} disabled={disabled}
              plan={(operation) => plan(operation, `${where} · ${moveTitle}`)()} />
          </div>
        </dialog>
      )}
    </div>
  );
}
