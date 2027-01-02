import { t } from "../../shared/i18n";
import { T } from "../design/T";
import type { PlanningEvidenceFreshness } from "./kernelConnection";
import { EvidencePreviewButton } from "./EvidencePreviewButton";
import type { PlanningCriterionEvidenceState, PlanningState, TaskEvidenceError, TaskEvidenceTaskState, TaskVerificationCurrentState, TaskVerificationExecutionOutcome, TaskVerificationNotRunReason, TaskVerificationRecipe } from "./protocol";
import { agoLabel } from "./taskList";
import { verificationBlockReason, verificationTarget, verificationTargetKey, type TaskVerificationRequests, type TaskVerificationTarget } from "./taskVerificationActions";

export interface TaskVerificationActions {
  verificationRequests?: TaskVerificationRequests;
  onRequestVerification?(target: TaskVerificationTarget): Promise<void>;
}

export const EVIDENCE_ERROR_LABEL: Record<TaskEvidenceError, string> = {
  invalid: t("kernel.evidenceInvalid"),
  missing: t("kernel.evidenceMissing"),
  artifact_missing: t("kernel.artifactMissing"),
  stale: t("kernel.evidenceMoved"),
  scope_changed: t("kernel.scopeChanged"),
  lease_changed: t("kernel.leaseChanged"),
  conflict: t("kernel.evidenceConflict"),
  unavailable: t("kernel.evidenceUnavailable"),
  limit: t("kernel.evidenceLimit"),
  human_confirmation_required: t("kernel.personNeeded"),
};
const HOST_LABEL: Record<TaskVerificationCurrentState, string> = {
  pending: t("kernel.akraPending"), running: t("kernel.akraRunning"), passed: t("kernel.akraPassed"), failed: t("kernel.akraFailed"),
  not_run: t("kernel.akraNotRun"), stale: t("kernel.akraStale"), unavailable: t("kernel.akraUnavailable"),
};
/** 무엇을 보고 무엇을 보지 않는지이다. 사용자의 권한으로 도는 확인은 그 사실을 적는다. */
const RECIPE_NOTE: Record<TaskVerificationRecipe, string> = {
  git_diff_check_v1: t("kernel.noteDiff"),
  repo_snapshot_test_v1: t("kernel.noteSnapshot"),
  repo_git_grep_v1: t("kernel.noteGrep"),
  repo_declared_command_v1: t("kernel.noteCommand"),
};
const NOT_RUN_LABEL: Record<TaskVerificationNotRunReason, string> = {
  unavailable: t("kernel.notRunEnvironment"), invalid_input: t("kernel.notRunInput"), stale: t("kernel.notRunStale"),
  scope_changed: t("kernel.notRunScope"), lease_changed: t("kernel.notRunLease"), configuration_changed: t("kernel.notRunConfig"),
  spawn_failed: t("kernel.notRunSpawn"), cancelled: t("kernel.notRunCancelled"),
};
function outcomeLabel(outcome: TaskVerificationExecutionOutcome): string {
  switch (outcome.kind) {
    case "exited": return t("kernel.exitCode", { code: outcome.exit_code });
    case "timed_out": return t("kernel.timedOut");
    case "cancelled": return t("kernel.runCancelled");
    case "output_limit": return t("kernel.outputLimit");
    case "signalled": return t("kernel.killed");
    case "io_failure": return t("kernel.ioError");
  }
}

export function TaskVerificationView({ entry, task, snapshot, freshness, verificationRequests, onRequestVerification }: {
  entry: PlanningCriterionEvidenceState;
  task: TaskEvidenceTaskState;
  snapshot: NonNullable<PlanningState["task_evidence"]>;
  freshness: PlanningEvidenceFreshness;
} & TaskVerificationActions) {
  const target = verificationTarget(task, entry.criterion.id);
  const request = verificationRequests?.[verificationTargetKey(target)];
  const host = entry.host_verification;
  const fact = host?.receipt?.verification;
  const recipe = entry.criterion.verification_recipe ?? host?.attempt?.recipe;
  const state = host?.state ?? (entry.criterion.verification_recipe ? "pending" : null);
  if (!state) return null;
  const current = freshness === "current" && !snapshot.unavailable && !task.unavailable;
  const interrupted = state === "not_run" && fact?.result.kind === "interrupted";
  const shown = interrupted ? t("kernel.akraInterrupted") : HOST_LABEL[state];
  const blocked = verificationBlockReason(snapshot, freshness, target, request);
  const detail = [
    fact?.result.kind === "executed" && state === "failed" ? outcomeLabel(fact.result.observation.outcome) : null,
    fact?.result.kind === "not_run" ? NOT_RUN_LABEL[fact.result.reason] : null,
    fact?.finished_at ? agoLabel(fact.finished_at) : null,
  ].filter(Boolean).join(" · ");
  return (
    <section className="task-evidence-host" aria-label={t("kernel.akraCheck")}>
      <div className="task-evidence-line">
        <span>
          <span data-testid="task-host-status" data-state={state} data-current={current && state !== "stale" && state !== "unavailable"}>
            {current ? shown : t("kernel.lastRead", { what: shown })}
          </span>
          {detail && <span className="muted"> · {detail}</span>}
        </span>
        {current && fact?.artifact && host?.receipt && <EvidencePreviewButton key={host.receipt.event_id} target={{
          kind: "host", task_id: task.scope.task_id, criterion_id: entry.criterion.id,
          scope_id: task.scope.scope_id, revision: task.scope.acceptance_revision,
          event_id: host.receipt.event_id, sha256: fact.artifact.sha256,
        }} />}
        {onRequestVerification && entry.criterion.verification_recipe && (
          <button type="button" className="button" data-testid="task-host-request" disabled={blocked !== null}
            onClick={() => { void onRequestVerification(target); }}>
            {request?.status === "sending" ? t("kernel.requestingCheck") : request?.status === "unknown" ? t("kernel.checkSameRequest") : state === "pending" ? t("kernel.checkWithAkra") : t("kernel.checkWithAkraAgain")}
          </button>
        )}
      </div>
      {onRequestVerification && blocked && !request && <p className="muted" data-testid="task-host-blocked">{blocked}</p>}
      {request && <p className={request.status === "unknown" || request.status === "rejected" ? "warning" : "muted"}
        role="status" data-testid="task-host-request-status">{request.message}</p>}
      {host?.unavailable && <p className="warning" data-testid="task-host-unavailable">{EVIDENCE_ERROR_LABEL[host.unavailable]}</p>}
      {interrupted && <p className="muted">{t("kernel.interruptedNote")}</p>}
      {recipe && <p className="muted">{RECIPE_NOTE[recipe]}</p>}
    </section>
  );
}

/** 확인 한 번의 ID, 커밋, 출력의 크기이다. "기록 정보" 안에 있다. */
export function TaskVerificationFacts({ host }: { host: PlanningCriterionEvidenceState["host_verification"] }) {
  if (!host?.attempt) return null;
  const fact = host.receipt?.verification;
  const executed = fact?.result.kind === "executed" ? fact.result.observation : null;
  return <><h4>{t("kernel.akraCheck")}</h4><dl className="task-evidence-metadata">
    <dt>{t("kernel.method")}</dt><dd><code>{host.attempt.recipe}</code></dd>
    <dt>{t("kernel.attempt")}</dt><dd>{t("kernel.times", { count: host.attempt.attempt })}</dd>
    <dt>{t("kernel.attemptId")}</dt><dd><code>{host.attempt.attempt_id}</code></dd>
    <dt>{t("kernel.criteriaRevision")}</dt><dd>{host.attempt.scope.acceptance_revision}</dd>
    <dt>{t("kernel.scopeId")}</dt><dd><code>{host.attempt.scope.scope_id}</code></dd>
    <dt>{t("kernel.requestedAt")}</dt><dd><time dateTime={host.attempt.requested_at}>{host.attempt.requested_at}</time></dd>
    {host.unavailable && <><dt>{t("kernel.unreadableWhy")}</dt><dd><code>{host.unavailable}</code></dd></>}
    {executed && <>
      <dt>{t("kernel.runResult")}</dt><dd>{outcomeLabel(executed.outcome)}</dd>
      <dt>{t("kernel.duration")}</dt><dd>{executed.duration_ms} ms</dd>
      <dt>{t("kernel.stdout")}</dt><dd><T k="kernel.outputFacts" values={{ size: executed.stdout.size_bytes, complete: executed.stdout.complete ? t("kernel.outputComplete") : t("kernel.outputIncomplete"), digest: <code>{executed.stdout.sha256}</code> }} /></dd>
      <dt>{t("kernel.stderr")}</dt><dd><T k="kernel.outputFacts" values={{ size: executed.stderr.size_bytes, complete: executed.stderr.complete ? t("kernel.outputComplete") : t("kernel.outputIncomplete"), digest: <code>{executed.stderr.sha256}</code> }} /></dd>
    </>}
    {fact?.finished_at && <><dt>{t("kernel.endedAt")}</dt><dd><time dateTime={fact.finished_at}>{fact.finished_at}</time></dd></>}
    {fact?.manifest && <>
      <dt>{t("kernel.baseCommitLabel")}</dt><dd><code>{fact.manifest.base_commit_sha}</code></dd>
      <dt>{t("kernel.verifiedCommit")}</dt><dd><code>{fact.manifest.source.head_commit_sha}</code></dd>
      <dt>{t("kernel.verifiedTree")}</dt><dd><code>{fact.manifest.source.tree_sha}</code></dd>
    </>}
    {fact?.artifact && <>
      <dt>{t("kernel.evidenceSha")}</dt><dd><code>{fact.artifact.sha256}</code></dd>
      <dt>{t("kernel.evidenceSize")}</dt><dd>{t("kernel.bytes", { size: fact.artifact.size_bytes })}</dd>
    </>}
  </dl></>;
}
