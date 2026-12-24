import { type ReactNode, useLayoutEffect, useState } from "react";
import { shortSha } from "./gitGraph";
import { protectionError } from "./protection";
import { groupDestination, type GitOperation, type GroupDestination } from "./gitOperations";

export const GROUP_DROP = "akra:group-base-drop";
export const DRAG_BRANCH = "application/x-akra-current-branch";
const LOCAL_ONLY = "base 다시 맞추기는 로컬만 바꿉니다. 원격에도 반영하려면 먼저 확인하십시오.";
/** Gateway 가 한 번에 받는 커밋의 최댓값이다. */
export const PICK_LIMIT = 32;

/** 단추 하나와 그 뜻이다. */
export function Choice({ note, children }: { note: ReactNode; children: ReactNode }) {
  return <div className="git-choice">{children}<span className="muted">{note}</span></div>;
}

type Props = {
  cwd: string;
  branch: string;
  base: string;
  picks: readonly string[];
  disabled: boolean;
  plan(operation: GitOperation, branch: string): void;
};

export function GroupPlanControls({ cwd, branch, base, picks, disabled, plan }: Props) {
  const [publish, setPublish] = useState<GroupDestination>();
  const [note, setNote] = useState(LOCAL_ONLY);
  const [checking, setChecking] = useState(false);
  const [order, setOrder] = useState(picks);
  const unavailable = disabled || checking || picks.length > PICK_LIMIT;

  function preview() {
    if (!unavailable) plan({ kind: "realign", base, commits: picks, ...(publish ? { publish } : {}) }, branch);
  }

  useLayoutEffect(() => {
    window.addEventListener(GROUP_DROP, preview);
    return () => window.removeEventListener(GROUP_DROP, preview);
  });

  function move(sha: string, direction: -1 | 1) {
    setOrder((previous) => {
      const index = previous.indexOf(sha);
      const destination = index + direction;
      if (index < 0 || destination < 0 || destination >= previous.length) return previous;
      const next = [...previous];
      next.splice(index, 1);
      next.splice(destination, 0, sha);
      return next;
    });
  }

  async function inspect() {
    setChecking(true);
    setPublish(undefined);
    try {
      const raw = await window.akra.gitOperator(cwd, "group-preview", branch);
      const target = groupDestination(JSON.parse(raw));
      if (!target || target.branch !== branch) throw new Error("목적지를 확인할 수 없습니다.");
      setPublish(target);
      setNote(`로컬을 끝낸 뒤에 ${target.url} 의 ${target.branch} (${shortSha(target.sha)}) 를 덮어쓸 수 있습니다. 그때 시스템 창이 다시 묻습니다.`);
    } catch (error) {
      setNote("원격은 바꾸지 않습니다. " + protectionError(error));
    } finally {
      setChecking(false);
    }
  }

  return (
    <>
      <Choice note={`브랜치를 이 커밋으로 옮기고, 고른 커밋 ${picks.length}개를 그 위에 다시 적용합니다.`}>
        <button type="button" disabled={unavailable} onClick={preview} data-testid="git-action-realign">base 다시 맞추기</button>
      </Choice>
      <Choice note={<span role="status">{note}</span>}>
        {publish
          ? <button type="button" onClick={() => { setPublish(undefined); setNote(LOCAL_ONLY); }}>원격은 그대로 두기</button>
          : <button type="button" disabled={disabled || checking} onClick={() => void inspect()} data-testid="git-action-remote-check">{checking ? "원격 확인 중…" : "원격에도 반영할지 확인"}</button>}
      </Choice>
      {order.length > 0 && order.length <= PICK_LIMIT && (
        <details className="git-rebase-order">
          <summary>순서를 정해 rebase</summary>
          <p className="muted">고른 커밋만 이 커밋의 위에 이 순서로 적용합니다. 로컬만 바꿉니다.</p>
          <ol aria-label="커밋 적용 순서">
            {order.map((sha, index) => (
              <li key={sha}>
                <code title={sha}>{shortSha(sha)}</code>{" "}
                <button type="button" disabled={unavailable || index === 0} aria-label={shortSha(sha) + " 위로 이동"}
                  onClick={() => move(sha, -1)}>위로</button>{" "}
                <button type="button" disabled={unavailable || index === order.length - 1} aria-label={shortSha(sha) + " 아래로 이동"}
                  onClick={() => move(sha, 1)}>아래로</button>
              </li>
            ))}
          </ol>
          <button type="button" disabled={unavailable}
            onClick={() => plan({ kind: "rebase", base, commits: order }, branch)} data-testid="git-action-rebase">이 순서로 rebase</button>
        </details>
      )}
    </>
  );
}
