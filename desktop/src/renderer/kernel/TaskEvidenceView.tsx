/** 작업의 완료 기준이다. 한 줄에 결과를 적고, 펼치면 할 수 있는 일이 있다. ID 와 SHA 는 "기록 정보" 에 있다. 판정과 쓰기 권한은 커널에 남긴다. */
import { Icon } from "../design/icons";
import type { PlanningEvidenceFreshness } from "./kernelConnection";
import { TaskVerificationFacts, TaskVerificationView, type TaskVerificationActions } from "./TaskVerificationView";
import { TaskCriterionWaiverView } from "./TaskCriterionWaiverView";
import { EvidencePreviewButton, type RunEvidenceReview } from "./EvidencePreviewButton";
import type { TaskCriterionWaiverActions } from "./taskCriterionWaiver";
import { agoLabel, criterionOutcome } from "./taskList";
import type {
  PlanningCriterionEvidenceState, PlanningState, TaskAcceptanceCriterion, TaskEvidenceError, TaskEvidenceTaskState, TaskEvidenceTree,
} from "./protocol";
import "./taskEvidence.css";

export type TaskEvidenceActions = TaskVerificationActions & TaskCriterionWaiverActions & {
  readonly runReview?: RunEvidenceReview;
};

export interface TaskEvidenceViewProps extends TaskEvidenceActions {
  taskId: string;
  snapshot: PlanningState["task_evidence"];
  freshness: PlanningEvidenceFreshness;
}

const CHANNEL_LABEL: Record<TaskAcceptanceCriterion["channel"], string> = {
  command: "명령으로 확인", data: "데이터로 확인", http: "HTTP 로 확인", screen: "화면으로 확인",
};
const REPORT_LABEL = { pass: "작업자 보고: 통과", fail: "작업자 보고: 실패", blocked: "작업자 보고: 막힘" } as const;

const ERROR_LABEL: Record<TaskEvidenceError, string> = {
  invalid: "증거 정보의 형식이 올바르지 않습니다.",
  missing: "필요한 증거 정보를 찾지 못했습니다.",
  artifact_missing: "증거 파일을 찾지 못했습니다.",
  stale: "조회 기준이 바뀌어 현재 상태를 확인하지 못했습니다.",
  scope_changed: "완료 기준의 범위가 바뀌었습니다.",
  lease_changed: "실행 중인 작업의 소유권이 바뀌었습니다.",
  conflict: "증거 정보가 충돌하여 현재 상태를 확인하지 못했습니다.",
  unavailable: "증거 정보를 읽지 못했습니다.",
  limit: "조회 한도를 넘어 증거 정보를 읽지 못했습니다.",
  human_confirmation_required: "사람의 확인이 필요한 상태입니다.",
};

const FRESHNESS_LABEL: Record<PlanningEvidenceFreshness, string | null> = {
  current: null,
  refreshing: "다시 확인하는 중입니다. 아래는 이전 조회의 내용입니다.",
  stale: "현재 상태를 확인하지 못했습니다. 아래는 마지막 조회의 내용입니다.",
};

function Unavailable({ reason }: { reason: TaskEvidenceError }) {
  return <p className="warning" data-testid="task-evidence-unavailable" data-reason={reason}>현재 상태를 확인할 수 없습니다. {ERROR_LABEL[reason]}</p>;
}

function TreeMetadata({ tree }: { tree: TaskEvidenceTree }) {
  return (
    <>
      <dt>커밋</dt><dd><code>{tree.head_commit_sha}</code></dd>
      <dt>파일 트리</dt><dd><code>{tree.tree_sha}</code></dd>
      <dt>작업 트리 상태</dt><dd>{tree.worktree_clean ? "변경 없음" : "변경 있음"}</dd>
    </>
  );
}

function CriterionRow({ entry, current, unavailable, task, snapshot, freshness, ...actions }: {
  entry: PlanningCriterionEvidenceState;
  current: boolean;
  unavailable: boolean;
  task: TaskEvidenceTaskState;
  snapshot: NonNullable<PlanningState["task_evidence"]>;
  freshness: PlanningEvidenceFreshness;
} & TaskEvidenceActions) {
  const state = unavailable ? null : entry.state;
  const outcome = criterionOutcome(entry);
  const known = current && !unavailable;
  const tone = known ? outcome.tone : "waiting";
  const evidence = entry.evidence?.evidence;
  const waiver = entry.waiver?.waiver;
  const currentReport = known && ["pass", "fail", "blocked", "human_passed", "human_failed"].includes(state ?? "");
  const currentWaiver = known && state === "waived";
  return (
    <li className="task-evidence-criterion" data-testid="task-evidence-criterion" data-tone={tone}>
      <details>
        <summary>
          <Icon name={tone === "confirmed" || tone === "waived" ? "check" : tone === "failed" ? "close" : "clock"} size={14} />
          <span className="task-evidence-scenario">{entry.criterion.scenario}{!entry.criterion.essential && <span className="muted"> · 필수 아님</span>}</span>
          <span className="task-evidence-outcome" data-testid="task-evidence-status" data-state={state ?? "unavailable"} data-current={known && state != null && state !== "stale"}>
            {unavailable ? "현재 상태 확인 불가" : `${current ? "" : "마지막 조회: "}${outcome.label}`}
          </span>
        </summary>
        <div className="task-evidence-body">
          <p className="muted">{CHANNEL_LABEL[entry.criterion.channel]}</p>
          <TaskVerificationView entry={entry} task={task} snapshot={snapshot} freshness={freshness} {...actions} />
          {evidence && <div className="task-evidence-line" data-testid="task-evidence-report">
            <span>{currentReport ? "" : "이전 "}{REPORT_LABEL[evidence.status]} <span className="muted">· {evidence.by} · {agoLabel(evidence.recorded_at)}</span></span>
            {currentReport && entry.evidence && <EvidencePreviewButton runReview={entry.criterion.channel === "command" ? undefined : actions.runReview} key={entry.evidence.event_id} target={{
              kind: "worker", task_id: task.scope.task_id, criterion_id: entry.criterion.id,
              scope_id: task.scope.scope_id, revision: task.scope.acceptance_revision,
              event_id: entry.evidence.event_id, sha256: evidence.artifact.sha256,
            }} />}
          </div>}
          {waiver && <div className="task-evidence-line" data-testid="task-evidence-waived">
            <span>{currentWaiver ? "사람이 면제" : "이전 사람 면제"} <span className="muted">· {agoLabel(waiver.recorded_at)}</span></span>
          </div>}
          <TaskCriterionWaiverView key={task.scope.scope_id + ":" + task.scope.acceptance_revision} task={task} entry={entry}
            snapshot={snapshot} freshness={freshness} {...actions} />
          <details className="task-evidence-record" data-testid="task-evidence-record">
            <summary>기록 정보</summary>
            <dl className="task-evidence-metadata"><dt>기준 ID</dt><dd><code>{entry.criterion.id}</code></dd></dl>
            <TaskVerificationFacts host={entry.host_verification} />
            {evidence && <><h4>작업자 보고</h4><dl className="task-evidence-metadata">
              <dt>기록 시각</dt><dd><time dateTime={evidence.recorded_at}>{evidence.recorded_at}</time></dd>
              <dt>시도</dt><dd>{evidence.attempt}회</dd>
              <dt>기준 판</dt><dd>{evidence.scope.acceptance_revision}</dd>
              <dt>범위 ID</dt><dd><code>{evidence.scope.scope_id}</code></dd>
              <dt>파일 SHA-256</dt><dd><code>{evidence.artifact.sha256}</code></dd>
              <dt>파일 크기</dt><dd>{evidence.artifact.size_bytes} 바이트</dd>
              <TreeMetadata tree={evidence.recorded_tree} />
            </dl></>}
            {waiver && <><h4>사람 면제</h4><dl className="task-evidence-metadata">
              <dt>기록 시각</dt><dd><time dateTime={waiver.recorded_at}>{waiver.recorded_at}</time></dd>
              <dt>기준 판</dt><dd>{waiver.scope.acceptance_revision}</dd>
              <dt>범위 ID</dt><dd><code>{waiver.scope.scope_id}</code></dd>
              <dt>면제 사유</dt><dd>원문은 제공되지 않습니다. SHA-256 <code>{waiver.reason_digest}</code></dd>
            </dl></>}
          </details>
        </div>
      </details>
    </li>
  );
}

const taskOf = (snapshot: PlanningState["task_evidence"], taskId: string) =>
  snapshot?.unavailable ? undefined : snapshot?.tasks.find((entry) => entry.scope.task_id === taskId);

/** 완료 기준의 목록이다. Akra 패널과 작업의 결과가 같이 쓴다. */
export function TaskCriteriaList({ taskId, snapshot, freshness, ...actions }: TaskEvidenceViewProps) {
  if (snapshot == null) return <p className="muted" data-testid="task-evidence-unsupported">기준·증거 정보가 제공되지 않았습니다.</p>;
  if (snapshot.unavailable) return <Unavailable reason={snapshot.unavailable} />;
  const task = taskOf(snapshot, taskId);
  if (!task) return <p className="muted" data-testid="task-evidence-missing">
    {snapshot.truncated ? "이 작업은 현재 조회 범위에 포함되지 않았습니다." : "이 작업의 기준·증거 항목이 반환되지 않았습니다."}
  </p>;
  return (
    <>
      {snapshot.truncated && (
        <p className="muted" data-testid="task-evidence-truncated">
          전체 작업 중 일부를 조회했습니다. 아래는 이 작업에 반환된 기준입니다.
        </p>
      )}
      {task.unavailable && <Unavailable reason={task.unavailable} />}
      {task.criteria.length === 0 ? <p className="muted" data-testid="task-evidence-empty">완료 기준이 없습니다.</p>
        : <ul className="task-evidence-criteria" data-testid="task-evidence-criteria">
          {task.criteria.map((entry) => (
            <CriterionRow key={entry.criterion.id} entry={entry} current={freshness === "current"}
              unavailable={task.unavailable != null} task={task} snapshot={snapshot} freshness={freshness} {...actions} />
          ))}
        </ul>}
      <details className="task-evidence-record">
        <summary>조회 기준 정보</summary>
        <dl className="task-evidence-metadata">
          <dt>작업 목록 판</dt><dd>{snapshot.planning_revision ?? "미제공"}</dd>
          <dt>증거 판</dt><dd>{snapshot.evidence_revision ?? "미제공"}</dd>
          <dt>완료 기준 판</dt><dd>{task.scope.acceptance_revision}</dd>
          <dt>범위 ID</dt><dd><code>{task.scope.scope_id}</code></dd>
          <dt>기준 SHA-256</dt><dd><code>{task.scope.criteria_sha256}</code></dd>
          {task.source ? (
            <>
              <dt>조회한 소스</dt><dd>{task.source.kind === "running_lease" ? "실행 중 작업" : "대기 중 작업"}</dd>
              <TreeMetadata tree={task.source.tree} />
            </>
          ) : (
            <><dt>조회한 소스</dt><dd>정보 미제공</dd></>
          )}
        </dl>
      </details>
    </>
  );
}

/** Akra 패널의 작업 한 줄 아래에 있다. 접힌 줄이 "몇 개 가운데 몇 개" 로 답한다. */
export function TaskEvidenceView({ taskId, snapshot, freshness, ...actions }: TaskEvidenceViewProps) {
  const task = taskOf(snapshot, taskId);
  const confirmed = task?.criteria.filter((entry) => criterionOutcome(entry).tone === "confirmed").length;
  const failed = task?.criteria.filter((entry) => criterionOutcome(entry).tone === "failed").length ?? 0;
  const summaryState = freshness === "refreshing" ? "확인 중" : freshness === "stale" ? "마지막 조회"
    : snapshot == null ? "미제공" : snapshot.unavailable || task?.unavailable ? "확인 불가"
      : !task ? (snapshot.truncated ? "조회 범위 밖" : "항목 없음") : null;
  const warning = FRESHNESS_LABEL[freshness];
  return (
    <details className="task-evidence" data-testid="task-evidence" data-task-id={taskId} data-freshness={freshness}>
      <summary>
        완료 기준{!task ? "" : task.criteria.length === 0 ? " 없음" : task.unavailable ? ` ${task.criteria.length}개` : ` ${task.criteria.length}개 가운데 ${confirmed}개 확인`}
        {failed > 0 && !task?.unavailable && <span className="task-evidence-failed"> · {failed}개 실패</span>}
        {summaryState && <span className="muted"> · {summaryState}</span>}
      </summary>
      {warning && <p className="warning" data-testid="task-evidence-freshness">{warning}</p>}
      <TaskCriteriaList taskId={taskId} snapshot={snapshot} freshness={freshness} {...actions} />
    </details>
  );
}
