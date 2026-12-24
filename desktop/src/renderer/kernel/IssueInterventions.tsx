import { useId, useState } from "react";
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
  const button = (action: (typeof actions)[number]) => <button type="button" className={"issues-action-button" + (action.command === "cancel_issue_work" ? " destructive" : "")} key={action.command} disabled={busy || !action.enabled} title={action.reason ?? undefined} aria-expanded={action.command === "steer_issue" ? steering : undefined} onClick={() => act(action.command)} data-testid={"issue-action-" + action.command}>{ISSUE_ACTION_LABEL[action.command]}</button>;
  return (
    <section className="issues-interventions" aria-label="이슈 개입" data-testid="issue-interventions">
      {!stale && <div id={listId} className="issues-more-actions" hidden={!open}>
        <div className="issues-action-list">{actions.filter((action) => !inFront(action)).map(button)}</div>
        {actions.filter((action) => !action.enabled && action.reason).map((action) => <p key={action.command} className="issues-action-reason" data-testid="issue-action-reason">{ISSUE_ACTION_LABEL[action.command]}: {action.reason}</p>)}
      </div>}
      {steering && steer?.enabled && (
        <form className="issues-steer" onSubmit={(event) => {
          event.preventDefault();
          if (!message.trim() || tooLong || busy || stale) return;
          void submit("steer_issue", message);
        }}>
          <label className="issues-input-label">작업자에게 보낼 추가 지시<textarea value={message} onChange={(event) => setMessage(event.target.value)} rows={3} disabled={busy} maxLength={65_536} aria-invalid={tooLong} data-testid="issue-steer-message" /></label>
          {tooLong && <p className="issues-inline-notice error" role="alert">추가 지시는 65,536바이트 이내로 적어 주세요.</p>}
          <div className="issues-form-actions">
            <button type="button" className="issues-action-button" disabled={busy} onClick={() => onDraftChange({ ...draft, steering: false })}>닫기</button>
            <button type="submit" className="issues-action-button primary" disabled={busy || stale || !message.trim() || tooLong} data-testid="issue-steer-send">추가 지시 보내기</button>
          </div>
        </form>
      )}
      {!stale && cancelling && cancel?.enabled && (
        <div className="issues-cancel-confirmation" role="group" aria-label="작업 취소 확인">
          <p>이 이슈의 자동 작업을 취소하고 실행 허가를 회수합니다. 지금 취소할까요?</p>
          <div className="issues-form-actions">
            <button type="button" className="issues-action-button" disabled={busy} onClick={() => onDraftChange({ ...draft, cancelling: false })}>돌아가기</button>
            <button type="button" className="issues-action-button destructive" disabled={busy} onClick={() => void submit("cancel_issue_work", undefined, true)} data-testid="issue-cancel-confirm">작업 취소 확인</button>
          </div>
        </div>
      )}
      {!stale && <div className="issues-control-bar">
        {control && <span className="issues-control-state" data-testid="issue-control-state">{control.cancelled ? "작업 취소됨" : control.taken_over ? "사용자가 맡음" : control.held ? "보류 중" : !control.tracked ? "추적 중지됨" : "추적 중"}</span>}
        {actions.filter(inFront).map(button)}
        <button type="button" className="issues-action-button" disabled={busy || !conversation || conversation.kind === "unavailable"} title={conversation?.kind === "unavailable" ? conversation.reason : undefined} onClick={() => void onOpenConversation()} data-testid="issue-open-conversation">내 대화로 열기</button>
        {actions.length > 0 && <button type="button" className="issues-action-button" aria-expanded={open} aria-controls={listId} onClick={() => setOpen(!open)} data-testid="issue-actions-more">작업 제어<Icon name={open ? "chevronDown" : "chevronRight"} size={13} /></button>}
      </div>}
    </section>
  );
}
