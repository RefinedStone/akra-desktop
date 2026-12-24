// 고른 커밋으로 하는 일이다. 지금 바로 쓸 만한 것만 한 줄에 두고, 전부는 "선택한 커밋 작업" 창에 묶는다. 창은 닫혀 있어도
// 그려 둔다: 브랜치 라벨을 줄에 놓는 끌기(`GROUP_DROP`)와 원격 확인의 결과가 창 안의 `GroupPlanControls` 에 있다.
import { useLayoutEffect, useRef } from "react";

import { command } from "../../shared/commands";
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
      {pickable && <button type="button" disabled={disabled} onClick={cherryPick}>고른 커밋 {picks.length}개 cherry-pick</button>}
      {firstBranch && <button type="button" disabled={disabled} onClick={() => choose(firstBranch.operation, null)}>체크아웃: {firstBranch.branch}</button>}
      {selectedStash && <button type="button" disabled={disabled} onClick={applyStash}>stash 적용</button>}
      <button type="button" title={command("graph-actions").title} onClick={show} data-testid="git-actions-more">다른 작업…</button>
    </div>
    <dialog className="dialog git-choices" aria-label={command("graph-actions").title} ref={dialog}>
      <header>
        <span><strong>{command("graph-actions").title}</strong> <code title={commit}>{shortSha(commit)}</code></span>
        <button type="button" onClick={() => dialog.current?.close()}>닫기</button>
      </header>
      <div className="git-choices-body">
        <p className="muted">고르면 계획을 먼저 보입니다. 저장소는 계획에서 "실행" 을 눌러야 바뀝니다.</p>
        <section>
          <h3>고른 커밋 {picks.length}개</h3>
          <Choice note={picks.length === 0 ? "먼저 그래프의 체크 상자로 커밋을 고르십시오." : pickable ? "현재 브랜치에 차례로 다시 적용합니다." : `한 번에 ${PICK_LIMIT}개까지 할 수 있습니다.`}>
            <button type="button" disabled={disabled || !pickable} onClick={cherryPick} data-testid="git-action-cherry-pick">cherry-pick</button>
          </Choice>
        </section>
        {reset && (
          <section>
            <h3>현재 브랜치 {reset.branch}</h3>
            <Choice note="이 커밋까지의 변경을 현재 브랜치에 합칩니다.">
              <button type="button" disabled={disabled} onClick={() => choose({ kind: "merge", source: commit }, reset.branch)} data-testid="git-action-merge">merge</button>
            </Choice>
            <GroupPlanControls key={JSON.stringify([cwd, reset.branch])} cwd={cwd} branch={reset.branch} base={commit} picks={picks} disabled={disabled} plan={choose} />
            <Choice note="브랜치를 이 커밋으로 옮깁니다. 뒤의 커밋은 브랜치에서 빠집니다.">
              <button type="button" data-danger disabled={disabled} onClick={() => choose(reset.operation, reset.branch)} data-testid="git-action-reset">여기로 reset ({reset.branch})</button>
            </Choice>
          </section>
        )}
        <section>
          <h3>작업 트리</h3>
          {checkoutBranches.map(({ operation, branch }) => (
            <Choice key={branch} note="작업 트리를 이 브랜치로 바꿉니다.">
              <button type="button" disabled={disabled} onClick={() => choose(operation, null)} data-testid="git-action-checkout-branch">체크아웃: {branch}</button>
            </Choice>
          ))}
          {checkoutCommit && (
            <Choice note="브랜치 없이 이 커밋의 파일을 봅니다.">
              <button type="button" disabled={disabled} onClick={() => choose(checkoutCommit, null)} data-testid="git-action-checkout-commit">이 커밋 체크아웃</button>
            </Choice>
          )}
          <Choice note="커밋하지 않은 변경을 치워 둡니다. 고른 커밋과는 관계가 없습니다.">
            <button type="button" disabled={disabled} onClick={() => choose({ kind: "stash_save" }, null)} data-testid="git-action-stash">stash 에 저장</button>
          </Choice>
          {selectedStash && (
            <Choice note="치워 둔 변경을 다시 가져옵니다. stash 는 남습니다.">
              <button type="button" disabled={disabled} onClick={applyStash}>stash 적용</button>
            </Choice>
          )}
        </section>
        {actions.movableBranches.length > 0 && (
          <section>
            <h3>다른 브랜치</h3>
            <Choice note="작업 트리의 파일은 바뀌지 않습니다.">
              <select value="" disabled={disabled} aria-label="이 커밋으로 옮길 브랜치" data-testid="git-action-move"
                onChange={(event) => event.target.value && choose({ kind: "move_branch", branch: event.target.value, target: commit }, null)}>
                <option value="">브랜치를 여기로 옮기기…</option>
                {actions.movableBranches.map((branch) => <option key={branch} value={branch}>{branch}</option>)}
              </select>
            </Choice>
          </section>
        )}
      </div>
    </dialog>
  </>;
}
