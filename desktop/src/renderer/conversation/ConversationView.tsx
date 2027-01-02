// 열린 스레드의 대화 기록이다. 긴 대화는 보이는 턴만 그린다 (P3 §7, 가상 스크롤).
// 도구 호출은 한 줄 요약으로 접고, 계획은 체크 목록으로, 변경은 요약 카드로 보여 준다 (R10).
// 사용자가 맨 아래를 보고 있으면 새 내용이 올 때 맨 아래를 따라간다. 위로 올려 읽는 중이면 따라가지 않는다.
import { turnErrorText } from "../session/goalText";
import { measureElement, useVirtualizer, type VirtualItem, type Virtualizer } from "@tanstack/react-virtual";
import { createContext, memo, type ReactNode, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { useShallow } from "zustand/react/shallow";

import { t } from "../../shared/i18n";
import type { TurnPlanStep } from "../../shared/protocol/generated/v2/TurnPlanStep";
import type { Turn as ProtocolTurn } from "../../shared/protocol/generated/v2/Turn";
import type { TurnStatus } from "../../shared/protocol/generated/v2/TurnStatus";
import { Icon, type IconName } from "../design/icons";
import { useReturnFocus } from "../design/useReturnFocus";
import type { TaskDraftSource } from "../kernel/TaskEditor";
import { limitReleaseLabel, useAccountLimits } from "../session/accountLimits";
import { LimitResetButton } from "../views/LimitResetButton";
import { loginStep, useCodexLogin } from "../session/codexLogin";
import { terminalOfOpenThread } from "../session/claudeTerminals";
import type { ThreadImageRef } from "../session/turnPages";
import { ConversationStoreContext, openThreadTitle, useConversationStore } from "../session/desktopStore";
import { useRunningCommands } from "../session/runningCommand";
import { useSettings } from "../session/settingsStore";
import { openReview, progressToast, toast, useUiStore } from "../session/uiStore";
import { AgentAnswerContext, AgentAskCard } from "./AgentAskCard";
import { type AnswerFiles, AnswerFilesContext } from "./answerFile";
import { AnswerMemory } from "./AnswerMemory";
import { asksPermission } from "./approvals";
import { AnswerImage } from "./AnswerImage";
import { FullCommand } from "./ApprovalPrompt";
import { GeneratedImage } from "./GeneratedImage";
import { isRemoteExecution } from "../session/akraExecution";
import { answeredAgentIds, answeredAskIds } from "./agentAsk";
import { AgentViewCard } from "./AgentViewCard";
import { latestViewId } from "./agentView";
import { ConversationMenu, conversationMenuTarget, type ConversationMenuTarget } from "./ConversationMenu";
import { conversationMarkdown } from "./conversationMarkdown";
import { copyText } from "./copyText";
import { QuestionBar } from "./QuestionBar";
import { questionAt, questionsOf, STEP_QUESTION } from "./questionNav";
import { memoryOnLeave, newContentTurnId, restoreStep } from "./newContent";
import { diffFileFromChange } from "./diff";
import { DiffFileList } from "./DiffView";
import { TurnChanges } from "./TurnChanges";
import { TurnCommits } from "./TurnCommits";
import { findNeedle, findTurns, findWork, foundLine, oneLine, shownAnswer, stepText } from "./find";
import { findRanges, showInside } from "./findRanges";
import { ItemView } from "./ItemView";
import { SeenPictures } from "./SeenPictures";
import { Slot } from "../slots";
import { Picture } from "../design/Picture";
import { Markdown } from "./Markdown";
import { ReadImageContext } from "./SavedImage";
import { waitingSteers } from "./steers";
import { type TurnView, turnMoment, turnsWithOtherWriter, turnsWithTerminal } from "./transcript";
import { type ReadingPlace, readingPlaceOf, rectOfPlace } from "./readingPlace";
import { dayBefore, endedAt } from "./turnTime";
import { chatgptProblem, CONTINUE_PROMPT, isUnauthorized, serverMessage, turnImages, turnInput, turnProblem } from "./turnEnding";
import { activitySummary, advisoryResult, answerText, codeCall, foldsWork, formatDuration, type GeneratedImageItem, groupWork, isUnverifiedChatgptTool, type StepItem, type StepKind, stepDetail, stepKind, stepPage, stepPictures, stepStatus, stepSummary, stepTestId, turnBlocks, type TurnBlock, type UserAttachment, type WorkBlock, webResults, writtenText } from "./turnBlocks";

const ESTIMATED_TURN_HEIGHT = 320;
const BOTTOM_THRESHOLD_PX = 64;
/** 답의 시작을 보일 때 그 위에 남기는 높이이다. 작업 과정의 줄이 보인다. */
const ANSWER_MARGIN_PX = 48;
/** 질문으로 갈 때 그 위에 두는 틈이다. */
const QUESTION_MARGIN_PX = 16;
/** 이 높이에 걸친 턴의 질문을 보인다. 질문 위의 틈보다 크고 턴 사이의 빈 칸(28px)보다 작아야 한다. */
const TOP_LINE_PX = 24;

const STEP_ICON: Record<StepKind, IconName> = { read: "file", search: "search", edit: "pencil", command: "terminal", tool: "bolt", web: "globe", image: "eye", wait: "clock", agent: "stack" };
const STEP_VERB: Record<StepKind, string> = { read: t("common.read"), search: t("conversation.verbSearch"), edit: t("conversation.edit"), command: t("conversation.verbRun"), tool: t("conversation.verbTool"), web: t("conversation.verbWeb"), image: t("conversation.picture"), wait: t("conversation.verbWait"), agent: t("conversation.verbAgent") };

const REQUEST_VERB: Partial<Record<StepKind, string>> = { command: t("conversation.verbCommand"), edit: t("conversation.verbFiles"), tool: t("conversation.verbTool") };

/** 모델이 본 그림이다. 읽지 못하면 아래의 경로만 남는다. */
function ViewedImage({ path }: { path: string }) {
  const local = useContext(AnswerFilesContext);
  return local && <div className="step-image"><AnswerImage folder={local.folder} files={local.files} path={path} alt={path.split(/[\\/]/).at(-1) ?? path}>{null}</AnswerImage></div>;
}

/** 단계의 명령, 코드, 출력이다. 길면 상자 안에서 스크롤하고, 단추로 상자를 글의 길이만큼 키운다.
 * `atEnd` 이면 끝을 보인다. 실패했거나 진행 중인 명령의 오류와 새 줄은 대개 끝에 있다.
 * 진행 중에 펼쳤으면 성공으로 끝나도 마지막 줄까지 따라간다. 사람이 위로 올리면 따라가지 않는다. */
function StepText({ text, atEnd = false, command = false, className, testId }: { text: string; atEnd?: boolean; command?: boolean; className?: string; testId?: string }) {
  const box = useRef<HTMLPreElement>(null);
  const follow = useRef(true);
  const [openedAtEnd] = useState(atEnd);
  const [whole, setWhole] = useState(false);
  /** 글이 상자보다 길다. 긴 줄은 접혀서 여러 줄이 되므로 줄의 수로는 모른다. */
  const [long, setLong] = useState(false);
  const lines = text.split("\n").length;
  useLayoutEffect(() => {
    const pre = box.current;
    if (!pre || whole) return;
    const measure = () => setLong(pre.scrollHeight > pre.clientHeight);
    measure();
    // 패널을 열어 상자가 좁아지면 줄이 더 접힌다.
    const observer = new ResizeObserver(measure);
    observer.observe(pre);
    return () => observer.disconnect();
  }, [text, whole]);
  useLayoutEffect(() => {
    if ((atEnd || openedAtEnd) && follow.current && box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [text, atEnd, openedAtEnd, whole]);
  return <>
    <pre ref={box} className={["step-output", command && "step-command", className, whole && "step-whole"].filter(Boolean).join(" ")} data-testid={testId}
      onScroll={({ currentTarget: { scrollHeight, scrollTop, clientHeight } }) => {
        follow.current = scrollHeight - scrollTop - clientHeight < 8;
      }}>{command && <><span className="prompt">$</span>{" "}</>}{text}</pre>
    {(long || whole) && <button type="button" className="ghost step-more" aria-expanded={whole} data-testid="step-more" onClick={() => {
      const pre = box.current!, above = pre.scrollTop;
      flushSync(() => setWhole(!whole));
      // 접으면 이 단추가 위로 간다. 상자의 앞이 화면 밖이면 그리로 간다.
      if (whole) { pre.scrollIntoView({ block: "nearest" }); return; }
      // 펴면 상자에서 보던 줄을 제자리에 둔다. 대화 목록이 새 높이를 잰 다음이어야 한다. 먼저 옮기면 목록이 한 번 더 옮긴다.
      const measured = new ResizeObserver(() => {
        measured.disconnect();
        // 그 사이에 이 줄이 화면을 떠났으면 옮길 것이 없다.
        const list = pre.closest(".conversation");
        if (list) list.scrollTop += above;
      });
      measured.observe(pre);
    }}>{whole ? t("common.collapse") : t("conversation.showAll", { size: lines > 1 ? t("conversation.lineCount", { count: lines }) : t("conversation.characterCount", { count: text.length }) })}</button>}
  </>;
}

/** 대화 안에서 찾는 글이다 (소문자). 접힌 과정에 그 글이 있으면 편다. */
const FindNeedleContext = createContext("");
/** 작업 단계에서도 찾을 때만 있다. */
const FindWorkContext = createContext("");
/** 찾기를 닫아도 마지막에 찾은 것을 준다. 찾아서 편 것이 저절로 접히면 보던 글이 사라진다. 사람이 접으면 `forget` 을 부른다. */
function useLastFound<T>(needle: string, found: T): [T, forget: () => void] {
  const last = useRef(found);
  const [, redraw] = useState({});
  if (needle !== "") last.current = found;
  return [last.current, () => { last.current = found; redraw({}); }];
}

type ReadLastTurn = (threadId: string) => Promise<ProtocolTurn | null>;
const ReadAgentContext = createContext<ReadLastTurn | undefined>(undefined);

/** 하위 작업이 마지막에 쓴 글이다. 단계의 기록에는 이름과 상태만 있어서, 펼칠 때 그 작업의 대화에서 읽는다. */
function AgentAnswer({ threadId, read }: { threadId: string; read: ReadLastTurn }) {
  const [shown, setShown] = useState<{ turn: ProtocolTurn | null } | { failed: string } | null>(null);
  const latest = useRef(0);
  const load = useCallback(() => {
    const request = ++latest.current;
    setShown(null);
    read(threadId).then((turn) => ({ turn }), (error: unknown) => ({ failed: error instanceof Error ? error.message : String(error) }))
      .then((result) => { if (latest.current === request) setShown(result); });
  }, [read, threadId]);
  useEffect(() => {
    load();
    return () => { latest.current += 1; };
  }, [load]);
  if (!shown) return <p className="step-note" role="status">{t("conversation.readingAgent")}</p>;
  const again = <button type="button" className="ghost step-more" onClick={load} data-testid="agent-answer-again">{t("conversation.readAgain")}</button>;
  if ("failed" in shown) return <><p className="step-error">{t("conversation.agentUnreadable", { reason: shown.failed })}</p>{again}</>;
  const { turn } = shown;
  const text = turn ? answerText(turn.items) : "";
  const running = turn?.status === "inProgress";
  return <>
    {/* 같은 하위 작업의 줄이 여러 개이면 앞의 줄도 가장 새 글을 보인다. 그때의 답으로 읽지 않게 말한다. */}
    {(running || text) && <p className="step-note">{running ? (text ? t("conversation.agentWorkingText") : t("conversation.agentWorking")) : t("conversation.agentLatest")}</p>}
    {turn?.error && <p className="step-error">{turnErrorText(turn.error)}</p>}
    {text ? <StepText text={text} testId="agent-answer" /> : !running && !turn?.error && <p className="step-note">{t("conversation.agentNoAnswer")}</p>}
    {running && again}
  </>;
}

/** 보존된 실행 출력과 오류를 보여 준다. */
/** 끝을 모르는 단계의 표시이다. 턴보다 오래 도는 명령이면 그렇게 적는다. */
function StepUnended({ id, children }: { id: string; children: ReactNode }) {
  const running = useRunningCommands((state) => Object.values(state.byThread).some((commands) => commands.some((command) => command.itemId === id)));
  return <span className={running ? "badge" : "badge badge-warn"}>{running ? t("conversation.stillRunning") : children}</span>;
}

const StepRow = memo(function StepRow({ step, turnStatus, defaultOpen, onTouch }: { step: StepItem; turnStatus: TurnStatus; defaultOpen: boolean; onTouch(id: string): void }) {
  const status = stepStatus(step, turnStatus);
  // 자세히 보기는 모든 줄을 편다. 하위 작업의 줄은 펼 때마다 서버에 묻고, 한 턴에 수백 줄일 수 있다. 그래서 사람이 펼 때만 읽는다.
  const [open, setOpen] = useState(defaultOpen && step.type !== "subAgentActivity");
  /** 파일이 이 PC 에 없는 대화는 변경 패널에서 볼 것이 없다. */
  const reviewable = useContext(AnswerFilesContext) !== null;
  const [revealedRequest, setRevealedRequest] = useState<StepItem | null>(null);
  const kind = stepKind(step);
  const detail = stepDetail(step);
  const unverified = isUnverifiedChatgptTool(step);
  const code = codeCall(step)?.code;
  const pictures = stepPictures(step);
  // 도구가 그림을 돌려주었으면 그 그림이 같은 페이지이다.
  const browserPage = pictures.length === 0 ? stepPage(step) : null;
  const pages = webResults(step);
  const readAgent = useContext(ReadAgentContext);
  const hasRequestArguments = (step.type === "mcpToolCall" || step.type === "dynamicToolCall") && step.arguments != null && !code && !detail.request && (unverified || JSON.stringify(step.arguments) !== "{}");
  const hasDetail = step.type === "fileChange" ? step.changes.length > 0 : Boolean(detail.command || detail.request || detail.output || detail.error || detail.note || code || hasRequestArguments || pictures.length > 0 || browserPage || pages.length > 0 || (step.type === "subAgentActivity" && readAgent));
  const needle = useContext(FindWorkContext);
  const found = needle !== "" && stepText(step).includes(needle);
  const line = found ? foundLine(step, needle) : stepSummary(step);
  // 한 줄에 없고 펼친 명령에만 있으면 펼친다.
  const [inside, forgetInside] = useLastFound(needle, found && !oneLine(line).toLowerCase().includes(needle));
  const expanded = hasDetail && (open || inside);
  const requestArgumentsVisible = revealedRequest === step;
  const advisory = advisoryResult(step);
  const durationMs = advisory ? advisory.durationMs : !unverified && "durationMs" in step && step.type !== "sleep" ? step.durationMs : null;
  return (
    <li className={`step step-${status}${found ? " step-found" : ""}`} data-testid={stepTestId(step)} data-status={status} data-command={detail.command} onFocus={() => onTouch(step.id)}>
      <button type="button" className="step-line" onClick={() => {
        forgetInside();
        setOpen(!expanded);
        setRevealedRequest(null);
        onTouch(step.id);
      }} disabled={!hasDetail || (found && inside)} aria-expanded={expanded}>
        <Icon name={STEP_ICON[kind]} size={13} />
        <span className="step-verb">{unverified ? REQUEST_VERB[kind] ?? STEP_VERB[kind] : STEP_VERB[kind]}</span>
        <code>{line}</code>
        {status === "running" && <span className="spinner" role="img" aria-label={t("common.runningNow")} />}
        {/* 성공은 표시하지 않는다. 단계의 96% 가 성공이어서, 표시하면 실패가 묻히고 명령이 먼저 잘린다. */}
        {status === "failed" && <span className="badge badge-bad">{"status" in step && step.status === "declined" ? t("conversation.declined") : t("common.failed")}</span>}
        {(status === "interrupted" || (status === "unknown" && !advisory)) && <StepUnended id={step.id}>
          {status === "interrupted" ? t("conversation.interrupted") : unverified ? t("conversation.runUnconfirmed") : t("conversation.notConfirmed")}
        </StepUnended>}
        {/* Tunnel 의 같은 사용자 기록이다. 확인된 결과로 보이지 않게 "참고" 를 붙인다 (plan 37 D1 결정 가). */}
        {advisory && <span className="badge badge-warn" data-testid="step-advisory" title={t("conversation.tunnelUnverified")}>{t("conversation.reference", { label: advisory.label })}</span>}
        {durationMs !== null && <span className="step-duration">{formatDuration(durationMs)}</span>}
        {hasDetail && <Icon name={expanded ? "chevronDown" : "chevronRight"} size={12} />}
      </button>
      {expanded && detail.error && <p className="step-error">{detail.error}</p>}
      {expanded && detail.note && <p className="step-note">{detail.note}</p>}
      {expanded && step.type === "imageView" && <ViewedImage path={step.path} />}
      {expanded && step.type === "subAgentActivity" && readAgent && <AgentAnswer threadId={step.agentThreadId} read={readAgent} />}
      {expanded && code && <StepText text={code} testId="step-code" />}
      {expanded && pictures.length > 0 && <div className="step-image">{pictures.map((url, index) => <Picture key={index} url={url} alt={t("conversation.toolPicture")} testId="step-picture" />)}</div>}
      {expanded && browserPage && <div className="step-image"><Picture url={browserPage.picture} alt={[t("conversation.pageThen"), browserPage.url].filter(Boolean).join(" · ")} testId="step-browser-page" /></div>}
      {expanded && detail.command && <StepText text={detail.command} command />}
      {expanded && detail.request && <StepText text={detail.request} className="step-request" testId="step-request" />}
      {expanded && detail.output && <StepText text={detail.output} atEnd={detail.command !== undefined && (status === "failed" || status === "running")} />}
      {expanded && pages.length > 0 && <ul className="step-output step-pages" data-testid="step-pages">{pages.map(({ url, title, host, snippet }) => (
        <li key={url}><a href={url} target="_blank" rel="noreferrer" title={url}>{title}</a>{title !== url && <span> · {host}</span>}{snippet && <p>{snippet}</p>}</li>
      ))}</ul>}
      {expanded && detail.fullCommand && <FullCommand text={detail.fullCommand} className="step-output step-command" />}
      {expanded && hasRequestArguments && (
        <>
          <button type="button" className="ghost step-arguments-toggle" aria-expanded={requestArgumentsVisible}
            onClick={() => setRevealedRequest(requestArgumentsVisible ? null : step)}>
            {requestArgumentsVisible ? t("conversation.hideArguments") : t("conversation.showArguments")}
          </button>
          {requestArgumentsVisible && <pre className="step-output" data-testid="step-request-arguments">
            {JSON.stringify(step.arguments, null, 2)}
          </pre>}
        </>
      )}
      {expanded && step.type === "fileChange" && (
        <>
          <DiffFileList files={step.changes.map(diffFileFromChange)} defaultOpen oneLine />
          {reviewable && <button type="button" className="ghost step-review" onClick={() => openReview()}>
            {t("conversation.openReview")}
          </button>}
        </>
      )}
    </li>
  );
});

const RECENT_STEPS = 3;

/**
 * 이어진 단계이다. 머리 줄을 누르거나 자세히 보기이면 모두 보인다.
 * 아니면 실행 중이거나 실패한 단계, 사람이 누르거나 포커스를 두거나 찾은 단계, 그리고 지금 일하는 묶음(`current`)의 최근 단계만 보인다.
 * 실행 중인 것만 보고 여닫으면 안 된다. 명령은 1초도 안 걸리고 그 사이는 몇 초라서 묶음이 깜빡인다.
 */
function Activity({ steps, turnStatus, current }: { steps: StepItem[]; turnStatus: TurnStatus; current: boolean }) {
  const detailed = useSettings(state => state.conversationDetail === "detailed");
  const statuses = steps.map((step) => stepStatus(step, turnStatus));
  const failed = statuses.filter((status) => status === "failed").length;
  const [override, setOverride] = useState<{detailed: boolean; open: boolean} | null>(null);
  const [touched, setTouched] = useState<ReadonlySet<string>>(new Set());
  const touch = useCallback((id: string) => setTouched((ids) => ids.has(id) ? ids : new Set(ids).add(id)), []);
  const needle = useContext(FindWorkContext);
  const [found, forgetFound] = useLastFound(needle, needle === "" ? [] : steps.filter((step) => stepText(step).includes(needle)).map(({ id }) => id));
  const all = override?.detailed === detailed ? override.open : detailed;
  const shown = all ? steps : steps.filter((step, index) => statuses[index] === "running" || statuses[index] === "failed" || touched.has(step.id) || found.includes(step.id) || (current && index >= steps.length - RECENT_STEPS));
  return (
    <div className="activity" data-testid="item-activity">
      <SeenPictures steps={steps}>
        <button type="button" className="activity-summary" onClick={() => {
          forgetFound();
          setOverride({detailed, open: !all});
          setTouched(new Set());
        }} aria-expanded={all}>
          <Icon name={all ? "chevronDown" : "chevronRight"} size={12} />
          <span>{activitySummary(steps)}</span>
          {failed > 0 && <span className="badge badge-bad">{t("conversation.failedCount", { count: failed })}</span>}
        </button>
      </SeenPictures>
      {shown.length > 0 && (
        <ul className="steps">
          {shown.map((step) => (
            <StepRow key={JSON.stringify([step.id, detailed])} step={step} turnStatus={turnStatus} defaultOpen={detailed} onTouch={touch} />
          ))}
        </ul>
      )}
    </div>
  );
}

const PLAN_STATE: Record<TurnPlanStep["status"], string> = { completed: "done", inProgress: "active", pending: "todo" };

export function PlanList({ steps }: { steps: readonly TurnPlanStep[] }) {
  return (
    <ol className="plan-steps">
      {steps.map((step, index) => (
        <li key={index} className={`plan-step plan-${PLAN_STATE[step.status]}`}>
          <span className="plan-mark">{step.status === "completed" && <Icon name="check" size={11} />}</span>
          {step.step}
        </li>
      ))}
    </ol>
  );
}

function sameAttachments(a: readonly UserAttachment[], b: readonly UserAttachment[]): boolean {
  const shown = (attachment: UserAttachment) => "image" in attachment ? attachment.image : "pasted" in attachment ? attachment.pasted : `${attachment.label}\n${attachment.note ?? ""}`;
  return a.length === b.length && a.every((attachment, index) => shown(attachment) === shown(b[index]!));
}

/** `current`: 진행 중인 턴의 마지막 덩어리이다. */
type BlockProps = { block: TurnBlock; turnStatus: TurnStatus; current?: boolean };

/** `turnBlocks` 는 덩어리 객체를 매번 새로 만든다. 그래서 내용(원본 아이템과 글)으로 비교한다. */
function sameBlock(previous: BlockProps, next: BlockProps): boolean {
  const a = previous.block;
  const b = next.block;
  if (previous.current !== next.current) return false;
  if (a.type === "activity") {
    return b.type === "activity" && previous.turnStatus === next.turnStatus && a.steps.length === b.steps.length && a.steps.every((step, index) => step === b.steps[index]);
  }
  if (a.type === "pictures") {
    return b.type === "pictures" && a.gathered === b.gathered && previous.turnStatus === next.turnStatus && a.items.length === b.items.length && a.items.every((item, index) => item === b.items[index]);
  }
  if (a.type === "other" || a.type === "ask" || a.type === "asked" || a.type === "view") {
    return b.type === a.type && a.item === (b as typeof a).item;
  }
  return a.type === b.type && a.id === b.id && a.text === b.text
    && (a.type !== "user" || sameAttachments(a.attachments, (b as typeof a).attachments))
    && (a.type !== "agent" || String(a.approvals) === String((b as typeof a).approvals));
}

/** 메시지 하나를 복사하는 단추이다 (plan 26 R2). 메시지에 마우스를 올리면 보인다. */
function MessageCopy({ text }: { text: string }) {
  return (
    <button type="button" className="ghost message-copy" onClick={() => copyText(text, t("conversation.messageCopied"))}>
      {t("common.copy")}
    </button>
  );
}

/** 전에 보낸 글과 이미지(data URL)를 초안에 다시 넣는다. 이미지의 자리가 없어 아무것도 넣지 않았으면 false 이다. */
type DraftAgain = (text: string, images?: readonly string[]) => boolean;

/** 턴을 시작한 질문을 고쳐 새 갈래에서 다시 묻는다. 나눌 수 있는 앞의 턴이 있을 때만 있다. */
const EditQuestionContext = createContext<{ messageId: string; edit(): void } | null>(null);

function MessageTools({ block }: { block: Extract<TurnBlock, { type: "user" }> }) {
  const question = useContext(EditQuestionContext);
  const text = writtenText(block);
  return text && (
    <div className="message-tools">
      {question?.messageId === block.id && <button type="button" className="ghost message-edit" data-testid="message-edit" onClick={question.edit}
        title={t("conversation.editAndForkHint")}>{t("conversation.editAndFork")}</button>}
      <MessageCopy text={text} />
    </div>
  );
}

const LONG_THOUGHT = 300;

/** 모델이 한 생각의 요약이다. 대부분 한 줄이라서 바로 보인다. 긴 생각은 앞부분만 보이고, 누르면 모두 보인다. */
function Thought({ text }: { text: string }) {
  const line = text.replaceAll("\n", " · ");
  const shown = (words: string) => <><Icon name="sparkle" size={13} /><span><span className="visually-hidden">{t("conversation.thinking")} </span>{words}</span></>;
  if (line.length <= LONG_THOUGHT) return <p className="thought" data-testid="item-thought">{shown(line)}</p>;
  return (
    <details className="reasoning" data-testid="item-thought">
      <summary>{shown(`${line.slice(0, 120).trimEnd()}…`)}</summary>
      <p>{text}</p>
    </details>
  );
}

const LONG_LINES = 20;
const LONG_CHARACTERS = 2_000;

/** 내가 보낸 글이다. 붙여넣은 기록처럼 긴 글은 앞부분만 보이고, 누르면 모두 보인다. 대화 안 찾기를 하는 동안에는 CSS 가 모두 보인다. */
function SentText({ text, maxLines = LONG_LINES, maxCharacters = LONG_CHARACTERS }: { text: string; maxLines?: number; maxCharacters?: number }) {
  const [open, setOpen] = useState(false);
  const lines = text.split("\n").length;
  if (lines <= maxLines && text.length <= maxCharacters) return <p>{text}</p>;
  return (
    <>
      <p className={open ? undefined : "sent-text-short"}>{text}</p>
      <button type="button" className="ghost message-more" aria-expanded={open} data-testid="message-more" onClick={(event) => {
        // 접으면 이 단추가 위로 간다. 메시지의 앞이 화면 밖이면 그리로 간다.
        const message = event.currentTarget.parentElement!;
        flushSync(() => setOpen(!open));
        if (open) message.scrollIntoView({ block: "nearest" });
      }}>{open ? t("common.collapse") : t("conversation.showAll", { size: lines > maxLines ? t("conversation.lineCount", { count: lines }) : t("conversation.characterCount", { count: text.length }) })}</button>
    </>
  );
}

const Block = memo(function Block({ block, turnStatus, current = false }: BlockProps) {
  switch (block.type) {
    case "user":
      return (
        <div className="user-message" data-testid="item-user">
          {block.attachments.some((attachment) => !("pasted" in attachment)) && <div className="sent-attachments">
            {block.attachments.map((attachment, index) => "pasted" in attachment ? null : "image" in attachment
              ? <Picture key={index} url={attachment.image} alt={t("conversation.sentImage")} testId="sent-image" />
              : <span key={index} className={attachment.note ? "sent-attachment noted" : "sent-attachment"}>
                <span className="chip" title={attachment.detail}>{attachment.label}</span>{" "}
                {attachment.note && <span className="sent-note">{attachment.note}</span>}
              </span>)}
          </div>}
          {block.attachments.map((attachment, index) => "pasted" in attachment && (
            <blockquote key={index} className="sent-paste" aria-label={t("conversation.pastedText")} data-testid="sent-paste">
              <SentText text={attachment.pasted} maxLines={6} maxCharacters={400} />
            </blockquote>
          ))}
          {block.text && <SentText text={block.text} />}
          <MessageTools block={block} />
        </div>
      );
    case "agent":
      return (
        <div className={block.plan ? "agent-message proposed-plan" : "agent-message"} data-testid={block.plan ? "item-plan" : "item-agent"}>
          {block.plan && <span className="tool-label">{t("conversation.plan")}</span>}
          <Markdown text={block.text} />
          <MessageCopy text={block.text} />
          {block.approvals?.map((note) => (
            <div key={note} className="chatgpt-approval-note" data-testid="chatgpt-approval-note">{t("conversation.chatgptApproval", { note })}</div>
          ))}
        </div>
      );
    case "reasoning":
      return <Thought text={block.text} />;
    case "activity":
      return <Activity steps={block.steps} turnStatus={turnStatus} current={current} />;
    case "ask":
      return <AgentAskCard item={block.item} />;
    case "asked":
      return (
        <section className="agent-ask settled" role="group" aria-label={t("conversation.claudeAsks")} data-testid="claude-asked">
          <header className="agent-ask-head">{t("conversation.claudeAsks")} {stepStatus(block.item, turnStatus) === "failed" && <span className="badge badge-bad">{t("common.failed")}</span>}</header>
          {block.questions.map(({ question, answer }) => (
            <div key={question}>
              <p className="agent-ask-message">{question}</p>
              {answer === null ? !block.unread && <p className="muted agent-ask-message">{t("conversation.noAnswer")}</p> : <p className="agent-ask-message"><span className="muted">{t("conversation.answer")}</span> <strong>{answer}</strong></p>}
            </div>
          ))}
          {block.unread && <p className="muted agent-ask-message">{block.unread}</p>}
        </section>
      );
    case "view":
      return <AgentViewCard item={block.item} />;
    case "pictures":
      return <Pictures items={block.items} turnStatus={turnStatus} most={block.gathered ? GATHERED_PICTURES : Infinity} />;
    case "other":
      return <ItemView item={block.item} />;
  }
}, sameBlock);

const GATHERED_PICTURES = 24;

/** 모델이 만든 그림들이다. `most` 보다 많으면 마지막 것들만 먼저 보인다. */
function Pictures({ items, turnStatus, most }: { items: readonly GeneratedImageItem[]; turnStatus: TurnStatus; most: number }) {
  const [all, setAll] = useState(false);
  const earlier = all ? 0 : Math.max(0, items.length - most);
  const box = useRef<HTMLDivElement>(null);
  // 보던 그림은 제자리에 있고 앞의 그림이 위로 붙는다.
  const showAll = () => {
    const first = box.current!.firstElementChild!, top = first.getBoundingClientRect().top;
    flushSync(() => setAll(true));
    const scroller = first.closest(".conversation")!;
    scroller.scrollTop += (first.getBoundingClientRect().top - top) / scroller.currentCSSZoom;
  };
  return (
    <>
      {earlier > 0 && <button type="button" className="subtle-button" onClick={showAll} data-testid="pictures-earlier">{t("conversation.earlierPictures", { count: earlier })}</button>}
      <div ref={box} className="turn-pictures" data-testid="item-pictures">{items.slice(earlier).map((item) => <GeneratedImage key={item.id} item={item} turnStatus={turnStatus} />)}</div>
    </>
  );
}

/** 맨 아래를 보고 있는지이다. */
const FollowBottomContext = createContext<{ readonly current: boolean }>({ current: true });

/** 턴이 끝날 때 접고 모아도 되는지이다. 위의 글을 읽거나 그림을 크게 보는 중이면 그대로 둔다. 보던 것이 사라지면 안 된다. */
const mayFold = (followBottom: { readonly current: boolean }) => followBottom.current && !document.querySelector(".picture-view");

/** 답에 이르는 과정을 한 줄로 접는다 (plan 58). `fold` 가 거짓이면 묶지 않은 것과 같게 보인다. */
function Work({ block, turnStatus, fold, children }: { block: WorkBlock; turnStatus: TurnStatus; fold: boolean; children: ReactNode }) {
  const detailed = useSettings((state) => state.conversationDetail === "detailed");
  const needle = useContext(FindNeedleContext);
  const workNeedle = useContext(FindWorkContext);
  const found = needle !== "" && block.blocks.some((each) => (each.type === "agent" && shownAnswer(each.text).includes(needle))
    || (workNeedle !== "" && each.type === "activity" && each.steps.some((step) => stepText(step).includes(workNeedle))));
  const [opened, forgetOpened] = useLastFound(needle, found);
  const [chosen, setChosen] = useState<{ detailed: boolean; open: boolean } | null>(null);
  const followBottom = useContext(FollowBottomContext);
  const [watched, setWatched] = useState(!fold);
  if (watched && fold) {
    setWatched(false);
    if (!mayFold(followBottom)) setChosen({ detailed, open: true });
  }
  const open = !fold || opened || (chosen?.detailed === detailed ? chosen.open : detailed);
  const steps = useMemo(() => block.blocks.flatMap((each) => (each.type === "activity" ? each.steps : [])), [block]);
  const failed = steps.filter((step) => stepStatus(step, turnStatus) === "failed").length;
  return (
    <div className={fold ? "turn-work" : "turn-work turn-work-flat"}>
      {fold && (
        <SeenPictures steps={steps}>
          <button type="button" className="activity-summary" aria-expanded={open} disabled={found} onClick={() => { forgetOpened(); setChosen({ detailed, open: !open }); }} data-testid="turn-work">
            <Icon name={open ? "chevronDown" : "chevronRight"} size={12} />
            <span>{[t("conversation.steps"), activitySummary(steps), failed > 0 && t("conversation.failedCount", { count: failed })].filter(Boolean).join(" · ")}</span>
          </button>
        </SeenPictures>
      )}
      {open && <div className="turn-work-open">{children}</div>}
    </div>
  );
}

function useElapsed(startedAtSeconds: number | null): string | null {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  return startedAtSeconds === null ? null : formatDuration(Math.max(0, Math.round(now / 1000 - startedAtSeconds)) * 1000);
}

function workingLabel(turn: TurnView, waiting: "approval" | "question" | undefined): string {
  if (waiting === "approval") return t("conversation.waitsApproval");
  if (waiting === "question") return t("conversation.waitsAnswer");
  if (turn.retrying) return t("conversation.reconnecting");
  const last = turn.items.at(-1);
  if (last?.type === "commandExecution" && last.status === "inProgress") return t("conversation.runsCommand");
  if (last?.type === "agentMessage" || last?.type === "plan") return t("conversation.writesAnswer");
  return t("conversation.thinks");
}

function Working({ turn }: { turn: TurnView }) {
  const terminal = useConversationStore(terminalOfOpenThread);
  const waiting = useConversationStore((state) => {
    const pending = state.pendingApprovals.filter((approval) => approval.turnId === turn.id);
    if (pending.length > 0) return pending.some(asksPermission) ? "approval" : "question";
    return terminal === "approval" || terminal === "question" ? terminal : undefined;
  });
  const elapsed = useElapsed(turn.startedAt);
  return (
    <div className={waiting ? "working waiting" : "working"}>
      <span className="working-dot" />
      <span className="shimmer">{workingLabel(turn, waiting)}</span>
      {elapsed && <span className="working-elapsed">{elapsed}</span>}
      {turn.retrying && !waiting && <span className="working-elapsed" data-testid="turn-retrying">{turn.retrying}</span>}
    </div>
  );
}

function copyAnswer(turn: TurnView): void {
  copyText(answerText(turn.items), t("conversation.answerCopied"));
}

/** 답 없이 끝난 턴이다. 까닭과 다음 할 일을 말한다. 마지막 턴이면 초안에 넣는 단추를 둔다. 보내지는 않는다. */
function TurnEnding({ turn, onDraft, onLogin, onTerminal }: { turn: TurnView; onDraft?: DraftAgain | undefined; onLogin?: (() => void) | undefined; onTerminal?: (() => Promise<boolean>) | undefined }) {
  const last = useConversationStore((state) => state.transcript?.turns.at(-1)?.id === turn.id);
  // 사용 한도는 이 PC 의 Codex 계정 것이다.
  const ownAccount = useConversationStore((state) => state.sourceHost === null);
  const release = useAccountLimits((state) => last && ownAccount ? limitReleaseLabel(state.snapshot) : null);
  const login = useCodexLogin();
  const step = last && onLogin && isUnauthorized(turn.errorInfo) ? loginStep(login, turn) : null;
  const chatgpt = chatgptProblem(turn.errorMessage);
  const problem = step?.text ?? turnProblem(turn.errorInfo, release, turn.errorMessage) ?? chatgpt?.text;
  const input = turnInput(turn);
  const images = turnImages(turn);
  const [moving, setMoving] = useState(false);
  const restored = useRef(false);
  const move = async () => {
    setMoving(true);
    // 글을 되돌리지 못하면 (이미지가 너무 많다) 터미널도 열지 않는다. 터미널만 열지 못했으면 다시 누를 때 글을 또 넣지 않는다.
    restored.current ||= onDraft!(input, images);
    if (!restored.current || !(await onTerminal!())) setMoving(false);
  };
  return (
    <div className={turn.status === "failed" ? "turn-ending failed" : "turn-ending"} data-testid="turn-ending">
      <p>{turn.status === "failed" ? t("conversation.turnFailed") : t("conversation.turnStopped")}{problem && ` ${problem}`}</p>
      {turn.errorMessage && <p className="turn-ending-detail">{serverMessage(turn.errorMessage)}</p>}
      {/* 여기서는 다시 보내도 실행되지 않는다. */}
      {last && onDraft && onTerminal && turn.errorInfo === "sandboxError" ? <div className="turn-ending-actions">
        <button type="button" className="button primary" disabled={moving} data-testid="turn-terminal" title={t("conversation.toTerminalHint")} onClick={() => void move()}>{t("app.claudeContinue")}</button>
      </div> : last && onDraft && <div className="turn-ending-actions">
        {ownAccount && turn.errorInfo === "usageLimitExceeded" && <LimitResetButton className="button primary" />}
        {step?.button && <button type="button" className="button primary" data-testid="turn-login" onClick={onLogin}>{step.button}</button>}
        {!chatgpt?.unsent && <button type="button" className="button" title={t("conversation.continueHint")} onClick={() => onDraft(CONTINUE_PROMPT)}>{t("conversation.continue")}</button>}
        {(input || images.length > 0) && <button type="button" className="button" title={t("conversation.reuseHint")} onClick={() => onDraft(input, images)}>{t("conversation.reuse")}</button>}
      </div>}
    </div>
  );
}

/** 이 턴에 보냈지만 기록에 아직 없는 추가 지시이다. 턴이 끝나도 없으면 모델이 읽지 않은 것이다. */
function WaitingSteers({ turn, onDraft }: { turn: TurnView; onDraft?: DraftAgain | undefined }) {
  const steers = useConversationStore(useShallow((state) => waitingSteers(state.steers, state.transcript).filter(({ turnId }) => turnId === turn.id)));
  const remove = useConversationStore((state) => state.removeSteer);
  const running = turn.status === "inProgress";
  return steers.map(({ item }, index) => {
    const input = turnInput({ items: [item] });
    const images = turnImages({ items: [item] });
    return (
      <div key={item.id} className="steer-waiting" data-testid="steer-waiting">
        {turnBlocks([item]).map((block) => <Block key={block.id} block={block} turnStatus={turn.status} />)}
        {!running && <p>{t("conversation.steerUnread")}</p>}
        {running && index === steers.length - 1 && <p>{t("conversation.steerSent")}</p>}
        {!running && onDraft && (input || images.length > 0) && (
          <button type="button" className="button" title={t("conversation.steerReuseHint")}
            onClick={() => { if (onDraft(input, images)) remove(item.id); }}>{t("conversation.reuse")}</button>
        )}
      </div>
    );
  });
}

/** 계획 모드를 끄고 구현을 부탁하는 글을 초안에 넣는다. 그렇게 할 수 없는 대화이면 null 이다. */
export const ImplementPlanContext = createContext<(() => void) | null>(null);

/** 계획으로 끝난 마지막 턴의 다음 할 일이다. */
function ImplementPlan({ turn }: { turn: TurnView }) {
  const implement = useContext(ImplementPlanContext);
  const last = useConversationStore((state) => state.transcript?.turns.at(-1)?.id === turn.id);
  if (!implement || !last || !turn.items.some((item) => item.type === "plan")) return null;
  return (
    <div className="turn-ending-actions">
      <button type="button" className="button primary" title={t("conversation.implementPlanHint")} onClick={implement} data-testid="implement-plan">{t("conversation.implementPlan")}</button>
    </div>
  );
}

const Turn = memo(function Turn({ turn, onDraft, onLogin, onTerminal, onEditQuestion }: { turn: TurnView; onDraft?: DraftAgain | undefined; onLogin?: (() => void) | undefined; onTerminal?: (() => Promise<boolean>) | undefined; onEditQuestion?: ((turnId: string) => void) | undefined }) {
  const question = useMemo(() => {
    const message = onEditQuestion && turnInput(turn) && turn.items.find((item) => item.type === "userMessage");
    return message ? { messageId: message.id, edit: () => onEditQuestion!(turn.id) } : null;
  }, [turn, onEditQuestion]);
  const ended = endedAt(turn);
  const fold = foldsWork(turn);
  const detailed = useSettings((state) => state.conversationDetail === "detailed");
  const followBottom = useContext(FollowBottomContext);
  const [folded, setFolded] = useState({ fold, gather: fold });
  if (folded.fold !== fold) setFolded({ fold, gather: fold && mayFold(followBottom) });
  const gather = folded.gather && !detailed;
  const blocks = useMemo(() => groupWork(turnBlocks(turn.items), gather), [turn.items, gather]);
  const last = blocks.at(-1);
  const current = turn.status !== "inProgress" ? undefined : last?.type === "work" ? last.blocks.at(-1) : last;
  const draw = (block: TurnBlock) => <Block key={block.id} block={block} turnStatus={turn.status} current={block === current} />;
  return (
    <article className="turn" data-testid="turn" data-picture-group data-turn-id={turn.id} data-status={turn.status}>
      <EditQuestionContext.Provider value={question}>
        {blocks.map((block) => (block.type === "work" ? (
          <Slot key={block.id} name="turn-work">
            <Work block={block} turnStatus={turn.status} fold={fold && block.blocks.length > 1}>{block.blocks.map(draw)}</Work>
          </Slot>
        ) : draw(block)))}
      </EditQuestionContext.Provider>
      {turn.plan && turn.plan.length > 0 && (
        <div className="plan-card">
          <header>
            <Icon name="check" size={13} />
            {t("conversation.planHead", { done: turn.plan.filter((step) => step.status === "completed").length, total: turn.plan.length })}
          </header>
          <PlanList steps={turn.plan} />
        </div>
      )}
      <TurnCommits turn={turn} />
      <TurnChanges turn={turn} />
      <WaitingSteers turn={turn} onDraft={onDraft} />
      {turn.status === "inProgress" && <Working turn={turn} />}
      {(turn.status === "interrupted" || turn.status === "failed") && <TurnEnding turn={turn} onDraft={onDraft} onLogin={onLogin} onTerminal={onTerminal} />}
      {turn.status === "completed" && <ImplementPlan turn={turn} />}
      {turn.status === "completed" && (
        <footer className="turn-footer">
          {turn.durationMs !== null && <span>{formatDuration(turn.durationMs)}{ended && <> · <time dateTime={ended.iso} title={ended.full} data-testid="turn-ended-at">{ended.label}</time></>}</span>}
          {answerText(turn.items) && <button type="button" className="ghost" onClick={() => copyAnswer(turn)}>
            {t("common.copy")}
          </button>}
          <AnswerMemory items={turn.items} />
        </footer>
      )}
    </article>
  );
});

/** 여기서 날이 바뀐다. `keep` 이면 날짜가 없어도 줄의 자리를 남긴다. */
function DayLine({ day, keep = false }: { day: string | null; keep?: boolean }) {
  if (!day) return keep && <div className="day-divider" aria-hidden="true">{"\u00a0"}</div>;
  return <div className="day-divider" role="separator" aria-label={day} data-testid="day-divider">{day}</div>;
}

/** 패널이 대화를 가리면 턴의 높이가 0 이 된다. 돌아올 때 자리가 남도록 마지막에 잰 높이를 쓴다. */
const measureShown = (element: Element, entry: ResizeObserverEntry | undefined, list: Virtualizer<HTMLElement, Element>) =>
  (element.getClientRects().length === 0 ? list.itemSizeCache.get(list.options.getItemKey(list.indexFromElement(element))) : undefined) ?? measureElement(element, entry, list);

/** 읽은 턴의 처음이 이 거리 안에 오면 이전 턴을 미리 읽는다. */
const OLDER_READ_DISTANCE_PX = 400;
const FIND_ALL = "akra-find";
const FIND_CURRENT = "akra-find-current";
/** 찾은 글에 표시하는 곳이다. 단계의 것은 find.ts 의 `stepText` 와 같은 글이다. 출력은 없다. */
const MESSAGES = ".user-message, .agent-message";
const STEPS = ".step-line > code, .step > .step-command, .step > .step-request, .step > [data-testid=step-code]";
/** 찾은 글자의 자리가 멈추기를 기다리는 최대 프레임이다 (약 0.5초). */
const REVEAL_FRAMES = 30;
/** 스크롤이 이만큼 멈추면 읽던 자리를 잰다. */
const READING_REST_MS = 120;
/** 맞출 턴을 그릴 때까지 기다리는 횟수이다. */
const FIT_WAITS = 20;

/**
 * 스레드별로 이 창이 기억하는 것이다 (#2843). 창의 메모리에만 있다.
 * - position: 읽던 문단. 맨 아래를 보고 있었으면 null 이고, 다시 열면 맨 아래로 간다.
 * - lastSeenTurnId: 이 스레드를 떠날 때의 마지막 턴. 다시 열 때 그 뒤의 턴 앞에 "새 내용" 구분선을 둔다.
 */
interface ThreadViewMemory {
  position: ReadingPlace | null;
  lastSeenTurnId: string | null;
  /** 읽던 자리가 아니라 사람이 찾아온 자리이다. 끝난 답보다 먼저이고, 이전 턴을 끝까지 읽어서 찾는다. */
  sought?: boolean;
}
const threadViewMemory = new Map<string, ThreadViewMemory>();

/** 다음에 이 대화를 열 때 그 턴에서 시작한다. 대화를 열기 바로 전에 부른다. */
export function openNextAtTurn(threadId: string, turnId: string): void {
  threadViewMemory.set(threadId, { position: { turnId, block: null, text: "", top: 0 }, lastSeenTurnId: null, sought: true });
}

/** 스레드마다 새로 만든다. 스크롤 자리와 "이전 턴" 읽기의 상태(읽는 중, 오류)가 다른 스레드로 넘어가지 않는다. */
/** 분기의 경계인 턴과, 새 대화의 초안이다. */
export interface ForkFrom {
  lastTurnId: string;
  draft?: string;
  images?: readonly string[];
}

interface ConversationViewProps {
  onLoadOlder(): Promise<void>;
  /** 열지 못한 대화를 다시 연다. */
  onReopen(): Promise<void>;
  /** 요약만 읽은 대화를 모두 읽는다. */
  onReadWhole(): Promise<void>;
  onDraftTask?(source: TaskDraftSource): void;
  /** 고른 글을 입력창 초안에 인용으로 붙인다 (#2842). 입력창이 없는 대화(원격)에는 주지 않는다. */
  onQuote?(text: string): void;
  /** 글과 보냈던 이미지를 입력창 초안에 그대로 붙인다. 보내지 않는다. 보낼 수 없는 대화에는 주지 않는다. */
  onDraft?: DraftAgain | undefined;
  /** 이 PC 의 Codex 에 로그인한다. 다른 곳에서 실행하는 대화에는 주지 않는다. */
  onLogin?: (() => void) | undefined;
  /** 이 대화를 앱 안의 터미널에서 잇는다. 열었으면 참이다. Claude 대화에만 준다. */
  onTerminal?(): Promise<boolean>;
  /** 이 대화를 분기한다 (#2625). `from` 이 없으면 마지막으로 끝난 턴까지이다. 분기할 수 없는 대화에는 주지 않는다. */
  onFork?(from?: ForkFrom): void;
  /** 하위 작업의 마지막 턴을 읽는다. 읽을 수 없는 대화(원격)에는 주지 않는다. */
  onReadAgent?: ReadLastTurn | undefined;
  /** 기록에서 번호만 받은 그림을 읽는다. */
  onReadImage?(threadId: string, image: ThreadImageRef): Promise<string>;
  /** 모델의 묻기에 답을 보낸다 (plan 36 §5.7). 보낼 수 없는 대화(원격)에는 주지 않는다. */
  onAnswer?(text: string): Promise<void>;
  /** 답의 파일 링크와 그림을 다룬다. 파일이 이 PC 에 없는 대화(원격)에는 주지 않는다. */
  answerFiles?: AnswerFiles | undefined;
}
/** 대화를 열지 못했다. 다른 스레드에 갔다 오지 않고 여기서 다시 연다. */
function OpenError({ reason, onReopen }: { reason: string; onReopen(): Promise<void> }) {
  const [reopening, setReopening] = useState(false);
  const reopen = () => {
    setReopening(true);
    void onReopen().finally(() => setReopening(false));
  };
  return (
    <div role="alert" className="column empty open-error" data-testid="thread-open-error">
      <strong>{t("conversation.openFailed")}</strong>
      <p className="muted">{reason}</p>
      <button type="button" className="button" onClick={reopen} disabled={reopening} data-testid="thread-reopen">{reopening ? t("conversation.openingNow") : t("common.retry")}</button>
    </div>
  );
}

export function ConversationView({ onLoadOlder, onReopen, onReadWhole, onDraftTask, onQuote, onDraft, onLogin, onTerminal, onFork, onReadAgent, onReadImage, onAnswer, answerFiles }: ConversationViewProps) {
  const openThreadId = useConversationStore((state) => state.openThreadId);
  if (!openThreadId) {
    return <p className="muted empty">{t("conversation.chooseThread")}</p>;
  }
  return <ThreadConversation key={openThreadId} threadId={openThreadId} onLoadOlder={onLoadOlder} onReopen={onReopen} onReadWhole={onReadWhole} onDraftTask={onDraftTask} onQuote={onQuote} onDraft={onDraft} onLogin={onLogin} onTerminal={onTerminal} onFork={onFork} onReadAgent={onReadAgent} onReadImage={onReadImage} onAnswer={onAnswer} answerFiles={answerFiles} />;
}

// Only message bodies contribute to a task. A DOM selection can span controls,
// tool/status cards and virtualized turns; those must not become instructions.
function selectedBodyText(node: Node): string {
  if (node.nodeType === Node.TEXT_NODE) return node.nodeValue ?? "";
  if (node instanceof Element) {
    if (node.matches("button, [role=button], [aria-hidden=true], input, textarea, select")) return "";
    if (node.tagName === "BR") return "\n";
    if (node.tagName === "PRE") return (node.textContent ?? "") + "\n";
  }
  const text = Array.from(node.childNodes, selectedBodyText).join("");
  return node instanceof Element && /^(P|DIV|H[1-6]|LI|BLOCKQUOTE|TR)$/.test(node.tagName) && !text.endsWith("\n")
    ? text + "\n" : text;
}

function selectedTaskSource(root: HTMLElement, threadId: string, selection: Selection | null): TaskDraftSource | null {
  if (!selection || selection.isCollapsed || selection.rangeCount !== 1
    || !root.contains(selection.anchorNode) || !root.contains(selection.focusNode)) return null;
  const range = selection.getRangeAt(0);
  const pieces: string[] = [];
  const turnIds = new Set<string>();
  let size = 0;
  for (const content of root.querySelectorAll<HTMLElement>(".user-message .sent-attachment.noted, .user-message > p, .agent-message > .markdown")) {
    if (!range.intersectsNode(content)) continue;
    const bounds = document.createRange();
    bounds.selectNodeContents(content);
    const clipped = range.cloneRange();
    if (range.compareBoundaryPoints(Range.START_TO_START, bounds) < 0) {
      clipped.setStart(bounds.startContainer, bounds.startOffset);
    }
    if (range.compareBoundaryPoints(Range.END_TO_END, bounds) > 0) {
      clipped.setEnd(bounds.endContainer, bounds.endOffset);
    }
    const text = selectedBodyText(clipped.cloneContents()).trim();
    const turnId = content.closest<HTMLElement>("[data-turn-id]")?.dataset.turnId;
    if (!text || !turnId) continue;
    size += text.length + (pieces.length ? 2 : 0);
    if (size > 32_768) return null;
    pieces.push(text);
    turnIds.add(turnId);
  }
  return pieces.length ? { text: pieces.join("\n\n"), threadId, turnIds: [...turnIds] } : null;
}

function ThreadConversation({ threadId, onLoadOlder, onReopen, onReadWhole, onDraftTask, onQuote, onDraft, onLogin, onTerminal, onFork, onReadAgent, onReadImage, onAnswer, answerFiles }: ConversationViewProps & { threadId: string }) {
  const readImage = useMemo(() => onReadImage && ((image: ThreadImageRef) => onReadImage(threadId, image)), [onReadImage, threadId]);
  const [menu, setMenu] = useState<(ConversationMenuTarget & { taskEpoch?: number }) | null>(null);
  const closeMenu = useCallback(() => setMenu(null), []);
  const conversationStore = useContext(ConversationStoreContext);
  const editQuestion = useCallback((turnId: string) => {
    const read = conversationStore.getState().transcript?.turns ?? [];
    const at = read.findIndex(({ id }) => id === turnId);
    if (at > 0) onFork?.({ lastTurnId: read[at - 1]!.id, draft: turnInput(read[at]!), images: turnImages(read[at]!) });
  }, [conversationStore, onFork]);
  const transcript = useConversationStore((state) => state.transcript);
  const transcriptError = useConversationStore((state) => state.transcriptError);
  const steers = useConversationStore((state) => state.steers);
  const localFolder = useConversationStore((state) => isRemoteExecution(state.transcript?.execution) ? null : state.transcript?.cwd ?? null);
  const moment = useConversationStore((state) => turnMoment(state.transcript));
  const localFiles = useMemo(() => answerFiles && localFolder ? { folder: localFolder, files: answerFiles, moment, commits: true as const } : null, [answerFiles, localFolder, moment]);
  const scrollRef = useRef<HTMLElement>(null);
  const taskEpoch = useRef(0);
  // A disconnect/reconnect can be batched into one React render. Invalidate
  // synchronously on every store boundary, not just the final visible state.
  useLayoutEffect(() => conversationStore.subscribe((next, previous) => {
    if (next.connection?.phase !== previous.connection?.phase
      || next.connection?.endpoint !== previous.connection?.endpoint
      || next.kernel.phase !== previous.kernel.phase
      || next.kernel.workspace !== previous.kernel.workspace
      || next.kernel.kernel !== previous.kernel.kernel
      || next.openThreadId !== previous.openThreadId
      || next.transcript?.cwd !== previous.transcript?.cwd) {
      taskEpoch.current += 1;
      setMenu(current => current?.taskSource ? null : current);
    }
  }), [conversationStore]);
  useLayoutEffect(() => {
    taskEpoch.current += 1;
    setMenu(current => current?.taskSource ? null : current);
  }, [onDraftTask]);
  const taskSource = (root: HTMLElement): TaskDraftSource | null => {
    const state = conversationStore.getState();
    if (!onDraftTask || state.connection?.phase !== "connected" || state.kernel.phase !== "attached"
      || state.openThreadId !== threadId || state.kernel.workspace !== state.transcript?.cwd) return null;
    return selectedTaskSource(root, threadId, window.getSelection());
  };
  // 스레드를 새로 열면 맨 아래(최근 턴)부터 보여 준다.
  const followBottom = useRef(true);
  const [atBottom, setAtBottom] = useState(true);
  /** 화면 맨 위에 걸친 턴이다 (plan 59). */
  const [topTurnId, setTopTurnId] = useState<string | null>(null);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [olderError, setOlderError] = useState<string | null>(null);
  const lastScrollTop = useRef(0);
  const terminal = useConversationStore(terminalOfOpenThread);
  const writerElsewhere = useConversationStore((state) => state.writerElsewhere);
  const turns = useMemo(() => turnsWithOtherWriter(turnsWithTerminal(transcript?.turns ?? [], terminal), writerElsewhere), [transcript?.turns, terminal, writerElsewhere]);
  const answerChannel = useMemo(() => ({
    answered: answeredAskIds(turns), answeredViews: answeredAgentIds(turns, "view"), latestView: latestViewId(turns), send: onAnswer ?? null,
  }), [turns, onAnswer]);

  const virtualizer = useVirtualizer({
    count: turns.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ESTIMATED_TURN_HEIGHT,
    getItemKey: (index) => turns[index]?.id ?? index,
    overscan: 3,
    // 이전 턴이 앞에 붙어도 보던 글이 제자리에 있다. 맨 아래를 따라가는 일은 `followBottom` 이 맡으므로 목록의 것은 끈다:
    // 켜면 맨 아래에서 접힌 항목을 펼 때 누른 줄이 위로 밀려난다.
    anchorTo: "end",
    scrollEndThreshold: -1,
    measureElement: measureShown,
  });
  /** 스크롤 상자의 처음에서 목록까지의 거리이다. 목록 앞에는 여백과 "이전 턴 더 보기" 와 날짜가 있다. 턴의 자리는 목록에서 재므로 스크롤과 견줄 때 뺀다. */
  const listStart = () => {
    const view = scrollRef.current, list = view?.querySelector<HTMLElement>(".turn-list");
    return view && list ? list.offsetTop - view.offsetTop : 0;
  };
  // 보던 곳보다 위에 있는 턴의 높이가 변하면 그만큼 스크롤을 옮긴다. 처음 잰 턴은 처음이 위에 있으면 된다: 어림한 높이가 모두 위에 있었다.
  // 목록의 기본값은 위로 올리는 동안 다시 잰 턴을 옮기지 않는다. 그러면 늦게 읽은 그림이 읽던 글을 밀어낸다.
  // shortcut: 화면의 위쪽 끝에 걸친 턴은 어디가 자랐는지 몰라서 옮기지 않는다. 그림이 이때 오는 일이 잦으면 그림의 크기를 먼저 읽어 자리를 잡는다.
  virtualizer.shouldAdjustScrollPositionOnItemSizeChange = (item: VirtualItem, _delta: number, list: Virtualizer<HTMLElement, Element>) => {
    // 맞추는 동안에는 문단의 자리만 본다.
    if (fitting.current) return false;
    const top = (list.scrollOffset ?? 0) - listStart();
    if (!list.itemSizeCache.has(item.key)) return item.start < top;
    return !followBottom.current && item.end <= top;
  };

  const findRequest = useUiStore((state) => state.findRequest);
  // 다시 연 스레드의 기억이다. 열 때 한 번 읽는다 (#2843).
  const remembered = useRef(threadViewMemory.get(threadId) ?? null);
  const restored = useRef(false);
  /** 보던 턴을 찾으려고 읽은 이전 페이지 수와, 읽기를 부탁할 때의 첫 턴이다. 같은 첫 턴에서 두 번 부탁하지 않는다. */
  const restorePages = useRef(0);
  const restoreRequestedAt = useRef<string | null>(null);
  const dividerTurnId = useMemo(
    () => newContentTurnId(turns.map((turn) => turn.id), remembered.current?.lastSeenTurnId),
    [turns],
  );
  const latestTurnId = useRef<string | null>(null);
  latestTurnId.current = turns.at(-1)?.id ?? null;
  // 화면이 아직 있을 때 잰다. 패널이 대화를 가렸으면 가리기 전에 잰 자리를 쓴다.
  useLayoutEffect(() => () => {
    const box = scrollRef.current;
    const position = followBottom.current ? null : fitting.current ?? (box && box.clientHeight > 0 ? readingPlaceOf(box) : reading.current);
    const memory = memoryOnLeave(threadViewMemory.get(threadId), restored.current, { position, lastSeenTurnId: latestTurnId.current });
    if (memory) threadViewMemory.set(threadId, memory);
  }, [threadId]);

  const showAnswer = conversationStore((state) => state.showAnswer);
  // 내용이 바뀔 때마다, 맨 아래를 보고 있었으면 맨 아래로 간다.
  useLayoutEffect(() => {
    // 명령 창에서 찾은 자리로 갈 때는 보던 자리를 되살리지 않는다.
    if (!restored.current && findRequest === null && turns.length > 0 && restoreRequestedAt.current !== turns[0]?.id) {
      // 새 내용이 있으면 그 앞에서, 아니면 보던 자리에서 시작한다. 둘 다 없으면 맨 아래이다.
      const sought = remembered.current?.sought ?? false;
      const startTurn = dividerTurnId ?? (showAnswer && !sought ? null : remembered.current?.position?.turnId) ?? null;
      const step = restoreStep(turns.map((turn) => turn.id), startTurn, Boolean(transcript?.olderTurnsCursor), sought ? 0 : restorePages.current);
      if (step.kind === "loadOlder") {
        // 보던 턴이 아직 읽히지 않았다. 한 페이지 더 읽고, 붙은 뒤 다시 고른다. 그동안은 맨 아래를 보인다.
        const firstTurnId = turns[0]?.id ?? null;
        restorePages.current += 1;
        restoreRequestedAt.current = firstTurnId;
        const giveUpIfUnchanged = () => {
          if (conversationStore.getState().transcript?.turns[0]?.id !== firstTurnId) return;
          restored.current = true;
          if (sought) toast(t("akra.context.openFailed"));
        };
        void onLoadOlder().then(giveUpIfUnchanged, giveUpIfUnchanged);
      } else {
        restored.current = true;
        if (sought && step.kind === "bottom") toast(t("akra.context.sourceMissing"));
      }
      if (step.kind === "scroll") {
        followBottom.current = false;
        setAtBottom(false);
        fit(dividerTurnId ? { turnId: dividerTurnId, block: null, text: "", top: 0 } : remembered.current!.position!);
        return;
      }
    }
    if (followBottom.current && turns.length > 0) {
      virtualizer.scrollToIndex(turns.length - 1, { align: "end" });
    }
  }, [transcript, turns, steers, virtualizer]);

  // 대화 안 찾기이다 (plan 26 R1). 기록에서 찾은 턴으로 스크롤하고, 화면에 그린 턴 안의 글에 표시한다.
  const findOpen = useUiStore((state) => state.findOpen);
  useReturnFocus(findOpen, scrollRef);
  const [query, setQuery] = useState("");
  /** 지금 찾은 턴이다. 이전 턴이 앞에 붙으면 순번이 바뀌므로 ID 로 기억한다. */
  const [foundTurnId, setFoundTurnId] = useState<string | null>(null);
  /** 명령 창에서 온 글이면 처음이 아니라 가장 최근의 자리로 간다. */
  const seekLatest = useRef(false);
  /** 작업 단계에서도 찾는다. 흔한 낱말은 명령에도 많아서, 사람이 켤 때만 찾는다. */
  const [findInWork, setFindInWork] = useState(false);
  const findInWorkRef = useRef(findInWork);
  findInWorkRef.current = findInWork;
  const work = useMemo(() => (findOpen ? findWork(turns, query) : []), [findOpen, turns, query]);
  const matches = useMemo(() => {
    const found = findOpen ? findTurns(turns, query) : [];
    return findInWork ? [...new Set([...found, ...work])].sort((a, b) => a - b) : found;
  }, [findOpen, turns, query, findInWork, work]);
  const matchCount = useRef(0);
  matchCount.current = matches.length;
  const matchAt = Math.max(0, matches.findIndex((index) => turns[index]?.id === foundTurnId));
  const currentTurn = matches[matchAt];
  /** 지금 턴 안에 있는 표시의 수와, 그중 지금 자리이다. 자리가 -1 이면 마지막이다. 글에만 있고 화면에 없는 문법 글자는 세지 않는다. */
  const [hits, setHits] = useState(0);
  const [hit, setHit] = useState(0);
  const hitAt = hit < 0 ? hits - 1 : Math.min(hit, hits - 1);
  /** 지금 자리의 표시이다. 턴을 아직 그리지 않았으면 null 이다. */
  const foundRange = useRef<Range | null>(null);
  const reveals = useRef(0);
  /** 찾은 자리로 옮기는 중이다. 이때의 스크롤은 사람이 위로 올린 것이 아니므로 이전 턴을 읽지 않는다. */
  const revealing = useRef(false);
  /** 가는 중인 질문이다. 키를 빨리 이어서 누르면 화면의 질문이 아니라 여기에서 센다. */
  const aimed = useRef<string | null>(null);
  const stepRef = useRef<(step: -1 | 1) => void>(() => {});
  useEffect(() => {
    const listener = (event: Event) => {
      if (!scrollRef.current?.checkVisibility()) return;
      event.preventDefault();
      stepRef.current((event as CustomEvent<-1 | 1>).detail);
    };
    window.addEventListener(STEP_QUESTION, listener);
    return () => window.removeEventListener(STEP_QUESTION, listener);
  }, []);
  /** 답의 시작을 보이려고 연 뒤에 아직 맨 아래에 있다. 늦게 온 그림이 답을 키우면 다시 맞춘다. 맨 아래를 떠나면 끝난다. */
  const answerFirst = useRef(false);
  /** 읽던 자리이다. 스크롤하는 동안에는 없고, 멈추면 잰다. */
  const reading = useRef<ReadingPlace | null>(null);
  const readingTimer = useRef(0);
  /** 마지막으로 맞춘 대화 상자의 크기이다. */
  const fittedSize = useRef({ width: 0, height: 0 });
  /** 대화를 다시 열었거나 너비가 바뀌어서 맞추고 있는 자리이다. */
  const fitting = useRef<ReadingPlace | null>(null);
  /** 맞추면서 마지막으로 쓴 스크롤이다. 이것과 다른 스크롤은 사람이 한 것이다. */
  const fittedTop = useRef(0);
  const readReading = () => {
    const box = scrollRef.current;
    if (box && box.clientHeight > 0 && !revealing.current) reading.current = readingPlaceOf(box);
  };
  const noteReading = () => {
    reading.current = null;
    window.clearTimeout(readingTimer.current);
    readingTimer.current = window.setTimeout(readReading, READING_REST_MS);
  };
  useEffect(() => () => window.clearTimeout(readingTimer.current), []);
  const measureBottom = () => {
    const element = scrollRef.current;
    if (!element || element.clientHeight === 0) return;
    // 입력창이 자라거나 터미널을 연 프레임에는 높이가 먼저 바뀌어 있다. 스크롤이 일어난 때의 높이로 견준다.
    followBottom.current = element.scrollHeight - element.scrollTop - (fittedSize.current.height || element.clientHeight) < BOTTOM_THRESHOLD_PX;
    setAtBottom(followBottom.current);
    if (!followBottom.current) answerFirst.current = false;
  };
  /** 턴으로 옮긴 뒤 그 안의 자리로 더 옮긴다. 턴의 높이를 재는 동안에는 자리가 바뀌므로, 두 프레임이 같을 때까지 기다린다. */
  const reveal = (rectOf: () => DOMRect | undefined, distance: (rect: DOMRect, view: DOMRect) => number) => {
    const turn = ++reveals.current;
    aimed.current = null;
    let last = Number.NaN;
    let frames = REVEAL_FRAMES;
    revealing.current = true;
    fitting.current = null;
    noteReading();
    // 마지막으로 옮긴 자리의 스크롤 이벤트는 다음 프레임에 온다. 이미 그 자리에 있었으면 이벤트가 없으므로 여기서 잰다.
    const finish = () => requestAnimationFrame(() => requestAnimationFrame(() => {
      if (turn !== reveals.current) return;
      revealing.current = false;
      measureBottom();
      noteReading();
    }));
    const step = () => {
      const root = scrollRef.current;
      if (!root || turn !== reveals.current) return;
      if (frames-- === 0) { finish(); return; }
      const rect = rectOf();
      if (!rect || rect.top !== last) {
        last = rect?.top ?? Number.NaN;
        requestAnimationFrame(step);
        return;
      }
      // 화면 좌표의 차이를 본문 확대 전의 스크롤 거리로 바꾼다.
      const moved = distance(rect, root.getBoundingClientRect()) / root.currentCSSZoom;
      if (moved !== 0) virtualizer.scrollBy(moved);
      finish();
    };
    requestAnimationFrame(step);
  };
  /** 지금 자리의 표시가 화면 밖이면 가운데로 옮긴다. 문단은 화면보다 길 수 있으므로 문단이 아니라 글자를 본다. */
  const revealMatch = () => reveal(() => {
    if (foundRange.current && scrollRef.current) showInside(foundRange.current, scrollRef.current);
    return foundRange.current?.getBoundingClientRect();
  },
    (rect, view) => (rect.top < view.top || rect.bottom > view.bottom ? rect.top - view.top - view.height / 2 : 0));
  /** 마지막 답의 시작을 보인다. 답이 화면에 모두 들어오면 맨 아래에 그대로 있는다. */
  const revealAnswer = () => {
    answerFirst.current = true;
    followBottom.current = true;
    setAtBottom(true);
    virtualizer.scrollToIndex(turns.length - 1, { align: "end" });
    reveal(() => [...scrollRef.current?.querySelectorAll(`.turn-row[data-index="${turns.length - 1}"] > .turn > .agent-message`) ?? []].at(-1)?.getBoundingClientRect(),
      (rect, view) => Math.min(0, rect.top - view.top - ANSWER_MARGIN_PX));
  };

  // 답의 그림은 글보다 늦게 온다. 맨 아래를 보고 있었으면 커진 만큼 따라간다. 접힌 것을 편 때는 `followBottom` 이 꺼져 있다.
  const totalSize = virtualizer.getTotalSize();
  const stayAtBottom = () => {
    const last = turns.at(-1);
    if (last?.status !== "completed" || !followBottom.current) answerFirst.current = false;
    if (!last || !followBottom.current) return;
    if (answerFirst.current) revealAnswer();
    else virtualizer.scrollToIndex(turns.length - 1, { align: "end" });
  };
  /** 읽던 문단이 있던 자리에서 벗어난 거리이다. 그 턴을 그리지 않았으면 null 이다. */
  const strayed = (place: ReadingPlace) => {
    const box = scrollRef.current, rect = box && rectOfPlace(box, place);
    return rect ? (rect.top - box.getBoundingClientRect().top - place.top) / box.currentCSSZoom : null;
  };
  /** 읽던 문단을 있던 자리로 옮긴다. */
  const alignReading = (place: ReadingPlace) => {
    const distance = strayed(place);
    if (distance) scrollToTop(scrollRef.current!.scrollTop + distance);
    return distance !== null;
  };
  const scrollToTop = (top: number) => {
    virtualizer.scrollToOffset(top);
    fittedTop.current = scrollRef.current!.scrollTop;
  };
  useLayoutEffect(() => {
    // 다시 잰 높이로 그린 바로 뒤이다. 어긋난 화면이 한 번도 보이지 않는다. 멈춰서 읽는 동안 늦은 그림이 오거나 과정이 접히고 펴져도 같다.
    if (fitting.current) aim(fitting.current);
    else if (reading.current && !followBottom.current) alignReading(reading.current);
    stayAtBottom();
  }, [totalSize]);
  // 여러 줄을 쓰거나 터미널을 열면 대화의 자리가 아래에서부터 줄어든다. 맨 아래를 보고 있었으면 답의 끝이 가려지지 않게 따라간다.
  // 너비가 바뀌면 글이 다시 접힌다. 위를 읽고 있었으면 읽던 문단을 있던 자리에 둔다.
  const stayAtReading = () => {
    const place = fitting.current ?? reading.current;
    if (place && !followBottom.current) fit(place);
  };
  /** 문단을 그 자리로 옮긴다. 턴을 아직 그리지 않았으면 어림한 자리로 간다. 그 자리의 턴을 재면 높이가 바뀌어 다시 겨눈다. */
  const aim = (place: ReadingPlace) => {
    const start = virtualizer.measurementsCache[turns.findIndex(({ id }) => id === place.turnId)]?.start;
    if (!alignReading(place) && start !== undefined) scrollToTop(listStart() + start);
  };
  /** 문단을 그 자리에 두고, 높이를 다 잴 때까지 맞춘다. */
  const fit = (place: ReadingPlace, waits = FIT_WAITS) => {
    fitting.current = place;
    fittedTop.current = scrollRef.current?.scrollTop ?? 0;
    aim(place);
    window.clearTimeout(readingTimer.current);
    readingTimer.current = window.setTimeout(() => {
      // 창이 가려져 있으면 프레임이 늦게 온다.
      if (strayed(place) === null && waits > 0) { fit(place, waits - 1); return; }
      fitting.current = null;
      measureBottom();
      // 여러 번 열고 닫아도 조금씩 밀리지 않도록 처음에 잰 자리를 계속 쓴다. 맞추는 동안 사람이 스크롤했으면 다시 잰다.
      if (Math.abs(strayed(place) ?? Infinity) < 2) reading.current = place;
      else noteReading();
    }, READING_REST_MS);
  };
  const stay = useRef({ stayAtBottom, stayAtReading });
  stay.current = { stayAtBottom, stayAtReading };
  const ready = transcript !== null;
  useEffect(() => {
    const box = scrollRef.current;
    if (!box) return;
    let hidden = false;
    fittedSize.current = { width: box.clientWidth, height: box.clientHeight };
    const observer = new ResizeObserver(() => {
      // 패널이 대화를 가렸다.
      if (box.clientHeight === 0) { hidden = true; return; }
      const { width, height } = fittedSize.current;
      if (box.clientWidth !== width) stay.current.stayAtReading();
      if (hidden || box.clientHeight !== height) stay.current.stayAtBottom();
      hidden = false;
      fittedSize.current = { width: box.clientWidth, height: box.clientHeight };
    });
    observer.observe(box);
    return () => observer.disconnect();
  }, [ready]);

  const goToMatch = (position: number, startHit = 0) => {
    if (matches.length === 0) return;
    const next = (position + matches.length) % matches.length;
    const index = matches[next];
    if (index === undefined) return;
    setFoundTurnId(turns[index]?.id ?? null);
    setHits(0);
    setHit(startHit);
    followBottom.current = false;
    virtualizer.scrollToIndex(index, { align: "start" });
    revealMatch();
  };
  /** 같은 턴 안의 다음 표시로 간다. 그 턴에 더 없으면 다음 턴으로 간다. */
  const goToHit = (step: 1 | -1) => {
    // 옮긴 턴을 아직 그리지 않아서 자리의 수를 모른다. 빨리 누른 키가 그 턴을 건너뛰지 않게 한다.
    if (hits === 0 && revealing.current) return;
    const next = hitAt + step;
    if (next < 0 || next >= hits || currentTurn === undefined) { goToMatch(matchAt + step, step < 0 ? -1 : 0); return; }
    setHit(next);
    followBottom.current = false;
    if (!foundRange.current) virtualizer.scrollToIndex(currentTurn, { align: "start" });
    revealMatch();
  };
  const goToMatchRef = useRef(goToMatch);
  goToMatchRef.current = goToMatch;
  const [findingOlder, setFindingOlder] = useState(false);
  const [readingWhole, setReadingWhole] = useState(false);
  const findInOlderRef = useRef(async () => {});
  const hasTurns = turns.length > 0;
  useEffect(() => {
    if (findRequest === null || !hasTurns) return;
    restored.current = true;
    seekLatest.current = true;
    setQuery(findRequest);
    useUiStore.setState({ findOpen: true, findRequest: null });
  }, [findRequest, hasTurns]);
  // 안 보는 사이에 끝난 답은 처음부터 보인다. 열 때 "새 내용" 줄이 있거나 찾는 글이 있으면 그 자리가 먼저이다.
  const opened = useRef(false);
  useEffect(() => {
    if (!hasTurns) return;
    const startsAtDivider = !opened.current && dividerTurnId !== null;
    opened.current = true;
    if (!showAnswer) return;
    conversationStore.setState({ showAnswer: false });
    if (!startsAtDivider && !remembered.current?.sought && !useUiStore.getState().findOpen && turns.at(-1)?.status === "completed") revealAnswer();
  }, [hasTurns, showAnswer]);
  // 찾는 글을 바꾸면 처음 찾은 턴으로 간다.
  useEffect(() => {
    if (!findOpen || !query.trim()) return;
    const latest = seekLatest.current;
    seekLatest.current = false;
    if (latest && matchCount.current === 0) void findInOlderRef.current();
    else goToMatchRef.current(latest ? matchCount.current - 1 : 0);
  }, [findOpen, query, findInWork]);

  // 그릴 때마다 표시를 다시 만든다: 스크롤하면 그려진 턴이 바뀐다. 찾기 막대가 열려 있을 때만 일한다.
  useLayoutEffect(() => {
    if (typeof CSS === "undefined" || !("highlights" in CSS)) return;
    const needle = findNeedle(query);
    const root = scrollRef.current;
    foundRange.current = null;
    if (!findOpen || needle.length === 0 || !root) {
      CSS.highlights.delete(FIND_ALL);
      CSS.highlights.delete(FIND_CURRENT);
      return;
    }
    const others: Range[] = [];
    const current: Range[] = [];
    for (const row of root.querySelectorAll<HTMLElement>(".turn-row")) {
      (Number(row.dataset.index) === currentTurn ? current : others).push(...findRanges(row.querySelectorAll(findInWork ? `${MESSAGES}, ${STEPS}` : MESSAGES), needle));
    }
    const found = current.at(Math.min(hit, current.length - 1));
    foundRange.current = found ?? null;
    if (current.length > 0) {
      setHits(current.length);
      // 마지막 자리를 한 번만 정한다. 답이 자라서 자리가 늘어도 보던 자리에 남는다.
      if (hit < 0) setHit(current.length - 1);
    }
    CSS.highlights.set(FIND_ALL, new Highlight(...others, ...current.filter((range) => range !== found)));
    CSS.highlights.set(FIND_CURRENT, found ? new Highlight(found) : new Highlight());
  });
  useEffect(
    () => () => {
      if (typeof CSS !== "undefined" && "highlights" in CSS) {
        CSS.highlights.delete(FIND_ALL);
        CSS.highlights.delete(FIND_CURRENT);
      }
    },
    [],
  );

  const readOlder = async () => {
    setOlderError(null);
    setLoadingOlder(true);
    try {
      await onLoadOlder();
    } catch (error) {
      setOlderError(error instanceof Error ? error.message : String(error));
    } finally {
      olderRead.current = null;
      setLoadingOlder(false);
    }
  };
  /** 이전 턴이 있던 대화이다. 다 읽은 뒤에도 단추의 줄을 남긴다: 줄이 사라지면 보던 글이 밀린다. */
  const hadOlder = useRef(false);
  /** 이전 쪽을 읽는다. 이미 읽는 중이면 그 읽기를 함께 기다린다. */
  const olderRead = useRef<Promise<void> | null>(null);
  const loadOlder = () => olderRead.current ??= readOlder();

  // 대화는 최근 턴부터 한 페이지씩 읽는다. 읽은 턴에 없는 글은 이전 턴을 더 읽으며 찾는다.
  const sought = useRef("");
  sought.current = findOpen ? query.trim() : "";
  // 화면을 떠나면 이전 턴을 더 읽지 않는다.
  useEffect(() => () => { sought.current = ""; }, []);
  /** 이전 턴에서 찾아 달라고 한 글이다. 찾는 중에 다른 글을 찾아 달라고 하면 그 글로 이어서 찾는다. */
  const olderNeedle = useRef("");
  const findInOlder = async () => {
    olderNeedle.current = sought.current;
    if (!olderNeedle.current || findingOlder) return;
    setFindingOlder(true);
    try {
      for (;;) {
        const before = conversationStore.getState().transcript;
        const cursor = before?.olderTurnsCursor;
        if (!cursor) return;
        await loadOlder();
        const after = conversationStore.getState().transcript;
        const needle = sought.current;
        // 찾는 글만 바꾸었거나, 스레드가 바뀌었거나, 더 읽지 못했으면 그만둔다.
        if (!needle || needle !== olderNeedle.current || after?.threadId !== before.threadId || after.olderTurnsCursor === cursor) return;
        // 앞에 붙은 턴만 센다. 읽는 동안 온 새 답은 이전 턴이 아니다.
        const older = after.turns.slice(0, after.turns.findIndex((turn) => turn.id === before.turns[0]?.id));
        const added = new Set([...findTurns(older, needle), ...(findInWorkRef.current ? findWork(older, needle) : [])]).size;
        if (added > 0) {
          // 새로 찾은 것 가운데 보던 자리에 가장 가까운 턴으로 간다.
          requestAnimationFrame(() => goToMatchRef.current(added - 1));
          return;
        }
      }
    } finally {
      setFindingOlder(false);
    }
  };
  findInOlderRef.current = findInOlder;

  /**
   * 질문과 답을 모두 복사한다. 이전 턴을 다 읽지 못했으면 일부만 복사하지 않고 그렇다고 말한다.
   * shortcut: 작업 단계까지 읽는다. 큰 대화에서 느리면 질문과 답만 주는 `itemsView: "summary"` 로 바꾼다. 그 요청은 턴 중간에 보낸 글을 뺀다.
   */
  const copyAll = async () => {
    const read = () => { const state = conversationStore.getState(); return state.transcript?.threadId === threadId ? state : null; };
    const done = read()?.transcript?.olderTurnsCursor ? progressToast(t("conversation.copyAllReading")) : undefined;
    for (let cursor = read()?.transcript?.olderTurnsCursor; cursor;) {
      await loadOlder();
      const next = read()?.transcript?.olderTurnsCursor;
      if (next === cursor) break;
      cursor = next;
    }
    done?.();
    const state = read();
    if (!state?.transcript || state.transcript.olderTurnsCursor) { toast(t("conversation.copyAllUnread")); return; }
    const whole = turnsWithTerminal(state.transcript.turns, terminalOfOpenThread(state));
    // 너무 커서 요약만 읽은 대화는 다시 읽어도 끊긴다. 읽은 것을 복사하고, 빠진 것을 말한다.
    copyText(conversationMarkdown(openThreadTitle(state), whole), t(state.transcript.summaryOnly ? "conversation.summaryCopied" : "conversation.allCopied", { count: whole.length }));
  };

  const topTurn = () => {
    const view = scrollRef.current;
    const top = view && virtualizer.getVirtualItemForOffset(view.scrollTop - listStart() + TOP_LINE_PX);
    return top ? String(top.key) : null;
  };
  const readTopTurn = () => setTopTurnId(topTurn());
  // 스크롤이 없는 짧은 대화이거나 턴의 높이를 다시 재면, 스크롤 이벤트 없이 맨 위의 턴이 정해진다.
  useLayoutEffect(readTopTurn);

  if (transcriptError) {
    return <OpenError reason={transcriptError} onReopen={onReopen} />;
  }
  if (!transcript) {
    return <div className="empty"><p className="muted column">{t("conversation.loadingMore")}</p></div>;
  }

  const toBottom = () => {
    // 아직 가는 중인 질문이 화면을 되돌리지 않게 한다.
    reveals.current += 1;
    revealing.current = false;
    followBottom.current = true;
    setAtBottom(true);
    virtualizer.scrollToIndex(turns.length - 1, { align: "end" });
  };
  const goToQuestion = (turnId: string) => {
    followBottom.current = false;
    virtualizer.scrollToIndex(turns.findIndex(({ id }) => id === turnId), { align: "start" });
    // 가는 동안 이전 턴이 앞에 붙으면 순번이 바뀌므로 그릴 때마다 찾는다.
    reveal(() => scrollRef.current?.querySelector(`.turn-row[data-index="${virtualizer.getVirtualItems().find(({ key }) => key === turnId)?.index}"] .user-message`)?.getBoundingClientRect(),
      (rect, view) => rect.top - view.top - QUESTION_MARGIN_PX);
    aimed.current = turnId;
  };
  const stepQuestion = (step: -1 | 1) => {
    const view = scrollRef.current, questions = questionsOf(turns), aim = revealing.current ? aimed.current : null;
    const from = questionAt(questions, turns.findIndex(({ id }) => id === (aim ?? topTurn())));
    if (!view || !from) return;
    const row = view.querySelector(`.turn-row[data-index="${from.index}"]`), asked = row?.querySelector(".user-message") ?? row;
    // 답을 읽는 중이면 먼저 그 답의 질문으로 간다.
    const inAnswer = aim === null && (!asked || asked.getBoundingClientRect().top < view.getBoundingClientRect().top - 1);
    const next = questions[questions.indexOf(from) + (step < 0 && inAnswer ? 0 : step)];
    if (next) goToQuestion(turns[next.index]!.id);
    else if (step > 0) toBottom();
    else if (transcript.olderTurnsCursor) void loadOlder();
  };
  stepRef.current = stepQuestion;
  const unreadOlder = query.trim() !== "" && transcript.olderTurnsCursor !== null;
  if (transcript.olderTurnsCursor) hadOlder.current = true;

  const onScroll = () => {
    const element = scrollRef.current;
    // 패널이 대화를 가리거나 너비가 바뀌어서 옮겨진 것은 사람의 스크롤이 아니다. 자리는 크기를 보는 쪽이 맞춘다.
    if (element && element.clientHeight > 0 && element.clientWidth === fittedSize.current.width) {
      if (Math.abs(element.scrollTop - fittedTop.current) > 1) fitting.current = null;
      if (!fitting.current) measureBottom();
      if (!revealing.current && !fitting.current) noteReading();
      // 위로 올려 읽은 턴의 처음에 가까워지면 이전 턴을 읽는다. 읽기에 실패하면 단추로만 다시 읽는다.
      const upward = element.scrollTop < lastScrollTop.current;
      lastScrollTop.current = element.scrollTop;
      if (upward && !revealing.current && !fitting.current && element.scrollTop < OLDER_READ_DISTANCE_PX && transcript.olderTurnsCursor && !olderError) void loadOlder();
      readTopTurn();
    }
  };

  return (
    <>
    {/* 대화 위의 자리이다. 다른 배너처럼 대화 상자 밖에 두어 찾기 막대와 겹치지 않는다. 제품은 비워 둔다 (plan 45). */}
    <Slot name="conversation-top" />
    {transcript.summaryOnly && (
      <div className="banner" data-testid="summary-only">
        <span>{t("conversation.onlyAnswers")}</span>
        <button type="button" className="button" title={t("conversation.readAllHint")} disabled={readingWhole}
          onClick={() => { setReadingWhole(true); void onReadWhole().finally(() => setReadingWhole(false)); }}>
          {readingWhole ? t("common.loading") : t("conversation.readAll")}
        </button>
      </div>
    )}
    <Slot name="question-nav">
      <QuestionBar turns={turns} topTurnId={topTurnId} onGoTo={goToQuestion} onStep={stepQuestion} older={transcript.olderTurnsCursor ? {
        label: loadingOlder ? t("conversation.loadingMore") : olderError ? t("conversation.olderFailed") : t("conversation.olderQuestions"), load: () => void loadOlder(),
      } : null} />
    </Slot>
    <div className="conversation-wrap">
      {findOpen && (
        <div className="find-bar" role="search" data-testid="find-bar">
          <input
            autoFocus
            data-find-input
            value={query}
            placeholder={t("conversation.findPlaceholder")}
            aria-label={t("conversation.findPlaceholder")}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && !event.nativeEvent.isComposing) {
                event.preventDefault();
                if (matches.length === 0 && work.length > 0 && !unreadOlder) setFindInWork(true);
                else if (matches.length === 0) void findInOlder();
                else goToHit(event.shiftKey ? -1 : 1);
              }
            }}
            data-testid="find-input"
          />
          <span className="find-count" data-testid="find-count" title={matches.length > 0 && hits > 1 ? t("conversation.hitsInTurn", { count: hits }) : undefined}>
            {matches.length > 0 ? t("conversation.findPlace", { at: matchAt + 1, total: matches.length, more: hits > 1 ? ` · ${hitAt + 1}/${hits}` : "" }) : unreadOlder ? t("conversation.notInRecent", { count: turns.length }) : query.trim() ? (work.length > 0 ? t("conversation.notInAnswers") : t("conversation.none")) : ""}
          </span>
          {(work.length > 0 || (findInWork && query.trim())) && (
            <button type="button" className="ghost" aria-pressed={findInWork} title={t("conversation.findWorkHint")} data-testid="find-work"
              onClick={(event) => {
                event.currentTarget.parentElement?.querySelector("input")?.focus();
                setFindInWork(!findInWork);
              }}>
              {t("conversation.stepTurns", { count: work.length })}
            </button>
          )}
          {unreadOlder && (
            <button type="button" className="ghost" title={olderError ?? t("conversation.findOlderHint")} disabled={findingOlder} data-testid="find-older"
              onClick={(event) => {
                // 다 읽으면 이 단추가 사라지므로 포커스를 입력에 둔다.
                event.currentTarget.parentElement?.querySelector("input")?.focus();
                void findInOlder();
              }}>
              {findingOlder ? t("conversation.findingOlder") : olderError ? t("conversation.findFailed") : t("conversation.findOlder")}
            </button>
          )}
          <button type="button" className="ghost" title={t("conversation.previousKey")} onClick={() => goToHit(-1)} data-find-step="-1" disabled={matches.length === 0}>
            {t("conversation.previous")}
          </button>
          <button type="button" className="ghost" title={t("conversation.nextKey")} onClick={() => goToHit(1)} data-find-step="1" disabled={matches.length === 0}>
            {t("conversation.next")}
          </button>
          <button type="button" className="icon-button" title={t("conversation.closeKey")} onClick={() => useUiStore.setState({ findOpen: false })}>
            <Icon name="close" />
          </button>
        </div>
      )}
      {menu && <ConversationMenu target={menu} onQuote={onQuote} onClose={closeMenu}
        onFork={onFork && ((turnId) => onFork(turnId ? { lastTurnId: turnId } : undefined))}
        onDraftTask={onDraftTask && ((source) => {
          if (source.threadId !== threadId || menu.taskEpoch !== taskEpoch.current) return;
          // Give the dialog a persistent focus origin before the menu item disappears.
          scrollRef.current?.focus({ preventScroll: true });
          onDraftTask(source);
        })}
        onCopyAll={() => void copyAll()}
        onFind={() => {
          useUiStore.setState({ findOpen: true, overlay: null });
          requestAnimationFrame(() => document.querySelector<HTMLInputElement>("[data-find-input]")?.select());
        }} />}
      <section className={findOpen && query.trim() ? "conversation finding" : "conversation"} data-testid="conversation" ref={scrollRef} onScroll={onScroll}
        // 접힌 것을 펴면 스크롤 이벤트 없이 높이만 바뀐다. 새 글이 편 자리를 밀어내지 않게 따라가기를 멈추고, 그린 뒤에 다시 잰다.
        onClick={(event) => {
          if (!(event.target as Element).closest("[aria-expanded], [aria-pressed], summary")) return;
          followBottom.current = false;
          // 누른 줄이 제자리에 있고 그 아래가 밀린다.
          reading.current = null;
          requestAnimationFrame(onScroll);
        }}
        onContextMenu={(event) => {
          const target = scrollRef.current && conversationMenuTarget(event, scrollRef.current);
          if (!target) return;
          event.preventDefault();
          setMenu({ ...target, taskSource: taskSource(scrollRef.current!), taskEpoch: taskEpoch.current });
        }}
        tabIndex={0}
        onKeyDown={(event) => {
          if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
          if (!scrollRef.current) return;
          const rect = scrollRef.current.getBoundingClientRect();
          const source = taskSource(scrollRef.current);
          if (!source) return;
          event.preventDefault();
          setMenu({ x: rect.left + 12, y: rect.top + 12, selection: source.text,
            messageCopy: null, code: null, link: null, taskSource: source, taskEpoch: taskEpoch.current });
        }}>
        <div className="column">
          {hadOlder.current && (
            <div className="load-older">
              {transcript.olderTurnsCursor ? (
                <button type="button" className="button" onClick={() => void loadOlder()} disabled={loadingOlder} data-testid="load-older">
                  {loadingOlder ? t("conversation.loadingMore") : t("conversation.olderTurns")}
                </button>
              ) : <span className="muted">{t("conversation.start")}</span>}
              {olderError && <span className="error">{olderError}</span>}
            </div>
          )}
          {turns.length === 0 && <p className="muted">{t("conversation.empty")}</p>}
          {/* 읽은 첫 턴의 날짜이다. 이전 턴이 앞에 붙으면 바뀌거나 없어지므로 목록 밖에 두고 자리를 남긴다: 읽던 턴의 높이가 변하면 보던 글이 밀린다. */}
          <DayLine day={dayBefore(turns, 0)} keep={hadOlder.current} />
          <FindNeedleContext.Provider value={findOpen ? findNeedle(query) : ""}>
          <FindWorkContext.Provider value={findOpen && findInWork ? findNeedle(query) : ""}>
          <FollowBottomContext.Provider value={followBottom}>
          <AgentAnswerContext.Provider value={answerChannel}>
          <AnswerFilesContext.Provider value={localFiles}>
          <ReadAgentContext.Provider value={onReadAgent}>
          <ReadImageContext.Provider value={readImage}>
          <div className="turn-list" style={{ height: totalSize }}>
            {virtualizer.getVirtualItems().map((row) => {
              const turn = turns[row.index];
              return turn ? (
                <div key={row.key} data-index={row.index} ref={virtualizer.measureElement} className="turn-row" style={{ transform: `translateY(${row.start}px)` }}>
                  {turn.id === dividerTurnId && <div className="new-content-divider" role="separator" data-testid="new-content-divider"><span>{t("conversation.newContent")}</span></div>}
                  <Turn turn={turn} onDraft={onDraft} onLogin={onLogin} onTerminal={onTerminal} onEditQuestion={onFork && row.index > 0 ? editQuestion : undefined} />
                  <DayLine day={dayBefore(turns, row.index + 1)} />
                </div>
              ) : null;
            })}
          </div>
          </ReadImageContext.Provider>
          </ReadAgentContext.Provider>
          </AnswerFilesContext.Provider>
          </AgentAnswerContext.Provider>
          </FollowBottomContext.Provider>
          </FindWorkContext.Provider>
          </FindNeedleContext.Provider>
          <Slot name="conversation-end" />
        </div>
      </section>
      {!atBottom && (
        <button
          type="button"
          className="jump-bottom"
          title={t("common.toBottom")}
          onClick={toBottom}
        >
          <Icon name="chevronDown" />
        </button>
      )}
    </div>
    </>
  );
}
