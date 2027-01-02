// 열린 스레드의 승인 요청이다 (P3 §6.4). 입력창 위에 붙는다. 다른 창에서 답하면 `serverRequest/resolved` 로 사라진다.
// 파일 변경 승인은 요청에 변경 내용이 없으므로, 같은 itemId 의 `fileChange` 아이템에서 diff 를 찾아 보여 준다 (R1).
// 진행 중인 `fileChange` 아이템은 실시간 `item/started` 로만 온다. `thread/turns/list`, `thread/read` 에는 없다
// (codex 0.159, 2026-11-06 실측). 그래서 요청이 온 뒤에 스레드를 연 창은 변경 내용을 받을 수 없다.
import { type KeyboardEvent as ReactKeyboardEvent, useMemo } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { T } from "../design/T";
import { useSettledClicks } from "../design/useSettledClicks";
import { useConversationStore } from "../session/desktopStore";
import { MOD_KEY } from "../session/uiStore";
import { answerKey, answersWithDecision, APPROVAL_DECISIONS, asksPermission, type ApprovalDecision, type PendingApproval } from "./approvals";
import { diffFileFromChange } from "./diff";
import { DiffFileList } from "./DiffView";
import { ElicitationForm, PermissionsDetail, UserInputForm } from "./ServerRequestForms";
import type { Transcript } from "./transcript";

export const APPROVAL_TITLE: Record<PendingApproval["kind"], string> = {
  command: t("conversation.approveCommand"),
  writeStdin: t("conversation.approveStdin"),
  fileChange: t("conversation.approveFiles"),
  permissions: t("conversation.approvePermissions"),
  mcpTool: t("conversation.approveTool"),
  userInput: t("conversation.modelQuestion"),
  elicitation: t("conversation.mcpInput"),
};

const DECISION_LABEL: Record<ApprovalDecision, string> = {
  accept: t("common.allow"),
  acceptForSession: t("conversation.allowSession"),
  decline: t("common.deny"),
};

const DECISION_KEY: Partial<Record<ApprovalDecision, string>> = { accept: `${MOD_KEY}⏎`, decline: `${MOD_KEY}⌫` };

function findFileChange(transcript: Transcript | null, turnId: string, itemId: string) {
  const item = transcript?.turns.find((turn) => turn.id === turnId)?.items.find((candidate) => candidate.id === itemId);
  return item?.type === "fileChange" ? item : null;
}

function ApprovalChanges({ threadId, turnId, itemId }: { threadId: string; turnId: string; itemId: string }) {
  const item = useConversationStore(state => state.transcript?.threadId === threadId ? findFileChange(state.transcript, turnId, itemId) : null);
  const files = useMemo(() => item?.changes.map(diffFileFromChange) ?? [], [item]);
  if (files.length === 0) {
    return (
      <p data-testid="approval-changes-missing">
        {t("conversation.changeNotReceived")}
      </p>
    );
  }
  return (
    <div className="approval-changes" data-testid="approval-changes">
      <DiffFileList files={files} defaultOpen />
    </div>
  );
}

/** 짧게 보인 명령의 원문이다. 셸의 경로와 옵션이 있다. */
export function FullCommand({ text, className }: { text: string; className: string }) {
  return <details className="full-command" data-testid="full-command"><summary>{t("conversation.wholeCommand")}</summary><pre className={className} data-command={text}>{text}</pre></details>;
}

export function ApprovalDetails({ approval }: { approval: PendingApproval }) {
  return <>
    {approval.command && <pre className="approval-command" data-command={approval.command}><span className="prompt">$</span> {approval.command}</pre>}
    {approval.fullCommand && <FullCommand text={approval.fullCommand} className="approval-command" />}
    {approval.reason && <p>{approval.reason}</p>}
    {(approval.network || approval.grantRoot) && <ul className="approval-permissions" data-testid="approval-scope">
      {approval.network && <li><T k="conversation.network" values={{ host: <code>{approval.network.host}</code>, protocol: approval.network.protocol }} /></li>}
      {approval.grantRoot && <li><T k="conversation.sessionWrite" values={{ root: <code>{approval.grantRoot}</code> }} /></li>}
    </ul>}
    {approval.kind === "fileChange" && <ApprovalChanges threadId={approval.threadId} turnId={approval.turnId} itemId={approval.itemId} />}
    {approval.tool && <p><code>{approval.tool.name}</code></p>}
    {approval.tool && (approval.tool.params.length === 0 ? <p>{t("conversation.noArguments")}</p> : <dl className="approval-params" data-testid="approval-params">
      {approval.tool.params.map(({ name, value }) => <div key={name}><dt>{name}</dt><dd>{value}</dd></div>)}
    </dl>)}
    {approval.permissions && <PermissionsDetail permissions={approval.permissions} />}
  </>;
}

// 버튼을 누른 채로 입력창에 복귀하면 남은 반복 입력이 초안을 보내거나 지울 수 있다.
function restoreComposer(input: HTMLTextAreaElement, key: string) {
  const guard = new AbortController();
  const { signal } = guard;
  input.addEventListener("keydown", event => {
    if (event.key !== key) return;
    if (!event.repeat) { guard.abort(); return; }
    event.preventDefault();
    event.stopPropagation();
  }, { signal });
  input.addEventListener("keyup", event => { if (event.key === key) guard.abort(); }, { signal });
  input.addEventListener("blur", () => guard.abort(), { signal });
  input.focus();
  if (document.activeElement !== input) guard.abort();
}

export function ApprovalPrompt({
  onAnswer,
  onRespond,
}: {
  onAnswer(requestId: PendingApproval["requestId"], decision: ApprovalDecision): void;
  /** 양식으로 답하는 요청(사용자 입력, elicitation)의 응답을 보낸다. */
  onRespond(requestId: PendingApproval["requestId"], result: unknown): void;
}) {
  // 원격 host 의 보기에서는 그 host 의 저장소를 읽는다 (plan 37 C3).
  const openThreadId = useConversationStore((state) => state.openThreadId);
  const pending = useConversationStore((state) => state.pendingApprovals);
  const approvals = pending.filter((approval) => approval.threadId === openThreadId);
  const cards = useSettledClicks(approvals.map(({ requestId }) => requestId).join());

  function answer(target: HTMLElement, approval: PendingApproval, decision: ApprovalDecision, key?: string) {
    const input = target.closest(".composer-area")?.querySelector<HTMLTextAreaElement>(".composer > textarea");
    onAnswer(approval.requestId, decision);
    if (input && key) restoreComposer(input, key);
    else input?.focus();
  }

  function decide(event: ReactKeyboardEvent<HTMLDivElement>, approval: PendingApproval) {
    if (event.key !== "Enter" && event.key !== "Backspace") return;
    // 한글 조합을 마치거나 키를 누르고 있을 때 버튼의 기본 클릭도 막는다.
    if (event.repeat || event.nativeEvent.isComposing || event.keyCode === 229) {
      event.preventDefault();
      return;
    }
    if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey || event.defaultPrevented) return;
    event.preventDefault();
    answer(event.currentTarget, approval, event.key === "Enter" ? "accept" : "decline", event.key);
  }

  if (approvals.length === 0) {
    return null;
  }
  return (
    <section ref={cards} className="approvals" data-testid="approvals">
      {approvals.map((approval) => (
        <div key={String(approval.requestId)} className={asksPermission(approval) ? "approval-card" : "question-card"} role="alertdialog" aria-label={APPROVAL_TITLE[approval.kind]} data-testid="approval">
          <header>
            <Icon name={asksPermission(approval) ? "alert" : "message"} />
            <strong>{APPROVAL_TITLE[approval.kind]}</strong>
            {approval.cwd && <span className="approval-cwd">{approval.cwd}</span>}
          </header>
          {answersWithDecision(approval.kind) ? <div className="approval-body" data-testid="approval-body">
            <ApprovalDetails approval={approval} />
            <span className="approval-more" data-testid="approval-more">{t("conversation.moreBelow")}</span>
          </div> : <ApprovalDetails approval={approval} />}
          {approval.questions && <UserInputForm requestKey={answerKey(approval)} questions={approval.questions} onRespond={(result) => onRespond(approval.requestId, result)} />}
          {approval.elicitation && <ElicitationForm requestKey={answerKey(approval)} request={approval.elicitation} onRespond={(result) => onRespond(approval.requestId, result)} />}
          {answersWithDecision(approval.kind) && <div className="approval-buttons" data-approval-decisions role="group" tabIndex={-1}
            aria-label={APPROVAL_TITLE[approval.kind]} onKeyDown={event => decide(event, approval)}>
            {APPROVAL_DECISIONS.filter((decision) => decision !== "acceptForSession" || approval.tool?.session !== false).map((decision) => (
              <button
                key={decision}
                type="button"
                className={decision === "accept" ? "button primary" : "button"}
                onClick={event => answer(event.currentTarget, approval, decision, event.detail === 0 ? "Enter" : undefined)}
                data-testid={`approval-${decision}`}
              >
                {DECISION_LABEL[decision]}
                {DECISION_KEY[decision] && <kbd>{DECISION_KEY[decision]}</kbd>}
              </button>
            ))}
            {approval.tool?.session && <span className="muted">{t("conversation.sessionToolHint")}</span>}
          </div>}
        </div>
      ))}
    </section>
  );
}
