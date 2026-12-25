import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { TaskCriteriaList } from "./TaskEvidenceView";
import { Icon } from "../design/icons";
import type { PlanningEvidenceFreshness } from "./kernelConnection";
import type { TaskDeliveryCriterionObservation, TaskDeliveryEvidenceReason, TaskEvidenceDeliveryMode, TaskEvidenceDeliveryStage } from "../../shared/kernel-protocol/generated";
import type { TaskAuthoringController, TaskResultAnswer } from "./taskAuthoring";
import { agoLabel, criterionOutcome, TASK_STATUS_LABEL, taskStatus } from "./taskList";
import { MERGE_STEP, PR_VALIDATION_PHASE, PR_VALIDATION_STATE, WORKER_STEP } from "./workerStatus";
import "./taskResult.css";

const RUN_STEP: Record<string, string> = { ...WORKER_STEP, completed: "끝남", finished: "끝남" };
const PR_STATE: Record<string, string> = PR_VALIDATION_STATE;
const PR_PHASE: Record<string, string> = PR_VALIDATION_PHASE;
const DELIVERY_STEP: Record<string, string> = MERGE_STEP;
/** 전달하기 전에 완료 기준의 증거를 본 기록이다. */
const EVIDENCE_STAGE: Record<TaskEvidenceDeliveryStage, string> = { push: "push 전", pull_request: "PR 만들기 전", integrate: "통합 전" };
const EVIDENCE_MODE: Record<TaskEvidenceDeliveryMode, string> = { observe: "기록만 함", enforce: "충족하지 않으면 막음" };
const EVIDENCE_STATE: Record<TaskDeliveryCriterionObservation["state"], string> = { host_passed: "Akra 가 확인", human_passed: "사람이 확인", waived: "사람이 면제", blocked: "충족하지 않음" };
const EVIDENCE_REASON: Record<TaskDeliveryEvidenceReason, string> = {
  criteria_missing: "완료 기준이 없음", criteria_not_met: "채우지 못한 완료 기준이 있음", evidence_missing: "증거가 없음", evidence_stale: "증거가 지금 소스의 것이 아님",
  evidence_unavailable: "증거를 읽지 못함", integration_source_mismatch: "통합할 소스가 확인한 소스와 다름",
  auto_requires_enforce: "자동 전달에는 증거의 강제가 필요함", auto_requires_machine_criterion: "자동 전달에는 Akra 가 확인하는 기준이 필요함",
};
const BLOCK_REASON: Record<string, string> = {
  runtime_already_owns_task: "이미 실행 중인 작업입니다.",
  startup_failed_until_task_changes: "시작하지 못했습니다. 작업을 고쳐야 다시 시작합니다.",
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
        {!scope ? "이 저장소 커널에 연결한 뒤 새로 고침을 누르세요."
          : freshness === "current" ? "저장소에서 마지막으로 읽은 사실입니다."
          : freshness === "refreshing" ? result ? "결과를 읽는 중입니다. 아래는 이전 조회의 내용입니다." : "결과를 읽는 중…"
            : "현재 상태를 확인하지 못했습니다. 남아 있는 내용은 마지막 조회입니다."}
      </p>
      <button type="button" className="button" onClick={() => setReload((value) => value + 1)} disabled={!scope || freshness === "refreshing"} data-testid="task-result-refresh">결과 새로 고침</button>
    </div>
    {error && <p role="alert" className="error">{error}</p>}
    {result?.status === "missing" && <p className="warning">현재 작업 원본에서 이 ID를 찾지 못했습니다.</p>}
    {result?.status === "unavailable" && <p className="warning">작업 원본을 읽을 수 없습니다.</p>}
    {task && result?.status === "available" && <>
      <section>
        <h3>완료 기준 {criteria.length > 0 && <span className="muted">{evidenceKnown ? criteria.length + "개 가운데 " + confirmed + "개 확인" : "현재 상태 미확인"}</span>}</h3>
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
        {!result.lineage_available && <p className="warning">작업 계보를 읽지 못했습니다.</p>}
        {!result.pr_lineage_complete && <p className="warning" data-testid="task-result-lineage-unknown">일부 PR의 작업 계보를 확인하지 못했습니다. PR이 없다고 판정할 수 없습니다.</p>}
        {!result.pull_requests.length && result.pr_lineage_complete && <p className="muted" data-testid="task-result-no-pr">이 작업에 연결된 PR 기록이 없습니다.</p>}
        {result.pull_requests.map((pr) => <article key={pr.record_id} data-testid="task-result-pr" className="task-result-pr">
          <p className="task-result-line">
            <Icon name="pullRequest" size={14} /><strong>PR #{pr.number}</strong>
            <span className="task-status" data-status={pr.merge_sha ? "done" : pr.state === "blocked" || pr.state === "failed" ? "blocked" : "ready"}>{pr.merge_sha ? "병합됨" : PR_STATE[pr.state] ?? pr.state}</span>
            <span className="muted">{pr.relation === "source" ? "이 작업에서 전달한 PR" : "이 작업이 보완하는 PR"}</span>
            <button type="button" className="button" aria-label={"PR #" + pr.number + " 열기"} onClick={() => window.akra.github.openExternal(pr.url)}>GitHub 에서 열기</button>
          </p>
          <p className="muted">{pr.current === false ? "후속 기록이 있는 이전 관찰" : pr.current == null ? "현재 관찰 여부 미확인" : freshness === "current" ? "현재 관찰" : "마지막 조회의 관찰"} · {PR_PHASE[pr.phase] ?? pr.phase} · {pr.reason}</p>
          {pr.blocker && <p className="warning">차단 이유: {pr.blocker}</p>}
          <details><summary>자세한 정보</summary><dl className="task-result-facts">
            <dt>원 작업</dt><dd><code>{pr.source_task_id}</code></dd>
            <dt>다음 확인</dt><dd>{pr.next_action}</dd>
            <dt>병합 커밋</dt><dd>{pr.merge_sha ? <code>{pr.merge_sha}</code> : "병합 SHA 미확인"}</dd>
            <dt>통합 방식</dt><dd>{pr.integration_method ?? "기록 없음"}</dd>
            <dt>통합 증거 커밋</dt><dd><code>{pr.integration_evidence_sha ?? "기록 없음"}</code></dd>
            <dt>검증 기록</dt><dd><code>{pr.record_id}</code></dd>
            {pr.successor_record_id && <><dt>후속 기록</dt><dd><code>{pr.successor_record_id}</code></dd></>}
          </dl></details>
        </article>)}
      </section>
      <section>
        <h3>실행</h3>
        {!result.runtime_available ? <p className="warning">실행·전달 기록을 읽지 못했습니다.</p> : <>
          {result.dispatch_blocks.map((block, index) => <p className="warning" key={index}>실행 차단: {BLOCK_REASON[block.reason] ?? block.reason} · {agoLabel(block.blocked_at)}</p>)}
          {!result.sessions.length && <p className="muted">남아 있는 실행 기록이 없습니다.</p>}
          {result.sessions.map((session) => <div key={session.session_key} className="task-result-run">
            <p>{RUN_STEP[session.state] ?? session.state} · {agoLabel(session.updated_at)}</p>
            <p className="muted">작업자 보고: {session.worker_validation_summary || "보고 없음"}</p>
            <details><summary>자세한 정보</summary><dl className="task-result-facts">
              <dt>작업자</dt><dd>{session.agent_id} · {session.completion_state}</dd>
              <dt>실행 ID</dt><dd><code>{session.session_key}</code></dd>
              <dt>브랜치</dt><dd>{session.branch}</dd>
              <dt>스레드</dt><dd>{session.thread_id ?? "기록 없음"}</dd>
              <dt>전달 결과</dt><dd>{session.delivery_outcome ?? "기록 없음"}</dd>
              <dt>갱신</dt><dd>{session.updated_at}</dd>
            </dl></details>
          </div>)}
          {result.deliveries.map((delivery) => <details key={delivery.queue_item_id} data-testid="task-result-delivery">
            <summary>전달 {DELIVERY_STEP[delivery.state.replaceAll(" ", "_")] ?? delivery.state}{delivery.note && " · " + delivery.note}</summary>
            <dl className="task-result-facts">
              <dt>통합 상태</dt><dd>{delivery.integration_state || "미제공"}</dd>
              <dt>전달 ID</dt><dd><code>{delivery.queue_item_id}</code></dd>
              <dt>브랜치</dt><dd>{delivery.branch}</dd>
              <dt>원본 커밋</dt><dd><code>{delivery.source_commit_sha || "미제공"}</code></dd>
              <dt>통합 커밋</dt><dd><code>{delivery.integration_commit_sha ?? "미제공"}</code></dd>
              <dt>대기 단계</dt><dd>{delivery.evidence_wait ? EVIDENCE_STAGE[delivery.evidence_wait] ?? delivery.evidence_wait : "기록 없음"}</dd>
            </dl>
            {delivery.pull_request_url && <button type="button" className="button" onClick={() => window.akra.github.openExternal(delivery.pull_request_url!)}>전달 PR #{delivery.pull_request_number ?? "?"} 열기</button>}
            {!delivery.evidence_available && <p className="warning">전달 증거의 작업 ID가 일치하지 않아 표시하지 않았습니다.</p>}
            {delivery.evidence_observations.map((observation) => <div key={observation.stage}>
              <p>{EVIDENCE_STAGE[observation.stage] ?? observation.stage}에 증거를 확인 · {EVIDENCE_MODE[observation.mode] ?? observation.mode} · <time dateTime={observation.observed_at} title={observation.observed_at}>{agoLabel(observation.observed_at)}</time></p>
              {observation.reasons.length > 0 && <p className="warning">{observation.mode === "enforce" ? "막은 이유" : "부족한 것"}: {observation.reasons.map((reason) => EVIDENCE_REASON[reason] ?? reason).join(", ")}</p>}
              <ul>{observation.criteria.map((criterion) => <li key={criterion.criterion_id}>
                {criteria.find((entry) => entry.criterion.id === criterion.criterion_id)?.criterion.scenario ?? <code>{criterion.criterion_id}</code>}: {EVIDENCE_STATE[criterion.state] ?? criterion.state}{criterion.reason ? " · " + (EVIDENCE_REASON[criterion.reason] ?? criterion.reason) : ""}
              </li>)}</ul>
            </div>)}
          </details>)}
        </>}
      </section>
      {result.work_order && <section>
        <h3>같은 묶음의 작업</h3>
        {result.work_order.external_reference_url && <p className="task-result-url">외부 참조: {result.work_order.external_reference_url}</p>}
        {result.work_order.related_task_ids.length > 0 && <ul>{result.work_order.related_task_ids.map((id) =>
          <li key={id}><button type="button" className="button" disabled={!onOpenTask} onClick={() => onOpenTask?.(id)}>{id} 열기</button></li>)}</ul>}
      </section>}
      <details><summary>자세한 정보</summary><dl className="task-result-facts" data-testid="task-result-facts" data-current={freshness === "current"}>
        <dt>작업 ID</dt><dd><code>{taskId}</code></dd>
        {result.work_order && <><dt>Work order</dt><dd><code>{result.work_order.work_order_id}</code></dd></>}
        <dt>작업 상태</dt><dd>{TASK_STATUS_LABEL[taskStatus(task)]}</dd>
        <dt>Akra 의 확인</dt><dd>{evidenceKnown ? "통과 " + hostPass + "개 · 실패 " + hostFail + "개 / 전체 기준 " + criteria.length + "개" : "현재 상태 미확인"}</dd>
        <dt>작업자 보고</dt><dd>{evidenceKnown ? "통과 보고 " + workerPass + "개" : "현재 상태 미확인"}</dd>
        <dt>사람 면제</dt><dd>{evidenceKnown ? waived + "개" : "현재 상태 미확인"}</dd>
        <dt>이 작업의 PR 병합</dt><dd>{result.pr_lineage_complete
          ? new Set(ownPrs.filter((pr) => pr.merge_sha).map((pr) => pr.url)).size + "개에 병합 SHA가 기록됨"
          : "PR 연결을 모두 확인하지 못함"}</dd>
        <dt>외부 이슈 종료</dt><dd>확인되지 않음 (이 조회에 없습니다)</dd>
      </dl></details>
    </>}
  </div>;
}
