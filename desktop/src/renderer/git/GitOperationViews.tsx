// git 작업의 화면이다 (plan 27 G3): 고른 커밋의 작업 단추, 계획, 결과 알림, 작업 기록.
// 단추는 계획을 읽는다. 저장소는 "실행"을 눌러야 바뀐다. Gateway 는 계획 뒤에 저장소가 바뀌었으면 실행하지 않고 새
// 계획을 준다. 끝난 작업은 알림과 작업 기록에서 되돌린다.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { t } from "../../shared/i18n";
import { CommitPlanButtons } from "./CommitPlanButtons";
import { protectionError } from "./protection";
import type { GatewayRequest } from "../work/notionHub";
import { fullTime, type GitRef, type GitWorktree } from "./gitGraph";
import {
  blockerText,
  canUndo,
  commitActions,
  executePlan,
  fetchOperations,
  fetchPlan,
  type GitOperation,
  type GitOperationOutcome,
  type GitOperationPlan,
  type GitOperationRecord,
  noticeFrom,
  type OperationNotice,
  outcomeFrom,
  operationTitle,
  planSummary,
  recordStatus,
  recordTitle,
  undoOperation,
} from "./gitOperations";

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export interface GitOperationLog {
  records: GitOperationRecord[];
  notice: OperationNotice | null;
  /** 되돌리기나 실행이 도는 중이다. */
  working: boolean;
  /** 실행의 결과를 받는다: 알림을 쓰고, 기록을 다시 읽고, 그래프를 다시 읽게 한다. */
  finished(outcome: GitOperationOutcome, undo?: boolean): void;
  undo(opId: string): void;
  dismiss(): void;
}

/** 저장소의 작업 기록과 마지막 결과이다. 폴더가 바뀌면 다시 읽는다. `onChanged` 는 저장소가 바뀌었을 때 부른다. */
export function useGitOperationLog(request: GatewayRequest, cwd: string | null, onChanged: () => void): GitOperationLog {
  const [records, setRecords] = useState<GitOperationRecord[]>([]);
  const [notice, setNotice] = useState<OperationNotice | null>(null);
  const [working, setWorking] = useState(false);
  // 늦게 온 답이 다른 폴더의 화면을 덮지 않게 한다.
  const shownCwd = useRef(cwd);
  shownCwd.current = cwd;

  const reload = useCallback(() => {
    if (!cwd) return;
    // 기록을 읽지 못해도 그래프는 쓸 수 있다. 옛 Gateway 에는 이 메서드가 없다.
    fetchOperations(request, cwd).then(
      (loaded) => shownCwd.current === cwd && setRecords(loaded),
      () => undefined,
    );
  }, [request, cwd]);

  useEffect(() => {
    setRecords([]);
    setNotice(null);
    reload();
  }, [reload]);

  const finished = useCallback(
    (outcome: GitOperationOutcome, undo = false) => {
      setNotice(noticeFrom(outcome, undo));
      reload();
      if (outcome.status === "done" || outcome.status === "paused" || outcome.status === "failed") onChanged();
    },
    [reload, onChanged],
  );

  const undo = useCallback(
    (opId: string) => {
      if (!cwd) return;
      setWorking(true);
      undoOperation(request, cwd, opId)
        .then(
          (outcome) => shownCwd.current === cwd && finished(outcome, true),
          (error: unknown) => shownCwd.current === cwd && setNotice({ text: t("git.undoFailed", { reason: errorText(error) }), failed: true, record: null }),
        )
        .finally(() => setWorking(false));
    },
    [request, cwd, finished],
  );

  return { records, notice, working, finished, undo, dismiss: useCallback(() => setNotice(null), []) };
}

/** 마지막 결과의 알림과 작업 기록이다. 패널의 머리 아래에 있다. */
export function OperationLogView({ request, log, cwd, busyReason }: { request: GatewayRequest; log: GitOperationLog; cwd: string; busyReason: string | null }) {
  const { records, notice, working } = log;
  const [resolving, setResolving] = useState(false);
  const [publicationNote,setPublicationNote]=useState("");
  const [resolutionError, setResolutionError] = useState("");
  const blocked = resolving || working || busyReason !== null;
  const resolve = async (opId: string, action: "continue" | "skip" | "abort") => {
    setResolving(true); setResolutionError("");
    try { log.finished(outcomeFrom(await request("akra/git/resolvePick", { cwd, opId, action }))); }
    catch (error) { setResolutionError(errorText(error)); }
    finally { setResolving(false); }
  };
  if (notice === null && records.length === 0) return null;
  return (
    <div className="git-operations">
      {notice !== null && (
        <div className={`git-operation-notice${notice.failed ? " error" : ""}`} role="status" data-testid="git-operation-notice">
          <span>{notice.text}</span>
          {notice.record !== null && canUndo(notice.record, cwd) && (
            <button type="button" disabled={blocked} title={busyReason ?? undefined} onClick={() => log.undo(notice.record!.opId)} data-testid="git-operation-undo">
              {t("common.undo")}
            </button>
          )}
          <button type="button" onClick={log.dismiss} aria-label={t("git.closeNotice")}>
            {t("common.close")}
          </button>
        </div>
      )}
      {publicationNote && <p role="status">{publicationNote}</p>}
      {resolutionError && <p role="alert">{resolutionError}</p>}
      {records.length > 0 && (
        <details className="git-operation-log" data-testid="git-operation-log">
          <summary>{t("git.history", { count: records.length })}</summary>
          <ul>
            {records.map((record) => (
              <li key={record.opId} data-testid="git-operation-entry">
                <span className="git-operation-title" title={record.error ?? record.worktree}>
                  {recordTitle(record)}
                </span>
                <span className="muted">
                  {recordStatus(record)} · {fullTime(record.startedAt)}
                </span>
                {record.operation.kind==="realign" && record.operation.publish && record.status==="done" && !record.undoneBy && record.worktree===cwd && <button disabled={blocked} onClick={async()=>{setResolving(true);try{await window.akra.gitOperator(cwd,"group-publish",record.opId);setPublicationNote(t("git.publishedToo"));}catch(e){setPublicationNote(`${t("git.publishUnknown")} `+protectionError(e));}finally{setResolving(false);}}}>{t("git.publishToo")}</button>}
                {(record.operation.kind === "cherry_pick" || record.operation.kind === "realign" || record.operation.kind === "rebase" || record.operation.kind === "merge")
                  && record.worktree === cwd && (record.status === "paused" || record.status === "started")
                  && ([["continue", t("git.continue")], ["skip", t("git.skip")], ["abort", t("git.abort")]] as const)
                    .filter(([action]) => record.operation.kind !== "merge" || action !== "skip")
                    .map(([action, label]) => <button type="button" key={action} disabled={blocked} onClick={() => void resolve(record.opId, action)}>{label}</button>)}
                {canUndo(record, cwd) && (
                  <button type="button" disabled={blocked} title={busyReason ?? undefined} onClick={() => log.undo(record.opId)}>
                    {t("common.undo")}
                  </button>
                )}
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}

type PlanState = { phase: "idle" } | { phase: "planning"; title: string } | { phase: "planned"; plan: GitOperationPlan; stale: boolean; running: boolean } | { phase: "failed"; message: string };

export interface CommitActionsProps {
  picks: readonly string[];
  request: GatewayRequest;
  cwd: string;
  commit: string;
  refs: readonly GitRef[];
  head: string | null;
  worktrees: readonly GitWorktree[];
  /** 지금 실행하면 안 되는 이유이다 (이 스레드의 턴이 실행 중이다). 계획은 볼 수 있다. */
  busyReason: string | null;
  log: GitOperationLog;
  /** 보이는 계획이 바뀌면 부른다. 계획이 닫히면 `null` 이다. 그래프가 결과를 점선으로 그린다. */
  onPreview(plan: GitOperationPlan | null): void;
}

/** 고른 커밋의 작업 단추와 계획이다. 커밋이 바뀌면 부모가 `key` 로 새로 만든다. */
export function CommitActionsView({ picks, request, cwd, commit, refs, head, worktrees, busyReason, log, onPreview }: CommitActionsProps) {
  const actions = useMemo(() => commitActions(commit, refs, head, worktrees), [commit, refs, head, worktrees]);
  const [state, setState] = useState<PlanState>({ phase: "idle" });
  const previewed = state.phase === "planned" ? state.plan : null;
  useEffect(() => {
    onPreview(previewed);
    return () => onPreview(null);
  }, [previewed, onPreview]);
  // 계획을 읽는 사이에 다른 작업을 고르면 앞의 답을 버린다.
  const asked = useRef(0);

  const plan = (operation: GitOperation, branch: string | null) => {
    const current = ++asked.current;
    setState({ phase: "planning", title: operationTitle(operation, branch) });
    fetchPlan(request, cwd, operation).then(
      (loaded) => current === asked.current && setState({ phase: "planned", plan: loaded, stale: false, running: false }),
      (error: unknown) => current === asked.current && setState({ phase: "failed", message: errorText(error) }),
    );
  };

  const run = (planned: GitOperationPlan) => {
    const current = ++asked.current;
    setState({ phase: "planned", plan: planned, stale: false, running: true });
    executePlan(request, cwd, planned).then(
      (outcome) => {
        if (current !== asked.current) return;
        // 저장소가 계획과 다르다. 고치지 않았다. 새 계획을 보이고 다시 정하게 한다.
        if (outcome.status === "stale") {
          setState({ phase: "planned", plan: outcome.plan, stale: true, running: false });
          return;
        }
        setState({ phase: "idle" });
        log.finished(outcome);
      },
      (error: unknown) => current === asked.current && setState({ phase: "failed", message: errorText(error) }),
    );
  };

  // 실행 중에는 다른 작업을 고르지 못한다. 고르면 실행의 답을 버리게 되고, 저장소는 이미 바뀌었다.
  const running = state.phase === "planned" && state.running;
  const nothing = actions.reset === null && actions.checkoutBranches.length === 0 && actions.checkoutCommit === null && actions.movableBranches.length === 0;
  if (nothing) return null;
  return (
    <div className="git-actions">
      <CommitPlanButtons cwd={cwd} picks={picks} actions={actions} disabled={running || log.working} commit={commit} plan={plan}
        selectedStash={refs.some((ref) => ref.kind === "stash" && ref.target === commit)} />
      {state.phase === "planning" && <p className="muted">{t("git.planning", { title: state.title })}</p>}
      {state.phase === "failed" && (
        <p className="error" data-testid="git-plan-error">
          {state.message}
        </p>
      )}
      {state.phase === "planned" && (
        <div className="git-plan" data-testid="git-plan">
          <strong>{operationTitle(state.plan.operation, state.plan.branch)}</strong>
          {state.stale && <p className="error">{t("git.planChanged")}</p>}
          <ul>
            {planSummary(state.plan).map((line) => (
              <li key={line} data-testid="git-plan-line">
                {line}
              </li>
            ))}
            {state.plan.blockers.map((blocker) => (
              <li key={blocker.code} className="error" title={blocker.message} data-testid="git-plan-blocker">
                {blockerText(blocker)}
              </li>
            ))}
            {state.plan.blockers.length === 0 && busyReason !== null && <li className="error">{busyReason}</li>}
          </ul>
          <div className="git-action-buttons">
            <button type="button" className="primary" disabled={state.running || log.working || busyReason !== null || state.plan.blockers.length > 0} onClick={() => run(state.plan)} data-testid="git-plan-run">
              {state.running ? t("git.runningNow") : t("git.run")}
            </button>
            <button type="button" disabled={state.running} onClick={() => setState({ phase: "idle" })} data-testid="git-plan-cancel">
              {t("common.cancel")}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
