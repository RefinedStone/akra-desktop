// Akra 패널이다 (plan 18 K3-6, plan 61). 열린 스레드의 저장소에서 사람을 기다리는 것부터 보인다: 확인할 것, 하는 중, 다음 작업.
// 병렬 실행은 늘 아래 막대에 있다. 풀의 실행·중단은 명시적인 커널 명령으로 요청하고 적용 상태는 커널에서 읽는다.
import { useState, type ReactNode } from "react";

import { t } from "../../shared/i18n";
import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import { usePendingReference } from "../session/akraReferences";
import { useDesktopStore } from "../session/desktopStore";
import { toast } from "../session/uiStore";
import { folderName } from "../sidebar/threadStatus";
import { akraWork, type AkraLook, type AkraWork, type LookTarget } from "./akraLooks";
import type { KernelView, PrCreationOfferDecision, PrCreationOfferOutcome } from "./kernelConnection";
import { parallelNotice, parallelTrouble } from "./parallelNotice";
import { PrCreationOfferActions } from "./PrCreationOfferActions";
import type { PlanningState, PlanningTask } from "./protocol";
import { criteriaSummary, TaskEvidenceView, type TaskEvidenceActions, type TaskEvidenceViewProps } from "./TaskEvidenceView";
import { TASK_STATUS_LABEL } from "./taskList";
import { MERGE_STEP, PR_VALIDATION_PHASE, PR_VALIDATION_STATE, WORKER_STEP } from "./workerStatus";
import "./taskEditor.css";
import "./kernelPanel.css";

const PLANNING_STATUS: Record<PlanningState["status"], string | null> = {
  uninitialized: t("kernel.noTaskList"),
  invalid: t("kernel.taskListUnreadable"),
  ready_without_task: t("kernel.noTaskToRun"),
  // 아래 목록이 답이다.
  ready_with_task: null,
};

interface PanelActions {
  onOpenThread(threadId: string): void;
  /** 작업을 주면 그 작업을 연다. */
  onEditTasks?(taskId?: string): void;
  /** 현황판과 같은 곳을 연다. */
  onOpenItem(item: AttentionItem): void;
  onDecidePrCreationOffer(item: AttentionItem, decision: PrCreationOfferDecision): Promise<PrCreationOfferOutcome>;
}

/** 펼친 완료 기준이다. 줄이 "확인할 것" 으로 옮겨 가도 펼친 채로 둔다. */
interface CriteriaView extends Omit<TaskEvidenceViewProps, "taskId"> {
  opened: ReadonlySet<string>;
  onToggle(taskId: string): void;
}

function CriteriaBody({ taskId, criteria }: { taskId: string | null | undefined; criteria: CriteriaView }) {
  if (!taskId || !criteria.opened.has(taskId) || !criteriaSummary(criteria, taskId)) return null;
  const { opened: _opened, onToggle: _onToggle, ...view } = criteria;
  return <div className="akra-open"><TaskEvidenceView taskId={taskId} {...view} /></div>;
}

/** 작업 줄의 오른쪽에 있는 기준의 수이다. 누르면 그 줄에서 펼친다. */
function CriteriaCount({ taskId, criteria }: { taskId: string | null | undefined; criteria: CriteriaView }) {
  const summary = taskId ? criteriaSummary(criteria, taskId) : null;
  if (!taskId || !summary) return null;
  return <button type="button" className="work-link akra-criteria" title={t("kernel.expandCriteria")} aria-expanded={criteria.opened.has(taskId)}
    data-testid="task-criteria-toggle" onClick={() => criteria.onToggle(taskId)}>
    {summary.text}{summary.failed > 0 && <span className="error"> · {t("kernel.failedCount", { count: summary.failed })}</span>}
  </button>;
}

function openTarget(target: LookTarget, { onOpenThread, onEditTasks, onOpenItem }: PanelActions): void {
  switch (target.kind) {
    case "thread": onOpenThread(target.id); return;
    case "task": onEditTasks?.(target.id); return;
    case "tasks": onEditTasks?.(); return;
    case "url": void window.akra.github.openExternal(target.url); return;
    case "item": onOpenItem(target.item); return;
  }
}

/** 확인할 것 한 줄이다. 현황판의 줄과 같은 모양이다. */
function LookRow({ look, criteria, actions }: { look: AkraLook; criteria: CriteriaView; actions: PanelActions }) {
  const { taskId, target, title } = look;
  const summary = taskId ? criteriaSummary(criteria, taskId) : null;
  const text = summary?.failed && look.unmet ? t("kernel.criteriaFailed", { total: summary.total, failed: summary.failed }) : look.text;
  const edits = target?.kind === "task" || target?.kind === "tasks";
  const canOpen = target !== null && (!edits || actions.onEditTasks !== undefined);
  const open = () => { if (target) openTarget(target, actions); };
  const shown = taskId !== undefined && criteria.opened.has(taskId);
  return <li className="fleet-row" data-group={look.bad ? "check" : "stopped"} data-testid="akra-look" data-source={look.source} data-task-id={taskId} tabIndex={-1}>
    <span className="fleet-dot" aria-hidden />
    <div className="fleet-text">
      {canOpen ? <button type="button" className="work-link fleet-title" onClick={open}>{title}</button> : <span className="fleet-title">{title}</span>}
      {text && <p>{text}</p>}
    </div>
    <div className="fleet-actions">
      {look.offer && <PrCreationOfferActions item={look.offer} onDecide={actions.onDecidePrCreationOffer} />}
      {taskId && summary && <button type="button" aria-expanded={shown} data-testid="task-criteria-toggle" onClick={() => criteria.onToggle(taskId)}>{shown ? t("kernel.hideCriteria") : t("kernel.showCriteria")}</button>}
      {target && <button type="button" disabled={!canOpen} onClick={open}>{look.action}</button>}
    </div>
    <CriteriaBody taskId={taskId} criteria={criteria} />
  </li>;
}

/** 확인할 것이 없을 때의 한 줄이다. 읽지 못했으면 없다고 하지 않는다. */
function LookState({ known, empty }: { known: AkraWork["known"]; empty: boolean }) {
  if (known === "known") return empty ? <p className="akra-calm" data-testid="akra-calm">{t("kernel.nothingToCheck")}</p> : null;
  return <p className={known === "failed" ? "akra-calm warning" : "akra-calm"} role="status" data-testid="akra-unknown">
    {known === "failed" ? t("kernel.looksUnreadable") : t("kernel.readingLooks")}</p>;
}

function Section({ title, count, children }: { title: string; count: number; children: ReactNode }) {
  return <section className="akra-section"><h3>{title} <span className="muted">{count}</span></h3>{children}</section>;
}

/** 도는 일이다: 작업자, 대화, 병합, PR 검증. 작업자의 자리와 브랜치는 제목의 설명에 있다. */
function WorkingRows({ work, threadTitle, criteria, onOpenThread }: { work: AkraWork; threadTitle(threadId: string): string; criteria: CriteriaView; onOpenThread(threadId: string): void }) {
  return <ul className="akra-rows">
    {work.workers.map(({ taskId, agent: { agent_id, slot_id, branch, thread_id, task_title, state, duration, summary } }) =>
      <li key={`${agent_id}-${slot_id}`} data-testid="kernel-agent" data-task-id={taskId} tabIndex={-1} title={`${slot_id} · ${branch}`}>
        {thread_id ? <button type="button" className="work-link" onClick={() => onOpenThread(thread_id)}>{task_title}</button> : <span>{task_title}</span>}
        <span className="akra-facts"><CriteriaCount taskId={taskId} criteria={criteria} />
          <span>{state === "running" ? "" : `${WORKER_STEP[state] ?? state} · `}{duration}</span></span>
        {summary && <p className="muted">{summary}</p>}
        <CriteriaBody taskId={taskId} criteria={criteria} />
      </li>)}
    {work.talks.map((activity) => <li key={activity.thread_id} data-testid="kernel-thread">
      <button type="button" className="work-link" onClick={() => onOpenThread(activity.thread_id)}>{threadTitle(activity.thread_id)}</button>
      <span className="akra-facts">{activity.auto_follow_active ? t("kernel.talkFollow") : t("common.conversation")}</span>
    </li>)}
    {work.merging.map((item) => <li key={`${item.branch}-${item.commit}`} data-testid="kernel-merge-item" title={item.branch}>
      <span>{item.task_title}</span>
      <span className={item.state === "blocked" || item.state === "failed" ? "akra-facts warning" : "akra-facts"}>{t("kernel.mergeStep", { step: MERGE_STEP[item.state] ?? item.state })}</span>
    </li>)}
    {work.validation && <li data-testid="kernel-pr-validation">
      <button type="button" className="work-link" title={t("kernel.openOnGithub")} onClick={() => window.akra.github.openExternal(work.validation!.url)}>PR #{work.validation.pull_request_number}</button>
      <span className="akra-facts">{PR_VALIDATION_PHASE[work.validation.phase] ?? work.validation.phase} · {PR_VALIDATION_STATE[work.validation.state] ?? work.validation.state}</span>
    </li>}
  </ul>;
}

function TaskRow({ task, criteria, onEditTasks }: { task: PlanningTask; criteria: CriteriaView; onEditTasks?: PanelActions["onEditTasks"] }) {
  return <li data-testid="kernel-task" data-task-id={task.task_id} tabIndex={-1} title={task.direction_title}>
    {onEditTasks ? <button type="button" className="work-link" onClick={() => onEditTasks(task.task_id)}>{task.title}</button> : <span>{task.title}</span>}
    <span className="akra-facts"><CriteriaCount taskId={task.task_id} criteria={criteria} />
      {task.status !== "ready" && <span>{TASK_STATUS_LABEL[task.status]}</span>}</span>
    <CriteriaBody taskId={task.task_id} criteria={criteria} />
  </li>;
}

function NextTasks({ planning, work, criteria, onEditTasks }: { planning: PlanningState; work: AkraWork; criteria: CriteriaView; onEditTasks?: PanelActions["onEditTasks"] }) {
  const proposed = planning.proposed_tasks.length;
  // 저장소의 문제가 "확인할 것" 에 있으면 같은 이유를 다시 적지 않는다.
  const said = work.looks.some((look) => look.source === "repository");
  const status = PLANNING_STATUS[planning.status] ?? (work.tasks.length === 0 ? t("kernel.noWaitingTasks") : null);
  return <>
    {status && <p className="muted" data-testid="kernel-planning-status">{status}</p>}
    {!said && planning.failure_reason && <p className="error">{planning.failure_reason}</p>}
    {!said && planning.auto_follow_pause_reason && <p className="warning">{t("kernel.followStopped", { reason: planning.auto_follow_pause_reason })}</p>}
    <ul className="akra-rows">{work.tasks.map((task) => <TaskRow key={task.task_id} task={task} criteria={criteria} onEditTasks={onEditTasks} />)}</ul>
    {proposed > 0 && <p className="akra-note">
      {onEditTasks ? <button type="button" className="work-link" onClick={() => onEditTasks()}>{t("kernel.proposals", { count: proposed })}</button> : t("kernel.proposals", { count: proposed })}
    </p>}
    {work.skipped.length > 0 && <details className="akra-note" data-agent-surface="kernel">
      <summary data-agent-action="skipped-tasks" data-agent-class="local">{t("kernel.skippedTasks", { count: work.skipped.length })}</summary>
      {work.skipped.map((task) => <p key={task.task_id}>{task.title}: {task.reason}</p>)}
    </details>}
  </>;
}

/** 병렬 실행의 상태와 단추이다. 늘 같은 자리에 있다. 모르는 때에는 그 사실과 다시 읽는 법만 적는다. */
function ParallelBar({ kernel: { parallel, parallelControl: control, autoFollow, phase }, onSetEnabled }: {
  kernel: Pick<KernelView, "parallel" | "parallelControl" | "autoFollow" | "phase">;
  onSetEnabled(enabled: boolean): Promise<void>;
}) {
  const follow = autoFollow && <span className="muted" data-testid="kernel-auto-follow"> · {autoFollow.max_turns === 0 ? t("kernel.followOff") : autoFollow.paused ? t("kernel.followPaused") : t("kernel.followTurns", { count: autoFollow.max_turns })}</span>;
  if (!parallel) return <div className="akra-parallel"><div><span className="muted">{t("kernel.readingParallel")}</span>{follow}</div></div>;
  const { enabled, supervisor } = parallel;
  const pool = supervisor?.pool;
  const notice = supervisor?.notice ? parallelNotice(supervisor.notice) : null;
  // 켜져 있으면 끌 수 있어야 한다.
  if (notice?.outsideRepository && !enabled) return <div className="akra-parallel"><div><span className="muted" data-testid="kernel-parallel-outside">{notice.text}</span>{follow}</div></div>;
  const facts = [
    enabled ? pool && t("kernel.slotsRunning", { total: pool.configured, running: pool.running }) : t("kernel.parallelOffHint"),
    pool?.awaiting_cleanup && t("kernel.cleanupWaiting", { count: pool.awaiting_cleanup }), supervisor?.state === "prepare" && t("kernel.preparing"),
  ].filter(Boolean);
  const trouble = parallelTrouble(parallel.status);
  const kernelText = notice?.detail ?? (notice ? null : trouble);
  return <div className="akra-parallel">
    <div>
      <span data-testid="kernel-parallel-mode"><strong>{enabled ? t("kernel.parallelOn") : t("kernel.parallelOff")}</strong>{(control.uncertain || control.pending) && ` ${t("kernel.lastKnown")}`}
        <span className="muted">{["", ...facts].join(" · ")}</span>
        {supervisor?.state === "recover" && <span className="warning"> · {t("kernel.needsRecovery")}</span>}</span>
      {follow}
      {/* 결과를 모르면 커넥션이 준 한 문장이 이유와 할 일을 말한다. */}
      {control.error ? <p className="error" role="alert" data-testid="kernel-parallel-error">{control.error}</p>
        : control.uncertain && <p className="warning" role="status">{t("kernel.refreshToRead", { notice: control.notice ?? "" })}</p>}
      {(notice || trouble) && <p className="warning" data-testid="kernel-parallel-reason">{notice?.text ?? t("kernel.parallelBlocked")}</p>}
      {kernelText && <details><summary>{t("kernel.kernelReason")}</summary><p>{kernelText}</p></details>}
    </div>
    <button type="button" data-testid="kernel-parallel-control" title={enabled ? t("kernel.stopParallel") : t("kernel.startParallelHint")}
      disabled={phase !== "attached" || control.pending !== null || control.uncertain} onClick={() => { void onSetEnabled(!enabled); }}>
      {control.pending === "enable" ? t("kernel.startRequested") : control.pending === "disable" ? t("kernel.stopRequested") : enabled ? t("kernel.stop") : t("kernel.start")}
    </button>
  </div>;
}

function KernelBody({ kernel, title, onSetParallelEnabled, actions, onRequestVerification, onWaiveCriterion, runReview }: {
  kernel: KernelView;
  title(threadId: string): string | undefined;
  onSetParallelEnabled(enabled: boolean): Promise<void>;
  actions: PanelActions;
} & TaskEvidenceActions) {
  const [opened, setOpened] = useState<ReadonlySet<string>>(new Set());
  // 답변의 `akra:task` 버튼이다. 패널의 어느 줄에 있어도 그 줄로 간다.
  usePendingReference("task", kernel.planning !== null, ({ id }) => {
    const row = document.querySelector<HTMLElement>(`[data-testid="kernel-panel"] li[data-task-id="${id}"]`);
    if (!row) { toast(t("kernel.taskNotListed", { id })); return; }
    row.scrollIntoView({ block: "center" });
    row.focus();
  });
  if (kernel.workspace === null) {
    return <p className="muted work-section">{t("kernel.panelIntro")}</p>;
  }
  if (kernel.phase === "failed") {
    return <p className="error work-section" data-testid="kernel-error">{kernel.message}</p>;
  }
  // 같은 커널에 다시 붙는 동안에는 보던 상태를 그대로 보인다.
  const reattaching = kernel.phase === "attaching" && kernel.kernel !== null;
  if (kernel.phase !== "attached" && !reattaching) {
    return <p className="muted work-section">{kernel.message ?? t("kernel.attaching")}</p>;
  }
  const attached = kernel.phase === "attached";
  const rowActions: PanelActions = attached ? actions : { ...actions, onEditTasks: undefined };
  const work = akraWork(kernel, title);
  const criteria: CriteriaView = {
    snapshot: kernel.planning?.task_evidence, freshness: kernel.planningEvidenceFreshness, runReview,
    verificationRequests: kernel.taskVerificationRequests, onRequestVerification: attached ? onRequestVerification : undefined,
    waiverRequests: kernel.taskCriterionWaiverRequests, onWaiveCriterion: attached ? onWaiveCriterion : undefined,
    opened, onToggle: (taskId) => setOpened((before) => { const next = new Set(before); if (!next.delete(taskId)) next.add(taskId); return next; }),
  };
  const working = work.workers.length + work.talks.length + work.merging.length + Number(work.validation !== null);
  return <>
    <div className="work-scroll akra-body">
      {reattaching && <p className="akra-calm">{t("kernel.reattaching")}</p>}
      {attached && kernel.message && <p className="akra-calm warning" data-testid="kernel-warning">{kernel.message}</p>}
      {work.looks.length > 0 && <Section title={t("kernel.toCheck")} count={work.looks.length}>
        <ul className="fleet-list">{work.looks.map((look) => <LookRow key={look.key} look={look} criteria={criteria} actions={rowActions} />)}</ul>
      </Section>}
      <LookState known={work.known} empty={work.looks.length === 0} />
      {working > 0 && <Section title={t("kernel.working")} count={working}>
        <WorkingRows work={work} threadTitle={(threadId) => title(threadId) ?? threadId} criteria={criteria} onOpenThread={actions.onOpenThread} />
      </Section>}
      <Section title={working > 0 || work.looks.length > 0 ? t("kernel.nextTasks") : t("kernel.tasks")} count={work.tasks.length}>
        {kernel.planning ? <NextTasks planning={kernel.planning} work={work} criteria={criteria} onEditTasks={rowActions.onEditTasks} /> : <p className="muted">{t("common.loading")}</p>}
      </Section>
    </div>
    <ParallelBar kernel={kernel} onSetEnabled={onSetParallelEnabled} />
  </>;
}

export function KernelPanel({ attentionPr, onRefresh, onSetParallelEnabled, onOpenThread, onEditTasks, onOpenItem, onDecidePrCreationOffer, ...evidence }: {
  attentionPr?: string | null;
  onRefresh(): Promise<void>;
  onSetParallelEnabled(enabled: boolean): Promise<void>;
} & PanelActions & TaskEvidenceActions) {
  const kernel = useDesktopStore((state) => state.kernel);
  const folders = useDesktopStore((state) => state.folders);
  const [refreshing, setRefreshing] = useState(false);
  const validation = kernel.phase === "attached" ? kernel.parallel?.supervisor?.pr_validation : null;
  const title = (threadId: string) => folders.flatMap((folder) => folder.threads).find((thread) => thread.id === threadId)?.title;
  const refresh = () => {
    setRefreshing(true);
    void onRefresh()
      .catch(() => undefined)
      .finally(() => setRefreshing(false));
  };
  return (
    <aside className="work-panel" data-testid="kernel-panel">
      <div className="work-header">
        <strong>Akra</strong>
        {kernel.kernel && kernel.workspace && (
          <span className="muted" title={`${kernel.workspace}\n${kernel.kernel}`} data-testid="kernel-identity" data-kernel={kernel.kernel}>
            {folderName(kernel.workspace)}
          </span>
        )}
        <div className="work-actions">
          {onEditTasks && <button type="button" onClick={() => onEditTasks()} disabled={kernel.phase !== "attached"} data-testid="kernel-edit-tasks">{t("kernel.editTasks")}</button>}
          <button type="button" onClick={refresh} disabled={kernel.phase !== "attached" || refreshing}>
            {refreshing ? t("common.loading") : t("common.refresh")}
          </button>
        </div>
      </div>
      {attentionPr && <section className="work-section" aria-live="polite" data-testid="attention-pr-target">
        <h3>{t("kernel.prFromNotice", { number: attentionPr })}</h3>
        {validation && String(validation.pull_request_number) === attentionPr
          ? <p>{PR_VALIDATION_STATE[validation.state] ?? validation.state} · {PR_VALIDATION_PHASE[validation.phase] ?? validation.phase} · {validation.blocker ?? validation.reason}</p>
          : <p>{t("kernel.prRecordUnknown")}</p>}
      </section>}
      <KernelBody key={kernel.kernel} kernel={kernel} title={title} onSetParallelEnabled={onSetParallelEnabled}
        actions={{ onOpenThread, onEditTasks, onOpenItem, onDecidePrCreationOffer }} {...evidence} />
    </aside>
  );
}
