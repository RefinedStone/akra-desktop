import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { t } from "../../shared/i18n";
import { T } from "../design/T";
import { TaskCriteriaList } from "./TaskEvidenceView";
import { Icon } from "../design/icons";
import type { PlanningEvidenceFreshness } from "./kernelConnection";
import type { TaskDeliveryCriterionObservation, TaskDeliveryEvidenceReason, TaskEvidenceDeliveryMode, TaskEvidenceDeliveryStage } from "../../shared/kernel-protocol/generated";
import type { TaskAuthoringController, TaskResultAnswer } from "./taskAuthoring";
import { agoLabel, criterionOutcome, TASK_STATUS_LABEL, taskStatus } from "./taskList";
import { MERGE_STEP, PR_VALIDATION_PHASE, PR_VALIDATION_STATE, WORKER_STEP } from "./workerStatus";
import "./taskResult.css";

const RUN_STEP: Record<string, string> = { ...WORKER_STEP, completed: t("kernel.finished"), finished: t("kernel.finished") };
const PR_STATE: Record<string, string> = PR_VALIDATION_STATE;
const PR_PHASE: Record<string, string> = PR_VALIDATION_PHASE;
const DELIVERY_STEP: Record<string, string> = MERGE_STEP;
/** 전달하기 전에 완료 기준의 증거를 본 기록이다. */
const EVIDENCE_STAGE: Record<TaskEvidenceDeliveryStage, string> = { push: t("kernel.beforePush"), pull_request: t("kernel.beforePr"), integrate: t("kernel.beforeIntegrate") };
const EVIDENCE_MODE: Record<TaskEvidenceDeliveryMode, string> = { observe: t("kernel.evidenceObserve"), enforce: t("kernel.evidenceEnforce") };
const EVIDENCE_STATE: Record<TaskDeliveryCriterionObservation["state"], string> = { host_passed: t("kernel.akraPassed"), human_passed: t("kernel.personPassed"), waived: t("kernel.waivedByPerson"), blocked: t("kernel.criterionNotMet") };
const EVIDENCE_REASON: Record<TaskDeliveryEvidenceReason, string> = {
  criteria_missing: t("kernel.whyNoCriteria"), criteria_not_met: t("kernel.whyNotMet"), evidence_missing: t("kernel.whyNoEvidence"), evidence_stale: t("kernel.whyStale"),
  evidence_unavailable: t("kernel.whyUnreadable"), integration_source_mismatch: t("kernel.whySource"),
  auto_requires_enforce: t("kernel.whyEnforce"), auto_requires_machine_criterion: t("kernel.whyMachine"),
};
const BLOCK_REASON: Record<string, string> = {
  runtime_already_owns_task: t("kernel.alreadyRunning"),
  startup_failed_until_task_changes: t("kernel.startupFailed"),
};

/** 먼저 "끝났는가" 를 답한다: 완료 기준, PR, 실행의 순서이다. 실행 ID 와 SHA 는 펼쳐야 보인다. 모르는 상태 값은 그대로 적는다. */
export function TaskResultView({ workspace, taskId, revision, controller, onOpenTask }: {
  workspace: string;
  taskId: string;
  revision: number | null | undefined;
  controller: TaskAuthoringController;
  onOpenTask?: (taskId: string) => void;
}) {
  const [reload, setReload] = useState(0);
  const [snapshot, setSnapshot] = useState<{ scope: string; answer: TaskResultAnswer } | null>(null);
  const scope = controller.resultScope(workspace);
  const [freshness, setFreshness] = useState<PlanningEvidenceFreshness>("refreshing");
  const [error, setError] = useState<string | null>(null);
  const sequence = useRef(0);
  const reviewScope = useRef(0);
  useLayoutEffect(() => {
    return () => { reviewScope.current++; };
  }, [controller, workspace, scope, taskId]);
  useEffect(() => {
    const current = ++sequence.current;
    if (!scope) { setFreshness("stale"); return; }
    setFreshness("refreshing");
    setError(null);
    void controller.readResult(workspace, taskId).then((answer) => {
      if (current !== sequence.current) return;
      setSnapshot({ scope, answer });
      setFreshness("current");
    }).catch((failure: unknown) => {
      if (current !== sequence.current) return;
      setFreshness("stale");
      setError(failure instanceof Error ? failure.message : String(failure));
    });
    return () => { sequence.current++; };
  }, [controller, workspace, taskId, revision, reload, scope]);
  const result = scope && snapshot?.scope === scope && snapshot.answer.task_id === taskId ? snapshot.answer : null;
  const task = result?.task;
  const evidenceTask = result?.evidence.unavailable ? undefined
    : result?.evidence.tasks.find((entry) => entry.scope.task_id === taskId);
  const evidenceKnown = freshness === "current" && !!evidenceTask && !evidenceTask.unavailable;
  const criteria = evidenceTask?.criteria ?? [];
  const hostPass = criteria.filter((entry) => entry.host_verification?.state === "passed" && !entry.host_verification.unavailable).length;
  const hostFail = criteria.filter((entry) => entry.host_verification?.state === "failed" && !entry.host_verification.unavailable).length;
  const workerPass = criteria.filter((entry) => entry.state === "pass").length;
  const waived = criteria.filter((entry) => entry.state === "waived").length;
  const confirmed = criteria.filter((entry) => criterionOutcome(entry).tone === "confirmed").length;
  const ownPrs = result?.pull_requests.filter((pr) => pr.relation === "source") ?? [];

  return <div className="task-result" data-testid="task-result" data-task-id={taskId}>
    <div className="task-result-heading">
      <p className={freshness === "current" || (freshness === "refreshing" && !result) ? "muted" : "warning"}>
        {!scope ? t("kernel.attachFirst")
          : freshness === "current" ? t("kernel.lastFacts")
          : freshness === "refreshing" ? result ? t("kernel.resultRefreshing") : t("kernel.readingResult")
            : t("kernel.resultStale")}
      </p>
      <button type="button" className="button" onClick={() => setReload((value) => value + 1)} disabled={!scope || freshness === "refreshing"} data-testid="task-result-refresh">{t("kernel.refreshResult")}</button>
    </div>
    {error && <p role="alert" className="error">{error}</p>}
    {result?.status === "missing" && <p className="warning">{t("kernel.idNotFound")}</p>}
    {result?.status === "unavailable" && <p className="warning">{t("kernel.sourceUnreadable")}</p>}
    {task && result?.status === "available" && <>
      <section>
        <h3><T k="kernel.criteriaTitle" values={{ count: criteria.length > 0 && <span className="muted">{evidenceKnown ? t("kernel.confirmedOf", { total: criteria.length, confirmed }) : t("kernel.currentUnknown")}</span> }} /></h3>
        <TaskCriteriaList taskId={taskId} snapshot={result.evidence} freshness={freshness} runReview={async (confirm) => {
          const current = reviewScope.current;
          await confirm();
          if (current !== reviewScope.current || controller.resultScope(workspace) !== scope) return;
          sequence.current++;
          setFreshness("refreshing");
          setReload((value) => value + 1);
        }} />
      </section>
      <section>
        <h3>PR</h3>
        {!result.lineage_available && <p className="warning">{t("kernel.lineageUnreadable")}</p>}
        {!result.pr_lineage_complete && <p className="warning" data-testid="task-result-lineage-unknown">{t("kernel.lineagePartly")}</p>}
        {!result.pull_requests.length && result.pr_lineage_complete && <p className="muted" data-testid="task-result-no-pr">{t("kernel.noPr")}</p>}
        {result.pull_requests.map((pr) => <article key={pr.record_id} data-testid="task-result-pr" className="task-result-pr">
          <p className="task-result-line">
            <Icon name="pullRequest" size={14} /><strong>PR #{pr.number}</strong>
            <span className="task-status" data-status={pr.merge_sha ? "done" : pr.state === "blocked" || pr.state === "failed" ? "blocked" : "ready"}>{pr.merge_sha ? t("kernel.merged") : PR_STATE[pr.state] ?? pr.state}</span>
            <span className="muted">{pr.relation === "source" ? t("kernel.prDelivered") : t("kernel.prRemediated")}</span>
            <button type="button" className="button" aria-label={t("kernel.openPrNumber", { number: pr.number })} onClick={() => window.akra.github.openExternal(pr.url)}>{t("kernel.openOnGithub")}</button>
          </p>
          <p className="muted">{pr.current === false ? t("kernel.observedEarlier") : pr.current == null ? t("kernel.observedUnknown") : freshness === "current" ? t("kernel.observedNow") : t("kernel.observedLast")} · {PR_PHASE[pr.phase] ?? pr.phase} · {pr.reason}</p>
          {pr.blocker && <p className="warning">{t("kernel.blockedBy", { reason: pr.blocker })}</p>}
          <details><summary>{t("kernel.moreDetails")}</summary><dl className="task-result-facts">
            <dt>{t("kernel.originalTask")}</dt><dd><code>{pr.source_task_id}</code></dd>
            <dt>{t("kernel.nextCheck")}</dt><dd>{pr.next_action}</dd>
            <dt>{t("kernel.mergeCommit")}</dt><dd>{pr.merge_sha ? <code>{pr.merge_sha}</code> : t("kernel.mergeShaUnknown")}</dd>
            <dt>{t("kernel.integrationMethod")}</dt><dd>{pr.integration_method ?? t("kernel.noRecord")}</dd>
            <dt>{t("kernel.integrationEvidence")}</dt><dd><code>{pr.integration_evidence_sha ?? t("kernel.noRecord")}</code></dd>
            <dt>{t("kernel.validationRecord")}</dt><dd><code>{pr.record_id}</code></dd>
            {pr.successor_record_id && <><dt>{t("kernel.laterRecord")}</dt><dd><code>{pr.successor_record_id}</code></dd></>}
          </dl></details>
        </article>)}
      </section>
      <section>
        <h3>{t("kernel.run")}</h3>
        {!result.runtime_available ? <p className="warning">{t("kernel.runsUnreadable")}</p> : <>
          {result.dispatch_blocks.map((block, index) => <p className="warning" key={index}>{t("kernel.dispatchBlocked", { reason: BLOCK_REASON[block.reason] ?? block.reason, time: agoLabel(block.blocked_at) })}</p>)}
          {!result.sessions.length && <p className="muted">{t("kernel.noRunRecords")}</p>}
          {result.sessions.map((session) => <div key={session.session_key} className="task-result-run">
            <p>{RUN_STEP[session.state] ?? session.state} · {agoLabel(session.updated_at)}</p>
            <p className="muted">{t("kernel.workerSaid", { report: session.worker_validation_summary || t("kernel.noReport") })}</p>
            <details><summary>{t("kernel.moreDetails")}</summary><dl className="task-result-facts">
              <dt>{t("kernel.worker")}</dt><dd>{session.agent_id} · {session.completion_state}</dd>
              <dt>{t("kernel.runId")}</dt><dd><code>{session.session_key}</code></dd>
              <dt>{t("kernel.branch")}</dt><dd>{session.branch}</dd>
              <dt>{t("kernel.thread")}</dt><dd>{session.thread_id ?? t("kernel.noRecord")}</dd>
              <dt>{t("kernel.deliveryResult")}</dt><dd>{session.delivery_outcome ?? t("kernel.noRecord")}</dd>
              <dt>{t("kernel.updated")}</dt><dd>{session.updated_at}</dd>
            </dl></details>
          </div>)}
          {result.deliveries.map((delivery) => <details key={delivery.queue_item_id} data-testid="task-result-delivery">
            <summary>{t("kernel.deliveryIs", { state: DELIVERY_STEP[delivery.state.replaceAll(" ", "_")] ?? delivery.state, note: delivery.note ? ` · ${delivery.note}` : "" })}</summary>
            <dl className="task-result-facts">
              <dt>{t("kernel.integrationState")}</dt><dd>{delivery.integration_state || t("kernel.notProvided")}</dd>
              <dt>{t("kernel.deliveryId")}</dt><dd><code>{delivery.queue_item_id}</code></dd>
              <dt>{t("kernel.branch")}</dt><dd>{delivery.branch}</dd>
              <dt>{t("kernel.sourceCommit")}</dt><dd><code>{delivery.source_commit_sha || t("kernel.notProvided")}</code></dd>
              <dt>{t("kernel.integrationCommit")}</dt><dd><code>{delivery.integration_commit_sha ?? t("kernel.notProvided")}</code></dd>
              <dt>{t("kernel.waitStage")}</dt><dd>{delivery.evidence_wait ? EVIDENCE_STAGE[delivery.evidence_wait] ?? delivery.evidence_wait : t("kernel.noRecord")}</dd>
            </dl>
            {delivery.pull_request_url && <button type="button" className="button" onClick={() => window.akra.github.openExternal(delivery.pull_request_url!)}>{t("kernel.openDeliveryPr", { number: delivery.pull_request_number ?? "?" })}</button>}
            {!delivery.evidence_available && <p className="warning">{t("kernel.deliveryMismatch")}</p>}
            {delivery.evidence_observations.map((observation) => <div key={observation.stage}>
              <p><T k="kernel.evidenceChecked" values={{ stage: EVIDENCE_STAGE[observation.stage] ?? observation.stage, mode: EVIDENCE_MODE[observation.mode] ?? observation.mode, time: <time dateTime={observation.observed_at} title={observation.observed_at}>{agoLabel(observation.observed_at)}</time> }} /></p>
              {observation.reasons.length > 0 && <p className="warning">{observation.mode === "enforce" ? t("kernel.whyBlocked") : t("kernel.whatIsMissing")}: {observation.reasons.map((reason) => EVIDENCE_REASON[reason] ?? reason).join(", ")}</p>}
              <ul>{observation.criteria.map((criterion) => <li key={criterion.criterion_id}>
                {criteria.find((entry) => entry.criterion.id === criterion.criterion_id)?.criterion.scenario ?? <code>{criterion.criterion_id}</code>}: {EVIDENCE_STATE[criterion.state] ?? criterion.state}{criterion.reason ? " · " + (EVIDENCE_REASON[criterion.reason] ?? criterion.reason) : ""}
              </li>)}</ul>
            </div>)}
          </details>)}
        </>}
      </section>
      {result.work_order && <section>
        <h3>{t("kernel.sameGroup")}</h3>
        {result.work_order.external_reference_url && <p className="task-result-url">{t("kernel.externalReference", { url: result.work_order.external_reference_url })}</p>}
        {result.work_order.related_task_ids.length > 0 && <ul>{result.work_order.related_task_ids.map((id) =>
          <li key={id}><button type="button" className="button" disabled={!onOpenTask} onClick={() => onOpenTask?.(id)}>{t("kernel.openNamed", { name: id })}</button></li>)}</ul>}
      </section>}
      <details><summary>{t("kernel.moreDetails")}</summary><dl className="task-result-facts" data-testid="task-result-facts" data-current={freshness === "current"}>
        <dt>{t("kernel.taskId")}</dt><dd><code>{taskId}</code></dd>
        {result.work_order && <><dt>Work order</dt><dd><code>{result.work_order.work_order_id}</code></dd></>}
        <dt>{t("kernel.taskStatus")}</dt><dd>{TASK_STATUS_LABEL[taskStatus(task)]}</dd>
        <dt>{t("kernel.akraCheck")}</dt><dd>{evidenceKnown ? t("kernel.akraCounts", { passed: hostPass, failed: hostFail, total: criteria.length }) : t("kernel.currentUnknown")}</dd>
        <dt>{t("kernel.workerReport")}</dt><dd>{evidenceKnown ? t("kernel.reportedPassed", { count: workerPass }) : t("kernel.currentUnknown")}</dd>
        <dt>{t("kernel.humanWaiver")}</dt><dd>{evidenceKnown ? t("kernel.count", { count: waived }) : t("kernel.currentUnknown")}</dd>
        <dt>{t("kernel.prMergeOfTask")}</dt><dd>{result.pr_lineage_complete
          ? t("kernel.mergeShaCount", { count: new Set(ownPrs.filter((pr) => pr.merge_sha).map((pr) => pr.url)).size })
          : t("kernel.prLinksUnknown")}</dd>
        <dt>{t("kernel.externalClose")}</dt><dd>{t("kernel.externalNotRead")}</dd>
      </dl></details>
    </>}
  </div>;
}
