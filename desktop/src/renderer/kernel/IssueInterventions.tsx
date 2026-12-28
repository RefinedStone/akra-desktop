import { useId, useState } from "react";
import { t } from "../../shared/i18n";
import { actionReasonText } from "./kernelText";
import { Icon } from "../design/icons";
import { ISSUE_ACTION_LABEL, issueTextBytes, type IssueCommandOutcome, type IssueInterventionDraft, type IssueInterventionName, type ReadyIssueDetail } from "./issueInteractions";

/** 지금 할 수 있으면 막대에 바로 보인다. 나머지는 "작업 제어" 안에 있다. */
const FRONT_ACTIONS: readonly IssueInterventionName[] = ["steer_issue", "release_issue", "track_issue"];

/** 이슈 상세의 아래에 늘 보이는 막대이다. 추가 지시와 취소 확인은 막대 위에 열린다. */
export function IssueInterventions({ detail, busy, stale, onIntervene, onOpenConversation, draft, onDraftChange }: {
  detail: ReadyIssueDetail;
  busy: boolean;
  /** 다시 읽는 중이다. 쓰던 지시만 남기고 서버의 과거 상태와 동작은 숨긴다. */
  stale: boolean;
  draft: IssueInterventionDraft;
  onDraftChange(draft: IssueInterventionDraft, submitted?: IssueInterventionDraft): void;
  onIntervene(action: IssueInterventionName, message?: string, confirm?: boolean): Promise<IssueCommandOutcome>;
  onOpenConversation(): Promise<void>;
}) {
  const { message, steering, cancelling } = draft;
  const [open, setOpen] = useState(false);
  const listId = useId();
  const setMessage = (message: string) => onDraftChange({ ...draft, message });
  const actions = detail.actions ?? [];
  const control = detail.control;
  const steer = actions.find((action) => action.command === "steer_issue");
  const cancel = actions.find((action) => action.command === "cancel_issue_work");
  const conversation = detail.conversation;
  const tooLong = issueTextBytes(message) > 65_536;
  const submit = async (action: IssueInterventionName, message?: string, confirm?: boolean) => {
    // Connection은 실패를 표시하고 결과를 반환한다. 예상 밖의 reject도 초안과 폼을 보존한다.
    let outcome: IssueCommandOutcome;
    try { outcome = await onIntervene(action, message, confirm); } catch { return; }
    if (outcome !== "succeeded") return;
    if (action === "steer_issue") onDraftChange({ ...draft, steering: false, message: "" }, draft);
    if (action === "cancel_issue_work") onDraftChange({ ...draft, cancelling: false }, draft);
  };
  const act = (action: IssueInterventionName) => {
    setOpen(false);
    if (action === "steer_issue") { onDraftChange({ ...draft, steering: !steering, cancelling: false }); return; }
    if (action === "cancel_issue_work") { onDraftChange({ ...draft, cancelling: true, steering: false }); return; }
    void submit(action);
  };
  const inFront = (action: (typeof actions)[number]) => action.enabled && FRONT_ACTIONS.includes(action.command);
  const button = (action: (typeof actions)[number]) => <button type="button" className={"issues-action-button" + (action.command === "cancel_issue_work" ? " destructive" : "")} key={action.command} disabled={busy || !action.enabled} title={actionReasonText(action)} aria-expanded={action.command === "steer_issue" ? steering : undefined} onClick={() => act(action.command)} data-testid={"issue-action-" + action.command}>{ISSUE_ACTION_LABEL[action.command]}</button>;
  return (
    <section className="issues-interventions" aria-label={t("kernel.interventions")} data-testid="issue-interventions">
      {!stale && <div id={listId} className="issues-more-actions" hidden={!open}>
        <div className="issues-action-list">{actions.filter((action) => !inFront(action)).map(button)}</div>
        {actions.filter((action) => !action.enabled && action.reason).map((action) => <p key={action.command} className="issues-action-reason" data-testid="issue-action-reason">{ISSUE_ACTION_LABEL[action.command]}: {actionReasonText(action)}</p>)}
      </div>}
      {steering && steer?.enabled && (
        <form className="issues-steer" onSubmit={(event) => {
          event.preventDefault();
          if (!message.trim() || tooLong || busy || stale) return;
          void submit("steer_issue", message);
        }}>
          <label className="issues-input-label">{t("kernel.steerWorker")}<textarea value={message} onChange={(event) => setMessage(event.target.value)} rows={3} disabled={busy} maxLength={65_536} aria-invalid={tooLong} data-testid="issue-steer-message" /></label>
          {tooLong && <p className="issues-inline-notice error" role="alert">{t("kernel.steerTooLong")}</p>}
          <div className="issues-form-actions">
            <button type="button" className="issues-action-button" disabled={busy} onClick={() => onDraftChange({ ...draft, steering: false })}>{t("common.close")}</button>
            <button type="submit" className="issues-action-button primary" disabled={busy || stale || !message.trim() || tooLong} data-testid="issue-steer-send">{t("kernel.sendSteer")}</button>
          </div>
        </form>
      )}
      {!stale && cancelling && cancel?.enabled && (
        <div className="issues-cancel-confirmation" role="group" aria-label={t("kernel.confirmCancelWork")}>
          <p>{t("kernel.askCancelWork")}</p>
          <div className="issues-form-actions">
            <button type="button" className="issues-action-button" disabled={busy} onClick={() => onDraftChange({ ...draft, cancelling: false })}>{t("kernel.goBack")}</button>
            <button type="button" className="issues-action-button destructive" disabled={busy} onClick={() => void submit("cancel_issue_work", undefined, true)} data-testid="issue-cancel-confirm">{t("kernel.confirmCancelWork")}</button>
          </div>
        </div>
      )}
      {!stale && <div className="issues-control-bar">
        {control && <span className="issues-control-state" data-testid="issue-control-state">{control.cancelled ? t("kernel.workCancelled") : control.taken_over ? t("kernel.takenOver") : control.held ? t("kernel.held") : !control.tracked ? t("kernel.untracked") : t("kernel.tracked")}</span>}
        {actions.filter(inFront).map(button)}
        <button type="button" className="issues-action-button" disabled={busy || !conversation || conversation.kind === "unavailable"} title={conversation?.kind === "unavailable" ? t("kernel.noSafeConversation") : undefined} onClick={() => void onOpenConversation()} data-testid="issue-open-conversation">{t("kernel.openAsMine")}</button>
        {actions.length > 0 && <button type="button" className="issues-action-button" aria-expanded={open} aria-controls={listId} onClick={() => setOpen(!open)} data-testid="issue-actions-more">{t("kernel.workControls")}<Icon name={open ? "chevronDown" : "chevronRight"} size={13} /></button>}
      </div>}
    </section>
  );
}
