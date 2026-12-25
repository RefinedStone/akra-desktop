import { TaskCriteriaEditor } from "./TaskCriteriaEditor";
import type { TaskAcceptanceCriterion, TaskAcceptanceChannel } from "./protocol";
import type { IssueDecisionFactRecord, IssueDecisionRequestState } from "./protocol";
import { ISSUE_ARBITER_WAIT_TEXT, issueDecisionAnswerOrigin } from "./issueArbiter";
import { issueDeadlineDateLabel, issueDecisionDeadline } from "./issueDecisionDeadline";
import { issueDeliveryReview } from "./issueDeliveryReview";
import { EMPTY_ISSUE_DECISION_DRAFT, ISSUE_DECISION_KIND_LABEL, ISSUE_DECISION_STATE_LABEL, decisionDraftIdentity, issueTextBytes, type IssueDecisionDraft, type ReadyIssueDetail } from "./issueInteractions";

export interface IssueDecisionCardsProps {
  decisions: readonly IssueDecisionRequestState[];
  asOfUnixMs?: number | null;
  busy: boolean;
  /** 다시 읽는 중이다. 쓰던 답만 남기고 서버의 과거 질문과 선택지는 숨긴다. */
  stale?: boolean;
  drafts: ReadonlyMap<string, IssueDecisionDraft>;
  onDraftChange(key: string, draft: IssueDecisionDraft): void;
  onAnswer(decisionId: string, option: string, note: string, criteria?: TaskAcceptanceCriterion[]): Promise<void>;
}

/** 질문·선택지·권고는 현재 공개 정책을 통과한 서버 표시값만 사용한다. */
function DecisionCard({ request, busy, stale = false, asOfUnixMs, state = request.state, reason, answerBy, onAnswer, draft = EMPTY_ISSUE_DECISION_DRAFT, onDraftChange }: {
  request: IssueDecisionRequestState;
  busy: boolean;
  stale?: boolean;
  asOfUnixMs?: number | null;
  state?: string;
  reason?: string;
  answerBy?: IssueDecisionFactRecord["answer_by"];
  onAnswer: IssueDecisionCardsProps["onAnswer"];
  draft?: IssueDecisionDraft;
  onDraftChange?(draft: IssueDecisionDraft): void;
}) {
  const { option, note } = draft;
  const setOption = (option: string) => onDraftChange?.({ ...draft, option });
  const setNote = (note: string) => onDraftChange?.({ ...draft, note });
  const open = state === "open";
  const arbiterWait = open ? request.arbiter_wait : null;
  const answerOrigin = state === "answered" ? issueDecisionAnswerOrigin(answerBy) : null;
  const delivery = issueDeliveryReview(request);
  const heading = delivery ? "결과 제출 승인" : ISSUE_DECISION_KIND_LABEL[request.kind] ?? "결정";
  const deadline = issueDecisionDeadline(request, asOfUnixMs);
  const tooLong = issueTextBytes(note) > 4_096;
  const selected = request.options.some((value) => value.id === option);
  const noteRequired = request.kind === "agent_question" && option === "reply";
  const missingNote = noteRequired && note.trim().length === 0;
  const adoptingCriteria = request.kind === "start_approval" && !request.basis.work_order_id && option === "start";
  const criteria = draft.criteria ?? [];
  const invalidCriteria = adoptingCriteria && (criteria.length === 0 || criteria.length > 64 || criteria.some((value) => !value.scenario.trim() || issueTextBytes(value.scenario) > 4_096) || criteria.reduce((total, value) => total + issueTextBytes(value.id) + issueTextBytes(value.scenario), 0) > 16_384);
  const setCriteria = (criteria: TaskAcceptanceCriterion[]) => onDraftChange?.({ ...draft, criteria });
  return (
    <section className="issues-decision-card" data-testid="issue-decision-card" data-decision-id={request.id} data-state={state} aria-label={heading}>
      <div className="issues-decision-heading">
        <strong>{heading}</strong>
        {!stale && <span className="issues-status" data-status={state}>{arbiterWait ? "사람 답변 대기" : delivery && open ? "사람 승인 대기" : ISSUE_DECISION_STATE_LABEL[state] ?? state}</span>}
      </div>
      {!stale && <>
        <p className="issues-decision-question" data-testid="issue-decision-question">{request.question}</p>
        {arbiterWait && <div className="issues-inline-notice muted" data-testid="issue-arbiter-wait" data-reason={arbiterWait.reason}>
          <p>{ISSUE_ARBITER_WAIT_TEXT[arbiterWait.reason]}</p>
          <p>사람의 답변을 기다립니다. 아래에서 답변을 선택할 수 있습니다.</p>
        </div>}
        {answerOrigin && <p className="issues-inline-notice muted" data-testid="issue-decision-origin">{answerOrigin}</p>}
        {delivery && <div className="issues-delivery-review" data-testid="issue-delivery-review">
          <p>{open ? "이 변경에 대한 사람의 답변을 기다립니다." : "이 결정에서 검토한 변경 범위입니다."}</p>
          <ul className="issues-reasons" aria-label="결과 제출 검토 이유">
            {delivery.reasons.map((reason) => <li key={reason.code} data-testid="issue-delivery-reason" data-reason={reason.code}>{reason.label}</li>)}
          </ul>
          <dl className="issues-facts">
            <div><dt>비교 기준 커밋</dt><dd><code data-testid="issue-delivery-base">{delivery.baseSha}</code></dd></div>
            <div><dt>제출 대상 커밋</dt><dd><code data-testid="issue-delivery-source">{delivery.sourceSha}</code></dd></div>
            <div><dt>변경 파일</dt><dd data-testid="issue-delivery-files">{delivery.files}</dd></div>
            <div><dt>변경 줄</dt><dd data-testid="issue-delivery-lines">{delivery.lines}</dd></div>
          </dl>
        </div>}
        {deadline && <p className="issues-inline-notice muted" data-testid="issue-decision-deadline">
          응답 기한 <time dateTime={deadline.dueAt}>{issueDeadlineDateLabel(deadline.dueAt)}</time>
          {open && <>
            {" · "}<span data-testid="issue-decision-remaining">{deadline.remaining}{deadline.asOf && <> (<time dateTime={deadline.asOf}>{issueDeadlineDateLabel(deadline.asOf)}</time> 조회 기준)</>}</span>{" "}
            <span data-testid="issue-decision-timeout">{deadline.afterDeadline}</span>
          </>}
        </p>}
        {reason && <p className="issues-inline-notice muted" data-testid="issue-decision-reason">{reason}</p>}
        <fieldset disabled={busy || !open} className="issues-decision-options">
          <legend className="visually-hidden">답변 선택</legend>
          {request.options.map((choice) => (
            <label key={choice.id} className="issues-decision-option" data-recommended={request.recommended === choice.id}>
              <input type="radio" name={"issue-decision-" + request.id} value={choice.id} checked={option === choice.id} onChange={() => setOption(choice.id)} />
              <span>
                <span className="issues-decision-option-label">{choice.label}{request.recommended === choice.id && <span className="issues-recommended">권고</span>}</span>
                <span className="issues-decision-effect">{choice.effect}</span>
              </span>
            </label>
          ))}
        </fieldset>
      </>}
      {open && (
        <>
          {adoptingCriteria && <section aria-label="이슈 완료 기준 확정" data-testid="issue-criteria-adoption">
            <p>이슈의 완료 기준을 작업에 연결합니다. 검증 채널과 필수 여부를 확인한 뒤 시작하세요.</p>
            {!stale && (request.criteria_scenarios ?? []).map((scenario, index) => {
              const id = "issue-criterion-" + (index + 1);
              const added = criteria.some((criterion) => criterion.id === id);
              return <label className="issues-input-label" key={id}>
                <span>{scenario}</span>
                <select aria-label={"제안 기준 " + (index + 1) + " 검증 채널"} value="" disabled={busy || added} onChange={(event) => {
                  const channel = event.target.value as TaskAcceptanceChannel;
                  if (!["command", "data", "http", "screen"].includes(channel)) return;
                  setCriteria([...criteria, { id, scenario, channel, essential: true }]);
                }}>
                  <option value="">{added ? "작업 기준에 추가됨" : "검증 채널을 선택하여 추가…"}</option>
                  <option value="command">명령</option><option value="data">데이터</option><option value="http">HTTP</option><option value="screen">화면</option>
                </select>
              </label>;
            })}
            <TaskCriteriaEditor value={criteria} onChange={setCriteria} disabled={busy} idPrefix={"issue-" + request.id} />
            {invalidCriteria && <p className="muted">작업 완료 기준을 한 개 이상 작성하고 검증 채널을 선택하세요. 각 기준은 4,096바이트 이내여야 합니다.</p>}
          </section>}
          <label className="issues-input-label">
            {noteRequired ? "공유할 답변" : "공유할 추가 설명"} <span className="muted">{noteRequired ? "(필수)" : "(선택)"}</span>
            <textarea value={note} onChange={(event) => setNote(event.target.value)} disabled={busy} rows={2} maxLength={4_096} aria-invalid={tooLong} required={noteRequired} aria-required={noteRequired} placeholder={noteRequired ? "원래 대화를 확인한 뒤 답변을 적어 주세요." : "선택에 필요한 설명을 적어 주세요."} data-testid="issue-decision-note" />
          </label>
          {tooLong && <p className="issues-inline-notice error" role="alert">추가 설명은 4,096바이트 이내로 적어 주세요.</p>}
          <div className="issues-decision-footer">
            <span>시스템 확인 창에서 한 번 더 확인합니다.</span>
            <button type="button" className="issues-action-button primary" disabled={busy || stale || !selected || tooLong || missingNote || invalidCriteria} onClick={() => void onAnswer(request.id, option, note, adoptingCriteria ? criteria : undefined)} data-testid="issue-decision-answer">{busy ? "처리 중…" : "선택 확인"}</button>
          </div>
        </>
      )}
    </section>
  );
}

export function IssueDecisionCards({ decisions, asOfUnixMs, busy, stale = false, onAnswer, drafts, onDraftChange }: IssueDecisionCardsProps) {
  if (decisions.length === 0) return null;
  return (
    <div className="issues-decisions" data-testid="issue-decisions">
      {decisions.map((request) => {
        const key = decisionDraftIdentity(request);
        return <DecisionCard key={key} request={request} busy={busy} stale={stale} asOfUnixMs={asOfUnixMs} onAnswer={onAnswer} draft={drafts.get(key)} onDraftChange={(draft) => onDraftChange(key, draft)} />;
      })}
    </div>
  );
}

const noAnswer = async () => {};

/** 끝난 결정이다. 한 줄로 접어 두고, 펼치면 그때의 질문과 선택지를 보인다. */
export function IssueDecisionHistory({ decisions, history, opened, onToggle }: {
  decisions: readonly IssueDecisionRequestState[]; history: ReadyIssueDetail["decision_history"];
  /** 펼친 결정의 id 이다. 상세를 다시 읽으면 이 목록이 새로 그려지므로 부모가 가진다. */
  opened: ReadonlySet<string>; onToggle(id: string, open: boolean): void;
}) {
  const openIds = new Set(decisions.map((request) => request.id));
  const resolved = (history ?? []).filter((entry) => !openIds.has(entry.decision.decision_id));
  if (resolved.length === 0) return null;
  return (
    <section className="issues-decision-history" aria-label="이전 결정" data-testid="issue-decision-history">
      <h3>이전 결정</h3>
      {resolved.map(({ decision, request, resolution_reason }) => {
        const origin = decision.state === "answered" ? issueDecisionAnswerOrigin(decision.answer_by) : null;
        return (
          <details key={decision.decision_id} className="issues-history-item" open={opened.has(decision.decision_id)} onToggle={(event) => onToggle(decision.decision_id, event.currentTarget.open)}>
            <summary>
              <strong>{ISSUE_DECISION_KIND_LABEL[decision.kind] ?? "이전 결정"}</strong>
              <span className="issues-status">{ISSUE_DECISION_STATE_LABEL[decision.state] ?? decision.state}</span>
              <span className="muted">{resolution_reason?.summary}</span>
            </summary>
            {request ? (
              <DecisionCard request={request} draft={{ option: decision.option ?? "", note: "" }} state={decision.state} answerBy={decision.answer_by} busy={true} reason={resolution_reason?.summary ?? "완료된 결정은 다시 답할 수 없습니다."} onAnswer={noAnswer} />
            ) : (
              <article className="issues-decision-card" data-testid="issue-decision-history-item" data-state={decision.state}>
                {origin && <p className="issues-inline-notice muted" data-testid="issue-decision-origin">{origin}</p>}
                <p className="issues-inline-notice muted">{resolution_reason?.summary ?? "완료된 결정입니다."}</p>
                <p className="issues-inline-notice muted">이전 질문과 선택지는 현재 공개 범위에서 표시할 수 없습니다.</p>
              </article>
            )}
          </details>
        );
      })}
    </section>
  );
}
