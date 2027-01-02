/** 작업의 완료 기준이다. 한 줄에 결과를 적고, 펼치면 할 수 있는 일이 있다. ID 와 SHA 는 "기록 정보" 에 있다. 판정과 쓰기 권한은 커널에 남긴다. */
import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { T } from "../design/T";
import type { PlanningEvidenceFreshness } from "./kernelConnection";
import { EVIDENCE_ERROR_LABEL, TaskVerificationFacts, TaskVerificationView, type TaskVerificationActions } from "./TaskVerificationView";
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
  command: t("kernel.byCommand"), data: t("kernel.byData"), http: t("kernel.byHttp"), screen: t("kernel.byScreen"),
};
const REPORT_LABEL = { pass: t("kernel.reportPassed"), fail: t("kernel.reportFailed"), blocked: t("kernel.reportBlocked") } as const;

const FRESHNESS_LABEL: Record<PlanningEvidenceFreshness, string | null> = {
  current: null,
  refreshing: t("kernel.evidenceRefreshing"),
  stale: t("kernel.evidenceStale"),
};

function Unavailable({ reason }: { reason: TaskEvidenceError }) {
  return <p className="warning" data-testid="task-evidence-unavailable" data-reason={reason}>{t("kernel.stateUnavailable", { reason: EVIDENCE_ERROR_LABEL[reason] })}</p>;
}

function TreeMetadata({ tree }: { tree: TaskEvidenceTree }) {
  return (
    <>
      <dt>{t("kernel.commit")}</dt><dd><code>{tree.head_commit_sha}</code></dd>
      <dt>{t("kernel.fileTree")}</dt><dd><code>{tree.tree_sha}</code></dd>
      <dt>{t("kernel.worktreeState")}</dt><dd>{tree.worktree_clean ? t("kernel.clean") : t("kernel.dirty")}</dd>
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
          <span className="task-evidence-scenario">{entry.criterion.scenario}{!entry.criterion.essential && <span className="muted"> · {t("kernel.notRequired")}</span>}</span>
          <span className="task-evidence-outcome" data-testid="task-evidence-status" data-state={state ?? "unavailable"} data-current={known && state != null && state !== "stale"}>
            {unavailable ? t("kernel.stateUnknownNow") : current ? outcome.label : t("kernel.lastRead", { what: outcome.label })}
          </span>
        </summary>
        <div className="task-evidence-body">
          <p className="muted">{CHANNEL_LABEL[entry.criterion.channel]}</p>
          <TaskVerificationView entry={entry} task={task} snapshot={snapshot} freshness={freshness} {...actions} />
          {evidence && <div className="task-evidence-line" data-testid="task-evidence-report">
            <span>{currentReport ? REPORT_LABEL[evidence.status] : t("kernel.earlierReport", { report: REPORT_LABEL[evidence.status] })} <span className="muted">· {evidence.by} · {agoLabel(evidence.recorded_at)}</span></span>
            {currentReport && entry.evidence && <EvidencePreviewButton runReview={entry.criterion.channel === "command" ? undefined : actions.runReview} key={entry.evidence.event_id} target={{
              kind: "worker", task_id: task.scope.task_id, criterion_id: entry.criterion.id,
              scope_id: task.scope.scope_id, revision: task.scope.acceptance_revision,
              event_id: entry.evidence.event_id, sha256: evidence.artifact.sha256,
            }} />}
          </div>}
          {waiver && <div className="task-evidence-line" data-testid="task-evidence-waived">
            <span>{currentWaiver ? t("kernel.waivedByPerson") : t("kernel.waivedEarlier")} <span className="muted">· {agoLabel(waiver.recorded_at)}</span></span>
          </div>}
          <TaskCriterionWaiverView key={task.scope.scope_id + ":" + task.scope.acceptance_revision} task={task} entry={entry}
            snapshot={snapshot} freshness={freshness} {...actions} />
          <details className="task-evidence-record" data-testid="task-evidence-record">
            <summary>{t("kernel.record")}</summary>
            <dl className="task-evidence-metadata"><dt>{t("kernel.criterionIdLabel")}</dt><dd><code>{entry.criterion.id}</code></dd></dl>
            <TaskVerificationFacts host={entry.host_verification} />
            {evidence && <><h4>{t("kernel.workerReport")}</h4><dl className="task-evidence-metadata">
              <dt>{t("kernel.recordedAt")}</dt><dd><time dateTime={evidence.recorded_at}>{evidence.recorded_at}</time></dd>
              <dt>{t("kernel.attempt")}</dt><dd>{t("kernel.times", { count: evidence.attempt })}</dd>
              <dt>{t("kernel.criteriaRevision")}</dt><dd>{evidence.scope.acceptance_revision}</dd>
              <dt>{t("kernel.scopeId")}</dt><dd><code>{evidence.scope.scope_id}</code></dd>
              <dt>{t("kernel.fileSha")}</dt><dd><code>{evidence.artifact.sha256}</code></dd>
              <dt>{t("kernel.fileSize")}</dt><dd>{t("kernel.bytes", { size: evidence.artifact.size_bytes })}</dd>
              <TreeMetadata tree={evidence.recorded_tree} />
            </dl></>}
            {waiver && <><h4>{t("kernel.humanWaiver")}</h4><dl className="task-evidence-metadata">
              <dt>{t("kernel.recordedAt")}</dt><dd><time dateTime={waiver.recorded_at}>{waiver.recorded_at}</time></dd>
              <dt>{t("kernel.criteriaRevision")}</dt><dd>{waiver.scope.acceptance_revision}</dd>
              <dt>{t("kernel.scopeId")}</dt><dd><code>{waiver.scope.scope_id}</code></dd>
              <dt>{t("kernel.waiveReason")}</dt><dd><T k="kernel.reasonDigest" values={{ digest: <code>{waiver.reason_digest}</code> }} /></dd>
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
  if (snapshot == null) return <p className="muted" data-testid="task-evidence-unsupported">{t("kernel.noEvidenceInfo")}</p>;
  if (snapshot.unavailable) return <Unavailable reason={snapshot.unavailable} />;
  const task = taskOf(snapshot, taskId);
  if (!task) return <p className="muted" data-testid="task-evidence-missing">
    {snapshot.truncated ? t("kernel.taskOutOfRange") : t("kernel.taskNoEvidence")}
  </p>;
  return (
    <>
      {snapshot.truncated && (
        <p className="muted" data-testid="task-evidence-truncated">
          {t("kernel.partlyRead")}
        </p>
      )}
      {task.unavailable && <Unavailable reason={task.unavailable} />}
      {task.criteria.length === 0 ? <p className="muted" data-testid="task-evidence-empty">{t("kernel.noCriteria")}</p>
        : <ul className="task-evidence-criteria" data-testid="task-evidence-criteria">
          {task.criteria.map((entry) => (
            <CriterionRow key={entry.criterion.id} entry={entry} current={freshness === "current"}
              unavailable={task.unavailable != null} task={task} snapshot={snapshot} freshness={freshness} {...actions} />
          ))}
        </ul>}
      <details className="task-evidence-record">
        <summary>{t("kernel.readBasis")}</summary>
        <dl className="task-evidence-metadata">
          <dt>{t("kernel.taskListRevision")}</dt><dd>{snapshot.planning_revision ?? t("kernel.notProvided")}</dd>
          <dt>{t("kernel.evidenceRevision")}</dt><dd>{snapshot.evidence_revision ?? t("kernel.notProvided")}</dd>
          <dt>{t("kernel.completionRevision")}</dt><dd>{task.scope.acceptance_revision}</dd>
          <dt>{t("kernel.scopeId")}</dt><dd><code>{task.scope.scope_id}</code></dd>
          <dt>{t("kernel.criteriaSha")}</dt><dd><code>{task.scope.criteria_sha256}</code></dd>
          {task.source ? (
            <>
              <dt>{t("kernel.readSource")}</dt><dd>{task.source.kind === "running_lease" ? t("kernel.runningTask") : t("kernel.waitingTask")}</dd>
              <TreeMetadata tree={task.source.tree} />
            </>
          ) : (
            <><dt>{t("kernel.readSource")}</dt><dd>{t("kernel.noInformation")}</dd></>
          )}
        </dl>
      </details>
    </>
  );
}

/** 완료 기준의 짧은 답이다. 지금 값이 아니면 그렇다고 적고 실패의 수를 말하지 않는다. 기준이 없으면 null 이다. */
export function criteriaSummary({ snapshot, freshness }: Pick<TaskEvidenceViewProps, "snapshot" | "freshness">, taskId: string): { text: string; total: number; failed: number } | null {
  if (snapshot == null) return null;
  const task = taskOf(snapshot, taskId);
  if (snapshot.unavailable || task?.unavailable) return { text: t("kernel.criteriaUnavailable"), total: 0, failed: 0 };
  if (!task) return snapshot.truncated ? { text: t("kernel.criteriaOutOfRange"), total: 0, failed: 0 } : null;
  const total = task.criteria.length;
  if (total === 0) return null;
  const tones = task.criteria.map((entry) => criterionOutcome(entry).tone);
  const text = t("kernel.criteriaMet", { met: tones.filter((tone) => tone === "confirmed" || tone === "waived").length, total });
  if (freshness !== "current") return { text: freshness === "refreshing" ? t("kernel.checkingWhat", { what: text }) : t("kernel.lastRead", { what: text }), total, failed: 0 };
  return { text, total, failed: tones.filter((tone) => tone === "failed").length };
}

/** Akra 패널의 줄에서 펼친 완료 기준이다. */
export function TaskEvidenceView({ taskId, freshness, ...rest }: TaskEvidenceViewProps) {
  const warning = FRESHNESS_LABEL[freshness];
  return (
    <div className="task-evidence" data-testid="task-evidence" data-task-id={taskId} data-freshness={freshness}>
      {warning && <p className="warning" data-testid="task-evidence-freshness">{warning}</p>}
      <TaskCriteriaList taskId={taskId} freshness={freshness} {...rest} />
    </div>
  );
}
