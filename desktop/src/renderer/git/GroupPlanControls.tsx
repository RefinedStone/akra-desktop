import { useLayoutEffect, useState } from "react";
import { shortSha } from "./gitGraph";
import { groupDestination, type GitOperation, type GroupDestination } from "./gitOperations";

export const GROUP_DROP = "akra:group-base-drop";
export const DRAG_BRANCH = "application/x-akra-current-branch";
const LOCAL_ONLY = "로컬 변경만 계획합니다. 원격 push 단계는 제외합니다.";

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
  const unavailable = disabled || checking || picks.length > 32;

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
      setNote("추가 확인 후에만 원격에 반영합니다: " + target.url + " " + target.branch + " @ " + target.sha);
    } catch (error) {
      setNote("원격 단계 제외: " + (error instanceof Error ? error.message : String(error)));
    } finally {
      setChecking(false);
    }
  }

  return (
    <div className="git-action-buttons git-group-plan">
      <button type="button" disabled={unavailable} onClick={preview}>이 커밋을 새 base로 계획</button>
      {order.length > 0 && order.length <= 32 && (
        <details>
          <summary>대화형 rebase</summary>
          <p className="muted">선택한 커밋만 새 base에 이 순서로 적용합니다.</p>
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
            onClick={() => plan({ kind: "rebase", base, commits: order }, branch)}>이 순서로 로컬 rebase 계획</button>
        </details>
      )}
      <button type="button" disabled={disabled || checking} onClick={() => void inspect()}>원격 단계 검토</button>
      {publish && <button type="button" onClick={() => { setPublish(undefined); setNote(LOCAL_ONLY); }}>로컬만</button>}
      <small className="muted" role="status">{note}</small>
    </div>
  );
}
