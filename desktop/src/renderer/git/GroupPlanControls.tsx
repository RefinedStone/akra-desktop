import { type ReactNode, useLayoutEffect, useState } from "react";
import { t } from "../../shared/i18n";
import { shortSha } from "./gitGraph";
import { protectionError } from "./protection";
import { groupDestination, type GitOperation, type GroupDestination } from "./gitOperations";

export const GROUP_DROP = "akra:group-base-drop";
export const DRAG_BRANCH = "application/x-akra-current-branch";
const LOCAL_ONLY = t("git.realignLocalOnly");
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
      if (!target || target.branch !== branch) throw new Error(t("git.destinationUnknown"));
      setPublish(target);
      setNote(t("git.publishAfter", { url: target.url, branch: target.branch, sha: shortSha(target.sha) }));
    } catch (error) {
      setNote(t("git.remoteUnchangedWhy", { reason: protectionError(error) }));
    } finally {
      setChecking(false);
    }
  }

  return (
    <>
      <Choice note={t("git.realignHint", { count: picks.length })}>
        <button type="button" disabled={unavailable} onClick={preview} data-testid="git-action-realign">{t("git.realign")}</button>
      </Choice>
      <Choice note={<span role="status">{note}</span>}>
        {publish
          ? <button type="button" onClick={() => { setPublish(undefined); setNote(LOCAL_ONLY); }}>{t("git.leaveRemote")}</button>
          : <button type="button" disabled={disabled || checking} onClick={() => void inspect()} data-testid="git-action-remote-check">{checking ? t("git.checkingRemote") : t("git.checkPublish")}</button>}
      </Choice>
      {order.length > 0 && order.length <= PICK_LIMIT && (
        <details className="git-rebase-order">
          <summary>{t("git.rebaseOrder")}</summary>
          <p className="muted">{t("git.rebaseHint")}</p>
          <ol aria-label={t("git.order")}>
            {order.map((sha, index) => (
              <li key={sha}>
                <code title={sha}>{shortSha(sha)}</code>{" "}
                <button type="button" disabled={unavailable || index === 0} aria-label={shortSha(sha) + ` ${t("git.moveUp")}`}
                  onClick={() => move(sha, -1)}>{t("git.up")}</button>{" "}
                <button type="button" disabled={unavailable || index === order.length - 1} aria-label={shortSha(sha) + ` ${t("git.moveDown")}`}
                  onClick={() => move(sha, 1)}>{t("git.down")}</button>
              </li>
            ))}
          </ol>
          <button type="button" disabled={unavailable}
            onClick={() => plan({ kind: "rebase", base, commits: order }, branch)} data-testid="git-action-rebase">{t("git.rebaseNow")}</button>
        </details>
      )}
    </>
  );
}
