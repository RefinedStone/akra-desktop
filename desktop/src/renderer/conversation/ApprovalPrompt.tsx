// 열린 스레드의 승인 요청이다 (P3 §6.4). 입력창 위에 붙는다. 다른 창에서 답하면 `serverRequest/resolved` 로 사라진다.
// 파일 변경 승인은 요청에 변경 내용이 없으므로, 같은 itemId 의 `fileChange` 아이템에서 diff 를 찾아 보여 준다 (R1).
// 진행 중인 `fileChange` 아이템은 실시간 `item/started` 로만 온다. `thread/turns/list`, `thread/read` 에는 없다
// (codex 0.159, 2026-11-06 실측). 그래서 요청이 온 뒤에 스레드를 연 창은 변경 내용을 받을 수 없다.
import { type KeyboardEvent as ReactKeyboardEvent, useMemo } from "react";

import { Icon } from "../design/icons";
import { useConversationStore } from "../session/desktopStore";
import { MOD_KEY } from "../session/uiStore";
import { answerKey, answersWithDecision, APPROVAL_DECISIONS, asksPermission, type ApprovalDecision, type PendingApproval } from "./approvals";
import { diffFileFromChange } from "./diff";
import { DiffFileList } from "./DiffView";
import { ElicitationForm, PermissionsDetail, UserInputForm } from "./ServerRequestForms";
import type { Transcript } from "./transcript";

export const APPROVAL_TITLE: Record<PendingApproval["kind"], string> = {
  command: "명령 실행 승인",
  writeStdin: "실행 중인 프로세스에 입력 보내기 승인",
  fileChange: "파일 변경 승인",
  permissions: "추가 권한 승인",
  mcpTool: "도구 사용 승인",
  userInput: "모델의 질문",
  elicitation: "MCP 서버의 입력 요청",
};

const DECISION_LABEL: Record<ApprovalDecision, string> = {
  accept: "허용",
  acceptForSession: "이 세션 동안 허용",
  decline: "거부",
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
        이 창은 요청이 온 뒤에 스레드를 열어서 변경 내용을 받지 못했습니다. 요청을 처음 받은 창에서 확인하세요.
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
  return <details className="full-command" data-testid="full-command"><summary>셸까지 전체 명령</summary><pre className={className} data-command={text}>{text}</pre></details>;
}

export function ApprovalDetails({ approval }: { approval: PendingApproval }) {
  return <>
    {approval.command && <pre className="approval-command" data-command={approval.command}><span className="prompt">$</span> {approval.command}</pre>}
    {approval.fullCommand && <FullCommand text={approval.fullCommand} className="approval-command" />}
    {approval.reason && <p>{approval.reason}</p>}
    {(approval.network || approval.grantRoot) && <ul className="approval-permissions" data-testid="approval-scope">
      {approval.network && <li>네트워크 접속: <code>{approval.network.host}</code> ({approval.network.protocol})</li>}
      {approval.grantRoot && <li>이 세션 동안 쓰기: <code>{approval.grantRoot}</code></li>}
    </ul>}
    {approval.kind === "fileChange" && <ApprovalChanges threadId={approval.threadId} turnId={approval.turnId} itemId={approval.itemId} />}
    {approval.tool && <p><code>{approval.tool.name}</code></p>}
    {approval.tool && (approval.tool.params.length === 0 ? <p>보낼 값 없이 부릅니다.</p> : <dl className="approval-params" data-testid="approval-params">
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
    <section className="approvals" data-testid="approvals">
      {approvals.map((approval) => (
        <div key={String(approval.requestId)} className={asksPermission(approval) ? "approval-card" : "question-card"} role="alertdialog" aria-label={APPROVAL_TITLE[approval.kind]} data-testid="approval">
          <header>
            <Icon name={asksPermission(approval) ? "alert" : "message"} />
            <strong>{APPROVAL_TITLE[approval.kind]}</strong>
            {approval.cwd && <span className="approval-cwd">{approval.cwd}</span>}
          </header>
          {answersWithDecision(approval.kind) ? <div className="approval-body" data-testid="approval-body">
            <ApprovalDetails approval={approval} />
            <span className="approval-more" data-testid="approval-more">아래에 내용이 더 있습니다</span>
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
            {approval.tool?.session && <span className="muted">세션 동안 허용하면 보낼 값이 달라도 이 도구를 다시 묻지 않습니다.</span>}
          </div>}
        </div>
      ))}
    </section>
  );
}
