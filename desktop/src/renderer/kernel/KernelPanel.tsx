// 커널 패널이다 (plan 18 K3-6). 열린 스레드의 저장소 커널이 하는 일(일이 남은 대화, 자동 후속, 병렬 작업,
// planning 큐)을 보여 준다. 풀의 실행·중단은 명시적인 커널 명령으로 요청하고 적용 상태는 커널에서 읽는다.
import { useState } from "react";

import { usePendingReference } from "../session/akraReferences";
import { useDesktopStore } from "../session/desktopStore";
import { toast } from "../session/uiStore";
import type { KernelView, ParallelControlView, PlanningEvidenceFreshness } from "./kernelConnection";
import { TaskEvidenceView, type TaskEvidenceViewProps, type TaskEvidenceActions } from "./TaskEvidenceView";
import { TASK_STATUS_LABEL } from "./taskList";
import type { ParallelAgent, ParallelPrValidation, ParallelState, PlanningState, PlanningTask, ThreadActivity } from "./protocol";
import { MERGE_STEP, PR_VALIDATION_PHASE, PR_VALIDATION_STATE, WORKER_STATUS_LABEL, WORKER_STEP, workerStatus, type WorkerStatus } from "./workerStatus";
import { parallelNotice } from "./parallelNotice";
import { folderName } from "../sidebar/threadStatus";
import "./taskEditor.css";
import "./kernelPanel.css";

const PLANNING_STATUS: Record<PlanningState["status"], string | null> = {
  uninitialized: "이 저장소에는 작업 목록이 없습니다.",
  invalid: "작업 목록을 읽을 수 없습니다.",
  ready_without_task: "실행할 작업이 없습니다.",
  // 아래 목록이 답이다.
  ready_with_task: null,
};

function ThreadRow({ activity, title, onOpenThread }: { activity: ThreadActivity; title: string; onOpenThread(threadId: string): void }) {
  return (
    <li className="work-item" data-testid="kernel-thread">
      <button type="button" className="work-link" title="대화 열기" onClick={() => onOpenThread(activity.thread_id)}>{title}</button>
      <div className="work-meta">
        {activity.approval && (
          <span className="badge badge-warn" title={activity.approval.details.join("\n")}>
            승인 대기: {activity.approval.summary}
          </span>
        )}
        {activity.running && <span className="work-badge">턴 진행 중</span>}
        {activity.auto_follow_active && <span className="work-badge">자동 후속</span>}
      </div>
    </li>
  );
}

function TaskRow({ task, onEditTasks, snapshot, freshness, ...actions }: { task: PlanningTask; onEditTasks?(taskId?: string): void } & Omit<TaskEvidenceViewProps, "taskId">) {
  return (
    <li className="work-item" data-testid="kernel-task" data-task-id={task.task_id} tabIndex={-1}>
      <div className="kernel-line">
        <span><span className="muted">{task.rank}. </span>{onEditTasks
          ? <button type="button" className="work-link" title="작업의 내용과 결과 열기" onClick={() => onEditTasks(task.task_id)}>{task.title}</button> : task.title}
          <span className="muted"> · {task.direction_title}</span></span>
        <span className="task-status" data-status={task.status}>{TASK_STATUS_LABEL[task.status]}</span>
      </div>
      <TaskEvidenceView taskId={task.task_id} snapshot={snapshot} freshness={freshness} {...actions} />
    </li>
  );
}

function PlanningSection({ planning, freshness, onEditTasks, ...actions }: { planning: PlanningState | null; freshness: PlanningEvidenceFreshness; onEditTasks?(taskId?: string): void } & TaskEvidenceActions) {
  // 답변의 `akra:task` 버튼이다. 진행 목록에 있는 작업만 보인다.
  usePendingReference("task", planning !== null, ({ id }) => {
    const row = document.querySelector<HTMLElement>(`[data-task-id="${id}"]`);
    if (!row) { toast(`진행 목록에 없는 작업입니다: ${id}`); return; }
    row.scrollIntoView({ block: "center" });
    row.focus();
  });
  if (!planning) {
    return <p className="muted">읽는 중…</p>;
  }
  return (
    <>
      {PLANNING_STATUS[planning.status] && <p className="muted" data-testid="kernel-planning-status">{PLANNING_STATUS[planning.status]}</p>}
      {planning.failure_reason && <p className="error">{planning.failure_reason}</p>}
      {planning.auto_follow_pause_reason && <p className="warning">자동 후속 멈춤: {planning.auto_follow_pause_reason}</p>}
      <ul>
        {planning.active_tasks.map((task) => (
          <TaskRow key={task.task_id} task={task} onEditTasks={onEditTasks} snapshot={planning.task_evidence} freshness={freshness} {...actions} />
        ))}
      </ul>
      {planning.proposed_tasks.length > 0 && <p className="muted">
        {onEditTasks ? <button type="button" className="work-link" onClick={() => onEditTasks()}>받아들이지 않은 제안 {planning.proposed_tasks.length}건</button>
          : `받아들이지 않은 제안 ${planning.proposed_tasks.length}건`}
      </p>}
      {planning.skipped_tasks.length > 0 && (
        <details data-agent-surface="kernel">
          <summary className="muted" data-agent-action="skipped-tasks" data-agent-class="local">제외된 작업 {planning.skipped_tasks.length}건</summary>
          <ul>
            {planning.skipped_tasks.map((task) => (
              <li key={task.task_id} className="muted">
                {task.title}: {task.reason}
              </li>
            ))}
          </ul>
        </details>
      )}
    </>
  );
}

const WORKER_BADGE: Record<WorkerStatus, string> = {
  waiting: "work-badge",
  running: "work-badge",
  blocked: "badge badge-warn",
  done: "badge badge-ok",
  failed: "badge badge-bad",
  unknown: "badge badge-warn",
};

/** 상태의 이름과 단계의 이름이 같은 말인 것은 한 번만 적는다. */
const SAME_AS_STATUS: ReadonlySet<ParallelAgent["state"]> = new Set(["running", "failed", "unknown"]);
/** 사람이 볼 것이 먼저이다. 나머지는 커널이 준 순서이다. */
const NEEDS_LOOK: ReadonlySet<WorkerStatus> = new Set(["failed", "blocked", "unknown"]);
const needsLook = (agent: ParallelAgent) => NEEDS_LOOK.has(workerStatus(agent.state));

/** 워커 한 줄이다 (#2378): 작업, 상태, 현재 단계, worktree(slot 과 branch). 스레드가 있으면 제목을 눌러 그 스레드로 간다. */
function WorkerRow({ agent, onOpenThread }: { agent: ParallelAgent; onOpenThread(threadId: string): void }) {
  const status = workerStatus(agent.state);
  const threadId = agent.thread_id;
  return (
    <li className="work-item" data-testid="kernel-agent" data-status={status}>
      <div className="kernel-line">
        {threadId ? (
          <button type="button" className="work-link" title="워커의 스레드 열기" onClick={() => onOpenThread(threadId)}>
            {agent.task_title}
          </button>
        ) : (
          <span>{agent.task_title}</span>
        )}
        <span className={WORKER_BADGE[status]}>{WORKER_STATUS_LABEL[status]}</span>
      </div>
      {agent.summary && <div>{agent.summary}</div>}
      <div className="work-meta muted">
        <span>{SAME_AS_STATUS.has(agent.state) ? "" : `${WORKER_STEP[agent.state] ?? agent.state} · `}{agent.duration}</span>
        <span title="worktree slot · branch">{agent.slot_id} · {agent.branch}</span>
      </div>
    </li>
  );
}

function PrValidation({ validation }: { validation: ParallelPrValidation }) {
  return <div className="work-item" data-testid="kernel-pr-validation">
    <div className="kernel-line">
      <button type="button" className="work-link" title="GitHub 에서 열기" onClick={() => window.akra.github.openExternal(validation.url)}>PR #{validation.pull_request_number}</button>
      <span className={validation.state === "blocked" || validation.state === "failed" ? "badge badge-warn" : "work-badge"}>{PR_VALIDATION_STATE[validation.state] ?? validation.state}</span>
    </div>
    <div className="muted">{PR_VALIDATION_PHASE[validation.phase] ?? validation.phase} · {validation.blocker ?? validation.reason}</div>
  </div>;
}

function ParallelSection({ parallel, control, canControl, onSetEnabled, onOpenThread }: {
  parallel: ParallelState | null;
  control: ParallelControlView;
  canControl: boolean;
  onSetEnabled(enabled: boolean): Promise<void>;
  onOpenThread(threadId: string): void;
}) {
  if (!parallel) {
    return <p className="muted">읽는 중…</p>;
  }
  const supervisor = parallel.supervisor;
  const notice = supervisor?.notice ? parallelNotice(supervisor.notice) : null;
  // 켜져 있으면 끌 수 있어야 한다.
  if (notice?.outsideRepository && !parallel.enabled) return <p className="muted" data-testid="kernel-parallel-outside">{notice.text}</p>;
  const pool = supervisor?.pool;
  const counts = !pool ? [] : [`자리 ${pool.configured}개`, `실행 ${pool.running}`, `대기 ${pool.idle}`,
    ...(pool.awaiting_cleanup ? [`정리 대기 ${pool.awaiting_cleanup}`] : []), ...(pool.blocked ? [`막힘 ${pool.blocked}`] : [])];
  return (
    <>
      <div className="kernel-line">
        <span data-testid="kernel-parallel-mode">
          <strong>{parallel.enabled ? "켜짐" : "꺼짐"}</strong>
          {(control.uncertain || control.pending) && " (마지막 확인)"}
          <span className="muted">{["", ...counts].join(" · ")}</span>
          {control.uncertain && <span className="warning"> · 상태 확인 필요</span>}
          {supervisor?.state === "recover" && <span className="warning"> · 복구 필요</span>}
          {supervisor?.state === "prepare" && <span className="muted"> · 준비 중</span>}
        </span>
        <button type="button" data-testid="kernel-parallel-control" disabled={!canControl || control.pending !== null || control.uncertain}
          onClick={() => { void onSetEnabled(!parallel.enabled); }}>
          {control.pending === "enable" ? "시작 요청 중…" : control.pending === "disable" ? "중단 요청 중…"
            : parallel.enabled ? "병렬 실행 중단" : "병렬 실행 시작"}
        </button>
      </div>
      {!parallel.enabled && <p className="muted">시작하면 이 저장소의 준비된 작업을 실행합니다. 이슈별 승인과 전달 조건은 유지됩니다.</p>}
      {control.uncertain && <p className="muted">새로 고침을 누르면 상태를 다시 읽습니다.</p>}
      {control.notice && <p className="muted" data-testid="kernel-parallel-notice">{control.notice}</p>}
      {control.error && <p className="error" role="alert" data-testid="kernel-parallel-error">{control.error}</p>}
      {parallel.status && <p className="muted" data-testid="kernel-parallel-status">{parallel.status}</p>}
      {supervisor && (
        <>
          {notice && <p className="warning" data-testid="kernel-parallel-reason">{notice.text}</p>}
          {notice?.detail && <details><summary className="muted">커널이 알린 이유</summary><p className="muted">{notice.detail}</p></details>}
          <ul>
            {[...supervisor.agents].sort((a, b) => Number(needsLook(b)) - Number(needsLook(a))).map((agent) => (
              <WorkerRow key={`${agent.agent_id}-${agent.slot_id}`} agent={agent} onOpenThread={onOpenThread} />
            ))}
          </ul>
          {supervisor.merge_queue.length > 0 && (
            <>
              <h4>병합 큐 ({supervisor.merge_queue.length})</h4>
              <ul>
                {supervisor.merge_queue.map((item) => (
                  <li key={`${item.branch}-${item.commit}`} className="work-item" data-testid="kernel-merge-item">
                    <div className="kernel-line">
                      <span>{item.task_title}<span className="muted"> · {item.branch}</span></span>
                      <span className={item.state === "blocked" || item.state === "failed" ? "badge badge-warn" : "work-badge"}>{MERGE_STEP[item.state] ?? item.state}</span>
                    </div>
                  </li>
                ))}
              </ul>
            </>
          )}
          {supervisor.pr_validation && <><h4>PR 검증</h4><PrValidation validation={supervisor.pr_validation} /></>}
        </>
      )}
    </>
  );
}

function KernelBody({
  kernel,
  threadTitle,
  onSetParallelEnabled,
  onOpenThread,
  onEditTasks,
  onRequestVerification,
  onWaiveCriterion,
  runReview,
}: {
  kernel: KernelView;
  threadTitle(threadId: string): string;
  onSetParallelEnabled(enabled: boolean): Promise<void>;
  onOpenThread(threadId: string): void;
  onEditTasks?(taskId?: string): void;
} & TaskEvidenceActions) {
  if (kernel.workspace === null) {
    return <p className="muted work-section">대화를 열면 그 저장소의 작업과 실행을 보여 줍니다.</p>;
  }
  if (kernel.phase === "failed") {
    return (
      <p className="error work-section" data-testid="kernel-error">
        {kernel.message}
      </p>
    );
  }
  // 같은 커널에 다시 붙는 동안에는 보던 상태를 그대로 보인다.
  const reattaching = kernel.phase === "attaching" && kernel.kernel !== null;
  if (kernel.phase !== "attached" && !reattaching) {
    return <p className="muted work-section">{kernel.message ?? "커널에 붙는 중…"}</p>;
  }
  return (
    <div className="work-scroll">
      {reattaching && <p className="muted work-section">다시 붙는 중…</p>}
      {kernel.phase === "attached" && kernel.message && (
        <p className="warning work-section" data-testid="kernel-warning">
          {kernel.message}
        </p>
      )}
      <section className="work-section">
        <h3>일이 남은 대화 ({kernel.threads.length})</h3>
        {kernel.threads.length === 0 && <p className="muted">진행 중인 턴, 승인, 자동 후속이 없습니다.</p>}
        <ul>
          {[...kernel.threads].sort((a, b) => Number(Boolean(b.approval)) - Number(Boolean(a.approval))).map((activity) => (
            <ThreadRow key={activity.thread_id} activity={activity} title={threadTitle(activity.thread_id)} onOpenThread={onOpenThread} />
          ))}
        </ul>
        {kernel.autoFollow && (
          <p className="muted" data-testid="kernel-auto-follow">
            {kernel.autoFollow.max_turns === 0 ? "자동 후속 꺼짐" : `자동 후속 최대 ${kernel.autoFollow.max_turns}턴`}
            {kernel.autoFollow.paused ? " · 멈춤" : ""}
          </p>
        )}
      </section>
      <section className="work-section">
        <h3>병렬 실행</h3>
        <ParallelSection parallel={kernel.parallel} control={kernel.parallelControl} canControl={kernel.phase === "attached"}
          onSetEnabled={onSetParallelEnabled} onOpenThread={onOpenThread} />
      </section>
      <section className="work-section">
        <h3>작업{kernel.planning && kernel.planning.active_tasks.length > 0 ? ` (${kernel.planning.active_tasks.length})` : ""}</h3>
        <PlanningSection planning={kernel.planning} freshness={kernel.planningEvidenceFreshness}
          runReview={runReview} onEditTasks={kernel.phase === "attached" ? onEditTasks : undefined}
          verificationRequests={kernel.taskVerificationRequests} onRequestVerification={kernel.phase === "attached" ? onRequestVerification : undefined}
          waiverRequests={kernel.taskCriterionWaiverRequests} onWaiveCriterion={kernel.phase === "attached" ? onWaiveCriterion : undefined} />
      </section>
    </div>
  );
}

export function KernelPanel({ attentionPr, onRefresh, onSetParallelEnabled, onOpenThread, onEditTasks, ...actions }: {
  attentionPr?: string | null;
  onRefresh(): Promise<void>;
  onSetParallelEnabled(enabled: boolean): Promise<void>;
  onOpenThread(threadId: string): void;
  /** 작업을 주면 그 작업을 연다. */
  onEditTasks?(taskId?: string): void;
} & TaskEvidenceActions) {
  const kernel = useDesktopStore((state) => state.kernel);
  const folders = useDesktopStore((state) => state.folders);
  const [refreshing, setRefreshing] = useState(false);
  const validation = kernel.phase === "attached" ? kernel.parallel?.supervisor?.pr_validation : null;
  const threadTitle = (threadId: string) =>
    folders.flatMap((folder) => folder.threads).find((thread) => thread.id === threadId)?.title ?? threadId;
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
          {onEditTasks && <button type="button" onClick={() => onEditTasks()} disabled={kernel.phase !== "attached"} data-testid="kernel-edit-tasks">작업 편집</button>}
          <button type="button" onClick={refresh} disabled={kernel.phase !== "attached" || refreshing}>
            {refreshing ? "읽는 중…" : "새로 고침"}
          </button>
        </div>
      </div>
      {attentionPr && <section className="work-section" aria-live="polite" data-testid="attention-pr-target">
        <h3>알림에서 연 PR #{attentionPr}</h3>
        {validation && String(validation.pull_request_number) === attentionPr
          ? <p>{PR_VALIDATION_STATE[validation.state] ?? validation.state} · {PR_VALIDATION_PHASE[validation.phase] ?? validation.phase} · {validation.blocker ?? validation.reason}</p>
          : <p>현재 이 PR의 검증 기록을 확인하지 못했습니다.</p>}
      </section>}
      <KernelBody kernel={kernel} threadTitle={threadTitle} onSetParallelEnabled={onSetParallelEnabled} onOpenThread={onOpenThread} onEditTasks={onEditTasks} {...actions} />
    </aside>
  );
}
