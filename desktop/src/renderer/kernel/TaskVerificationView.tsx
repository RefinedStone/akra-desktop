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
const HOST_LABEL: Record<TaskVerificationCurrentState, string> = {
  pending: "Akra 의 확인 대기", running: "Akra 가 확인하는 중", passed: "Akra 가 확인", failed: "Akra 의 확인 실패",
  not_run: "Akra 가 확인하지 못함", stale: "이전 기준의 Akra 확인", unavailable: "Akra 의 확인 결과를 읽을 수 없음",
};
/** 무엇을 보고 무엇을 보지 않는지이다. 사용자의 권한으로 도는 확인은 그 사실을 적는다. */
const RECIPE_NOTE: Record<TaskVerificationRecipe, string> = {
  git_diff_check_v1: "Akra 는 diff 의 공백 오류와 충돌 표시만 봅니다. 빌드와 시험의 통과는 따로 확인해야 합니다.",
  repo_snapshot_test_v1: "Akra 는 같은 소스의 결과 파일과 기대 파일이 같은지 봅니다. 확인 창에서 승인해야 합니다.",
  repo_git_grep_v1: "Akra 는 저장소가 정한 문자열을 찾습니다. 확인 창에서 명령과 소스를 승인해야 한 번 실행합니다.",
  repo_declared_command_v1: "Akra 는 저장소가 정한 프로그램을 소스의 복사본에서 한 번 실행합니다. 확인 창에서 승인해야 합니다. 이 프로그램은 샌드박스 없이 지금 사용자의 권한으로 실행됩니다.",
};
const NOT_RUN_LABEL: Record<TaskVerificationNotRunReason, string> = {
  unavailable: "실행 환경을 사용할 수 없음", invalid_input: "검증 입력이 올바르지 않음", stale: "조회 기준 변경",
  scope_changed: "완료 기준 범위 변경", lease_changed: "실행 작업의 소유권 변경", configuration_changed: "검증 설정 변경",
  spawn_failed: "검증 프로세스를 시작하지 못함", cancelled: "실행 전 취소",
};
function outcomeLabel(outcome: TaskVerificationExecutionOutcome): string {
  switch (outcome.kind) {
    case "exited": return `종료 코드 ${outcome.exit_code}`;
    case "timed_out": return "시간 초과";
    case "cancelled": return "실행 취소";
    case "output_limit": return "출력 한도 초과";
    case "signalled": return "프로세스 강제 종료";
    case "io_failure": return "입출력 오류";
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
  const blocked = verificationBlockReason(snapshot, freshness, target, request);
  const detail = [
    fact?.result.kind === "executed" && state === "failed" ? outcomeLabel(fact.result.observation.outcome) : null,
    fact?.result.kind === "not_run" ? NOT_RUN_LABEL[fact.result.reason] : null,
    fact?.finished_at ? agoLabel(fact.finished_at) : null,
  ].filter(Boolean).join(" · ");
  return (
    <section className="task-evidence-host" aria-label="Akra 의 확인">
      <div className="task-evidence-line">
        <span>
          <span data-testid="task-host-status" data-state={state} data-current={current && state !== "stale" && state !== "unavailable"}>
            {!current ? "마지막 조회: " : ""}{interrupted ? "Akra 의 확인 중단" : HOST_LABEL[state]}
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
            {request?.status === "sending" ? "요청 중…" : request?.status === "unknown" ? "같은 요청 다시 확인" : state === "pending" ? "Akra 로 확인" : "Akra 로 다시 확인"}
          </button>
        )}
      </div>
      {onRequestVerification && blocked && !request && <p className="muted" data-testid="task-host-blocked">{blocked}</p>}
      {request && <p className={request.status === "unknown" || request.status === "rejected" ? "warning" : "muted"}
        role="status" data-testid="task-host-request-status">{request.message}</p>}
      {host?.unavailable && <p className="warning" data-testid="task-host-unavailable">{EVIDENCE_ERROR_LABEL[host.unavailable]}</p>}
      {interrupted && <p className="muted">실행 결과를 확정하기 전에 중단되었습니다.</p>}
      {recipe && <p className="muted">{RECIPE_NOTE[recipe]}</p>}
    </section>
  );
}

/** 확인 한 번의 ID, 커밋, 출력의 크기이다. "기록 정보" 안에 있다. */
export function TaskVerificationFacts({ host }: { host: PlanningCriterionEvidenceState["host_verification"] }) {
  if (!host?.attempt) return null;
  const fact = host.receipt?.verification;
  const executed = fact?.result.kind === "executed" ? fact.result.observation : null;
  return <><h4>Akra 의 확인</h4><dl className="task-evidence-metadata">
    <dt>방법</dt><dd><code>{host.attempt.recipe}</code></dd>
    <dt>시도</dt><dd>{host.attempt.attempt}회</dd>
    <dt>시도 ID</dt><dd><code>{host.attempt.attempt_id}</code></dd>
    <dt>기준 판</dt><dd>{host.attempt.scope.acceptance_revision}</dd>
    <dt>범위 ID</dt><dd><code>{host.attempt.scope.scope_id}</code></dd>
    <dt>요청 시각</dt><dd><time dateTime={host.attempt.requested_at}>{host.attempt.requested_at}</time></dd>
    {host.unavailable && <><dt>읽지 못한 이유</dt><dd><code>{host.unavailable}</code></dd></>}
    {executed && <>
      <dt>실행 결과</dt><dd>{outcomeLabel(executed.outcome)}</dd>
      <dt>소요 시간</dt><dd>{executed.duration_ms} ms</dd>
      <dt>표준 출력</dt><dd>{executed.stdout.size_bytes} 바이트 · {executed.stdout.complete ? "수집 완료" : "불완전"} · <code>{executed.stdout.sha256}</code></dd>
      <dt>표준 오류</dt><dd>{executed.stderr.size_bytes} 바이트 · {executed.stderr.complete ? "수집 완료" : "불완전"} · <code>{executed.stderr.sha256}</code></dd>
    </>}
    {fact?.finished_at && <><dt>종료 시각</dt><dd><time dateTime={fact.finished_at}>{fact.finished_at}</time></dd></>}
    {fact?.manifest && <>
      <dt>기준 커밋</dt><dd><code>{fact.manifest.base_commit_sha}</code></dd>
      <dt>검증한 커밋</dt><dd><code>{fact.manifest.source.head_commit_sha}</code></dd>
      <dt>검증한 파일 트리</dt><dd><code>{fact.manifest.source.tree_sha}</code></dd>
    </>}
    {fact?.artifact && <>
      <dt>증거 SHA-256</dt><dd><code>{fact.artifact.sha256}</code></dd>
      <dt>증거 크기</dt><dd>{fact.artifact.size_bytes} 바이트</dd>
    </>}
  </dl></>;
}
