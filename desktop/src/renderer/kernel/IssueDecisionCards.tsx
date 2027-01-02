import { t } from "../../shared/i18n";
import { decisionEndText, decisionText } from "./kernelText";
import { T } from "../design/T";
import { TaskCriteriaEditor } from "./TaskCriteriaEditor";
import type { TaskAcceptanceCriterion, TaskAcceptanceChannel } from "./protocol";
import type { IssueDecisionFactRecord, IssueDecisionRequestState } from "./protocol";
import { useDesktopStore } from "../session/desktopStore";
import { issueArbiterWaitText, issueDecisionAnswerOrigin } from "./issueArbiter";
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
  const codexVersion = useDesktopStore((state) => state.gateway?.codexVersion);
  const { option, note } = draft;
  const setOption = (option: string) => onDraftChange?.({ ...draft, option });
  const setNote = (note: string) => onDraftChange?.({ ...draft, note });
  const open = state === "open";
  const arbiterWait = open ? request.arbiter_wait : null;
  const answerOrigin = state === "answered" ? issueDecisionAnswerOrigin(answerBy) : null;
  const delivery = issueDeliveryReview(request);
  const heading = delivery ? t("kernel.approveDelivery") : ISSUE_DECISION_KIND_LABEL[request.kind] ?? t("kernel.decision");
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
        {!stale && <span className="issues-status" data-status={state}>{arbiterWait ? t("kernel.waitsForAnswer") : delivery && open ? t("kernel.waitsForApproval") : ISSUE_DECISION_STATE_LABEL[state] ?? state}</span>}
      </div>
      {!stale && <>
        <p className="issues-decision-question" data-testid="issue-decision-question">{decisionText(request.question, request.question_code)}</p>
        {arbiterWait && <div className="issues-inline-notice muted" data-testid="issue-arbiter-wait" data-reason={arbiterWait.reason}>
          <p>{issueArbiterWaitText(arbiterWait.reason, codexVersion)}</p>
          <p>{t("kernel.answerBelow")}</p>
        </div>}
        {answerOrigin && <p className="issues-inline-notice muted" data-testid="issue-decision-origin">{answerOrigin}</p>}
        {delivery && <div className="issues-delivery-review" data-testid="issue-delivery-review">
          <p>{open ? t("kernel.changeWaits") : t("kernel.reviewedRange")}</p>
          <ul className="issues-reasons" aria-label={t("kernel.deliveryReasons")}>
            {delivery.reasons.map((reason) => <li key={reason.code} data-testid="issue-delivery-reason" data-reason={reason.code}>{reason.label}</li>)}
          </ul>
          <dl className="issues-facts">
            <div><dt>{t("kernel.baseCommit")}</dt><dd><code data-testid="issue-delivery-base">{delivery.baseSha}</code></dd></div>
            <div><dt>{t("kernel.deliveryCommit")}</dt><dd><code data-testid="issue-delivery-source">{delivery.sourceSha}</code></dd></div>
            <div><dt>{t("kernel.changedFiles")}</dt><dd data-testid="issue-delivery-files">{delivery.files}</dd></div>
            <div><dt>{t("kernel.changedLines")}</dt><dd data-testid="issue-delivery-lines">{delivery.lines}</dd></div>
          </dl>
        </div>}
        {deadline && <p className="issues-inline-notice muted" data-testid="issue-decision-deadline">
          <T k="kernel.answerBy" values={{ time: <time dateTime={deadline.dueAt}>{issueDeadlineDateLabel(deadline.dueAt)}</time> }} />
          {open && <>
            {" · "}<span data-testid="issue-decision-remaining">{deadline.remaining}{deadline.asOf && <> <T k="kernel.asOf" values={{ time: <time dateTime={deadline.asOf}>{issueDeadlineDateLabel(deadline.asOf)}</time> }} /></>}</span>{" "}
            <span data-testid="issue-decision-timeout">{deadline.afterDeadline}</span>
          </>}
        </p>}
        {reason && <p className="issues-inline-notice muted" data-testid="issue-decision-reason">{reason}</p>}
        <fieldset disabled={busy || !open} className="issues-decision-options">
          <legend className="visually-hidden">{t("kernel.chooseAnswer")}</legend>
          {request.options.map((choice) => (
            <label key={choice.id} className="issues-decision-option" data-recommended={request.recommended === choice.id}>
              <input type="radio" name={"issue-decision-" + request.id} value={choice.id} checked={option === choice.id} onChange={() => setOption(choice.id)} />
              <span>
                <span className="issues-decision-option-label">{decisionText(choice.label, choice.label_code)}{request.recommended === choice.id && <span className="issues-recommended">{t("kernel.recommended")}</span>}</span>
                <span className="issues-decision-effect">{decisionText(choice.effect, choice.effect_code)}</span>
              </span>
            </label>
          ))}
        </fieldset>
      </>}
      {open && (
        <>
          {adoptingCriteria && <section aria-label={t("kernel.confirmCriteria")} data-testid="issue-criteria-adoption">
            <p>{t("kernel.confirmCriteriaHint")}</p>
            {!stale && (request.criteria_scenarios ?? []).map((scenario, index) => {
              const id = "issue-criterion-" + (index + 1);
              const added = criteria.some((criterion) => criterion.id === id);
              return <label className="issues-input-label" key={id}>
                <span>{scenario}</span>
                <select aria-label={`${t("kernel.proposedCriterion")} ` + (index + 1) + ` ${t("kernel.channel")}`} value="" disabled={busy || added} onChange={(event) => {
                  const channel = event.target.value as TaskAcceptanceChannel;
                  if (!["command", "data", "http", "screen"].includes(channel)) return;
                  setCriteria([...criteria, { id, scenario, channel, essential: true }]);
                }}>
                  <option value="">{added ? t("kernel.criterionAdded") : t("kernel.chooseChannel")}</option>
                  <option value="command">{t("kernel.channelCommand")}</option><option value="data">{t("kernel.channelData")}</option><option value="http">HTTP</option><option value="screen">{t("kernel.channelScreen")}</option>
                </select>
              </label>;
            })}
            <TaskCriteriaEditor value={criteria} onChange={setCriteria} disabled={busy} idPrefix={"issue-" + request.id} />
            {invalidCriteria && <p className="muted">{t("kernel.criteriaInvalid")}</p>}
          </section>}
          <label className="issues-input-label">
            {noteRequired ? t("kernel.answerToShare") : t("kernel.noteToShare")} <span className="muted">{noteRequired ? t("kernel.requiredMark") : t("kernel.optionalMark")}</span>
            <textarea value={note} onChange={(event) => setNote(event.target.value)} disabled={busy} rows={2} maxLength={4_096} aria-invalid={tooLong} required={noteRequired} aria-required={noteRequired} placeholder={noteRequired ? t("kernel.answerPlaceholder") : t("kernel.notePlaceholder")} data-testid="issue-decision-note" />
          </label>
          {tooLong && <p className="issues-inline-notice error" role="alert">{t("kernel.noteTooLong")}</p>}
          <div className="issues-decision-footer">
            <span>{t("kernel.systemConfirms")}</span>
            <button type="button" className="issues-action-button primary" disabled={busy || stale || !selected || tooLong || missingNote || invalidCriteria} onClick={() => void onAnswer(request.id, option, note, adoptingCriteria ? criteria : undefined)} data-testid="issue-decision-answer">{busy ? t("kernel.processing") : t("kernel.confirmChoice")}</button>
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
    <section className="issues-decision-history" aria-label={t("kernel.earlierDecisions")} data-testid="issue-decision-history">
      <h3>{t("kernel.earlierDecisions")}</h3>
      {resolved.map(({ decision, request, resolution_reason }) => {
        const origin = decision.state === "answered" ? issueDecisionAnswerOrigin(decision.answer_by) : null;
        return (
          <details key={decision.decision_id} className="issues-history-item" open={opened.has(decision.decision_id)} onToggle={(event) => onToggle(decision.decision_id, event.currentTarget.open)}>
            <summary>
              <strong>{ISSUE_DECISION_KIND_LABEL[decision.kind] ?? t("kernel.earlierDecisions")}</strong>
              <span className="issues-status">{ISSUE_DECISION_STATE_LABEL[decision.state] ?? decision.state}</span>
              <span className="muted">{decisionEndText(resolution_reason)}</span>
            </summary>
            {request ? (
              <DecisionCard request={request} draft={{ option: decision.option ?? "", note: "" }} state={decision.state} answerBy={decision.answer_by} busy={true} reason={decisionEndText(resolution_reason) ?? t("kernel.decisionClosed")} onAnswer={noAnswer} />
            ) : (
              <article className="issues-decision-card" data-testid="issue-decision-history-item" data-state={decision.state}>
                {origin && <p className="issues-inline-notice muted" data-testid="issue-decision-origin">{origin}</p>}
                <p className="issues-inline-notice muted">{decisionEndText(resolution_reason) ?? t("kernel.decisionDone")}</p>
                <p className="issues-inline-notice muted">{t("kernel.decisionHidden")}</p>
              </article>
            )}
          </details>
        );
      })}
    </section>
  );
}
