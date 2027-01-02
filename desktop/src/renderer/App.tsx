import { t } from "../shared/i18n";
import { askConfirm } from "./design/askConfirm";
import { T } from "./design/T";
import { FLEET_READ_MS, observeFleet } from "./kernel/fleetFeed";
import { useAttentionSignals } from "./kernel/useAttentionSignals";
// 화면 틀이다 (R10): 사이드바, 위 막대, 본문(새 스레드 · 현황판 · 대화와 입력창), 터미널, 오른쪽 패널.
// 모양은 UX 블루프린트(`blueprint/`)를 따른다. 대화 상태는 `DesktopSession` 과 `desktopStore` 가 가진다.
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { keepPlace, openNewThread, openThreadFolder } from "./session/newThread";
import { NEW_THREAD, type ThreadModelSettings } from "./session/nextTurnSettings";

import { extensionEvent, useRepositoryExtensions, useLocalUserExtensions, type ChangeSubscription, type ExtensionCall } from "./extensions/repositoryExtensions";
import { useBlogActivity } from "./extensions/blogActivity";
import { useStorageEnded } from "./extensions/storageActivity";
import { focusBlogArticle, viewingBlogArticle } from "./extensions/blogFocus";
import { type BlogActivity, activityTitle, didStop } from "./extensions/techBlogStages";
import { ExtensionPanel } from "./extensions/ExtensionPanel";
import { panelForExtension, registeredPanel } from "./extensions/registry";
import { useFeedbackOpen } from "./conversation/DiffFeedbackSelection";
import { ConfigProblemBanner } from "./views/ConfigProblemBanner";
import { PanelTabs } from "./views/PanelTabs";
import { ToolMenu, useToolPins } from "./views/ToolMenu";
import { availablePanels, panels as PANELS, isPanelId } from "./extensions/panelDefinitions";
import { STORAGE_EVIDENCE_EVENT, isStorageReference, queueStorageEvidence, clearStorageEvidence } from "./storage/storageEvidence";
import { storageErrorText } from "./storage/storageReasons";
import { STORAGE_EXTENSION } from "./storage/storageTypes";
import type { AkraReference } from "../shared/akraReference";
import type { GitPullRequest } from "../shared/bridge";
import { submitAgentAnswer } from "./conversation/agentAnswerSubmission";
import { AKRA_REFERENCE_EVENT } from "./conversation/akraReferenceLink";
import { type AnswerFile, type AnswerFiles, fullPath, isDocument } from "./conversation/answerFile";
import { openAkraReference } from "./session/akraReferences";
import { BrowserPanel } from "./browser/BrowserPanel";
import { AgentUiBar } from "./agentUi/AgentUiBar";
import { createDesktopAgentHandler, desktopAgentScope } from "./agentUi/desktopAgentScreen";
import { answerUiCall, useAgentUi } from "./agentUi/agentUiHost";
import { outlivingCommands, useRunningCommands } from "./session/runningCommand";
import { useSettings } from "./session/settingsStore";
import { ApprovalPrompt } from "./conversation/ApprovalPrompt";
import { AsyncQuestionCards } from "./conversation/AsyncQuestionCards";
import { ThreadNotices } from "./conversation/ThreadNotices";
import { AreaBoundary } from "./views/AreaBoundary";
import { addToDraft, moveDraft } from "./conversation/addToDraft";
import { appendDraftQuote, appendQuote, appendTerminalOutput, appendText } from "./conversation/quote";
import { attentionFailureTurn } from "./conversation/attentionFailure";
import { currentFileTarget } from "./conversation/attachmentSource";
import { handoffText, targetKey } from "./conversation/fileAttachment";
import { linkVerificationTask, readVerificationTask, threadVerification, type ThreadVerification, verificationLinkScope } from "./conversation/threadVerification";
import { threadDraftKey } from "./conversation/threadDraftKey";
import { McpWriteApprovals } from "./conversation/McpWriteApprovals";
import { MergedThreadOffer, mergedPullRequest, mergedThreadPullRequest } from "./conversation/MergedThreadOffer";
import { ChecksWatch } from "./conversation/checksWatch";
import { returnToBase, useReturnBase } from "./conversation/returnToBase";
import { pullRequestBadgeClass } from "./conversation/BranchCommits";
import { deliveryProgress } from "./conversation/deliveryProgress";
import { Composer, type ComposerActions } from "./conversation/Composer";
import { ConversationView, ImplementPlanContext, openNextAtTurn, type ForkFrom } from "./conversation/ConversationView";
import { changeImages, hasImages, type ImageAttachment, imagesRead, MAX_IMAGES, reattachImages, useImageDrafts } from "./conversation/imageAttachments";
import { isTurnInProgress, type Transcript } from "./conversation/transcript";
import { useWorkingTree, type WorkingTree, workingTreeCounts, WorkingTreePanel } from "./conversation/WorkingTreePanel";
import { Icon } from "./design/icons";
import { PopButton } from "./design/PopButton";
import { useResizableWidth } from "./design/useResizableWidth";
import { useReturnFocus } from "./design/useReturnFocus";
import { KernelPanel } from "./kernel/KernelPanel";
import { TaskEditor, type TaskDraftSource } from "./kernel/TaskEditor";
import { IssuePanel } from "./kernel/IssuePanel";
import type { IssueDecisionAttention, KernelInterest, PrCreationOfferDecision } from "./kernel/kernelConnection";
import type { AttentionItem } from "./kernel/protocol";
import { executionText, isRemoteExecution } from "./session/akraExecution";
import { GATEWAY_OFFLINE } from "./rpc/jsonRpcClient";
import { CHATGPT_POC_HOST, CLAUDE_HOST, DesktopSession, type ForkThreadOutcome, remoteHostBridge } from "./session/desktopSession";
import type { Thread } from "../shared/protocol/generated/v2/Thread";
import type { PromptSource } from "./session/nextPrompt";
import { reconcileRemoteSessions } from "./session/remoteSessions";
import { goalDraftKey, remoteComposerKey } from "./conversation/composerAction";
import { keepReading, takesWords, terminalOfOpenThread, type TerminalState, type TerminalWait, watchClaudeTerminals } from "./session/claudeTerminals";
import { localThreadCwd, showsClaude, showsLocalConversation, useLocalStore, useShownFolder } from "./session/localConversation";
import { experimentalConnection } from "./session/experimentalConnection";
import { ConversationStoreContext, type DesktopStore, desktopSessionStore, openThreadCwd, openThreadTitle, remoteHostKey, remoteHostStore, useConversationStore, useDesktopStore } from "./session/desktopStore";
import { limitReopened, useAccountLimits } from "./session/accountLimits";
import { ATTENTION_TEXT, type AttentionEvent, attentionEvents, isCurrentIssueDecisionAttention, issueDecisionAttentionEvents } from "./session/attention";
import { type NavEntry, stepNav } from "./session/navHistory";
import { accountServiceHost, chooseReviewBeside, clearHandedDraft, closeChat, closeDot, COMPACT_MAX_WIDTH, conversationHost, dotDraftKey, fitSideColumns, forgetDrafts, handOffToNewThread, HOME_DRAFT, isCrowded, isDotDockVisible, isSidebarShown, migrateThreadDraft, MOD_KEY, ON_WINDOWS, openingPanel, openPanel, openReview, openSettings, openTerminal, type PanelId, progressToast, type ReviewFolder, setDraft, showDot, showDocument, type ShownDocument, shownDocument, showHome, showNavEntry, showRemoteAgentsWhenDotsAreOn, shownRemoteHosts, showView, toast, togglePanel, toggleTerminal, useUiStore, visit } from "./session/uiStore";
import { watchUnsaved } from "./session/unsavedEdits";
import { openThreadWorks, turnInWorktree, useTurnEnds, watchEndsElsewhere } from "./session/turnInWorktree";
import type { ThreadImageRef } from "./session/turnPages";
import { keepUnread } from "./session/unreadMarks";
import { isClaudeThread } from "./sidebar/pcThreads";
import { CoveredConversationMark, SidebarToggle } from "./sidebar/HiddenListMark";
import { Sidebar, type ThreadActions } from "./sidebar/Sidebar";
import { archiveBlocked, branchLabel, folderName, placeName } from "./sidebar/threadStatus";
import { useFolderParents } from "./sidebar/resumeThreads";
import { copyText } from "./conversation/copyText";
import { findCodexApp, openInCodexApp, useCodexApp } from "./session/codexApp";
import { rememberPrompt } from "./conversation/promptHistory";
import { conversationTerminals, forgetEnded } from "./terminal/conversationTerminals";
import { TerminalDock } from "./terminal/TerminalDock";
import { ChatDock } from "./views/ChatDock";
import { DotDock } from "./views/DotDock";
import { notifyDotReply, notifyIssueDecision, notifyOs } from "./views/notify";
import { watchPastes } from "./views/pasteNotice";
import { DiagnosticsDialog } from "./views/DiagnosticsDialog";
import { announceNewFeatures, NewFeaturesDialog } from "./views/NewFeaturesDialog";
import { LimitResetContext } from "./views/LimitResetButton";
import { useClaudeTalksSwitch } from "./views/ProjectContextRows";
import { useSearchModelFile } from "./views/SearchModel";
import { SettingsDialog } from "./views/SettingsDialog";
import { useAppSettings } from "./views/useAppSettings";
import { useDelegatedChatSettings } from "./views/useDelegatedChatSettings";
import { useZoom, useZoomFactor, zoomStyle } from "./views/useZoom";
import { panelZoomScope, type ZoomScope } from "../shared/zoom";
import { useMissingFolder } from "./views/HomeFolderPicker";
import { commandHandlers, CommandPalette, Fleet, Home, ShortcutsDialog, Toasts, useShortcuts, ZoomNotice } from "./views/Views";
import type { ClaudeSearch } from "./views/CommandViews";
import { useTheme } from "./views/useTheme";
import type { FleetApprovalDecision, ReadAttentionFailure } from "./views/FleetAttentionActions";
import type { Goal } from "./session/goalControl";
import { useObserveGoals, revealGoal, useGoalFeed } from "./session/goalFeed";
import { NewChatDialog, type ChatStart } from "./work/NewChatDialog";
import { GoalEditor, GoalLine, GoalPanel } from "./work/GoalPanel";
import { TunnelMonitor } from "./work/TunnelMonitor";
import { DelegationPanel } from "./work/DelegationPanel";
import { PrReviewResult, type PrReviewMode, type StoredPrReview } from "./work/PrReviewResult";
import { delegationActions } from "./work/delegationGateway";
import { dotActions } from "./conversation/dotDelegationView";
import { CodexGoalLine } from "./conversation/CodexGoalLine";
import { type LeftoverActions, LeftoverCard } from "./conversation/LeftoverCard";
import { RunningCommandsLine, RunningCommandsWatch } from "./conversation/RunningCommands";
import { DotJobsLine, DotJobsPanel, DotSendButton, useDotJobs, useDotJobsFeed } from "./conversation/DotDelegation";
import { DocumentsPanel } from "./work/DocumentsPanel";
import { threadFiles } from "./work/threadFiles";
import { AnswerDocument } from "./conversation/AnswerDocument";
import { WorkTab } from "./work/WorkTab";
import { openIssueAutomationUrl } from "./kernel/issueAutomationLinks";
import type { GatewayRequest } from "./work/notionHub";

import { GitGraphPanel } from "./git/GitGraphPanel";
import { useClaudeDocuments } from "./work/claudeDocuments";
import { useWrittenDocuments } from "./work/writtenDocuments";
import { changedCount, fetchThreadDocuments, markThreadDocumentRead, refreshThreadDocuments, type ThreadDocument, type ThreadDocumentsState } from "./work/threadDocuments";
import { Slot } from "./slots";
import { AkraMain, useAkraBuild } from "./akra/AkraEntry";

export const CLIENT_VERSION = "2.0.0";


function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

let lastOpenedFile: AnswerFile | null = null;
/** 없는 파일은 이유와 경로를 알린다. `from` 은 링크가 있는 문서이다. */
/** 보고 있지 않은 대화의 예약이 멈추면 알린다. 보고 있으면 입력창 위의 목록에 까닭이 있다. */
const tellQueueStopped = (host: string) => (threadId: string, reason: string): void => queueMicrotask(() => {
  // 떠나면서 멈춘 예약은 새 대화가 화면에 온 뒤에 본다.
  const state = (host === "local" ? useDesktopStore : remoteHostStore(host)).getState();
  if (conversationHost(useUiStore.getState()) === host && state.openThreadId === threadId) return;
  const title = state.folders.flatMap((folder) => folder.threads).find((thread) => thread.id === threadId)?.title;
  toast(t("app.queueStopped", { title: title || t("common.untitled"), reason }));
});

function openLinkedFile(folder: string, file: AnswerFile, from: ShownDocument | null): void {
  const revision = useUiStore.getState().navigationRevision;
  lastOpenedFile = file;
  const opened = isDocument(file) ? window.akra.readAnswerDocument(folder, file.path).then(() => {
    // 읽는 동안 다른 대화로 옮겼거나 다른 파일을 눌렀으면 열지 않는다.
    if (useUiStore.getState().navigationRevision !== revision || lastOpenedFile !== file) return;
    openPanel("docs");
    // 문서 안의 제목으로 가는 링크이면 앞 문서는 그대로이다.
    const same = from !== null && fullPath(from.folder, from.path) === fullPath(folder, file.path);
    showDocument({ folder, path: file.path, heading: file.heading, from: same ? from.from : from });
  }) : window.akra.openAnswerFile(folder, file.path, file.line);
  opened.catch((error: unknown) => toast(t("app.openFailed", { reason: errorText(error), path: file.path })));
}
const ANSWER_FILES: AnswerFiles = {
  open: (folder, file) => openLinkedFile(folder, file, null),
  edit: (folder, path) => void window.akra.openAnswerFile(folder, path, null)
    .catch((error: unknown) => toast(t("app.openFailed", { reason: errorText(error), path }))),
  readDocument: (folder, path) => window.akra.readAnswerDocument(folder, path),
  mediaUrl: (folder, path) => window.akra.answerMediaUrl(folder, path),
  find: (folder, names) => window.akra.findAnswerFiles(folder, names),
  readImage: (folder, path) => window.akra.readAnswerImage(folder, path),
};
const DOCUMENT_FILES: AnswerFiles = { ...ANSWER_FILES, open: (folder, file) => openLinkedFile(folder, file, shownDocument(useUiStore.getState())) };

/** 이동 기록의 항목으로 지금 갈 수 있는지 본다. 보관했거나 지운 스레드와 꺼진 원격 호스트는 건너뛴다 (plan 26 U-2). */
function navEntryExists(entry: NavEntry): boolean {
  const state = useDesktopStore.getState();
  if (entry.view === "thread") {
    return (state.openThreadId === entry.threadId && state.transcriptError === null) || state.folders.some((folder) => folder.threads.some((thread) => thread.id === entry.threadId));
  }
  if (entry.view === "remote") {
    const ui = useUiStore.getState();
    return shownRemoteHosts(ui.remoteAgents, ui.remoteWriteHosts, remoteHostKey(state)).includes(entry.host);
  }
  return true;
}

/**
 * 쓰기를 허용한 원격 호스트의 출처 표시이다 (plan 37 §8, A2). Codex 의 대화처럼 보이지 않게 한다: 도구는 Akra 의 승인과
 * sandbox 없이 실행된다. PoC host 는 ChatGPT 도구 승인 카드만 대신 누르고 (C3), 다른 host 는 승인 요청에 답하지 않는다.
 */
/** 열린 ChatGPT PoC 대화의 도구 실행 위치이다 (plan 38 §5.6). 다른 대화에는 없다. */
function ExecutionNote() {
  const execution = useConversationStore((state) => state.transcript?.execution);
  return execution ? <span data-testid="remote-execution">{executionText(execution)}</span> : null;
}

/** 새 Claude 대화의 작업 폴더이다. 지금 보는 화면의 폴더를 쓰고, 없으면 사용자에게 묻는다. */
async function claudeFolder(): Promise<string | null> {
  const { view, remoteHost, homeCwd } = useUiStore.getState();
  const shown = view === "remote" && remoteHost === CLAUDE_HOST ? openThreadCwd(remoteHostStore(CLAUDE_HOST).getState())
    : view === "home" ? homeCwd : null;
  return shown ?? openThreadCwd(useDesktopStore.getState()) ?? homeCwd ?? await window.akra.chooseFolder();
}


/** Claude Code 가 셸에서 떠서 세션을 열었다고 적을 때까지이다. 두 번 누르면 한 세션을 두 번 연다. */
const CLAUDE_START_MS = 3000;
/** 터미널을 여는 중인 대화이다. 여는 단추가 둘이다. */
const claudeStarting = new Set<string>();

/** 답을 받은 적이 없으면 이어 갈 세션이 없다. */
const hasAnswer = (transcript: Transcript | null): boolean => transcript?.turns.some((turn) => turn.items.some((item) => item.type !== "userMessage")) === true;

/** 열린 Claude 대화를 앱 안의 터미널에서 Claude Code 로 잇는다. 두 곳이 한 세션에 함께 쓰지 않게 턴이 끝난 뒤에만 한다. 그사이에 다른 화면으로 갔으면 거짓이다. */
async function openClaudeTerminal(session: DesktopSession | undefined): Promise<boolean> {
  const { openThreadId } = remoteHostStore(CLAUDE_HOST).getState();
  if (!openThreadId) return false;
  if (claudeStarting.has(openThreadId)) throw new Error(t("app.terminalOpening"));
  claudeStarting.add(openThreadId);
  let started = false;
  try { return started = await startClaude(session, openThreadId); }
  finally { setTimeout(() => claudeStarting.delete(openThreadId), started ? CLAUDE_START_MS : 0); }
}

async function startClaude(session: DesktopSession | undefined, threadId: string): Promise<boolean> {
  const opened = remoteHostStore(CLAUDE_HOST).getState(), cwd = openThreadCwd(opened);
  if (!cwd) return false;
  // 세션은 첫 턴이 만들고, 예약한 글이나 다른 창이 방금 턴을 시작했을 수 있다. 둘 다 host 의 지금 값을 본다.
  const thread: (Thread & { akraOpenPid?: number | null; akraRecorded?: boolean }) | undefined = await session?.readThread(threadId);
  if (!showsClaude(useUiStore.getState()) || remoteHostStore(CLAUDE_HOST).getState().openThreadId !== threadId) return false;
  if (thread?.status?.type === "active") throw new Error(t("app.claudeTurnStarted"));
  if (thread?.akraOpenPid) throw new Error(t("app.claudeOpenElsewhere", { pid: thread.akraOpenPid }));
  const id = thread?.sessionId;
  // 이 글은 셸에서 실행된다.
  if (!id || !/^[\da-f-]{36}$/i.test(id)) throw new Error(t("app.claudeNoSession"));
  // 기록이 없으면 이 대화의 id 로 시작한다. 그래서 터미널에서 한 말이 새 대화가 아니라 이 대화에 온다.
  openTerminal(cwd, `claude ${thread?.akraRecorded ?? hasAnswer(opened.transcript) ? "--resume" : "--session-id"} ${id}`, threadId);
  return true;
}

function ClaudeTerminalButton({ session }: { session(): DesktopSession | undefined }) {
  const threadId = useConversationStore((state) => state.transcript?.threadId);
  const working = useConversationStore((state) => isTurnInProgress(state.transcript));
  const answered = useConversationStore((state) => hasAnswer(state.transcript));
  const [asking, setAsking] = useState(false);
  return <button type="button" className="chip-button" disabled={!threadId || working || asking} data-testid="claude-terminal"
    title={working ? t("app.claudeAfterTurn") : t("app.claudeTerminalHint")}
    onClick={() => { setAsking(true); void openClaudeTerminal(session()).then(() => setTimeout(() => setAsking(false), CLAUDE_START_MS),
      (error: unknown) => { toast(errorText(error)); setAsking(false); }); }}><Icon name="terminal" size={12} />{answered ? t("app.claudeContinue") : t("app.claudeStart")}</button>;
}

const TERMINAL_NOTE: Record<TerminalState, string> = {
  running: t("app.claudeBusy"),
  approval: t("app.claudeApproval"),
  question: t("app.claudeQuestion"),
  shell: t("app.claudeShell"),
  open: t("app.claudeOpen"),
};

/** 터미널이 대화를 쥐고 있어서 여기서는 보낼 수 없다. 쓰던 글은 그 터미널로 넘긴다. */
function ClaudeTerminalNote({ terminal, threadId, draftKey, session }: { terminal: TerminalState; threadId: string; draftKey: string; session(): DesktopSession | undefined }) {
  const draft = useUiStore((state) => state.drafts[draftKey] ?? "");
  const hand = async () => {
    // 화면의 상태는 5초까지 늦다. 그사이에 물음이 떴을 수 있다.
    if (!takesWords(await session()?.readLoaded(), threadId)) return toast(t("app.claudeNotTaking"));
    if (useUiStore.getState().drafts[draftKey] !== draft) return;
    const handed = (text: string) => (hasImages(draftKey) ? `${text} ${t("app.imagesNotHanded")}` : text);
    // 터미널이 받았는지는 답이 없다. ↑ 로 되찾을 수 있게 한다.
    const forget = () => { rememberPrompt(draft); setDraft(draftKey, ""); };
    if (conversationTerminals.get(threadId)?.take(draft)) {
      forget();
      toast(handed(t("app.draftHanded")));
    } else copyText(draft, handed(t("app.draftToPaste")), () => {
      if (useUiStore.getState().drafts[draftKey] === draft) forget();
      else toast(t("app.draftChanged"));
    }, t("session.clearHere"));
  };
  return <p className="muted" role="status" data-testid="claude-terminal-note">{TERMINAL_NOTE[terminal]}
    {" "}<span className="note-actions">
      {conversationTerminals.has(threadId) && <button type="button" className="button" onClick={() => conversationTerminals.get(threadId)?.show()} data-testid="claude-terminal-show">{t("app.showTerminal")}</button>}
      {terminal !== "approval" && terminal !== "question" && draft.trim() && <button type="button" className="button" onClick={() => void hand().catch((error: unknown) => toast(errorText(error)))} data-testid="claude-terminal-hand">{t("app.handDraft")}</button>}
    </span>
  </p>;
}

const TERMINAL_WAIT: Record<TerminalWait, string> = {
  approval: t("app.terminalWaitsApproval"), question: t("app.terminalWaitsAnswer"), finished: t("app.terminalTurnEnded"),
};

function WritableRemoteBanner({ host, session }: { host: string; session(): DesktopSession | undefined }) {
  const cwd = useConversationStore(openThreadCwd);
  const terminal = useConversationStore(terminalOfOpenThread);
  const missing = useMissingFolder(host === CLAUDE_HOST ? cwd : null);
  if (host === CLAUDE_HOST) return (
    <div className="banner claude-banner" data-testid="remote-banner" data-remote-writes="limited">
      <strong>Claude Code</strong>
      <PopButton testId="claude-policy" title={t("app.claudePolicy")} label={<><Icon name="eye" size={12} />{ON_WINDOWS ? t("app.needsSandbox") : t("app.writesFolder")}<Icon name="chevronDown" size={11} /></>}>
        {() => <>
          <p>{t("app.claudePolicyFiles")}</p>
          <p>{t("app.claudePolicyTerminal")}</p>
          {ON_WINDOWS && <p>{t("app.claudePolicyWindows")}</p>}
        </>}
      </PopButton>
      {cwd && <code title={cwd} data-testid="remote-source">{cwd}</code>}
      {/* Claude Code 는 대화를 그 폴더에서만 잇는다. 지운 워크트리의 대화는 터미널도 host 도 거절한다. */}
      {missing ? <span className="badge badge-warn" role="status" data-testid="claude-folder-missing">{t("views.folderMissing")}</span>
        : cwd && !terminal && <ClaudeTerminalButton session={session} />}
    </div>
  );
  if (host === CHATGPT_POC_HOST) return (
    <div className="banner poc-banner" data-testid="remote-banner" data-remote-writes="limited">
      <div data-testid="remote-source">
        <strong><Icon name="message" />{host}</strong>
        <span><Icon name="alert" size={14} />{t("app.pocNoApproval")}</span>
      </div>
      <ExecutionNote />
    </div>
  );
  return (
    <div className="banner warning" data-testid="remote-banner" data-remote-writes="limited">
      <span data-testid="remote-source">
        <T k="app.remoteLimited" values={{ host: <strong>{host}</strong> }} />
      </span>
      <ExecutionNote />
    </div>
  );
}

/** 쓰기를 허용한 원격 호스트의 입력창이다. 스레드마다 새로 만든다. steer 는 보내지 않는다 (plan 37 §5.3). */
function RemoteComposer({ host, session, openThread, newGoal, reuseInput, searchFiles }: {
  searchFiles: ComposerActions["searchFiles"];
  newGoal(draft: string): void; reuseInput(text: string, images: readonly string[]): boolean;
  host: string; session(): DesktopSession | undefined; openThread(host: string, id: string): void;
}) {
  const threadId = useConversationStore((state) => state.openThreadId);
  const endpoint = useConversationStore((state) => state.connection?.endpoint ?? "");
  const draftKey = remoteComposerKey(endpoint, host, threadId ?? "");
  const live = () => {
    const state = remoteHostStore(host).getState();
    if (!useUiStore.getState().remoteWriteHosts.includes(host) || state.openThreadId !== threadId || state.connection?.endpoint !== endpoint) {
      throw new Error(t("app.remoteChanged"));
    }
    const current = session();
    if (!current) throw new Error(t("app.remoteNotConnected", { host }));
    return current;
  };
  const actions: ComposerActions = {
    sendMessage: async (text, images, beforeSend) => live().sendMessage(text, images, beforeSend),
    interrupt: async () => live().interrupt(),
    steer: false,
    startThread: async () => false,
    ...(host === CLAUDE_HOST && {
      nextPrompt: session()?.nextPrompt,
      canPredict: (source: PromptSource) => session()?.canPredict(source.threadId, source.turnId, source) === true,
      queue: session()?.nextTurnQueue,
      queueMessage: (text, attachment, images) => live().queueMessage(text, attachment, images),
      resumeQueuedMessages: () => live().resumeQueuedMessages(),
      reuseInput,
      ...(searchFiles && { searchFiles }),
    }),
    // 다음 턴의 모델과 추론 수준을 고른다. 두 host 모두 승인·sandbox 정책은 바꾸지 못한다.
    ...((host === CLAUDE_HOST || host === CHATGPT_POC_HOST) && { modelSettings: session()?.nextTurnSettings, policySettings: false }),
    ...(host === CHATGPT_POC_HOST && {
      openGoal(goal: Goal) {
        revealGoal(goal, threadId ?? undefined);
        if (goal.threadId !== threadId) openThread(host, goal.threadId);
      },
    }),
  };
  // 승인 카드는 PoC host 의 ChatGPT 도구 승인뿐이다. 다른 host 의 세션은 승인 요청을 거절하므로 카드가 없다.
  const execution = useConversationStore((state) => state.transcript?.execution);
  const terminal = useConversationStore(terminalOfOpenThread);
  const approvals = <>
    {terminal && threadId && <ClaudeTerminalNote terminal={terminal} threadId={threadId} draftKey={draftKey} session={session} />}
    <ApprovalPrompt onAnswer={(requestId, decision) => session()?.answerApproval(requestId, decision)}
      onRespond={(requestId, result) => session()?.answerServerRequest(requestId, result)} />
    {execution && <p className="muted poc-execution" data-testid="composer-execution">{executionText(execution)}</p>}
  </>;
  const editing = useGoalFeed(s => !!threadId && s.editing === threadId);
  const active = session();
  const ready = useConversationStore(s => s.connection?.phase === "connected" && s.transcript?.threadId === threadId);
  const switcher = host === CHATGPT_POC_HOST && threadId && ready && <div className="goal-mode" role="group" aria-label={t("app.inputMode")}>
    <button type="button" aria-pressed={!editing} onClick={() => useGoalFeed.setState({ editing: null })}>{t("common.conversation")}</button>
    <button type="button" aria-pressed={editing} onClick={() => useGoalFeed.setState({ editing: threadId })}>{t("common.goal")}</button>
  </div>;
  return <Composer key={draftKey} remoteDraftKey={draftKey} actions={actions} above={approvals} mode={switcher}
    editor={switcher && editing && active && threadId && <GoalEditor session={active} threadId={threadId}
      backendId={host} draftKey={goalDraftKey(draftKey)} mode={switcher} newGoal={newGoal} />} />;
}

/** 대화 분기 단추의 설명이다 (#2625). 대화 분기는 Git worktree 복제가 아니다. */
const FORK_HINT = t("app.forkHint");
const FORK_RETRY_WARNING = t("app.forkRetryWarning");

function reuseImages(key: string, urls: readonly string[] = []): boolean {
  const attached = reattachImages(key, urls);
  if (!attached) toast(t("app.tooManyImages", { count: MAX_IMAGES }));
  else if (urls.length > MAX_IMAGES) toast(t("app.firstImages", { count: MAX_IMAGES }));
  return attached;
}

function forkOutcomeText(outcome: ForkThreadOutcome, from?: ForkFrom): string {
  if (outcome.kind === "opened" && from) return from.draft
    ? t("app.forkedBeforeQuestion")
    : t("app.forkedAtTurn");
  if (outcome.kind === "opened") return t("app.forkedOpened");
  if (outcome.kind === "created") return t("app.forkedCreated");
  return outcome.reason;
}

/** 열린 로컬 대화를 분기하는 단추이다. 누르면 끝날 때까지 다시 누를 수 없다. */
function ThreadForkButton({ onFork, testId }: { onFork(): Promise<void>; testId: string }) {
  const [forking, setForking] = useState(false);
  const connected = useDesktopStore((state) => state.connection?.phase === "connected");
  const loaded = useDesktopStore((state) => state.transcript !== null && state.transcript.threadId === state.openThreadId);
  const fork = () => {
    setForking(true);
    void onFork().catch((error: unknown) => toast(errorText(error))).finally(() => setForking(false));
  };
  return (
    <button type="button" className="chip-button" onClick={fork} disabled={forking || !connected || !loaded} title={FORK_HINT} aria-label={t("app.forkLabel", { hint: FORK_HINT })} data-testid={testId}>
      <Icon name="branch" size={12} />
      {forking ? t("app.forking") : <span className="bar-label">{t("app.fork")}</span>}
    </button>
  );
}

/** 분기한 대화에서 보인다. 원본으로 돌아가는 단추와 같은 작업 폴더를 쓰는 위험을 알린다. */
function ForkedFromBanner({ onOpenThread }: { onOpenThread(threadId: string): void }) {
  const sourceId = useDesktopStore((state) => state.folders.flatMap((folder) => folder.threads).find((thread) => thread.id === state.openThreadId)?.forkedFromId ?? null);
  const sourceListed = useDesktopStore((state) => sourceId !== null && state.folders.some((folder) => folder.threads.some((thread) => thread.id === sourceId)));
  if (!sourceId) return null;
  return (
    <div className="banner" data-testid="forked-from-banner">
      <span>{t("app.forkedNote")}</span>
      {sourceListed && (
        <button type="button" className="chip-button" onClick={() => onOpenThread(sourceId)} data-testid="forked-from-open">{t("app.openOriginal")}</button>
      )}
    </div>
  );
}

function TopBar({ sidebarShown, goalVisible, tree, documentCount, changedDocumentCount, onNavigate, onFork, delegationEnabled, enabledExtensions, blog }: { sidebarShown: boolean; goalVisible: boolean; tree: WorkingTree; documentCount: number; changedDocumentCount: number; onNavigate(delta: -1 | 1): void; onFork(): Promise<void>; enabledExtensions: string[]; delegationEnabled: boolean; blog: BlogActivity }) {
  // 스레드 목록이 바뀌면 갈 수 있는 곳도 바뀐다.
  useDesktopStore((state) => state.folders);
  const canGoBack = useUiStore((state) => stepNav(state.nav, -1, navEntryExists) !== null);
  const canGoForward = useUiStore((state) => stepNav(state.nav, 1, navEntryExists) !== null);
  const panel = useUiStore((state) => state.panel);
  const terminalOpen = useUiStore((state) => state.terminalOpen);
  const inThread = useUiStore(showsLocalConversation);
  const useStore = useLocalStore();
  const title = useStore(openThreadTitle);
  const opened = useDesktopStore((state) => state.transcript !== null);
  /** Claude 대화는 분기하지 못한다. */
  const canFork = useUiStore((state) => state.view === "thread");
  const elsewhere = useDesktopStore((state) => state.writerElsewhere || state.lockedElsewhere);
  const cwd = useStore(openThreadCwd);
  const parents = useFolderParents();
  // 창이 여럿이면 작업 표시줄과 창 전환 화면에서 이 제목으로 구별한다.
  const windowTitle = [inThread && title, inThread && title && cwd && folderName(cwd), "Akra ADE"].filter(Boolean).join(" - ");
  useEffect(() => { document.title = windowTitle; }, [windowTitle]);
  const counts = workingTreeCounts(tree);
  /** 새 스레드 화면에서는 고른 폴더의 변경이다. */
  const showsFolder = useUiStore((state) => state.view === "home") || inThread;
  const nextDelivery = showsFolder ? deliveryProgress(tree)?.next : undefined;
  const pullRequest = tree.branch.phase === "loaded" && tree.branch.summary.ok ? tree.branch.summary.pullRequest : null;
  const paused = useUiStore(state => state.panel === "review" && state.reviewLayout === "conversation");
  const pinned = useToolPins();
  const dotShown = useDotJobs((state) => state.status !== null);
  const tools = availablePanels({ goal: goalVisible, delegation: delegationEnabled, dotJobs: dotShown, extensions: enabledExtensions });
  // 열린 패널의 이름은 패널 머리의 탭에 있다. 위 막대에는 고정한 도구와 알릴 것이 있는 도구만 둔다.
  const visible = ({ id }: typeof PANELS[number]) => id === "review"
    || pinned.pins.includes(id) || (id === "docs" && !!documentCount)
    || (id === "akra.tech-blog" && !!(blog.running || blog.unread));
  const zoom = useZoomFactor("topbar");
  // `--zoom` 은 macOS 창 단추의 자리를 비우는 CSS 가 쓴다. 단추는 위 막대를 확대해도 같은 자리에 있다.
  const style = zoom === 1 ? undefined : ({ zoom, "--zoom": zoom } as React.CSSProperties);
  return (
    <header className={sidebarShown ? "top-bar" : "top-bar no-sidebar"} style={style} data-zoom-scope="topbar" data-testid="gateway-info">
      <SidebarToggle shown={sidebarShown} />
      <button type="button" className="icon-button" title={t("app.backKey", { key: MOD_KEY })} onClick={() => onNavigate(-1)} disabled={!canGoBack} data-testid="nav-back">
        <Icon name="chevronLeft" />
      </button>
      <button type="button" className="icon-button" title={t("app.forwardKey", { key: MOD_KEY })} onClick={() => onNavigate(1)} disabled={!canGoForward} data-testid="nav-forward">
        <Icon name="chevronRight" />
      </button>
      {inThread && title && cwd && (
        <div className="top-title">
          <span className="muted" title={cwd}>
            {placeName(cwd, parents)}
          </span>
          <Icon name="chevronRight" size={12} />
          <strong title={title}>{title}</strong>
          {counts?.branch && (
            <span className="chip" title={t("app.folderBranch", { branch: counts.branch })}>
              <Icon name="branch" size={12} />
              <span className="top-branch">{branchLabel(counts.branch)}</span>
            </span>
          )}
          {pullRequest && (
            <span className={pullRequestBadgeClass(pullRequest)} title={pullRequest.title} data-testid="top-pr">
              PR #{pullRequest.number}
            </span>
          )}
          {/* 잠긴 대화에서는 잠금 카드에 이 단추를 둔다. */}
          {canFork && opened && !elsewhere && <ThreadForkButton onFork={onFork} testId="thread-fork" />}
        </div>
      )}
      <span className="bar-spacer" />
      <Slot name="top-tools">
      {tools.filter(visible).map((item) => {
        if (item.id === "review" && paused) return <button key={item.id} type="button"
          className="chip-button" data-testid={item.testId} aria-pressed={false}
          onClick={() => togglePanel("review")}><Icon name="diff" size={14} />{t("app.resumeReview")}</button>;
        const selected = panel === item.id;
        if (item.id === "review" && showsFolder && (nextDelivery || counts && counts.added + counts.removed > 0)) {
          return (
            <button key={item.id} type="button" className={selected ? "chip-button selected" : "chip-button"}
              title={[tree.cwd !== tree.own && tree.cwd, nextDelivery ? t("app.next", { step: nextDelivery.label }) : item.label].filter(Boolean).join(" · ")} onClick={() => togglePanel(item.id)} aria-pressed={selected} data-testid={item.testId}>
              <Icon name="diff" size={13} />
              {tree.cwd && tree.cwd !== tree.own && <span className="chip-folder">{folderName(tree.cwd)}</span>}
              {counts && counts.added + counts.removed > 0 && <span className="counts">
                <span className="count-add">+{counts.added}</span> <span className="count-del">−{counts.removed}</span>
              </span>}
              {nextDelivery && <span>{t("app.next", { step: nextDelivery.label })}</span>}
            </button>
          );
        }
        if (item.id === "docs" && documentCount) {
          return (
            <button key={item.id} type="button" className={selected ? "chip-button selected" : "chip-button"} title={item.label} onClick={() => togglePanel(item.id)} aria-pressed={selected} data-testid={item.testId}>
              {t("app.documents", { count: documentCount })}
              {changedDocumentCount ? ` · ${t("app.documentsChanged", { count: changedDocumentCount })}` : ""}
            </button>
          );
        }
        if (item.id === "akra.tech-blog") {
          const title = activityTitle(blog);
          return (
            <button key={item.id} type="button" className={selected ? "icon-button selected blog-activity" : "icon-button blog-activity"} title={title} aria-label={title} onClick={() => {
              // 읽지 않은 결과가 있으면 그 글을 연다 (plan 31 §6.5).
              if (!selected && blog.next) focusBlogArticle(blog.next);
              togglePanel(item.id);
            }} aria-pressed={selected} data-testid={item.testId}>
              <Icon name={item.icon} />
              {blog.running ? <span className="status-mark-running" data-testid="blog-activity-running" />
                : blog.unread ? <span className={blog.stopped ? "blog-dot stopped" : "blog-dot"} data-testid="blog-activity-unread" /> : null}
            </button>
          );
        }
        return (
          <button key={item.id} type="button" className={selected ? "chip-button selected" : "chip-button"} title={item.label} onClick={() => togglePanel(item.id)} aria-pressed={selected} data-testid={item.testId}>
            <Icon name={item.icon} size={14} />{item.label}
          </button>
        );
      })}
      <ToolMenu tools={tools} name={t("common.tools")} testId="tools-more" className="chip-button" label={<><Icon name="grid" size={14} />{t("common.tools")}</>} top={{ visible, pinned }} />
      </Slot>
      <button type="button" className={terminalOpen ? "chip-button selected" : "chip-button"} title={t("app.terminalKey", { key: MOD_KEY })} aria-label={t("common.terminal")} onClick={toggleTerminal} aria-pressed={terminalOpen} data-testid="terminal-toggle">
        <Icon name="terminal" size={14} /><span className="bar-label">{t("common.terminal")}</span>
      </button>
    </header>
  );
}

/** 세션 요청이 실패했을 때만 위 막대 아래에 보인다. */
function SessionBanner() {
  const sessionError = useDesktopStore((state) => state.sessionError);
  return sessionError && <div className="banner"><span className="error">{sessionError}</span></div>;
}

/**
 * 다른 Codex 앱이 열린 스레드의 쓰기 잠금을 가지고 있을 때 보인다. 그 앱에서 턴이 도는 동안은 입력창 자리에, 아니면 입력창 위에
 * 있다. "다시 시도"는 다시 구독을 시도한다.
 */
function WriterElsewhereCard({ onReconnect, onFork }: { onReconnect(): Promise<void>; onFork(): Promise<void> }) {
  const [reconnecting, setReconnecting] = useState(false);
  const [refused, setRefused] = useState(false);
  const codexApp = useCodexApp((state) => state.knows);
  const openThere = () => {
    const threadId = useDesktopStore.getState().openThreadId;
    if (!threadId) return;
    const key = threadDraftKey(threadId);
    const written = () => handoffText(useUiStore.getState().drafts[key] ?? "", useUiStore.getState().fileLists[key] ?? []);
    const copied = written();
    void openInCodexApp(threadId, copied, hasImages(threadId), () => {
      if (written() === copied) clearHandedDraft(key);
      else toast(t("app.draftChanged"));
    });
  };
  const reconnect = () => {
    setReconnecting(true);
    void onReconnect().catch(() => setRefused(true)).finally(() => setReconnecting(false));
  };
  return (
    <div className="composer composer-locked" role="group" aria-label={t("app.openElsewhere")} data-testid="writer-elsewhere-card">
      <Icon name="lock" size={18} />
      <div className="composer-locked-text">
        <strong role="status">{refused ? t("app.stillOpenElsewhere") : t("app.openElsewhere")}</strong>
        <span className="muted">{[codexApp && t("app.codexAppDetail"),
          t("app.openElsewhereDetail")].filter(Boolean).join(" ")}</span>
        <div className="composer-locked-actions">
          {codexApp && <button type="button" className="chip-button selected" onClick={openThere} data-testid="writer-elsewhere-codex-app">{t("app.openInCodexApp")}</button>}
          <ThreadForkButton onFork={onFork} testId="writer-elsewhere-fork" />
          <button type="button" className="chip-button" onClick={reconnect} disabled={reconnecting} data-testid="writer-elsewhere-reconnect">
            {reconnecting ? t("app.connecting") : t("common.retry")}
          </button>
        </div>
      </div>
    </div>
  );
}

const MIN_PANEL_WIDTH = 360;
const MAX_PANEL_WIDTH = 900;

function RightPanel({ goalVisible, panel, maximized, allowReviewSplit, delegationEnabled, enabledExtensions, children }: { goalVisible: boolean; panel: PanelId; maximized: boolean; allowReviewSplit: boolean; enabledExtensions: string[]; delegationEnabled: boolean; children: React.ReactNode }) {
  useReturnFocus(true);
  const wide = useResizableWidth("panel", 520, MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
  // 목표는 대화를 읽으면서 본다. 다른 패널보다 좁게 시작하고 폭도 따로 둔다.
  const goal = useResizableWidth("goal", 400, MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
  const [width, handle] = panel === "goal" ? goal : wide;
  const conversation = useUiStore(showsLocalConversation);
  const review = panel === "review" && conversation;
  const layout = useUiStore(s => s.reviewLayout);
  const paused = review && layout === "conversation";
  const extension = panelForExtension(panel);
  const name = extension?.label ?? (panel === "delegation" ? t("app.panelDelegation") : panel === "graph" ? t("app.panelGraph") : t("app.panelIssues"));
  const maximizeLabel = maximized ? t("app.restorePanel", { panel: name }) : t("app.maximizePanel", { panel: name });
  const zoom = useZoomFactor(panelZoomScope(panel));
  const agentOpened = useAgentUi((state) => state.openedPanel === panel);
  const dotShown = useDotJobs((state) => state.status !== null);
  const tools = availablePanels({ goal: goalVisible, delegation: delegationEnabled, dotJobs: dotShown || panel === "dot-jobs", extensions: enabledExtensions });
  return (
    <aside className="right-panel" inert={paused} style={paused ? { display: "none" } : maximized ? undefined : { width }} data-testid="right-panel" data-panel={panel} data-maximized={maximized}>
      {!maximized && <div className="resize-handle" {...handle} />}
      <header className="panel-tabs">
        <Slot name="panel-tabs">
        <PanelTabs panel={panel} tools={tools} />
        {review && <button type="button" className="button review-back" data-testid="review-back" onClick={() => {
          useUiStore.setState({ reviewLayout: "conversation", panelMaximized: false });
          requestAnimationFrame(() => document.querySelector<HTMLButtonElement>('[data-testid="review-toggle"]')?.focus());
        }}><CoveredConversationMark />{t("app.backToConversation")}</button>}
        {review && allowReviewSplit && <button type="button" className="button review-split"
          onClick={() => chooseReviewBeside(layout !== "split")}>
          {layout === "split" ? t("app.wideView") : t("app.besideView")}
        </button>}
        </Slot>
        {agentOpened && <span className="agent-ui-opened" data-testid="agent-ui-opened">{t("app.openedByAi")}</span>}
        {(extension || panel === "issues" || panel === "delegation" || panel === "graph") && (
          <button type="button" className="icon-button" title={maximizeLabel} aria-label={maximizeLabel} aria-expanded={maximized} onClick={() => useUiStore.setState({ panelMaximized: !maximized })} data-testid={`${panel}-${maximized ? "restore" : "maximize"}`}>
            <Icon name={maximized ? "panel" : "popOut"} />
          </button>
        )}
        <button type="button" className="icon-button" title={t("app.closePanel")} onClick={() => useUiStore.setState({ panel: null, panelMaximized: false })}>
          <Icon name="close" />
        </button>
      </header>
      {/* 탭 머리줄은 그대로 두고 탭의 내용만 확대한다. 탭마다 값이 따로 있다. */}
      <div className="panel-body" style={zoomStyle(zoom)} data-zoom-scope={panelZoomScope(panel)}>
        <AreaBoundary resetKey={panel} area={t("app.areaPanel")}>{children}</AreaBoundary>
      </div>
    </aside>
  );
}



/** 포커스가 영역 밖일 때 단축키가 바꾸는 영역이다: 지금 보이는 본문 보기. */
const currentBodyScope = (): ZoomScope => useUiStore.getState().view;

export function App() {
  const session = useRef<DesktopSession | null>(null);
  useEffect(announceNewFeatures, []);
  const { state: delegationSettings } = useDelegatedChatSettings();
  const delegationEnabled = delegationSettings?.active === true;
  const homeCwd = useUiStore((state) => state.homeCwd);
  const view = useUiStore((state) => state.view);
  const sidebarOpen = useUiStore((state) => state.sidebarOpen);
  const panel = useUiStore((state) => state.panel);
  const answerDocument = useUiStore(shownDocument);
  const remoteHost = useUiStore((state) => state.remoteHost);
  /** 화면에 있는 대화의 저장소이다. */
  const shownStore = view === "remote" && remoteHost ? remoteHostStore(remoteHost) : useDesktopStore;
  /** 파일이 이 PC 에 있는 대화이다. */
  const shownFiles = view !== "remote" || remoteHost === CLAUDE_HOST ? ANSWER_FILES : undefined;
  const [documentsRefresh, setDocumentsRefresh] = useState(0);
  const written = useWrittenDocuments(shownStore, shownFiles, documentsRefresh);
  const fileCount = shownStore(({ transcript }) => transcript && shownFiles && !isRemoteExecution(transcript.execution) ? threadFiles(transcript.turns, transcript.cwd, written).length : 0);
  const overlay = useUiStore((state) => state.overlay);
  const codexHome = useDesktopStore((state) => state.codexHome);
  useEffect(() => findCodexApp(codexHome), [codexHome]);
  useEffect(() => {
    // Replace the hidden panel without dismissing the settings the user is editing.
    if (delegationSettings && !delegationEnabled && panel === "delegation") {
      useUiStore.setState({ panel: "tunnel", panelMaximized: false });
    }
  }, [delegationSettings, delegationEnabled, panel]);
  const openCwd = useDesktopStore(openThreadCwd);
  const shownFolder = useShownFolder();
  const threadLoaded = useDesktopStore((state) => state.transcript !== null && state.transcript.threadId === state.openThreadId);
  const localReview = useUiStore((state) => state.panel === "review" && state.reviewMode === "local");
  const checks = useRef<ChecksWatch<{ entry: NavEntry; reviewFolder: ReviewFolder | null }> | null>(null);
  const tree = useWorkingTree(window.akra, localReview, (cwd, summary) => {
    const { nav, reviewFolder } = useUiStore.getState();
    const entry = nav.entries[nav.index];
    if (entry) checks.current?.show(cwd, summary, { entry, reviewFolder });
  });
  const shownTree = useRef(tree.cwd);
  shownTree.current = tree.cwd;
  useZoom(currentBodyScope);
  useAppSettings();
  const bodyZoom = useZoomFactor(view);
  // 앱 메뉴의 "설정…" (⌘,) 은 main 이 받아서 이 창에 알린다.
  useEffect(() => window.akra.settings.onOpen(() => openSettings()), []);
  useEffect(() => useAccountLimits.subscribe((now, before) => {
    if (limitReopened(now, before)) toast(t("app.limitReset"));
  }), []);
  // 실행 중인 턴이 있는지 main 에 알린다. main 이 "일할 때만 잠자기 방지"에 쓴다 (plan 26 W5).
  // 접속이 끊기면 턴의 상태를 알 수 없다. 그때는 일하는 중으로 치지 않는다: 잠자기 방지가 켜진 채로 남지 않는다.
  const activeThreads = useDesktopStore((state) => state.connection?.phase === "connected" ? state.activeThreadIds : null);
  const claudeThreads = remoteHostStore(CLAUDE_HOST)((state) => state.connection?.phase === "connected" ? state.activeThreadIds : null);
  const claudeConnected = claudeThreads !== null;
  const codexElsewhere = useDesktopStore((state) => state.connection?.phase === "connected" && state.elsewhereThreadIds.length > 0);
  const terminalWorks = remoteHostStore(CLAUDE_HOST)((state) => Object.values(state.terminals ?? {}).includes("running"));
  useEffect(() => window.akra.settings.reportWorking(Boolean(activeThreads?.length || claudeThreads?.length), activeThreads && [...activeThreads, ...claudeThreads ?? []],
    codexElsewhere || terminalWorks), [activeThreads, claudeThreads, codexElsewhere, terminalWorks]);
  useAttentionSignals();
  useEffect(keepPlace, []);
  useEffect(() => keepUnread(useDesktopStore, "codex"), []);
  useEffect(() => keepUnread(remoteHostStore(CLAUDE_HOST), "claude"), []);
  // 프로젝트(열린 스레드의 폴더)가 바뀌면 이 창이 연 로컬 복원본을 다시 잠근다 (#2427).
  useEffect(() => () => window.akra.vaultRestore.projectChanged(), [openCwd]);

  useTheme();

  useEffect(() => {
    const created = new DesktopSession(window.akra, { ...desktopSessionStore(), notice: toast }, CLIENT_VERSION);
    created.activeAkraRoom = () => {
      const dock = useUiStore.getState().dotDock;
      return dock?.workRoom ? { dotId: dock.dotId, roomId: dock.workRoom } : null;
    };
    created.onAkraRoom = (dotId, roomId) => showDot("local", dotId, roomId);
    created.onAkraTalk = async ({ provider, threadId, turnId }) => {
      const claude = provider === "claude";
      const owner = claude ? remoteSessions.current.get(CLAUDE_HOST) : created;
      if (!owner) throw new Error("Claude host is not connected");
      const revision = useUiStore.getState().navigationRevision;
      if (!await owner.hasThread(threadId)) return false;
      // 묻는 동안 사람이 다른 화면으로 갔으면 그 화면을 빼앗지 않는다.
      if (useUiStore.getState().navigationRevision !== revision) return true;
      if (turnId) openNextAtTurn(threadId, turnId);
      if (claude) openRemoteThread(CLAUDE_HOST, threadId);
      else openThread(threadId);
      return true;
    };
    created.agentUi = { enabled: () => useSettings.getState().agentUi };
    created.history = () => experimentalConnection(window.akra.remote, CLIENT_VERSION);
    const unsubscribe = created.onVersionProviderReady(() => setDocumentsRefresh((value) => value + 1));
    created.onQueueStopped = tellQueueStopped("local");
    created.start();
    session.current = created;
    const unqueue = created.nextTurnQueue.subscribe(reportReservations), uncount = useRunningCommands.subscribe(reportReservations);
    // 턴이 끝나면 그 턴의 명령도 센다. 목록을 다시 읽지 못해도 센다.
    const unturn = useDesktopStore.subscribe((now, before) => { if (now.transcript?.turns.at(-1)?.status !== before.transcript?.turns.at(-1)?.status) reportReservations(); });
    return () => {
      unqueue();
      uncount();
      unturn();
      window.akra.settings.reportReservations(0, 0);
      unsubscribe();
      created.stop();
    };
  }, []);

  // Codex 앱에서 만든 대화를 찾는다. 창으로 돌아올 때와, 창이 보이는 동안 현황판과 같은 간격으로 읽는다. 그 앱에서 도는 턴을 알면
  // 창이 보이지 않아도 읽는다: 끝난 것을 모르면 컴퓨터가 계속 잠들지 않는다.
  useEffect(() => {
    const read = () => void session.current?.addRecentThreads();
    const timer = window.setInterval(() => { if (!document.hidden || useDesktopStore.getState().elsewhereThreadIds.length > 0) read(); }, FLEET_READ_MS);
    window.addEventListener("focus", read);
    return () => { window.clearInterval(timer); window.removeEventListener("focus", read); };
  }, []);

  useEffect(() => watchUnsaved(window.akra.settings.reportUnsaved), []);
  useEffect(watchPastes, []);

  useEffect(() => {
    void showRemoteAgentsWhenDotsAreOn().catch(() => undefined);
  }, []);

  // 원격 호스트(plan 25)마다 읽기 전용 세션을 하나 둔다. 사용자가 켰고 Gateway 가 그 호스트를 알릴 때만 접속한다.
  // 사용자가 쓰기를 허용한 호스트는 Dots 와 따로 보이고, 제한된 쓰기만 한다 (plan 37 A2).
  const remoteSessions = useRef(new Map<string, DesktopSession>());
  // Codex 와 Claude 의 입력창은 예약을 창의 메모리에 둔다. main 은 창을 닫기 전에 건수로 묻는다. 글은 보내지 않는다.
  // 첨부가 있는 예약은 그 대화를 보는 동안에만 저절로 이어진다. 세션은 자기 호스트의 대화만 안다. 그래서 다른 호스트의 대화가 화면에
  // 오면 떠난 세션의 것을 여기서 보류한다. 스레드가 아닌 화면은 대화를 떠난 것이 아니다.
  useEffect(() => useUiStore.subscribe((now, before) => {
    const shown = conversationHost(now);
    if (!shown || shown === conversationHost(before)) return;
    for (const [host, left] of [["local", session.current] as const, ...remoteSessions.current]) {
      if (host !== shown) left?.nextTurnQueue.pauseAttached(t("session.queueAttachmentsMoved"));
    }
  }), []);
  const reportReservations = () => {
    const { openThreadId, transcript } = useDesktopStore.getState(), turn = transcript?.turns.at(-1);
    window.akra.settings.reportReservations(
      [session.current, ...remoteSessions.current.values()].reduce((sum, each) => sum + (each?.nextTurnQueue.reservationCount() ?? 0), 0),
      Object.keys(useRunningCommands.getState().byThread).reduce((sum, id) => sum + outlivingCommands(id, id === openThreadId ? turn : undefined).length, 0));
  };
  const remoteAgents = useUiStore((state) => state.remoteAgents);
  const remoteHosts = useDesktopStore(remoteHostKey);
  const accountHost = accountServiceHost(remoteAgents, remoteHosts);
  const writeHostKey = useUiStore((state) => state.remoteWriteHosts.join(","));
  const sessionHostKey = shownRemoteHosts(remoteAgents, writeHostKey.split(","), remoteHosts).join(",");
  useEffect(() => {
    const returnQueued = (host: string, session: DesktopSession) => {
      const queued = session.nextTurnQueue.takeQueued();
      const endpoint = remoteHostStore(host).getState().connection?.endpoint ?? "";
      for (const { threadId, text, images } of queued) {
        const key = remoteComposerKey(endpoint, host, threadId);
        if (text) setDraft(key, appendText(useUiStore.getState().drafts[key] ?? "", text));
        // 한도를 넘어도 버리지 않는다. 사람이 빼고 보낸다.
        changeImages(key, (current) => [...current, ...images.map((url) => ({ id: crypto.randomUUID(), name: t("app.queuedImage"), url }))]);
      }
      if (queued.length > 0) toast(t("app.queueReturned", { count: queued.length }));
    };
    const close = (host: string, session: DesktopSession) => {
      returnQueued(host, session);
      const state = remoteHostStore(host).getState();
      if (state.openThreadId && session.isTurnSubmissionPending(state.openThreadId)) {
        toast(t("app.remoteSendUnknown", { host }));
      }
      session.updateLimitedWrites(false);
      session.stop();
      reportReservations();
      window.akra.remote.close(host);
    };
    reconcileRemoteSessions(remoteSessions.current, sessionHostKey ? sessionHostKey.split(",") : [], writeHostKey.split(","),
      (host, writable) => {
        const created = new DesktopSession(remoteHostBridge(window.akra.remote, host, "main"), {
          ...desktopSessionStore(remoteHostStore(host)),
          notice: (message) => { if (useUiStore.getState().remoteWriteHosts.includes(host)) toast(message); },
        }, CLIENT_VERSION, undefined, true);
        if (writable) created.allowLimitedWrites();
        if (host === CHATGPT_POC_HOST) created.allowChatgptApprovals();
        if (host === CLAUDE_HOST) created.allowClaudeApprovals();
        created.nextTurnQueue.subscribe(reportReservations);
        created.onQueueStopped = tellQueueStopped(host);
        created.start();
        return created;
      },
      (session, writable, host) => {
        if (!writable) returnQueued(host, session);
        session.updateLimitedWrites(writable);
      }, close);
  }, [sessionHostKey, writeHostKey]);
  useEffect(() => {
    const sessions = remoteSessions.current;
    return () => {
      for (const [host, session] of sessions) {
        session.stop();
        window.akra.remote.close(host);
      }
      sessions.clear();
    };
  }, []);
  // 원격 구역을 끄거나 그 호스트가 목록에서 빠지면 원격 대화 화면을 닫는다.
  const remoteVisible = remoteHost !== null && sessionHostKey.split(",").includes(remoteHost);
  const remoteWritable = remoteVisible && writeHostKey.split(",").includes(remoteHost);
  const goalsEnabled = sessionHostKey.split(",").includes(CHATGPT_POC_HOST) && writeHostKey.split(",").includes(CHATGPT_POC_HOST);
  useObserveGoals(remoteSessions, goalsEnabled, view === "fleet" || (view === "remote" && remoteHost === CHATGPT_POC_HOST));
  // 목표 패널은 ChatGPT 대화를 볼 때에만 있다 (plan 51). 그리기 전에 닫아서 빈 패널이 보이지 않게 한다.
  const dotJobsShown = useDotJobs((state) => state.status !== null);
  const goalVisible = goalsEnabled && view === "remote" && remoteHost === CHATGPT_POC_HOST;
  useLayoutEffect(() => {
    if (panel === "goal" && !goalVisible) useUiStore.setState({ panel: null, panelMaximized: false });
  }, [panel, goalVisible]);
  useEffect(() => {
    if (view !== "remote" || remoteVisible) return;
    const { overlay } = useUiStore.getState();
    showView("home");
    // 설정에서 껐을 때이다. 설정 창은 그대로 둔다.
    useUiStore.setState({ overlay });
  }, [view, remoteVisible]);
  // dot 과의 대화는 보기와 따로 옆 칸에 있다. 원격 구역을 끄거나 그 호스트가 목록에서 빠지면 옆 칸을 닫는다.
  const dotDock = useUiStore((state) => state.dotDock);
  const dotDockVisible = dotDock !== null && (dotDock.workRoom !== undefined || dotDock.host === accountHost);
  useEffect(() => {
    if (dotDock !== null && !dotDockVisible) closeDot();
  }, [dotDock, dotDockVisible]);
  // 창을 줄이면 두 옆 칸이 함께 있을 자리가 없어진다.
  useEffect(() => {
    window.addEventListener("resize", fitSideColumns);
    return () => window.removeEventListener("resize", fitSideColumns);
  }, []);
  // dot 창이 대화를 본 창으로 되돌리면 옆 칸에 연다.
  useEffect(
    () =>
      window.akra.dots.onSeen((host, dotId) => {
        const store = remoteHostStore(host).getState();
        const room = store.dots.find((dot) => dot.id === dotId)?.messagingRoomId;
        if (room) store.markDotRoomRead(room);
      }),
    [],
  );
  // 그 창에서 쓰던 글이 가장 새 글이다: 옆 칸의 초안으로 둔다.
  useEffect(
    () =>
      window.akra.dots.onDock((host, dotId, draft) => {
        setDraft(dotDraftKey(dotId), draft);
        showDot(host, dotId);
      }),
    [],
  );
  // dot 이 답을 끝냈는데 사용자가 그 대화를 보고 있지 않으면 운영체제 알림을 보인다. 누르면 그 대화가 옆 칸에 열린다.
  // 그 dot 의 창이 열려 있으면 그 창이 알린다: 본 창은 알리지 않는다. 안 읽음 표시는 남긴다. 사용자가 그 창에서
  // 답을 보면 창이 알려 주고(`onSeen`), 그때 지운다.
  useEffect(() => {
    if (!accountHost) return;
    const host = accountHost;
    const store = remoteHostStore(host);
    let seen = store.getState().dotReplies;
    return store.subscribe((state) => {
      if (state.dotReplies === seen) return;
      const previous = seen;
      seen = state.dotReplies;
      for (const dot of state.dots) {
        const room = dot.messagingRoomId;
        if (room === null || (state.dotReplies[room] ?? 0) === (previous[room] ?? 0)) continue;
        if (!document.hidden && isDotDockVisible(useUiStore.getState(), host, dot.id)) continue;
        window.akra.dots.hasWindow(host, dot.id).then(
          (inWindow) => inWindow || notifyDotReply(dot.displayName, () => showDot(host, dot.id)),
          () => undefined,
        );
      }
    });
  }, [accountHost]);
  const dotDockHost = dotDock?.host ?? null;
  const workRoom = dotDock?.workRoom;
  const dotGatewayRequest = useMemo<GatewayRequest>(
    () => (method, params) => {
      const current = workRoom ? session.current : dotDockHost ? remoteSessions.current.get(dotDockHost) : undefined;
      return current ? current.requestGatewayService(method, params) : Promise.reject(new Error(t("app.remoteDisconnected")));
    },
    [dotDockHost, workRoom],
  );
  const watchDotRoom = useCallback((roomId: string) => { if (dotDockHost) void (workRoom ? session.current : remoteSessions.current.get(dotDockHost))?.watchOpenedDotRoom(roomId); }, [dotDockHost, workRoom]);
  // ChatGPT 대화 옆 칸이다 (plan 25). dot 옆 칸과 같은 자리를 쓴다. 원격 구역을 끄거나 그 호스트가 빠지면 닫는다.
  const chatDock = useUiStore((state) => state.chatDock);
  const chatDockVisible = chatDock !== null && chatDock.host === accountHost;
  useEffect(() => {
    if (chatDock !== null && !chatDockVisible) closeChat();
  }, [chatDock, chatDockVisible]);
  const chatDockHost = chatDock?.host ?? null;
  const readChat = useCallback(
    async (id: string) => { if (chatDockHost) await remoteSessions.current.get(chatDockHost)?.readChat(id); },
    [chatDockHost],
  );
  const readSessionId = useCallback(async (host: string, threadId: string) => {
    const thread = await remoteSessions.current.get(host)?.readThread(threadId);
    if (!thread) throw new Error(GATEWAY_OFFLINE);
    if (!thread.preview) throw new Error(t("app.claudeNoMessage"));
    return thread.sessionId;
  }, []);
  const reloadRemoteThreads = useCallback(async (host: string) => { await remoteSessions.current.get(host)?.reloadThreads(); }, []);
  const reloadChats = useCallback((host: string) => void remoteSessions.current.get(host)?.reloadChats(), []);
  // 로컬 스레드의 이름 바꾸기와 보관은 열린 세션으로 보낸다 (#2841).
  const threadActions = useMemo<ThreadActions>(() => {
    const live = () => {
      if (!session.current) throw new Error(GATEWAY_OFFLINE);
      return session.current;
    };
    return {
      candidate: (threadId) => session.current?.titleCandidate(threadId),
      canSuggestTitle: (threadId) => session.current?.canSuggestTitle(threadId) ?? false,
      suggestTitle: async (threadId) => live().suggestTitle(threadId),
      rename: async (threadId, name) => live().renameThread(threadId, name),
      archive: async (threadId) => {
        const folder = openThreadFolder();
        await live().archiveThread(threadId);
        // 보관한 대화를 연 채로 두면 목록에 없는 대화에 이어서 쓰게 된다.
        if (useUiStore.getState().view === "thread" && useDesktopStore.getState().openThreadId === threadId) openNewThread(folder);
      },
      unarchive: async (threadId) => live().unarchiveThread(threadId),
      remove: async (threadId) => {
        // 묻는 동안 다른 창에서 되돌렸으면 다시 쓰는 대화이다.
        if (useDesktopStore.getState().folders.some((folder) => folder.threads.some((thread) => thread.id === threadId))) throw new Error(t("sidebar.deleteRestored"));
        await live().deleteThread(threadId);
        forgetDrafts(threadId);
        changeImages(threadId, () => []);
      },
      pin: async (threadId, pinned) => live().pinThread(threadId, pinned),
      markUnread: (threadId) => {
        useDesktopStore.getState().markThreadUnread(threadId);
        void session.current?.markUnread(threadId).catch(() => undefined);
      },
      listArchived: async (cursor) => live().listArchivedThreads(cursor),
    };
  }, []);

  const loadRemoteThread = useCallback((host: string, threadId: string) => {
    const state = remoteHostStore(host).getState();
    if (state.openThreadId === threadId && state.transcript?.threadId === threadId) {
      state.readThread(threadId);
      // 터미널로 알 수 없는 `claude` (`claude -p`, 편집기)가 이어 썼을 수 있다. 여기서 도는 턴의 글은 알림으로 온다.
      if (host === CLAUDE_HOST && !state.activeThreadIds.includes(threadId)) void remoteSessions.current.get(host)?.readNewTurns().catch(() => undefined);
      return;
    }
    void remoteSessions.current.get(host)?.openThread(threadId);
  }, []);
  // 쓰기를 허용한 원격 호스트에 새 대화를 만든다 (plan 37 A2). 로컬 폴더는 Claude host 에만 보낸다.
  const [chatStart, setChatStart] = useState<ChatStart | null>(null);
  const [setup, setSetup] = useState<ChatStart["mode"] | null>(null);
  const chatConnected = remoteHostStore(CHATGPT_POC_HOST)(s => s.connection?.phase === "connected");
  useEffect(() => { if (overlay !== "settings") setSetup(null); }, [overlay]);
  const startChat = (mode: ChatStart["mode"]) => {
    if (goalsEnabled && chatConnected) {
      useUiStore.setState({ overlay: null });
      setChatStart({ mode });
    } else {
      setSetup(mode);
      openSettings();
    }
  };
  const newGoal = (draft: string, again?: { device: string }) => setChatStart({ mode: "goal", draft, ...(again && { again }) });
  const chatSession = goalsEnabled ? remoteSessions.current.get(CHATGPT_POC_HOST) : undefined;
  useEffect(() => { setChatStart(null); }, [chatSession]);
  async function createChat(device: string | null, draft: string) {
    const host = CHATGPT_POC_HOST;
    const current = remoteHostStore(host).getState();
    if (!chatSession || !chatStart || current.connection?.phase !== "connected"
        || remoteSessions.current.get(host) !== chatSession || !useUiStore.getState().remoteWriteHosts.includes(host)) {
      throw new Error(t("app.chatgptCheck"));
    }
    const endpoint = current.connection.endpoint;
    const threadId = await chatSession.startThread(null, undefined, device);
    const state = remoteHostStore(host).getState();
    if (remoteSessions.current.get(host) !== chatSession || state.connection?.endpoint !== endpoint
        || state.openThreadId !== threadId || !useUiStore.getState().remoteWriteHosts.includes(host)) {
      throw new Error(t("app.connectionChanged"));
    }
    const key = goalDraftKey(remoteComposerKey(endpoint, host, threadId));
    if (draft && !useUiStore.getState().drafts[key]) setDraft(key, draft);
    useGoalFeed.setState({ editing: chatStart.mode === "goal" ? threadId : null });
    setChatStart(null);
    visit({ view: "remote", host, threadId });
  }
  const startRemoteThread = useCallback(async (host: string, toolHost?: string | null, folder?: string) => {
    const current = remoteSessions.current.get(host);
    if (!current || !useUiStore.getState().remoteWriteHosts.includes(host)) return;
    try {
      const cwd = host === CLAUDE_HOST ? folder ?? await claudeFolder() : null;
      if (host === CLAUDE_HOST && !cwd) return;
      const { navigationRevision: revision, homeWorkspaceMode: mode } = useUiStore.getState();
      const stayed = () => {
        const { navigationRevision, homeCwd, homeWorkspaceMode } = useUiStore.getState();
        // 기다리는 동안 새 스레드 화면에서 다른 폴더나 격리 공간을 골랐으면 쓰던 글은 그곳의 것이다.
        return navigationRevision === revision && (!folder || (homeCwd === folder && homeWorkspaceMode === mode));
      };
      const threadId = await current.startThread(cwd, undefined, toolHost, stayed);
      if (folder) await imagesRead(HOME_DRAFT);
      if (!stayed()) return;
      visit({ view: "remote", host, threadId });
      // 새 스레드 화면에서 쓰던 글은 그 화면에서 시작한 대화로 간다.
      if (folder) moveDraft(HOME_DRAFT, remoteComposerKey(remoteHostStore(host).getState().connection?.endpoint ?? "", host, threadId));
    } catch (error) {
      toast(t("app.newFailed", { reason: errorText(error) }));
    }
  }, []);
  // tool host 는 ChatGPT PoC host 만 고른다 (plan 38). 다른 host 는 `toolHost/list` 를 모른다.
  const loadToolHosts = useCallback((host: string) =>
    host === CHATGPT_POC_HOST ? remoteSessions.current.get(host)?.listToolHosts() : undefined, []);
  const openRemoteThread = useCallback(
    (host: string, threadId: string) => {
      visit({ view: "remote", host, threadId });
      loadRemoteThread(host, threadId);
    },
    [loadRemoteThread],
  );

  // 열린 패널은 같은 저장소 커널을 공유하고, 패널 밖에서는 결정 이벤트만 구독한다.
  const delegationWorkspace = openCwd ?? homeCwd;
  // 커널의 PR 검토와 병합 뒤 정리는 Codex 대화에만 묶인다.
  const reviewPr = view === "thread" && !localReview && tree.cwd === tree.own && tree.branch.phase === "loaded" && tree.branch.summary.ok ? tree.branch.summary.pullRequest : null;
  const [issueAttentionTarget, setIssueAttentionTarget] = useState<IssueDecisionAttention | null>(null);
  const selectedExtension = panelForExtension(panel);
  const selectedRegistered = registeredPanel(panel);
  useEffect(() => { if (panel !== "akra.storage-analysis") clearStorageEvidence(); }, [panel]);
  const extensionWorkspace = view === "thread" ? openCwd : view === "home" ? homeCwd : null;
  const [fleetWorkspace, setFleetWorkspace] = useState<string | null>(null);
  const fleetWorkspaceRevision = useRef(0);
  const [attentionPr, setAttentionPr] = useState<{workspace: string; number: string} | null>(null);
  useEffect(() => { if (panel !== "kernel") setAttentionPr(null); }, [panel]);
  const defaultWorkspace = view === "fleet" ? fleetWorkspace ?? openCwd ?? homeCwd : shownFolder;
  const [taskEditor, setTaskEditor] = useState<{ workspace: string; source?: TaskDraftSource; initialTaskId?: string } | null>(null);
  // 작업 편집 창이 열려 있으면 그 저장소에 붙어 있는다. 알림이 다른 저장소를 열어도 쓰던 글과 저장할 곳이 남는다.
  const kernelWorkspace = taskEditor ? taskEditor.workspace : selectedExtension?.scope === "repository" || overlay === "settings" ? extensionWorkspace
    : panel === "issues" && issueAttentionTarget ? issueAttentionTarget.workspace
    : (panel === "delegation" || panel === "tunnel") && delegationEnabled ? delegationWorkspace
    : panel === "review" && reviewPr ? tree.cwd : defaultWorkspace;
  const akraBuild = useAkraBuild(defaultWorkspace) && kernelWorkspace === defaultWorkspace;
  const kernelInterest: KernelInterest = ((panel === "delegation" || panel === "tunnel") && delegationEnabled) || panel === "review" ? "delegation"
    : panel === "issues" ? "issues" : panel === "kernel" ? "overview" : "issue_attention";
  const kernelPhase = useDesktopStore((state) => state.kernel.phase);
  const attachedWorkspace = useDesktopStore((state) => state.kernel.workspace);
  const openTaskEditor = useCallback((source?: TaskDraftSource, initialTaskId?: string) => {
    const current = useDesktopStore.getState();
    if (!session.current || !attachedWorkspace || kernelPhase !== "attached"
      || current.connection?.phase !== "connected" || current.kernel.phase !== "attached"
      || current.kernel.workspace !== attachedWorkspace
      || (source && (current.openThreadId !== source.threadId || openThreadCwd(current) !== attachedWorkspace))) return;
    session.current.taskAuthoring.beginDraft(attachedWorkspace);
    setTaskEditor({ workspace: attachedWorkspace, source, initialTaskId });
  }, [attachedWorkspace, kernelPhase]);
  const kernelMessage = useDesktopStore((state) => state.kernel.message);
  const reviewLayout = useUiStore(s => s.reviewLayout);
  const inLocalConversation = useUiStore(showsLocalConversation);
  const terminalVisible = useUiStore(s => s.terminalOpen);
  const editingFeedback = useFeedbackOpen();
  const canExpandReview = !terminalVisible && !editingFeedback;
  const [compact, setCompact] = useState(() => window.innerWidth <= COMPACT_MAX_WIDTH);
  useEffect(() => {
    const query = window.matchMedia(`(max-width: ${COMPACT_MAX_WIDTH}px)`);
    const sync = () => setCompact(query.matches);
    sync();
    query.addEventListener("change", sync);
    return () => query.removeEventListener("change", sync);
  }, []);
  const sidebarShown = useUiStore((state) => isSidebarShown(state, compact));
  const crowded = useUiStore((state) => isCrowded(state, compact));
  useEffect(() => { if (!crowded) useUiStore.setState({ sidebarKept: false }); }, [crowded]);
  const panelMaximized = useUiStore((state) => state.panelMaximized)
    || (compact && panel === "review" && reviewLayout === "auto" && inLocalConversation && canExpandReview);
  useEffect(() => {
    let current = true;
    const active = session.current;
    void (async () => {
      const interests: KernelInterest[] = [kernelInterest, "issue_attention"];
      if (akraBuild && kernelInterest !== "overview") interests.push("overview");
      await active?.showKernel(kernelWorkspace, interests);
      if (current && kernelInterest === "issues" && issueAttentionTarget) await active?.selectIssueFromAttention(issueAttentionTarget);
    })();
    return () => { current = false; };
  }, [kernelWorkspace, kernelInterest, issueAttentionTarget, akraBuild]);
  useEffect(() => { setIssueAttentionTarget(null); }, [openCwd, shownFolder]);
  useEffect(() => { if (panel !== "issues") setIssueAttentionTarget(null); }, [panel]);

  const loadThread = useCallback((threadId: string) => {
    // 이미 열려서 기록이 있는 스레드는 다시 읽지 않는다. 다시 읽으면 실시간으로만 오는 값(턴 diff, 계획, 사용량)을 잃는다.
    const state = useDesktopStore.getState();
    if (state.openThreadId === threadId && state.transcript?.threadId === threadId) {
      session.current?.catchUp();
      state.readThread(threadId);
      return;
    }
    void session.current?.openThread(threadId);
  }, []);
  const openThread = useCallback(
    (threadId: string) => {
      visit({ view: "thread", threadId });
      loadThread(threadId);
    },
    [loadThread],
  );
  /** 이어서 할 대화와 현황판은 Codex 와 Claude Code 의 것을 함께 보인다. */
  const resumeThread = useCallback((threadId: string) => {
    if (isClaudeThread(threadId)) openRemoteThread(CLAUDE_HOST, threadId);
    else openThread(threadId);
  }, [openRemoteThread, openThread]);

  useClaudeTalksSwitch();
  useSearchModelFile();
  const claudeWritable = useUiStore((state) => state.remoteWriteHosts.includes(CLAUDE_HOST)) && claudeConnected;
  const claudeSearch = useMemo<ClaudeSearch | null>(() => claudeConnected ? {
    search: async (term) => await remoteSessions.current.get(CLAUDE_HOST)?.searchThreads(term) ?? [], open: (threadId) => openRemoteThread(CLAUDE_HOST, threadId),
    start: claudeWritable ? () => void startRemoteThread(CLAUDE_HOST) : undefined,
  } : null, [claudeConnected, claudeWritable, openRemoteThread, startRemoteThread]);

  const answerFleetApproval: FleetApprovalDecision = (approval, decision) => {
    // 요청을 보인 세션만 받는다. 다른 세션은 그 요청을 모른다.
    if (useUiStore.getState().view === "fleet" && [session.current, remoteSessions.current.get(CLAUDE_HOST)].some((each) => each?.answerDashboardApproval(approval, decision))) return;
    toast(t("app.approvalChanged"));
  };

  const readFleetFailure: ReadAttentionFailure = async item => {
    const turnId = attentionFailureTurn(item);
    const active = session.current;
    const { connection, kernel } = useDesktopStore.getState();
    const navigation = useUiStore.getState().navigationRevision;
    const workspaceRevision = fleetWorkspaceRevision.current;
    const threadId = item.subject.id;
    if (!turnId || !active || connection?.phase !== "connected" || !kernel.kernel || !defaultWorkspace) return null;
    const isCurrent = () => {
      const ui = useUiStore.getState();
      const state = useDesktopStore.getState();
      return ui.view === "fleet" && ui.navigationRevision === navigation && fleetWorkspaceRevision.current === workspaceRevision
        && session.current === active && state.connection === connection && state.kernel.phase === "attached"
        && state.kernel.workspace === defaultWorkspace && state.kernel.kernel === kernel.kernel
        && state.kernel.attentionItems?.some(entry => entry.id === item.id && entry.revision === item.revision
          && entry.subject.kind === "thread" && entry.subject.id === threadId && attentionFailureTurn(entry) === turnId);
    };
    if (!isCurrent()) return null;
    const details = await active.readAttentionFailure(threadId, turnId);
    if (!details || !isCurrent()) return null;
    let added = false;
    return { ...details, handOff() {
      if (!isCurrent()) return false;
      if (added) return true;
      const key = targetKey({ hostId: connection.endpoint, worktree: details.cwd, threadId });
      const text = [t("app.failedTurn", { id: turnId }), details.error, details.answer].filter(Boolean).join("\n\n");
      migrateThreadDraft(threadId, key);
      setDraft(key, appendDraftQuote(useUiStore.getState().drafts[key] ?? "", text));
      added = true;
      toast(t("app.failureAdded"));
      return true;
    } };
  };

  useEffect(() => {
    let last: string | null | undefined;
    let applying = false;
    const publish = () => {
      if (applying) return;
      const scope = desktopAgentScope();
      if (scope !== last) {
        last = scope;
        window.akra.reportDesktopAgentScope(scope);
      }
    };
    const answer = createDesktopAgentHandler(openThread);
    const unsubscribeDesktop = useDesktopStore.subscribe(publish);
    const unsubscribeUi = useUiStore.subscribe(publish);
    const unsubscribeAction = window.akra.onDesktopAgentAction((action) => {
      applying = action.method === "action/apply";
      try {
        window.akra.answerDesktopAgentAction(action.id, answer(action));
      } finally {
        // Opening a confirmed thread changes scope. Report the result before revoking the connection.
        applying = false;
        publish();
      }
    });
    publish();
    return () => {
      unsubscribeDesktop();
      unsubscribeUi();
      unsubscribeAction();
      window.akra.reportDesktopAgentScope(null);
    };
  }, [openThread]);

  // 열린 로컬 대화를 분기한다 (#2625). 응답이 왔을 때 사용자가 그 사이 화면을 옮겼으면 새 대화를 열지 않는다.
  const forkOpenThread = useCallback(async (from?: ForkFrom) => {
    const current = session.current;
    const { openThreadId: sourceThreadId, lockedElsewhere, writerElsewhere } = useDesktopStore.getState();
    if (!current || !sourceThreadId) return;
    // 잠긴 대화에는 보낼 수 없다. 거기에 써 둔 글을 이어 쓸 갈래로 옮긴다.
    const stuckDraft = !from && (lockedElsewhere || writerElsewhere) ? threadDraftKey(sourceThreadId) : null;
    const approvedSnapshot = current.forkOutcomeSnapshot(sourceThreadId);
    if (approvedSnapshot === null) {
      toast(t("app.forkRecordUnreadable"));
      return;
    }
    if (approvedSnapshot !== "[]" && !await askConfirm(FORK_RETRY_WARNING, t("app.forkAgain"))) return;
    const revision = useUiStore.getState().navigationRevision;
    if (stuckDraft) await imagesRead(sourceThreadId);
    // 대화 안의 버튼과 메뉴에는 진행을 보일 자리가 없다.
    const done = progressToast(t("app.forking"));
    const outcome = await current.forkThread(sourceThreadId, (threadId) => {
      const ui = useUiStore.getState();
      if (ui.view !== "thread" || ui.navigationRevision !== revision) return false;
      visit({ view: "thread", threadId });
      // 분기하는 동안 또 붙인 이미지를 아직 읽고 있으면, 글과 이미지를 나누지 않고 원본에 남긴다.
      if (stuckDraft && (ui.drafts[stuckDraft] || ui.fileLists[stuckDraft]?.some((file) => file.included) || hasImages(sourceThreadId)) && !useImageDrafts.getState().reading[sourceThreadId]) moveDraft(stuckDraft, threadId, sourceThreadId);
      return true;
    }, approvedSnapshot, from?.lastTurnId, (threadId) => {
      // 응답보다 먼저 목록에서 연 갈래에 사용자가 쓴 글은 덮지 않는다.
      const key = threadDraftKey(threadId);
      if (!from?.draft || useUiStore.getState().drafts[key] !== undefined || hasImages(threadId)) return;
      setDraft(key, from.draft);
      reuseImages(threadId, from.images);
    }).finally(done);
    toast(forkOutcomeText(outcome, from));
  }, []);
  const forkFrom = useCallback((from?: ForkFrom) => void forkOpenThread(from).catch((error: unknown) => toast(errorText(error))), [forkOpenThread]);

  // 대화에서 고른 글은 인용으로, 터미널의 출력은 코드 블록으로 붙인다.
  const quoteIntoDraft = useCallback((text: string) => addToDraft(appendQuote, text), []);
  const signIn = useCallback(() => {
    void session.current?.startCodexLogin().then(url => { if (url) window.akra.github.openExternal(url); });
  }, []);
  const resetLimit = useCallback((accountId: string | null) => session.current?.resetLimit(accountId) ?? Promise.reject(new Error(GATEWAY_OFFLINE)), []);
  const readLastTurn = useCallback(async (threadId: string) => await session.current?.readLastTurn(threadId) ?? null, []);
  const readImage = useCallback((threadId: string, image: ThreadImageRef) => session.current!.readImage(threadId, image), []);
  const runningCommands = useCallback(async (threadId: string) => await session.current?.runningCommands(threadId) ?? [], []);
  const stopCommand = useCallback(async (threadId: string, processId: string) => session.current?.stopCommand(threadId, processId), []);
  const leftoverActions = useMemo<LeftoverActions>(() => ({
    clearQueued: async (ids) => session.current?.clearLeftoverQueue(ids),
    pauseGoal: async () => { const threadId = useDesktopStore.getState().openThreadId; if (threadId) await session.current?.changeCodexGoal(threadId, "paused"); },
    start: async () => session.current?.hold(true),
  }), []);
  const recheckConfig = useCallback(async () => await session.current?.checkConfig() ?? null, []);
  const reuseInDraft = useCallback((text: string, images?: readonly string[]) => {
    const threadId = useDesktopStore.getState().openThreadId;
    if (!threadId || !reuseImages(threadId, images)) return false;
    addToDraft(appendText, text);
    return true;
  }, []);
  const implementPlan = useCallback(() => {
    const threadId = useDesktopStore.getState().openThreadId;
    if (threadId && reuseInDraft(t("conversation.implementPlanDraft"))) session.current?.nextTurnSettings.setPolicy(threadId, "mode", "default");
  }, [reuseInDraft]);
  const quoteTerminal = useCallback((text: string) => addToDraft(appendTerminalOutput, text), []);
  const reuseForClaude = useCallback((text: string, images?: readonly string[]) => {
    const { openThreadId: threadId, connection } = remoteHostStore(CLAUDE_HOST).getState();
    if (!threadId || !reuseImages(remoteComposerKey(connection?.endpoint ?? "", CLAUDE_HOST, threadId), images)) return false;
    addToDraft(appendText, text);
    return true;
  }, []);

  const claudeInTerminal = useCallback(() => openClaudeTerminal(remoteSessions.current.get(CLAUDE_HOST)).catch((error: unknown) => { toast(errorText(error)); return false; }), []);

  // 이동 기록에서 뒤나 앞으로 간다 (plan 26 N1). 기록의 자리만 옮기고, 그 항목의 스레드를 연다.
  const navigate = useCallback(
    (delta: -1 | 1) => {
      const target = stepNav(useUiStore.getState().nav, delta, navEntryExists);
      const entry = target && showNavEntry(target);
      if (entry?.view === "thread") loadThread(entry.threadId);
      if (entry?.view === "remote") loadRemoteThread(entry.host, entry.threadId);
    },
    [loadThread, loadRemoteThread],
  );
  useShortcuts(navigate, resumeThread);

  // 턴이 끝나거나 승인 요청이 오면 운영체제 알림을 보인다 (plan 26 A1). 누르면 그 스레드를 연다. 창에 포커스가 있을
  // 때도 알릴지는 알림 설정이 정한다 (`notifyOs`). 알림에는 스레드 이름만 넣는다. 대화의 글은 넣지 않는다.
  useEffect(
    () =>
      useDesktopStore.subscribe((state, previous) => {
        for (const event of issueDecisionAttentionEvents(previous, state)) {
          notifyIssueDecision(() => openingPanel("issues", () => { setIssueAttentionTarget({ ...event }); openPanel("issues"); }), `akra:issue-decision:${event.kernel}:${event.decisionId}`,
            event.arbiter ? (event.arbiter.outcome === "applied" ? "arbiter_applied" : "arbiter_waiting") : event.reminderId !== undefined,
            () => isCurrentIssueDecisionAttention(useDesktopStore.getState(), event));
        }
      }),
    [],
  );
  // Gateway 의 연결이 끊기면 아래의 구독을 다시 만든다. 그동안 끝난 턴도 알아야 하므로 마지막으로 안 상태를 밖에 둔다.
  const [endsElsewhere] = useState(() => new Map([useDesktopStore, remoteHostStore(CLAUDE_HOST)].map((store) => [store, watchEndsElsewhere(store.getState())])));
  useEffect(() => {
    const notify = (store: DesktopStore, open: (threadId: string) => void, { threadId, kind }: AttentionEvent, text: string) => {
      const title = store.getState().folders.flatMap((folder) => folder.threads).find((thread) => thread.id === threadId)?.title ?? "Akra";
      notifyOs(title, text, () => {
        open(threadId);
        // 창이 뒤에 있는 동안 끝난 턴은 읽지 않음이 아니다. 알림을 누른 사람은 그 답을 보러 왔다.
        if (kind === "finished") store.setState({ showAnswer: true });
      }, `akra:${kind}:${threadId}`);
    };
    // 턴이 끝나기 전에 떠난 대화의 PR 은 화면이 읽지 않는다. 그 폴더를 한 번 읽어서 CI 를 기다린다.
    const watchChecks = (store: DesktopStore, entry: NavEntry & { threadId: string }) => {
      const { folders, openThreadId, threadVisible } = store.getState();
      const cwd = folders.find((folder) => folder.threads.some((thread) => thread.id === entry.threadId))?.cwd;
      // 보고 있는 대화의 턴이 끝나면 변경 패널이 읽는다. 저장소마다 열린 대화가 있으므로, 화면에 있는지도 본다.
      if (!cwd || (threadVisible && cwd === shownTree.current && openThreadId === entry.threadId)) return;
      void checks.current?.look(cwd, { entry, reviewFolder: null });
    };
    const notifyThreads = (store: DesktopStore, open: (threadId: string) => void, entryOf: (threadId: string) => NavEntry & { threadId: string }) => store.subscribe((state, previous) => {
      for (const event of attentionEvents(previous, state)) {
        notify(store, open, event, ATTENTION_TEXT[event.kind]);
        if (event.kind === "finished" || event.kind === "failed") watchChecks(store, entryOf(event.threadId));
      }
      // 사람은 push 를 대개 그 앱에서 시킨다. 그 앱은 CI 가 끝난 것을 말하지 않는다.
      for (const threadId of endsElsewhere.get(store)?.(state) ?? []) watchChecks(store, entryOf(threadId));
    });
    const claude = remoteHostStore(CLAUDE_HOST);
    const openClaude = (threadId: string) => openRemoteThread(CLAUDE_HOST, threadId);
    const stops = [notifyThreads(useDesktopStore, openThread, (threadId) => ({ view: "thread", threadId })),
      notifyThreads(claude, openClaude, (threadId) => ({ view: "remote", host: CLAUDE_HOST, threadId })),
      claude.subscribe(({ terminals }, before) => { if (terminals !== before.terminals) forgetEnded(terminals); })];
    if (claudeConnected) stops.push(watchClaudeTerminals(claude, () => remoteSessions.current.get(CLAUDE_HOST),
      (threadId, kind) => notify(claude, openClaude, { threadId, kind }, TERMINAL_WAIT[kind])));
    return () => stops.forEach((stop) => stop());
  }, [openThread, openRemoteThread, claudeConnected, endsElsewhere]);

  // 기다리던 CI 가 끝나면 알린다. 누르면 그 폴더의 변경 패널을 연다. 턴이 도는 폴더는 에이전트가 이어서 하고, 턴의 끝을 따로 알린다.
  useEffect(() => {
    const watch = new ChecksWatch<{ entry: NavEntry; reviewFolder: ReviewFolder | null }>(
      (cwd, fresh) => window.akra.gitBranchSummary(cwd, fresh),
      ({ cwd, root, pr: { number, openComments }, passed, place: { entry, reviewFolder } }) => void turnInWorktree(cwd, [{ path: root }]).then((running) => {
        if (running) return;
        const checks = passed ? t("app.ciPassed", { number }) : t("app.ciFailed", { number });
        const text = openComments ? `${checks} ${t("app.openComments", { count: openComments })}` : checks;
        const open = () => {
          if (entry.view === "thread") openThread(entry.threadId);
          else if (entry.view === "remote") openRemoteThread(entry.host, entry.threadId);
          else showHome(cwd);
          openReview(reviewFolder);
        };
        // 그 폴더의 변경 패널을 보고 있으면 화면이 바뀐다.
        if (useUiStore.getState().panel !== "review" || shownTree.current !== cwd) toast(text, open, t("common.show"));
        notifyOs("Akra", text, open, `akra:checks:${cwd}:${number}`);
      }));
    checks.current = watch;
    return () => watch.stop();
  }, [openThread, openRemoteThread]);

  // 대화가 화면에 있는지 저장소에 알린다. 다른 보기에 있는 동안 끝난 턴은 읽지 않음이 된다. 대화로 돌아오면 지운다.
  useEffect(() => {
    for (const [store, shown] of [[useDesktopStore, view === "thread"], [remoteHostStore(CLAUDE_HOST), view === "remote" && remoteHost === CLAUDE_HOST]] as const) {
      const threadVisible = shown && !panelMaximized;
      store.setState({ threadVisible });
      const { openThreadId, readThread } = store.getState();
      if (threadVisible && openThreadId) readThread(openThreadId);
    }
  }, [view, remoteHost, panelMaximized]);

  /** 업무 패널이 만든 글을 새 스레드 화면의 입력창에 채운다. 폴더는 열린 스레드의 것을 먼저 고른다. 보내기는 사용자가 한다. */
  const openIssueConversation = async () => {
    const target = await session.current?.readIssueConversation();
    if (!target) return;
    if (target.kind === "unavailable") { toast(target.reason); return; }
    if (target.kind === "thread") {
      useUiStore.setState({ panel: null, panelMaximized: false });
      openThread(target.thread_id);
      return;
    }
    const workspace = useDesktopStore.getState().kernel.issues.selectedIssue?.project_scope.workspace_dir;
    if (workspace) useUiStore.setState({ homeCwd: workspace });
    useUiStore.setState({ panel: null, panelMaximized: false });
    handOffToNewThread(`${target.shared_copy.title}\n\n${target.shared_copy.body}`);
  };

  const handOff = async (text: string) => {
    const cwd = openThreadFolder();
    if (cwd) useUiStore.setState({ homeCwd: cwd });
    handOffToNewThread(text);
  };
  const handOffLinear = async (text: string) => {
    const cwd = showsLocalConversation(useUiStore.getState()) ? openThreadFolder() : null;
    const folder = cwd ?? await window.akra.chooseFolder();
    if (!folder) return;
    useUiStore.setState({ homeCwd: folder });
    handOffToNewThread(text);
  };

  // 스킬 패널이 쓰는 두 함수이다 (#2383). 패널이 다시 읽지 않도록 한 번만 만든다.
  const listCodexSkills = useCallback(
    (cwd: string | null, forceReload: boolean) => session.current?.listSkills(cwd, forceReload) ?? Promise.reject(new Error(t("app.sessionNotStarted"))),
    [],
  );
  const onSkillsChanged = useCallback((listener: () => void) => session.current?.onSkillsChanged(listener) ?? (() => undefined), []);

  // 패널이 접속마다 새 객체를 받지 않도록 한 번만 만든다. 요청은 그때의 세션으로 보낸다.
  const gatewayRequest = useMemo<GatewayRequest>(
    () =>
      function request<T>(method: string, params: unknown): Promise<T> {
        const current = session.current;
        return current ? current.requestGatewayService<T>(method, params) : Promise.reject(new Error(t("app.sessionNotStarted")));
      },
    [],
  );

  useEffect(() => observeFleet(gatewayRequest), [gatewayRequest]);
  const connected = useDesktopStore((state) => state.connection?.phase === "connected");
  const kernelId = useDesktopStore(s => s.kernel.kernel);
  const subscribeExtension: ChangeSubscription = useCallback((listener) =>
    session.current?.onExtensionChanged(extensionEvent, listener) ?? (() => {}), []);
  const extensions = useRepositoryExtensions(gatewayRequest, subscribeExtension,
    connected && view !== "remote" && kernelPhase === "attached" && attachedWorkspace === kernelWorkspace ? kernelId : null);
  const endpoint = useDesktopStore(state => state.connection?.endpoint ?? "");
  const localExtensions = useLocalUserExtensions(gatewayRequest, subscribeExtension, connected, endpoint);
  const selectedExtensions = selectedExtension?.scope === "local_user" ? localExtensions : extensions;
  const enabledExtensions = view === "remote" ? [] : [...extensions.enabledIds, ...localExtensions.enabledIds];
  const closeDisabledExtension = !!selectedExtension && (view === "remote" || selectedExtensions.ready && !selectedExtensions.enabledIds.includes(selectedExtension.id));
  const registeredCall = useCallback<ExtensionCall>((action, input, key) => selectedExtension
    ? selectedExtensions.invoke(selectedExtension.id, action, input, key)
    : Promise.reject(new Error(t("app.noExtensionCommands"))), [selectedExtension?.id, selectedExtensions.invoke]);
  // 글이 끝나거나 멈추면 알린다 (plan 31 §7.8). 패널이 블로그를 보이고 있으면 화면이 바뀌므로 토스트는 띄우지 않는다.
  // OS 알림에는 글의 제목과 내용을 넣지 않는다: 잠금 화면과 알림 기록에 남는다.
  // 알림을 누를 때 다른 저장소를 보고 있으면 글이 속한 저장소로 옮긴 뒤 연다.
  const blogWorkspace = useRef(kernelWorkspace);
  blogWorkspace.current = kernelWorkspace;
  const shownWorkspace = useRef(extensionWorkspace);
  shownWorkspace.current = extensionWorkspace;
  const blog = useBlogActivity(extensions, useCallback((article) => {
    const workspace = blogWorkspace.current;
    const text = didStop(article) ? t("app.blogStopped") : t("app.blogReady");
    const shown = useUiStore.getState().panel === "akra.tech-blog" && viewingBlogArticle() === article.id;
    if (!shown) toast(text);
    notifyOs("Akra", text, () => {
      const moving = !!workspace && shownWorkspace.current !== workspace;
      if (moving) showHome(workspace);
      openingPanel("akra.tech-blog", () => { focusBlogArticle(article.id, !moving); openPanel("akra.tech-blog"); });
    }, `akra:blog:${article.id}`);
  }, []));
  useStorageEnded(localExtensions, (job) => {
    const text = job.state === "completed" ? t("app.storageAnalyzed") : t("app.storageStopped");
    const open = () => {
      if (!localExtensions.enabledIds.includes(STORAGE_EXTENSION)) { openSettings("extensions"); return; }
      // 다른 접속의 대화에는 이 패널이 없다.
      if (useUiStore.getState().view === "remote") showHome();
      openingPanel(STORAGE_EXTENSION, () => openPanel(STORAGE_EXTENSION));
    };
    if (useUiStore.getState().panel !== STORAGE_EXTENSION) toast(job.error ? `${text} ${storageErrorText(job.error)}` : text, open, t("common.show"));
    notifyOs("Akra", text, open, `akra:storage:${job.id}`);
  });
  useEffect(() => {
    if (closeDisabledExtension || panel && !isPanelId(panel)) {
      useUiStore.setState({ panel: null, panelMaximized: false });
      requestAnimationFrame(() => document.querySelector<HTMLButtonElement>('[data-testid="tools-more"]')?.focus());
    }
  }, [closeDisabledExtension, panel]);
  useEffect(() => {
    const show = (event: Event) => {
      const reference = (event as CustomEvent<unknown>).detail;
      const ui = useUiStore.getState(), state = useDesktopStore.getState();
      if (!isStorageReference(reference)) return;
      if (ui.view !== "thread" || !state.openThreadId || !localExtensions.enabledIds.includes("akra.storage-analysis")) {
        toast(t("app.evidenceNeedsStorage")); return;
      }
      const { openThreadId } = state;
      openingPanel("akra.storage-analysis", () => { queueStorageEvidence(reference, openThreadId, ui.navigationRevision); openPanel("akra.storage-analysis"); });
    };
    window.addEventListener(STORAGE_EVIDENCE_EVENT, show);
    return () => window.removeEventListener(STORAGE_EVIDENCE_EVENT, show);
  }, [localExtensions.enabledIds.join("|")]);
  // 답변의 `akra:` 버튼이다 (plan 36 §5.8). 사람이 눌렀으므로 스레드도 연다.
  useEffect(() => {
    const open = (event: Event) => {
      const reference = (event as CustomEvent<AkraReference>).detail;
      if (reference.kind === "thread") openThread(reference.id);
      else if (!openAkraReference(reference)) toast(t("app.placeUnopenable"));
    };
    window.addEventListener(AKRA_REFERENCE_EVENT, open);
    return () => window.removeEventListener(AKRA_REFERENCE_EVENT, open);
  }, [openThread]);

  // 스레드를 열 때와 턴이 끝날 때 그 스레드의 관련 문서를 읽는다 (plan 22). Gateway 가 이때 새 기록에서 문서를 찾아
  // 장부에 적는다. 패널이 닫혀 있어도 한다. 모델을 부르지 않는 조회이다.
  // 목록을 먼저 보이고, 그 뒤에 문서가 바뀌었는지 확인한다. 확인은 외부 서비스에 물어서 느릴 수 있다.
  // 확인이 실패하면 (이전 Gateway, 서비스에 닿지 않음) 목록을 그대로 둔다.
  const delegation = useMemo(() => delegationActions(
    (method, params) => session.current?.requestDelegation(method, params) ?? Promise.reject(new Error(t("app.gatewayNotStarted"))),
    window.akra.delegatedChat.open,
    window.akra.delegatedChat.onManualClosed,
  ), []);
  const dot = useMemo(() => dotActions(
    (method, params) => session.current?.requestDelegation(method, params) ?? Promise.reject(new Error(t("app.gatewayNotStarted"))),
  ), []);
  const delegationsRevision = useDesktopStore((state) => state.kernel.delegationsRevision ?? 0);
  const readPrReview = useCallback(async (number: number) => {
    const current = session.current;
    if (!current) throw new Error(t("app.gatewayNotStarted"));
    const [{ review }, { pr_review: mode }] = await Promise.all([
      current.requestDelegation<{ review: StoredPrReview | null }>("akra/kernel/query", { query: { type: "pr_review_result", number } }),
      current.requestDelegation<{ pr_review: PrReviewMode }>("akra/kernel/query", { query: { type: "feature_bindings" } }),
    ]);
    return { review, mode };
  }, []);
  const openThreadId = useDesktopStore((state) => state.openThreadId);
  const writerElsewhere = useDesktopStore((state) => state.writerElsewhere);
  const lockedElsewhere = useDesktopStore((state) => state.lockedElsewhere);
  // 구독하지 않고 보기만 하는 대화는 알림이 오지 않는다. 화면에 있는 동안 따라간다. 구독한 대화이면 아무것도 묻지 않는다.
  useEffect(() => view === "thread"
    ? keepReading(async () => { if (!document.hidden) await session.current?.followOtherWriter(); })
    : undefined, [view, openThreadId]);
  // 화면에 있는 대화의 마지막 결과를 보았다. 다시 켜거나 목록을 다시 읽어도 읽지 않음으로 돌아가지 않게 적는다. 창이 뒤에 있는
  // 동안 나온 결과는 창으로 돌아온 때에 본 것이다.
  const seenTurn = useDesktopStore((state) => state.threadVisible ? state.transcript?.turns.at(-1)?.id : undefined);
  const seenStatus = useDesktopStore((state) => state.transcript?.turns.at(-1)?.status);
  useEffect(() => {
    if (!openThreadId || !seenTurn || !seenStatus || seenStatus === "inProgress") return;
    const see = () => void session.current?.markSeen(openThreadId, { id: seenTurn, status: seenStatus }).catch(() => undefined);
    if (document.hasFocus()) { see(); return; }
    window.addEventListener("focus", see, { once: true });
    return () => window.removeEventListener("focus", see);
  }, [openThreadId, seenTurn, seenStatus]);

  /** 열린 대화에 입력창이 있다. */
  const canQuote = view === "remote" ? remoteHost === CLAUDE_HOST && remoteWritable : view === "thread" && threadLoaded && !writerElsewhere;
  // 열린 대화의 dot 일이다 (plan 45). 붙은 kernel 이 그 대화의 작업공간일 때만 읽는다.
  useDotJobsFeed(connected && kernelPhase === "attached" && attachedWorkspace === openCwd ? dot : undefined,
    view === "thread" ? openThreadId : null, delegationsRevision);
  const browserThreadId = view === "thread" ? openThreadId : null;
  useEffect(() => {
    void window.akra.browser.agent.setActiveThread(browserThreadId).catch((error: unknown) => toast(errorText(error)));
  }, [browserThreadId]);
  // 대화 안의 모델이 이 창을 다루는 호출이다 (plan 36). main 은 그 대화를 보이는 창에만 보낸다.
  useEffect(() => window.akra.agentUi.onCall((request) => {
    const failed = { status: "denied" as const, text: "The window could not handle the call." };
    // `ui_wait` 만 기다린 뒤 답한다. 나머지는 바로 답한다.
    void (async () => answerUiCall(request))().catch(() => failed).then((answer) => window.akra.agentUi.answer(request.callId, answer));
  }), []);
  // 보이는 창이 없는 대화에서 모델이 물었다. 사이드바가 그 스레드를 응답 필요로 표시한다 (plan 36 §5.7).
  useEffect(() => window.akra.agentUi.onAsked((threadId) => useDesktopStore.getState().markAsked(threadId)), []);
  const turnInProgress = useDesktopStore(openThreadWorks), turnEnds = useTurnEnds(useDesktopStore);
  const cleanupScope = useDesktopStore(state => state.connection?.phase === "connected" && state.transcript &&
    !isRemoteExecution(state.transcript.execution) && state.transcript.threadId === state.openThreadId
    && !archiveBlocked(state.openThreadId, state) && !state.pendingApprovals.some(approval => approval.threadId === state.openThreadId)
    ? targetKey({hostId: state.connection.endpoint, worktree: state.transcript.cwd, threadId: state.openThreadId}) : null);
  /** 폴더는 되돌렸고 스레드는 아직 보관하지 못했다. 폴더는 이미 다른 브랜치이므로 병합된 PR 을 기억한다. */
  const [returned, setReturned] = useState<{ threadId: string; pr: GitPullRequest; text: string; root: string } | null>(null);
  useEffect(() => { if (turnInProgress) setReturned(null); }, [turnInProgress]);
  const mergedPr = view !== "thread" || !cleanupScope || localReview || tree.cwd !== tree.own || turnInProgress ? null
    : returned?.threadId === openThreadId ? returned.pr : mergedThreadPullRequest(tree);
  const cleanupIdentity = mergedPr && JSON.stringify([cleanupScope, mergedPr.url, mergedPr.headOid]);
  /** 카드의 답을 입력창과 같은 규칙으로 보낸다: 턴이 도는 중이면 추가 지시가 된다. 여러 창에서도 한 번만 간다. */
  const answerAgent = (text: string) => {
    const sender = session.current;
    return submitAgentAnswer(window.akra.agentUi, openThreadId, text,
      () => !!sender && session.current === sender && useUiStore.getState().view === "thread" && useDesktopStore.getState().openThreadId === openThreadId,
      (beforeSend) => sender ? sender.sendMessage(text, [], beforeSend) : Promise.resolve(undefined));
  };
  const returnTo = useReturnBase(tree);
  const archiveMergedThread = async (threadId: string, cwd: string, pr: GitPullRequest, base?: typeof returnTo) => {
    const nav = useUiStore.getState().navigationRevision;
    const current = session.current;
    const {connection} = useDesktopStore.getState();
    const focused = () => {
      const ui = useUiStore.getState();
      const now = useDesktopStore.getState();
      return current && session.current === current && now.connection === connection && now.connection?.phase === "connected"
        && ui.view === "thread" && ui.navigationRevision === nav && now.openThreadId === threadId
        && now.transcript?.threadId === threadId && now.transcript.cwd === cwd && !isRemoteExecution(now.transcript.execution)
        && !now.pendingApprovals.some(approval => approval.threadId === threadId) && !isTurnInProgress(now.transcript);
    };
    if (!current || !focused()) throw new Error(t("app.archiveReopen"));
    const folder = openThreadFolder();
    let done = returned?.threadId === threadId ? returned : null;
    if (!done) {
      const summary = await window.akra.gitBranchSummary(cwd, true);
      const latest = mergedPullRequest(summary);
      if (!focused() || !latest || latest.url !== pr.url || latest.headOid !== pr.headOid) {
        throw new Error(t("app.mergeChanged"));
      }
      if (base && summary.ok && summary.branch && summary.headOid) {
        done = { threadId, pr, root: base.root, text: await returnToBase(window.akra, cwd, summary.branch, summary.headOid, base) };
        setReturned(done);
        tree.refresh();
      }
    }
    await current.archiveThread(threadId);
    setReturned(null);
    // 대화의 폴더가 기준 브랜치에 없으면 되돌리면서 사라졌다.
    const next = done && !(folder && await window.akra.folderExists(folder)) ? done.root : folder;
    if (useUiStore.getState().navigationRevision === nav) openNewThread(next);
    toast([t("app.threadArchived"), done?.text].filter(Boolean).join(" "));
  };

  const [verificationRevision, refreshVerification] = useState(0);
  const [verificationRead, setVerificationRead] = useState<{scope: string; info: ThreadVerification} | null>(null);
  const verificationKernel = useDesktopStore(state => state.kernel.phase === "attached" && state.kernel.workspace === tree.cwd ? state.kernel.kernel : null);
  const target = view === "thread" && panel === "review" ? currentFileTarget() : null;
  const verificationScope = target && verificationKernel ? verificationLinkScope(target, verificationKernel) : null;
  useEffect(() => {
    setVerificationRead(null);
    if (!verificationScope || !tree.cwd) return;
    const taskId = readVerificationTask(verificationScope);
    if (!taskId) return;
    let active = true;
    void session.current?.taskAuthoring.readResult(tree.cwd, taskId).then(result => {
      const info = threadVerification(result);
      if (active && info) setVerificationRead({scope: verificationScope, info});
    }, () => undefined);
    return () => { active = false; };
  }, [verificationScope, tree.cwd, verificationRevision]);
  const verify = verificationRead?.scope === verificationScope ? verificationRead : null;
  const handOffVerification = async () => {
    const controller = session.current?.taskAuthoring;
    if (!controller || !target || !verify?.info.missing) return;
    const nav = useUiStore.getState().navigationRevision;
    const current = () => {
      const ui = useUiStore.getState(), state = useDesktopStore.getState(), live = currentFileTarget();
      return session.current?.taskAuthoring === controller && ui.panel === "review" && ui.navigationRevision === nav
        && live && state.kernel.phase === "attached" && state.kernel.kernel
        && state.kernel.workspace === live.worktree && verificationLinkScope(live, state.kernel.kernel) === verify.scope
        && readVerificationTask(verify.scope) === verify.info.taskId;
    };
    if (!current()) return;
    try {
      const update = threadVerification(await controller.readResult(target.worktree, verify.info.taskId));
      if (!current()) return;
      if (!update?.missing || update.scopeId !== verify.info.scopeId || update.acceptanceRevision !== verify.info.acceptanceRevision
        || update.missing.id !== verify.info.missing.id) {
        refreshVerification(value => value + 1);
        toast(t("app.criterionChanged"));
        return;
      }
      const criterion = update.missing;
      const key = targetKey(target);
      migrateThreadDraft(target.threadId, key);
      setDraft(key, appendDraftQuote(useUiStore.getState().drafts[key] ?? "",
        t("app.criterionQuote", { task: update.taskId, criterion: criterion.id, scenario: criterion.scenario })));
      toast(t("app.criterionAdded"));
    } catch {
      if (current()) toast(t("app.criterionUnchecked"));
    }
  };
  const [documents, setDocuments] = useState<ThreadDocumentsState>({ phase: "idle" });
  const readClaudeThread = useCallback(async (threadId: string) => remoteSessions.current.get(CLAUDE_HOST)?.readThread(threadId), []);
  const claudeShown = view === "remote" && remoteHost === CLAUDE_HOST;
  const claudeDocuments = useClaudeDocuments(claudeShown, documentsRefresh, readClaudeThread);
  // 외부 문서는 이 Gateway 의 스레드에서만 찾는다. Claude 의 대화는 Claude Code 가 적은 PR 만 안다.
  const shownDocuments: ThreadDocumentsState = claudeShown ? claudeDocuments : view === "remote" ? { phase: "idle" } : documents;
  const documentsReadAt = useRef(documentsRefresh);
  useEffect(() => {
    if (!openThreadId || !connected) {
      setDocuments({ phase: "idle" });
      return;
    }
    // 턴이 끝나면 다시 읽는다. 아직 읽지 못한 대화와 "새로 고침"은 턴이 도는 동안에도 읽는다.
    if (turnInProgress && documents.phase === "loaded" && documents.threadId === openThreadId && documentsReadAt.current === documentsRefresh) return;
    let current = true;
    setDocuments((previous) => (previous.phase === "loaded" && previous.threadId === openThreadId ? previous : { phase: "loading", threadId: openThreadId }));
    const show = (found: ThreadDocument[]) => current && setDocuments({ phase: "loaded", threadId: openThreadId, documents: found });
    fetchThreadDocuments(gatewayRequest, openThreadId).then(
      (found) => {
        if (current) documentsReadAt.current = documentsRefresh;
        show(found);
        if (current && found.length > 0) refreshThreadDocuments(gatewayRequest, openThreadId).then(show, () => undefined);
      },
      (error: unknown) => current && setDocuments({ phase: "failed", threadId: openThreadId, message: errorText(error) }),
    );
    return () => {
      current = false;
    };
  }, [openThreadId, connected, turnEnds, documentsRefresh, gatewayRequest]);
  // 사용자가 바뀐 문서를 열었다. 실패하면 표시가 남고, 다음에 열 때 다시 한다.
  const markDocumentRead = (document: ThreadDocument) => {
    if (!openThreadId) return;
    const threadId = openThreadId;
    markThreadDocumentRead(gatewayRequest, threadId, document).then(
      (found) => setDocuments((previous) => (previous.phase === "loaded" && previous.threadId === threadId ? { ...previous, documents: found } : previous)),
      () => undefined,
    );
  };

  const finishNewThread = async (current: DesktopSession, threadId: string, text: string, images: readonly ImageAttachment[], settings: ThreadModelSettings) => {
    const emptied = current.nextTurnSettings.adopt(threadId, settings);
    // 답을 기다리는 동안 사용자가 옮겼으면 세션이 새 스레드를 열지 않았다. 그때는 보내기만 한다.
    if (useDesktopStore.getState().openThreadId === threadId) visit({ view: "thread", threadId });
    try {
      await current.sendFirstMessage(threadId, text, images.map((image) => image.url));
    } catch (error) {
      toast(t("app.firstSendFailed", { reason: errorText(error) }));
      // 새 스레드가 지금 열려 있고 그사이 쓴 글이나 붙인 이미지가 없을 때만 그 초안에 돌려준다. 아니면 처음 화면의 초안을 남긴다.
      const key = threadDraftKey(threadId);
      if (key === threadId || useUiStore.getState().drafts[key] || hasImages(threadId)) {
        current.nextTurnSettings.giveBack(settings, emptied);
        return false;
      }
      setDraft(key, text);
      changeImages(threadId, () => images);
    }
    return true;
  };
  const writerCard = <WriterElsewhereCard onReconnect={async () => session.current?.hold()} onFork={forkOpenThread} />;
  const composerActions: ComposerActions = {
    manifestRequest: gatewayRequest,
    runCommand: (id) => commandHandlers(undefined, resumeThread)[id]?.(),
    // `@` 파일 언급은 열린 대화의 폴더, 새 스레드 화면이면 고른 폴더에서 찾는다 (#2837).
    searchFiles: async (query) => {
      const cwd = view === "home" ? useUiStore.getState().homeCwd : localThreadCwd();
      return cwd && session.current ? session.current.searchFiles(cwd, query) : [];
    },
    // 잠긴 것을 알면 글자마다 묻지 않는다. 보낼 때 다시 연결한다.
    onWrite: () => { if (!useDesktopStore.getState().lockedElsewhere && !useDesktopStore.getState().leftover) void session.current?.hold().catch(() => undefined); },
    modelSettings: session.current?.nextTurnSettings,
    compaction: session.current?.compaction,
    nextPrompt: session.current?.nextPrompt,
    canPredict: source => session.current?.canPredict(source.threadId, source.turnId, source) === true,
    queue: session.current?.nextTurnQueue,
    queueMessage: (text, attachment, images) => {
      if (!session.current) throw new Error(t("session.queueNeedsConnection"));
      session.current.queueMessage(text, attachment, images);
    },
    resumeQueuedMessages: () => session.current?.resumeQueuedMessages(),
    reuseInput: reuseInDraft,
    proposeTurnContext: async scope => {
      if (!session.current) throw new Error(t("session.checkOpenLocal"));
      return session.current.proposeTurnContext(scope);
    },
    sendMessage: async (text, images, beforeSend, approval) => session.current?.sendMessage(text, images, beforeSend, approval),
    interrupt: async () => session.current?.interrupt(),
    startThread: async (text, images) => {
      const current = session.current;
      const cwd = useUiStore.getState().homeCwd ?? (await window.akra.chooseFolder());
      if (!cwd || !current) return false;
      const revision = useUiStore.getState().navigationRevision;
      const stayed = () => useUiStore.getState().navigationRevision === revision;
      const settings = current.nextTurnSettings.snapshot(NEW_THREAD);
      const threadId = await current.startThread(cwd, undefined, undefined, stayed);
      // 보낼 때 고른 폴더이다. 다음 새 스레드도 여기서 시작한다.
      if (!useUiStore.getState().homeCwd) useUiStore.setState({ homeCwd: cwd });
      return finishNewThread(current, threadId, text, images, settings);
    },
  };

  /** 확인할 항목이 가리키는 곳을 연다. 현황판과 Akra 패널이 같이 쓴다. */
  const openAttentionItem = (item: AttentionItem) => {
    const kernel = useDesktopStore.getState().kernel;
    if (kernel.phase !== "attached" || !kernel.workspace || kernel.workspace !== defaultWorkspace || !kernel.kernel || !kernel.attentionItems?.some(entry => entry.id === item.id)) {
      toast(t("app.attentionReload")); return;
    }
    switch (item.subject.kind) {
      case "thread": openThread(item.subject.id); return;
      case "task": setTaskEditor({workspace: kernel.workspace, initialTaskId: item.subject.id}); return;
      case "issue_decision": {
        const target = item.subject.issue ? { workspace: kernel.workspace, kernel: kernel.kernel, decisionId: item.subject.id, issue: item.subject.issue }
          : kernel.issueAttention.find(entry => entry.decisionId === item.subject.id);
        if (!target) { toast(t("app.decisionNoIssue", { id: item.subject.id })); return; }
        openingPanel("issues", () => { setIssueAttentionTarget(target); openPanel("issues"); }); return;
      }
      case "pull_request": {
        const pr = {workspace: kernel.workspace, number: item.subject.id};
        openingPanel("kernel", () => { setAttentionPr(pr); openPanel("kernel"); }); return;
      }
      case "repository": openingPanel("kernel", () => { setAttentionPr(null); openPanel("kernel"); }); return;
    }
  };
  const decidePrCreationOffer = async (item: AttentionItem, decision: PrCreationOfferDecision) => {
    const current = session.current;
    if (!current) throw new Error(GATEWAY_OFFLINE);
    return current.decidePrCreationOffer(item, decision);
  };

  return (
    <LimitResetContext value={resetLimit}>
    <div className="shell">
      {/* 숨길 때 내리지 않는다. 묶는 기준, 고른 스레드, 스크롤이 남는다. */}
      {sidebarOpen && <div style={{ display: sidebarShown ? "contents" : "none" }}><AreaBoundary area={t("app.areaSidebar")}><Slot name="sidebar"><Sidebar onOpenThread={openThread} onOpenRemoteThread={openRemoteThread} onStartRemoteThread={startRemoteThread} onLoadToolHosts={loadToolHosts} onReloadChats={reloadChats} onReloadRemoteThreads={reloadRemoteThreads} onReadSessionId={readSessionId} threadActions={threadActions} /></Slot></AreaBoundary></div>}
      <div className="workspace">
        <Slot name="top-bar"><TopBar sidebarShown={sidebarShown} goalVisible={goalVisible} onNavigate={navigate} onFork={forkOpenThread} tree={tree} documentCount={(shownDocuments.phase === "loaded" ? shownDocuments.documents.length : 0) + fileCount} changedDocumentCount={shownDocuments.phase === "loaded" ? changedCount(shownDocuments.documents) : 0} delegationEnabled={delegationEnabled} enabledExtensions={enabledExtensions} blog={blog} /></Slot>
        <RunningCommandsWatch read={runningCommands} />
        <SessionBanner />
        <ConfigProblemBanner recheck={recheckConfig} />
        <Toasts />
        <div className={panelMaximized ? "workspace-body with-maximized-panel" : "workspace-body"}>
          <main className="main">
            {/* 본문 보기만 확대한다. 터미널은 자기 배율을 글자 크기로 쓰므로 이 칸 밖에 둔다. */}
            <div className="main-view" style={zoomStyle(bodyZoom)} data-zoom-scope={view}>
            <Slot name="main"><AkraMain engineSettings={session.current?.engineSettings} workspace={defaultWorkspace} onRefresh={async () => session.current?.refreshKernel()} onStartParallel={async workspace => {
              const current = useDesktopStore.getState().kernel;
              if (current.phase === "attached" && current.workspace === workspace && current.parallel?.enabled === false) {
                await session.current?.setParallelEnabled(true);
              }
            }} onChooseFolder={() => window.akra.chooseFolder()}>
            {view === "home" && <Home tree={tree} startChat={startChat} startClaude={claudeWritable ? (cwd) => startRemoteThread(CLAUDE_HOST, undefined, cwd) : undefined} actions={composerActions} request={gatewayRequest} onChooseFolder={() => window.akra.chooseFolder()} onOpenThread={resumeThread}
              onLogin={signIn}
              onStartIsolated={async (cwd, baseCommit, text, images, settings, { wanted, watched, started }) => {
                const active = session.current;
                if (!active) throw new Error(t("app.checkGateway"));
                const inScope = () => session.current === active && wanted();
                const { homeBase } = useUiStore.getState();
                const threadId = await active.startIsolatedThread(cwd, baseCommit, inScope, watched);
                started();
                if (!inScope()) return false;
                // 고른 기준은 시작한 일의 것이다. 다음 새 대화는 폴더의 지금 커밋에서 시작한다. 글이 새 대화 화면에 남으면 기준도 남긴다.
                let chosenSince = useUiStore.getState().homeBase !== homeBase;
                if (!chosenSince) useUiStore.setState({ homeBase: null });
                const stop = useUiStore.subscribe((now, before) => { chosenSince ||= now.homeBase !== before.homeBase; });
                const accepted = await finishNewThread(active, threadId, text, images, settings).finally(stop);
                if (!accepted && !chosenSince) useUiStore.setState({ homeBase });
                return accepted;
              }} />}
            {view === "fleet" && <Fleet onOpenGoal={goal => {
              revealGoal(goal);
              openRemoteThread(CHATGPT_POC_HOST, goal.threadId);
            }} onOpenThread={resumeThread} workspace={defaultWorkspace}
              onAnswerApproval={answerFleetApproval} onReadFailure={readFleetFailure} onRefresh={() => session.current?.refreshAttention()}
              onDecidePrCreationOffer={decidePrCreationOffer} onWorkspace={path => {
              fleetWorkspaceRevision.current++;
              setIssueAttentionTarget(null);
              setAttentionPr(null);
              useUiStore.setState({ panel: null, panelMaximized: false, overlay: null });
              setFleetWorkspace(path);
            }} onOpenItem={openAttentionItem} />}
            {view === "thread" && (
              <>
                <ForkedFromBanner onOpenThread={openThread} />
                {/* 대화가 그리다 실패해도 입력창과 초안은 남는다. */}
                <AreaBoundary resetKey={openThreadId ?? ""} area={t("app.areaConversation")}>
                  <ImplementPlanContext value={writerElsewhere ? null : implementPlan}>
                  <ConversationView onLoadOlder={async () => session.current?.loadOlderTurns()} onReopen={async () => session.current?.reopenThread()} onReadWhole={async () => session.current?.readWholeThread()} answerFiles={ANSWER_FILES}
                    onDraftTask={connected && kernelPhase === "attached" && attachedWorkspace === openCwd ? openTaskEditor : undefined}
                    onQuote={writerElsewhere ? undefined : quoteIntoDraft} onDraft={writerElsewhere ? undefined : reuseInDraft} onLogin={signIn} onFork={forkFrom} onReadAgent={readLastTurn} onReadImage={readImage}
                    onAnswer={answerAgent} />
                  </ImplementPlanContext>
                </AreaBoundary>
                {/* 스레드마다 새로 만든다. 전송 중 표시와 오류가 다른 스레드의 입력창으로 넘어가지 않는다. 초안은 `uiStore` 에 남는다. */}
                <Slot name="composer">
                <Composer key={openThreadId ?? ""} actions={composerActions}
                  editor={writerElsewhere && writerCard}
                  after={(draft) => <DotSendButton draft={draft} />} above={<>
                  <DotJobsLine />
                  <CodexGoalLine change={async (threadId, status) => session.current?.changeCodexGoal(threadId, status)} restore={async (goal) => session.current?.restoreCodexGoal(goal)} />
                  <RunningCommandsLine read={runningCommands} stop={stopCommand} />
                  {mergedPr && cleanupIdentity && openThreadId && tree.cwd && <MergedThreadOffer
                    key={cleanupIdentity} identity={cleanupIdentity}
                    number={mergedPr.number} returnTo={returnTo?.name}
                    archive={(returning) => archiveMergedThread(openThreadId, tree.cwd!, mergedPr, returning ? returnTo : undefined)} />}
                  <AgentUiBar bridge={window.akra.agentUi} threadId={openThreadId} onOpenThread={openThread}
                    onReconnect={() => { void session.current?.reopenThread(); }} />
                  <ThreadNotices threadId={openThreadId} />
                  <AsyncQuestionCards onAnswer={answerAgent} />
                  <ApprovalPrompt onAnswer={(requestId, decision) => session.current?.answerApproval(requestId, decision)}
                    onRespond={(requestId, result) => session.current?.answerServerRequest(requestId, result)} />
                  {!writerElsewhere && !lockedElsewhere && <LeftoverCard actions={leftoverActions} />}
                  {lockedElsewhere && !writerElsewhere && writerCard}
                </>} />
                </Slot>
              </>
            )}
            {view === "remote" && remoteHost && remoteVisible && (
              <ConversationStoreContext.Provider value={remoteHostStore(remoteHost)}>
                {/* 클라우드 스레드는 읽기만 한다. 말을 거는 곳은 dot 의 대화(옆 칸)이다. */}
                {remoteWritable ? <WritableRemoteBanner host={remoteHost} session={() => remoteSessions.current.get(remoteHost)} /> : (
                  <div className="banner" data-testid="remote-banner">
                    <span>{t("app.cloudReadOnly")}</span>
                    <ExecutionNote />
                  </div>
                )}
                {remoteWritable && remoteHost === CHATGPT_POC_HOST && (
                  <AreaBoundary resetKey={remoteHost} area={t("app.areaGoal")}>
                    <Slot name="goal-panel"><GoalLine /></Slot>
                  </AreaBoundary>
                )}
                <AreaBoundary resetKey={remoteHost} area={t("app.areaConversation")}>
                  <ConversationView onLoadOlder={async () => remoteSessions.current.get(remoteHost)?.loadOlderTurns()}
                    onReopen={async () => remoteSessions.current.get(remoteHost)?.reopenThread()}
                    onReadWhole={async () => remoteSessions.current.get(remoteHost)?.readWholeThread()}
                    onQuote={remoteHost === CLAUDE_HOST ? quoteIntoDraft : undefined} onDraft={remoteHost === CLAUDE_HOST ? reuseForClaude : undefined}
                    onTerminal={claudeInTerminal}
                    answerFiles={remoteHost === CLAUDE_HOST ? ANSWER_FILES : undefined} />
                </AreaBoundary>
                {remoteWritable && <RemoteComposer newGoal={newGoal} searchFiles={composerActions.searchFiles} reuseInput={reuseForClaude} openThread={openRemoteThread} host={remoteHost} session={() => remoteSessions.current.get(remoteHost)} />}
              </ConversationStoreContext.Provider>
            )}
            </AkraMain></Slot>
            </div>
            <TerminalDock bridge={window.akra.terminal} onQuote={canQuote ? quoteTerminal : undefined} />
          </main>
          <Slot name="right-panel">
          {panel && (
            <RightPanel goalVisible={goalVisible} panel={panel} maximized={panelMaximized} allowReviewSplit={compact && canExpandReview} delegationEnabled={delegationEnabled} enabledExtensions={enabledExtensions}>
              {panel === "tunnel" && <TunnelMonitor key={delegationWorkspace} bridge={window.akra.tunnel} delegationSettings={delegationSettings}
                readAccount={delegationEnabled && delegationWorkspace && connected && kernelPhase === "attached" && attachedWorkspace === delegationWorkspace ? delegation.accountStatus : undefined}
                openDelegation={delegationEnabled ? () => openPanel("delegation") : undefined} />}
              {panel === "goal" && goalVisible && (
                <ConversationStoreContext.Provider value={remoteHostStore(CHATGPT_POC_HOST)}>
                  <GoalPanel newGoal={newGoal} session={remoteSessions.current.get(CHATGPT_POC_HOST)} backendId={CHATGPT_POC_HOST}
                    openThread={(id) => openRemoteThread(CHATGPT_POC_HOST, id)} />
                </ConversationStoreContext.Provider>
              )}
              {panel === "dot-jobs" && <DotJobsPanel onQuote={writerElsewhere ? undefined : quoteIntoDraft} />}
              {panel === "delegation" && delegationEnabled && (
                <DelegationPanel
                  key={delegationWorkspace}
                  workspace={delegationWorkspace}
                  actions={delegation}
                  changes={delegationsRevision}
                  ready={connected && kernelPhase === "attached" && attachedWorkspace === delegationWorkspace}
                  message={delegationWorkspace
                    ? kernelMessage ?? t("app.kernelConnecting")
                    : t("app.delegationNeedsFolder")}
                  retry={kernelPhase === "failed" ? () => void session.current?.refreshKernel() : undefined}
                  onQuote={canQuote ? quoteIntoDraft : undefined}
                />
              )}
              {panel === "review" && (
                <Slot name="review-panel">
                  <WorkingTreePanel tree={tree} git={window.akra} onOpenUrl={(url) => window.akra.github.openExternal(url)}
                    verification={verify?.info} onVerify={() => { void handOffVerification(); }}>
                    {reviewPr && connected && kernelPhase === "attached" && attachedWorkspace === tree.cwd && (
                      <PrReviewResult key={`${tree.cwd}:${reviewPr.number}`} number={reviewPr.number} head={reviewPr.headOid} read={readPrReview} />
                    )}
                  </WorkingTreePanel>
                </Slot>
              )}
              {selectedRegistered && <ExtensionPanel key={`${selectedRegistered.id}:${selectedExtensions.kernel}:${endpoint}`} id={selectedRegistered.id}
                call={registeredCall} epoch={selectedExtensions.epoch} scopeKey={`${endpoint}:${selectedExtensions.kernel}:${selectedExtension?.scope === "local_user" ? localExtensions.generation : "repository"}`}
                workspace={extensionWorkspace} threadId={view === "thread" ? openThreadId : null} enabled={!selectedExtension || selectedExtensions.enabledIds.includes(selectedExtension.id)}
                skills={{ cwd: shownFolder, connected, conversation: view === "home" || (view === "thread" && openThreadId !== null) ? "codex" : showsClaude({ view, remoteHost }) ? "claude" : "none", skills: window.akra.skills, listCodexSkills, onSkillsChanged }} />}
              {panel === "graph" && (
                <Slot name="git-graph"><GitGraphPanel
                  request={gatewayRequest}
                  cwd={shownFolder}
                  maximized={panelMaximized}
                  openThreadId={view === "thread" ? openThreadId : null}
                  // 변경 패널이 읽은 값을 쓴다. 같은 폴더일 때만이다.
                  changes={tree.cwd === shownFolder && tree.panel.phase === "loaded" && tree.panel.result.ok ? tree.panel.result.files.length : null}
                  onOpenChanges={() => openReview()}
                  onOpenThread={openThread}
                /></Slot>
              )}
              {panel === "kernel" && <Slot name="kernel-panel"><KernelPanel attentionPr={attentionPr?.workspace === kernelWorkspace ? attentionPr.number : null} onRefresh={async () => { session.current?.refreshAttention(); await session.current?.refreshKernel(); }}
                onOpenItem={openAttentionItem} onDecidePrCreationOffer={decidePrCreationOffer}
                runReview={async (confirm) => session.current?.reviewKernelEvidence(confirm)}
                onSetParallelEnabled={async (enabled) => session.current?.setParallelEnabled(enabled)} onOpenThread={openThread}
                onEditTasks={(taskId) => openTaskEditor(undefined, taskId)}
                onRequestVerification={async (target) => session.current?.requestTaskVerification(target)}
                onWaiveCriterion={async (target, reason) => session.current?.waiveTaskCriterion(target, reason) ?? "rejected"} /></Slot>}
              {panel === "issues" && (
                <Slot name="issue-panel"><IssuePanel
                  key={kernelWorkspace}
                  attentionTarget={issueAttentionTarget}
                  onRefresh={async () => session.current?.refreshIssues()}
                  onSelectIssue={async (issue) => session.current?.selectIssue(issue)}
                  onClearIssueSelection={() => session.current?.clearIssueSelection()}
                  onRefreshDetail={async () => session.current?.refreshIssueDetail()}
                  onRefreshPolicy={async () => session.current?.refreshIssueAutomationPolicy()}
                  onOpenPolicyFile={async (workspace, scope, expectedPath) => window.akra.openIssueAutomationPolicyFile({ workspace, scope, expectedPath, host: { kind: "local" } })}
                  onNextPage={async () => session.current?.nextIssuesPage()}
                  onPreviousPage={async () => session.current?.previousIssuesPage()}
                  onSetMode={async (mode) => session.current?.setIssueAutomationMode(mode)}
                  onSync={async () => session.current?.syncIssues()}
                  onSetAutonomy={async (level) => session.current?.setIssueAutonomy(level)}
                  onSetBindingPaused={async (paused) => session.current?.setIssueBindingPaused(paused)}
                  onRetryQuota={async (lane, revision) => session.current?.retryIssueAccountQuota(lane, revision)}
                  onAnswerDecision={async (decisionId, option, note, criteria) => session.current?.answerIssueDecision(decisionId, option, note, criteria)}
                  onIntervene={async (action, message, confirm) => session.current?.interveneIssue(action, message, confirm) ?? "unavailable"}
                  onConfirmCommentRequest={async (commentId) => session.current?.confirmCommentRequest(commentId) ?? "unavailable"}
                  onOpenConversation={openIssueConversation}
                  onOpenUrl={(url) => {
                    void openIssueAutomationUrl(url, {
                      request: gatewayRequest, native: window.akra.providerCredentials,
                      openGitHub: (value) => window.akra.github.openExternal(value),
                    }).catch((error: unknown) => toast(errorText(error)));
                  }}
                /></Slot>
              )}
              {panel === "browser" && <BrowserPanel bridge={window.akra.browser} threadId={browserThreadId} onStartConversation={async () => {
                const current = session.current;
                const cwd = shownFolder ?? useUiStore.getState().homeCwd ?? (await window.akra.chooseFolder());
                if (!cwd || !current) return;
                const threadId = await current.startBrowserThread(cwd, window.akra.browser.agent);
                visit({ view: "thread", threadId });
              }} />}
              {panel === "work" && <WorkTab reviewJobs={delegation} request={gatewayRequest} onHandOff={handOff} onLinearHandOff={handOffLinear} onOpenThread={openThread} />}
              {panel === "docs" && (
                <ConversationStoreContext.Provider value={shownStore}>
                  {answerDocument
                    ? <AnswerDocument key={fullPath(answerDocument.folder, answerDocument.path)} document={answerDocument} files={DOCUMENT_FILES} />
                    : <DocumentsPanel state={shownDocuments} files={shownFiles} written={written}
                      onLoadOlder={async () => (view === "remote" && remoteHost ? remoteSessions.current.get(remoteHost) : session.current)?.loadOlderTurns()}
                      onRefresh={() => setDocumentsRefresh((count) => count + 1)} onOpenChanged={markDocumentRead} />}
                </ConversationStoreContext.Provider>
              )}
            </RightPanel>
          )}
          </Slot>
          {dotDock !== null && dotDockVisible && <DotDock workRoom={workRoom} host={dotDock.host} dotId={dotDock.dotId} request={dotGatewayRequest} watchRoom={watchDotRoom} visible={!panelMaximized} />}
          {chatDock !== null && chatDockVisible && <ChatDock key={JSON.stringify([chatDock.host, chatDock.chatId])} host={chatDock.host} chatId={chatDock.chatId} readChat={readChat} />}
        </div>
      </div>
      {chatStart && chatSession && <NewChatDialog start={chatStart} session={chatSession}
        create={createChat} close={() => setChatStart(null)} />}
      {overlay === "palette" && <CommandPalette clientVersion={CLIENT_VERSION} startChat={startChat} onOpenThread={resumeThread} claude={claudeSearch}
        panels={availablePanels({ goal: goalVisible, delegation: delegationEnabled, dotJobs: dotJobsShown, extensions: enabledExtensions })} />}
      {overlay === "shortcuts" && <ShortcutsDialog />}
      {overlay === "diagnostics" && <DiagnosticsDialog />}
      {overlay === "new-features" && <NewFeaturesDialog />}
      {overlay === "settings" && <SettingsDialog chatSetup={setup && {
        label: setup === "goal" ? t("common.startGoal") : t("common.chatWithChatgpt"),
        connected: chatConnected && goalsEnabled, next: () => startChat(setup),
      }} extensions={extensions} localExtensions={localExtensions} engineSettings={session.current?.engineSettings} readAuxiliaryUsage={async signal => session.current?.readAuxiliaryUsage(signal) ?? null} chooseFolder={async () => {
        const path = await window.akra.chooseFolder();
        if (path) { showView("home"); useUiStore.setState({ homeCwd: path }); }
      }}/>}
      <ZoomNotice />
      {taskEditor && session.current && <Slot name="task-editor"><TaskEditor key={taskEditor.workspace} initialTaskId={taskEditor.initialTaskId}
        workspace={taskEditor.workspace} source={taskEditor.source} controller={session.current.taskAuthoring}
        onClose={() => setTaskEditor(null)} onStart={(text) => {
          setTaskEditor(null);
          useUiStore.setState({ homeCwd: taskEditor.workspace });
          handOffToNewThread(text);
        }} onSaved={(taskId, createdFromSource) => {
          const source = taskEditor.source;
          const {connection, kernel} = useDesktopStore.getState();
          if (createdFromSource && source && connection?.phase === "connected" && kernel.phase === "attached"
            && kernel.workspace === taskEditor.workspace && kernel.kernel) {
            const scope = verificationLinkScope({hostId: connection.endpoint, worktree: taskEditor.workspace, threadId: source.threadId}, kernel.kernel);
            if (!linkVerificationTask(scope, taskId)) toast(t("app.taskLinkFailed"));
          }
          refreshVerification(value => value + 1);
          void session.current?.refreshKernel();
        }} /></Slot>}
      <McpWriteApprovals onAnswer={async (id, approve) => session.current?.answerMcpWrite(id, approve)} />
    </div>
    </LimitResetContext>
  );
}
