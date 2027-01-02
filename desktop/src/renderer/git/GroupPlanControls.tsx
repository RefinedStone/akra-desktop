import { type ReactNode, useLayoutEffect, useState } from "react";
import { t } from "../../shared/i18n";
import { shortSha } from "./gitGraph";
import { protectionError } from "./protection";
import { toast } from "../session/uiStore";
import type { Move } from "./branchDistance";
import { groupDestination, type GitOperation, type GroupDestination } from "./gitOperations";

export const GROUP_DROP = "akra:group-base-drop";
export const DRAG_BRANCH = "application/x-akra-current-branch";
const LOCAL_ONLY = t("git.realignLocalOnly");

/** 단추 하나와 그 뜻이다. */
function Choice({ note, children }: { note: ReactNode; children: ReactNode }) {
  return <div className="git-choice">{children}<span className="muted">{note}</span></div>;
}

type Props = {
  cwd: string;
  branch: string;
  base: string;
  move: Move;
  disabled: boolean;
  plan(operation: GitOperation): void;
};

export function GroupPlanControls({ cwd, branch, base, move, disabled, plan }: Props) {
  const [publish, setPublish] = useState<GroupDestination>();
  const [note, setNote] = useState(LOCAL_ONLY);
  const [checking, setChecking] = useState(false);
  const commits = "commits" in move ? move.commits : [];
  // 목록은 새 커밋이 앞이다. 적용은 오래된 커밋부터 한다.
  const [order, setOrder] = useState(() => commits.toReversed());
  const unavailable = disabled || checking || "reason" in move;

  function preview() {
    if ("reason" in move) toast(move.reason);
    else if (!unavailable) plan({ kind: "realign", base, commits: move.commits, ...(publish ? { publish } : {}) });
  }

  useLayoutEffect(() => {
    window.addEventListener(GROUP_DROP, preview);
    return () => window.removeEventListener(GROUP_DROP, preview);
  });

  function moveInOrder(sha: string, direction: -1 | 1) {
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
      <Choice note={"reason" in move ? move.reason : t("git.realignHint", { count: commits.length })}>
        <button type="button" disabled={unavailable} onClick={preview} data-testid="git-action-realign">{t("git.realign")}</button>
      </Choice>
      <Choice note={<span role="status">{note}</span>}>
        {publish
          ? <button type="button" onClick={() => { setPublish(undefined); setNote(LOCAL_ONLY); }}>{t("git.leaveRemote")}</button>
          : <button type="button" disabled={disabled || checking} onClick={() => void inspect()} data-testid="git-action-remote-check">{checking ? t("git.checkingRemote") : t("git.checkPublish")}</button>}
      </Choice>
      {order.length > 0 && (
        <details className="git-rebase-order">
          <summary>{t("git.rebaseOrder")}</summary>
          <p className="muted">{t("git.rebaseHint")}</p>
          <ol aria-label={t("git.order")}>
            {order.map((sha, index) => (
              <li key={sha}>
                <code title={sha}>{shortSha(sha)}</code>{" "}
                <button type="button" disabled={unavailable || index === 0} aria-label={`${shortSha(sha)} ${t("git.moveUp")}`}
                  onClick={() => moveInOrder(sha, -1)}>{t("git.up")}</button>{" "}
                <button type="button" disabled={unavailable || index === order.length - 1} aria-label={`${shortSha(sha)} ${t("git.moveDown")}`}
                  onClick={() => moveInOrder(sha, 1)}>{t("git.down")}</button>
              </li>
            ))}
          </ol>
          <button type="button" disabled={unavailable}
            onClick={() => plan({ kind: "rebase", base, commits: order })} data-testid="git-action-rebase">{t("git.rebaseNow")}</button>
        </details>
      )}
    </>
  );
}
