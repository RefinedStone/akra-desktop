// git 작업의 화면이다 (plan 27 G3, plan 62): 계획, 결과 알림, 끝나지 않은 작업, 작업 기록. 계획과 요청은 `useGitPlan.ts` 와
// `useGitOperationLog.ts` 가 한다.
import { useEffect, useRef } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { openPanel } from "../session/uiStore";
import { fullTime, type GitWorktreeProgress, samePath } from "./gitGraph";
import { blockerText, canUndo, type GitOperationRecord, planSummary, recordStatus, recordTitle } from "./gitOperations";
import type { GitOperationLog, ResolveAction } from "./useGitOperationLog";
import type { GitPlan } from "./useGitPlan";

/** 계획과 그 실행 단추이다. 실행 전에 저장소는 그대로이다. */
export function PlanCard({ plan: { state, run, cancel }, isPushed, blockedBy }: { plan: GitPlan; isPushed(commit: string): boolean | null; /** 지금 실행하면 안 되는 까닭이다. 계획은 볼 수 있다. */ blockedBy: string | null }) {
  const card = useRef<HTMLElement>(null);
  // 중괄호가 필요하다: `scrollIntoView` 는 Promise 를 돌려주고, React 는 돌려받은 것을 정리 함수로 부른다.
  useEffect(() => { card.current?.scrollIntoView({ block: "nearest" }); }, [state]);
  if (state.phase === "idle") return null;
  if (state.phase === "planning") return <p className="muted">{t("git.planning", { title: state.title })}</p>;
  if (state.phase === "failed") return <p className="error" role="alert" data-testid="git-plan-error">{state.message}</p>;
  const { plan, title, stale, running } = state;
  return (
    <section className="git-plan" ref={card} aria-label={t("git.plan")} data-testid="git-plan">
      <strong>{title}</strong>
      {stale && <p className="error">{t("git.planChanged")}</p>}
      <ul>
        {planSummary(plan, isPushed).map((line) => <li key={line} data-testid="git-plan-line">{line}</li>)}
        {plan.blockers.map((blocker) => <li key={blocker.code} className="error" title={blocker.message} data-testid="git-plan-blocker">{blockerText(blocker, plan.operation.kind)}</li>)}
        {plan.blockers.length === 0 && blockedBy !== null && <li className="error">{blockedBy}</li>}
      </ul>
      <div className="git-buttons">
        <button type="button" className="primary" disabled={running || blockedBy !== null || plan.blockers.length > 0} onClick={run} data-testid="git-plan-run">{running ? t("git.runningNow") : t("git.run")}</button>
        <button type="button" disabled={running} onClick={cancel} data-testid="git-plan-cancel">{t("common.cancel")}</button>
      </div>
    </section>
  );
}

interface LogProps {
  log: GitOperationLog;
  cwd: string;
  /** 지금 저장소를 고치면 안 되는 까닭이다 (이 작업 트리의 턴이 실행 중이다). */
  busyReason: string | null;
}

/** 마지막 작업의 결과 한 줄이다. */
export function OperationNoticeLine({ log, cwd, busyReason }: LogProps) {
  const { notice, working, undo, dismiss } = log;
  if (notice === null) return null;
  const { record } = notice;
  return (
    <div className={`git-operation-notice${notice.failed ? " error" : ""}`} role="status" data-testid="git-operation-notice">
      <span>{notice.text}</span>
      {record !== null && canUndo(record, cwd) && <button type="button" disabled={working || busyReason !== null} title={busyReason ?? undefined} onClick={() => undo(record.opId)} data-testid="git-operation-undo">{t("common.undo")}</button>}
      <button type="button" className="icon-button" title={t("git.closeNotice")} aria-label={t("git.closeNotice")} onClick={dismiss}><Icon name="close" size={13} /></button>
    </div>
  );
}

const RESOLVABLE: readonly GitOperationRecord["operation"]["kind"][] = ["cherry_pick", "realign", "rebase", "merge"];
const RESOLVES: readonly { action: ResolveAction; label: string }[] = [{ action: "continue", label: t("git.continue") }, { action: "skip", label: t("git.skip") }, { action: "abort", label: t("git.abort") }];

/** 이 작업 트리에서 이어 가거나 중단할 수 있는 기록이다. */
const resolvable = (record: GitOperationRecord, cwd: string) =>
  RESOLVABLE.includes(record.operation.kind) && samePath(record.worktree, cwd) && (record.status === "paused" || record.status === "started");

function ResolveButtons({ record, log: { working, resolve }, busyReason }: { record: GitOperationRecord } & LogProps) {
  return RESOLVES.filter(({ action }) => record.operation.kind !== "merge" || action !== "skip").map(({ action, label }) => (
    <button key={action} type="button" disabled={working || busyReason !== null} title={busyReason ?? undefined} onClick={() => resolve(record.opId, action)}>{label}</button>
  ));
}

/** 끝나지 않은 일을 알리고, 이어 가는 단추를 같은 자리에 둔다. */
export function UnfinishedWork({ parts, progress, ...props }: { /** `unfinishedWork` 의 글들이다. */ parts: readonly string[]; progress: GitWorktreeProgress | null } & LogProps) {
  if (parts.length === 0) return null;
  const record = progress?.operation ? props.log.records.find((each) => resolvable(each, props.cwd)) : undefined;
  return (
    <section className="git-status-strip" role="status" data-testid="git-status-strip">
      <strong><Icon name="alert" size={14} /> {parts.join(" · ")}</strong>
      {progress?.operation && <>
        <p>{t(progress.conflictedFiles > 0 ? "git.fixConflicts" : "git.canContinue")}{!record && ` ${t("git.notByAkra")}`}</p>
        <div className="git-buttons">
          {progress.conflictedFiles > 0 && <button type="button" className="primary" onClick={() => openPanel("review")}>{t("git.showConflicts")}</button>}
          {record && <ResolveButtons record={record} {...props} />}
        </div>
      </>}
    </section>
  );
}

/** 이 저장소의 작업들이다. 새 것이 앞이다. 일지는 모든 작업 트리가 함께 쓴다. */
export function OperationLogView({ log, cwd, busyReason, onBack }: LogProps & { onBack(): void }) {
  const blocked = log.working || busyReason !== null;
  return (
    <section className="git-cover" aria-label={t("git.historyTitle")} data-testid="git-operation-log">
      <div className="git-cover-head"><button type="button" onClick={onBack}>{t("git.backToList")}</button><strong>{t("git.historyTitle")}</strong></div>
      <OperationNoticeLine log={log} cwd={cwd} busyReason={busyReason} />
      <ul>
        {log.records.map((record) => (
          <li key={record.opId} data-testid="git-operation-entry">
            <span className="git-operation-title" title={record.error ?? record.worktree}>{recordTitle(record)}</span>
            <span className="muted">{recordStatus(record)} · {fullTime(record.startedAt)}</span>
            {record.operation.kind === "realign" && record.operation.publish && record.status === "done" && record.undoneBy === null && samePath(record.worktree, cwd)
              && <button type="button" disabled={blocked} title={busyReason ?? undefined} onClick={() => log.publish(record.opId)}>{t("git.publishToo")}</button>}
            {resolvable(record, cwd) && <ResolveButtons record={record} log={log} cwd={cwd} busyReason={busyReason} />}
            {canUndo(record, cwd) && <button type="button" disabled={blocked} title={busyReason ?? undefined} onClick={() => log.undo(record.opId)}>{t("common.undo")}</button>}
          </li>
        ))}
      </ul>
    </section>
  );
}
