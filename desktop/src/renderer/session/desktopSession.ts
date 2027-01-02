import type { ContextSource } from "../akra/contextSource";
import { connectAkra, type AkraSessionDraft } from "../akra/gatewaySource";
import { EngineSettingsController } from "../views/engineSettings";
import { linkContextSettings } from "../views/projectContextSettings";
import { t } from "../../shared/i18n";
import { parseGoalReadiness, type Goal, type GoalCommand, type GoalPublication, type GoalPublish, type GoalReadiness } from "./goalControl";
import { displayGoals, parseGoalSnapshot } from "./goalSnapshot";
import { goalError, turnErrorText } from "./goalText";
import { akraExecution, toolHostList, type AkraExecution, type ToolHostList } from "./akraExecution";
import { IsolatedWorkspaceStarter, type PreparedWorkspace } from "./isolatedWorkspace";
// 접속이 맺어질 때마다 initialize 를 다시 하고 Gateway 정보와 작업 폴더 목록을 읽는다 (P2 §4.5).
// 스레드를 열면 `thread/resume` 으로 기록을 받고, 그 스레드의 알림을 화면 프레임마다 묶어 반영한다 (P3 §6.1, §7).
// 다시 연결되면 열려 있던 스레드를 다시 resume 한다 (P3 §6.5).
// 다른 Codex 프로세스가 그 스레드의 쓰기 잠금을 가지고 있으면 resume 이 거절된다. 그때는 thread/read 로 읽기만 한다.
// 입력(새 턴, steer, 중단, 새 스레드)과 승인 요청 응답도 여기서 보낸다 (P3 §6.2, §6.4). 턴을 만드는 요청은
// 사용자가 보낸 메시지에서만 나간다.
import { CLAUDE_HOST, DOTS_CLOUD_HOST, type AkraBridge, type RemoteHostBridge } from "../../shared/bridge";
import { AGENT_MCP_SERVER, TOOL_BUNDLES, type BrowserAgentBridge, type BrowserRegistration, type ToolBundle, type UiRegistrationClaim } from "../../shared/browserAgent";
import type { ListMcpServerStatusResponse } from "../../shared/protocol/generated/v2/ListMcpServerStatusResponse";
import type { ListMcpServerStatusParams } from "../../shared/protocol/generated/v2/ListMcpServerStatusParams";
import type { InitializeResponse } from "../../shared/protocol/generated/InitializeResponse";
import type { FuzzyFileSearchResponse } from "../../shared/protocol/generated/FuzzyFileSearchResponse";
import { initializeParams, NATIVE_PREDICTION } from "./sessionHandshake";
import type { SkillsListParams } from "../../shared/protocol/generated/v2/SkillsListParams";
import type { SkillsListResponse } from "../../shared/protocol/generated/v2/SkillsListResponse";
import type { Thread } from "../../shared/protocol/generated/v2/Thread";
import type { ThreadForkParams } from "../../shared/protocol/generated/v2/ThreadForkParams";
import type { ThreadForkResponse } from "../../shared/protocol/generated/v2/ThreadForkResponse";
import type { ThreadLoadedListResponse } from "../../shared/protocol/generated/v2/ThreadLoadedListResponse";
import type { ThreadListResponse } from "../../shared/protocol/generated/v2/ThreadListResponse";
import type { ThreadGoal } from "../../shared/protocol/generated/v2/ThreadGoal";
import type { ConsumeAccountRateLimitResetCreditResponse } from "../../shared/protocol/generated/v2/ConsumeAccountRateLimitResetCreditResponse";
import type { ThreadGoalGetResponse } from "../../shared/protocol/generated/v2/ThreadGoalGetResponse";
import type { ThreadGoalSetResponse } from "../../shared/protocol/generated/v2/ThreadGoalSetResponse";
import type { ThreadReadResponse } from "../../shared/protocol/generated/v2/ThreadReadResponse";
import type { ThreadResumeResponse } from "../../shared/protocol/generated/v2/ThreadResumeResponse";
import type { ThreadSearchResult } from "../../shared/protocol/generated/v2/ThreadSearchResult";
import type { ThreadStartResponse } from "../../shared/protocol/generated/v2/ThreadStartResponse";
import type { TurnStartResponse } from "../../shared/protocol/generated/v2/TurnStartResponse";
import type { ThreadStatus } from "../../shared/protocol/generated/v2/ThreadStatus";
import type { ThreadTurnsListResponse } from "../../shared/protocol/generated/v2/ThreadTurnsListResponse";
import type { TurnItemsView } from "../../shared/protocol/generated/v2/TurnItemsView";
import type { ThreadUnarchiveResponse } from "../../shared/protocol/generated/v2/ThreadUnarchiveResponse";
import type { Turn as ProtocolTurn } from "../../shared/protocol/generated/v2/Turn";
import type { UserInput } from "../../shared/protocol/generated/v2/UserInput";
import { GENERATED_CODEX_VERSION } from "../../shared/protocol/version";
import { answerKey, answersWithDecision, type ApprovalDecision, approvalKey, keptAnswers, mcpToolResponse, type PendingApproval, permissionsResponse, toPendingApproval } from "../conversation/approvals";
import { failedTurnDetails, type AttentionFailure } from "../conversation/attentionFailure";
import { notedQuestions } from "../conversation/asyncQuestions";
import { FrameBatcher, type FrameScheduler } from "../conversation/frameBatcher";
import {
  applyNotifications,
  isTurnInProgress,
  notificationThreadId,
  appendNewerTurns,
  prependOlderTurns,
  runsElsewhere,
  transcriptFromThread,
  type Transcript,
  type TurnView,
} from "../conversation/transcript";
import { KernelConnection, type IssueDecisionAttention, type KernelInterest } from "../kernel/kernelConnection";
import { TaskAuthoringController } from "../kernel/taskAuthoring";
import type { IssueAutonomyLevel, IssueCommandOutcome, IssueConversationTarget, IssueInterventionName } from "../kernel/issueInteractions";
import { KERNEL_METHOD, type IssueAutomationModeRecord, type IssueEventReference } from "../kernel/protocol";
import { GATEWAY_OFFLINE, isDefiniteRejection, JsonRpcClient, JsonRpcError, type JsonRpcId, NO_RESPONSE } from "../rpc/jsonRpcClient";
import { checkCodexVersion } from "./codexVersion";
import { ChatHistory } from "./chatHistory";
import { isCodexLoginUrl } from "../../shared/providerLinks";
import { SerialQueue } from "../../shared/serialQueue";
import type { LoginAccountResponse } from "../../shared/protocol/generated/v2/LoginAccountResponse";
import { applyAccountRead, applyLoginNotification, useCodexLogin } from "./codexLogin";
import { configProblem, useConfigProblem } from "./configProblem";
import { ACCOUNT_LIMITS_READ, applyAccountLimitsNotification, applyAccountLimitsRead, limitResetPending, limitReopened, type LimitResetOutcome, limitUsedUp, setAccountLimitsStatus, untilLimitReset, useAccountLimits } from "./accountLimits";
import { applyMcpWriteApprovalNotification, clearMcpWriteApprovals, MCP_WRITE_APPROVAL_ANSWER, MCP_WRITE_APPROVAL_SUBSCRIBE, removeMcpWriteApproval } from "./mcpWriteApprovals";
import { NextTurnQueue, type QueuedAttachment } from "./nextTurnQueue";
import { NextTurnSettingsController } from "./nextTurnSettings";
import { parseTurnContextProposal, type TurnContextApproval, type TurnContextProposal, type TurnContextScope } from "./turnContext";
import { ThreadCompactionController } from "./threadCompaction";
import { readThreadImage, readTurns, type ThreadImageRef, type TurnPageParams } from "./turnPages";
import { type ExperimentalConnection, within } from "./experimentalConnection";
import { applyCodexGoal, showCodexGoal, useCodexGoal } from "./codexGoal";
import { type Leftover, readLeftover, refused } from "./leftover";
import { endTurnOfCommands, leaveRunningCommands, type RunningCommand, setRunningCommands } from "./runningCommand";
import { EMPTY_FORK_SNAPSHOT, ForkOutcomeJournal } from "./forkOutcomeJournal";
import { type ReadState, ReadReceipts } from "./readReceipts";
import { applyThreadNotice } from "./threadNotices";
import { ProvisionalThreadTitles, threadDisplayTitle, validTitleCandidate } from "./threadTitles";
import { completedPromptSource, matchesPromptSource, NextPromptController, type PromptSource } from "./nextPrompt";
import { parseAuxiliaryUsage, type AuxiliaryUsageSnapshot } from "./auxiliaryUsage";
import { PINNED_SECTION, type DotLiveState, type DotSummary, type GatewayInfo, type SessionStore, sortFolders, type WorkspaceFolder, type WorkspaceThread } from "./desktopStore";

const THREAD_LIST_LIMIT = 100;
/** 보관한 스레드는 펼칠 때 한 쪽씩 보인다. */
const ARCHIVED_LIST_LIMIT = 30;
/** 스레드를 열 때와 "이전 턴 더 보기" 한 번에 읽는 턴 수이다. 가장 큰 실측 스레드에서 10턴은 약 11 MB, 270ms 였다. */
const TURN_PAGE_SIZE = 10;
const EXPERIMENTAL_TIMEOUT_MS = 15_000;
/** 떠난 대화에서 도는 명령이 끝났는지 다시 보는 사이이다. */
const KEPT_LEFT_MS = 60_000;
/** 기록의 요약을 읽다가 이만큼 이어서 끊기면 그만둔다. */
const SUMMARY_DROP_LIMIT = 3;
/** 첫 턴 전의 새 스레드에 대한 app-server 오류이다 (2026-11-05 실측: `no rollout found for thread id …`). */
const NO_ROLLOUT_ERROR = /no rollout found/i;
/**
 * 다른 Codex 프로세스(예: Codex 앱)가 스레드의 쓰기 잠금을 가지고 있을 때의 resume 오류이다 (2026-11-18 실측,
 * codex 0.167.2: `thread … already has an active writer`). 이때도 `thread/read` 와 `thread/turns/list` 는 된다.
 */
const WRITER_ELSEWHERE_ERROR = /already has an active writer/i;
const WRITER_ELSEWHERE_SEND_ERROR = t("session.writerElsewhereSend");
/** 보관과 되돌리기도 쓰기 잠금이 있어야 한다. Codex 앱은 다른 대화로 옮긴 뒤에도 열었던 대화의 잠금을 오래 가지고 있다. */
function archiveError(error: unknown): unknown {
  return error instanceof JsonRpcError && WRITER_ELSEWHERE_ERROR.test(error.message)
    ? new Error(t("session.writerElsewhere")) : error;
}
/** 대화 분기의 경계를 고를 때 읽는 가장 새 턴 수이다. 가장 새 턴이 진행 중이면 그 앞 턴이 경계이다. */
const FORK_BOUNDARY_PAGE_SIZE = 2;
/** 등록의 MCP 서버 설정이다. 서버 이름은 묶음과 무관하게 하나이다 (plan 36 §5.1). */
function agentToolConfig(registration: BrowserRegistration): Record<string, unknown> {
  const key = `mcp_servers.${AGENT_MCP_SERVER}`;
  return {
    [`${key}.command`]: registration.command,
    [`${key}.args`]: [...registration.args],
    [`${key}.env.ELECTRON_RUN_AS_NODE`]: "1",
    [`${key}.env.AKRA_AGENT_SESSION_FILE`]: registration.sessionFile,
  };
}
const FORK_NO_FINISHED_TURN = t("session.forkNoTurn");
const FORK_UNKNOWN = t("session.forkUnknown");
/** `thread/fork` 응답을 기다리는 시간이다 (taskAuthoring 의 저장 대기와 같은 값). 지나면 결과를 모른다. */
export const FORK_RESPONSE_TIMEOUT_MS = 20_000;
const FORK_TIMED_OUT = Symbol("fork timed out");
/** shortcut: 최대 50 페이지(5,000 스레드)까지만 읽는다. 더 많으면 사이드바를 필요할 때 더 읽는 방식으로 바꾼다. */
const THREAD_LIST_MAX_PAGES = 50;
type ListedThreads = ThreadListResponse & { readStates?: Readonly<Record<string, ReadState>> | null };
/** 답이 하나 오지 않아도 다음 읽기를 막지 않는다. */
const RECENT_READ_TIMEOUT_MS = 10_000;
/** 다른 앱의 턴이 이만큼 조용하면 끝난 것으로 본다. 실제 기록 13만 개에서 턴 안의 간격이 이보다 긴 것은 하나였다. */
const ELSEWHERE_QUIET_S = 600;

interface ResumeLoading {
  threadId: string;
  buffer: QueuedNotification[];
}


interface QueuedNotification {
  method: string;
  params: unknown;
}

/**
 * 클라우드 에이전트(dot)가 만든 스레드인지이다. 2026-11-14 실계정에서 dot 의 작업 스레드는 `aeon_child`, 사용자가
 * 만든 클라우드 스레드는 `user` 였다.
 */
function isCliEmptyThread(thread: Thread): boolean {
  return thread.threadSource === "akra-cli" && !thread.ephemeral && !thread.parentThreadId && thread.preview === "";
}

export function isAgentThreadSource(threadSource: string | null | undefined): boolean {
  return typeof threadSource === "string" && threadSource.startsWith("aeon");
}

/**
 * 마지막으로 일한 때이다. 서버의 `updatedAt` 은 대화를 열거나 이름만 바꿔도 지금이 된다 (2026-12-28 실측, codex 0.180.0). 그것으로
 * 놓으면 한 번 열어 본 옛 대화가 맨 위로 온다. `recencyAt` 은 마지막 턴의 시작이고, Codex 앱도 그것으로 놓는다. Claude 에서는
 * 마지막으로 말한 때이고, 기록에 없으면 null 이다.
 */
export function lastUsedAt(thread: Thread): number {
  return thread.recencyAt ?? thread.updatedAt;
}

/** 스레드가 있는 묶음의 id 이다. 묶음을 모르는 서버의 스레드이면 undefined 이다. */
function sectionOf(thread: Thread): string | null | undefined {
  const section = thread.section as Thread["section"] | undefined;
  return section && section.id;
}

/** 사이드바에 필요한 값만 고른다. */
function workspaceThread(thread: Thread, title: string): WorkspaceThread {
  const usedAt = lastUsedAt(thread), section = sectionOf(thread);
  return {
    id: thread.id,
    title,
    updatedAt: usedAt,
    ...(usedAt === thread.updatedAt ? {} : { titleAt: thread.updatedAt }),
    ...(section === undefined ? {} : { section }),
    branch: thread.gitInfo?.branch ?? null,
    ...(thread.gitInfo?.originUrl ? { origin: thread.gitInfo.originUrl } : {}),
    failed: thread.status?.type === "systemError",
    ...((thread as { akraRecap?: string | null }).akraRecap ? { recap: (thread as { akraRecap?: string }).akraRecap! } : {}),
    ...(thread.forkedFromId ? { forkedFromId: thread.forkedFromId } : {}),
    ...(isAgentThreadSource(thread.threadSource) ? { agentThread: true } : {}),
    ...withExecution(thread),
  };
}

function withExecution(thread: Thread): { execution?: AkraExecution } {
  const execution = akraExecution(thread);
  return execution ? { execution } : {};
}

/**
 * 대화 분기의 결과이다 (#2625). `refused` 는 서버에 대화를 만들지 않았다. `unknown` 은 접속이 끊기거나 응답이
 * `FORK_RESPONSE_TIMEOUT_MS` 안에 오지 않아서 서버가 만들었는지 모른다: 자동으로 다시 보내지 않는다. 늦게 온 성공은
 * 목록에만 넣는다. `created` 는 사용자가 다른 화면으로 가서 목록에만 넣었다.
 */
export type ForkThreadOutcome =
  | { kind: "opened"; threadId: string }
  | { kind: "created"; threadId: string }
  | { kind: "refused"; reason: string }
  | { kind: "unknown"; reason: string };

/**
 * 1차 범위(일반 로컬 사용자 대화)가 아닌 원본이면 이유를 돌려준다. 브라우저 대화는 읽은 턴에 브라우저 도구 호출이
 * 있는지로 판정한다. shortcut: 읽지 않은 이전 턴은 보지 않는다. 그래도 일반 fork 는 thread/start 의 MCP 설정을
 * 옮기지 않으므로(codex 0.172.0 `load_for_cwd`) 브라우저 세션 파일을 나눠 쓰지 않는다.
 */
export function forkBlockReason(thread: Pick<Thread, "id" | "ephemeral" | "parentThreadId" | "threadSource">, transcript: Transcript | null): string | null {
  if (thread.ephemeral || thread.parentThreadId || isAgentThreadSource(thread.threadSource)) {
    return t("session.forkKinds");
  }
  const browser = transcript?.threadId === thread.id
    && transcript.turns.some((turn) => turn.items.some((item) => item.type === "mcpToolCall"
      && (item.server === "akra_browser" || (item.server === AGENT_MCP_SERVER && item.tool.startsWith("browser_")))));
  return browser ? t("session.forkBrowser") : null;
}

/** `thread/fork` 응답의 새 대화이다. id 가 없거나 원본과 같으면 null 이다. */
function forkedThreadOf(response: ThreadForkResponse | undefined, sourceThreadId: string, sourceCwd: string): Thread | null {
  const forked = response?.thread;
  return typeof forked?.id === "string" && forked.id.length > 0 && forked.id !== sourceThreadId
    && forked.forkedFromId === sourceThreadId && forked.cwd === sourceCwd ? forked : null;
}

export function groupThreadsByCwd(threads: readonly Thread[]): WorkspaceFolder[] {
  const folders = new Map<string, WorkspaceFolder>();
  // rollout 전체 검사는 페이지 사이에 같은 스레드를 다시 줄 수 있다 (2026-11-06 실측: 306행 중 고유 292개).
  const seen = new Set<string>();
  for (const thread of threads) {
    if (seen.has(thread.id)) continue;
    seen.add(thread.id);
    const folder = folders.get(thread.cwd) ?? { cwd: thread.cwd, threads: [] };
    folder.threads.push(workspaceThread(thread, threadDisplayTitle(thread.name, thread.preview)));
    folders.set(thread.cwd, folder);
  }
  return sortFolders([...folders.values()]);
}

/** 목록의 진행 중 스레드에, 목록을 읽는 동안 받은 상태 변경을 덮어 최종 목록을 만든다. */
function activeThreadIds(threads: readonly Thread[], changes: ReadonlyMap<string, boolean>): string[] {
  const active = new Set(threads.filter((thread) => thread.status?.type === "active").map((thread) => thread.id));
  for (const [threadId, isActive] of changes) {
    if (isActive) {
      active.add(threadId);
    } else {
      active.delete(threadId);
    }
  }
  return [...active];
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** 패널이 직접 부를 수 있는 Gateway 메서드이다. app-server 메서드와 커널 명령은 이 길로 보내지 않는다. */
const GATEWAY_SERVICE_PREFIXES = ["akra/mcp/", "akra/context/", "akra/dots/", "akra/git/", "akra/issue/", "akra/providerCredentials/", "akra/providers/"];
/** 원격 호스트의 dot 목록이다 (D-19). dots 가 꺼진 Gateway 는 모르는 method 로 답한다. */
const DOTS_LIST_METHOD = "akra/dots/list";
/** 방의 실시간 상태를 보기 시작한다. 그 뒤 `akra/dots/live` 알림이 온다. */
const DOTS_WATCH_METHOD = "akra/dots/watch";
const DOTS_UNWATCH_METHOD = "akra/dots/unwatch";
const DOTS_LIVE_NOTIFICATION = "akra/dots/live";
/** 세션이 쓰는 메시지 버스이다. `local` 은 `window.akra` 이고, 원격 호스트는 `remoteHostBridge` 이다. */
export type SessionBridge = Pick<AkraBridge, "send" | "onMessage" | "onConnectionState" | "ready"> & Partial<Pick<AkraBridge, "browser" | "confirmIssueAutomationMode" | "confirmIssueDecision" | "confirmIssueAutonomy" | "confirmIssueBindingResume" | "confirmIssueCommentRequest" | "confirmTaskCriterionWaiver">> & {
  readonly dotCatalog?: true;
  readonly chatHistory?: true;
};

/** 원격 호스트 하나의 메시지 버스이다 (plan 25). `ready` 가 그 호스트의 접속을 연다. */
export function remoteHostBridge(remote: RemoteHostBridge, host: string, role: "main" | "dot-window"): SessionBridge {
  return {
    ...(host === DOTS_CLOUD_HOST ? { dotCatalog: true, ...(role === "main" ? { chatHistory: true } : {}) } : {}),
    send: (text) => remote.send(host, text),
    onMessage: (listener) => remote.onMessage((from, text) => from === host && listener(text)),
    onConnectionState: (listener) => remote.onConnectionState((from, state) => from === host && listener(state)),
    ready: () => remote.open(host),
  };
}

const READ_ONLY_ERROR = t("session.remoteReadOnly");

/**
 * 쓰기를 허용한 원격 host 가 보낼 수 있는 메서드이다 (plan 37 §5.3, A2). 승인 응답, steer, 압축, 분기, 이름 바꾸기,
 * 보관은 들지 않는다. 승인은 C3 (#3219) 가 별도 capability 로 연다.
 */
const LIMITED_WRITE_METHODS: ReadonlySet<string> = new Set(["thread/start", "turn/start", "turn/interrupt", "thread/stop"]);

/** ChatGPT PoC shim 의 host id 이다 (Gateway `CHATGPT_SHIM_HOST_ID`). 이 host 만 도구 승인 카드에 답한다 (C3). */
export const CHATGPT_POC_HOST = "chatgpt-poc";
export { CLAUDE_HOST };
/** Claude host 가 끝난 턴 뒤에 보내는 다음 입력 제안이다 (#3392). 이름은 host 의 `suggest_prompt` 와 같아야 한다. */
const CLAUDE_PROMPT_SUGGESTION = "akra/claude/promptSuggestion";
/** shim 이 ChatGPT 도구 승인 카드를 보내는 서버 요청이다. 수락은 "Allow once", 거절과 취소는 "Deny" 이다. */
const CHATGPT_APPROVAL_METHOD = "mcpServer/elicitation/request";
const CLAUDE_APPROVAL_METHODS = ["item/commandExecution/requestApproval", "item/fileChange/requestApproval"];

/** 열린 스레드의 기록과, 다른 프로세스가 쓰기 잠금을 가져서 구독하지 못하고 읽기만 했는지이다. */
interface OpenedThread {
  thread: Thread;
  writerElsewhere: boolean;
  model?: string | null;
  effort?: string | null;
  approvalPolicy?: unknown;
  sandbox?: unknown;
  collaborationMode?: unknown;
}

export class DesktopSession {
  readonly engineSettings: EngineSettingsController;
  /** Installed only by the main local window after initialization. */
  onAkraRoom?: (dotId: string, roomId: string) => void;
  activeAkraRoom?: () => { dotId: string; roomId: string } | null;
  /** 맥락의 원본인 대화를 그 자리에서 연다. 그 대화가 없으면 거짓이다. */
  onAkraTalk?: ContextSource["openTalk"];
  private akraEndpoint = "";
  private akraHome = "";
  private akraDraft: AkraSessionDraft = { text: "", revision: 0 };
  private stopAkra?: () => void;
  readonly nextTurnSettings: NextTurnSettingsController;
  readonly nextTurnQueue: NextTurnQueue;
  readonly nextPrompt: NextPromptController;
  private predictionTurn: { threadId: string; turnId: string; user: string; generation: number } | null = null;
  readonly compaction: ThreadCompactionController;
  private readonly pendingTurnStarts = new Set<string>();
  private readonly acknowledgedTurnStarts = new Map<string, string>();
  private readonly versionProviderListeners = new Set<() => void>();

  onVersionProviderReady(listener: () => void): () => void {
    this.versionProviderListeners.add(listener);
    return () => this.versionProviderListeners.delete(listener);
  }
  private readonly client: JsonRpcClient;
  private readonly isolatedWorkspace: IsolatedWorkspaceStarter;
  private readonly batcher: FrameBatcher<QueuedNotification>;
  private readonly unsubscribers: Array<() => void> = [];
  private readonly skillsChangedListeners = new Set<() => void>();
  /** resume 응답을 기다리는 동안 그 스레드에 온 알림이다. 응답을 반영한 뒤 이어서 반영한다. */
  private loading: ResumeLoading | null = null;
  /** 탐색/resume 세대는 스트리밍으로 바뀌는 transcript 객체와 분리한다. */
  private conversationGeneration = 0;
  /** initialize 가 thread/list 를 읽는 동안 받은 진행 상태 변경이다 (스레드 id → 진행 중). */
  private statusChangesWhileListing: Map<string, boolean> | null = null;
  private readingRecent = false;
  private receiptWrites = new Map<string, Promise<void>>();
  /** 묶음(고정)이 바뀐 횟수이다. 그 전에 물은 목록의 묶음은 옛것이다. */
  private sectionRevision = 0;
  /** 이 접속에서 바뀐 묶음이다. 처음 목록을 읽는 동안 바뀐 것을 그 목록이 덮지 않게 한다. */
  private movedThreads = new Map<string, string | null>();
  private readonly receipts = new ReadReceipts();
  /** 목록을 읽는 동안 턴이 끝난 스레드이다. 그 답의 읽음 기록은 끝나기 전의 것일 수 있다. */
  private readonly endedWhileListing = new Set<string>();
  /** 스레드마다 마지막으로 물은 실행 상태이다. */
  private readonly elsewhereAsks = new Map<string, symbol>();
  private connected = false;
  private forkConnectionEpoch = 0;
  private providerVersionScope = "";
  /**
   * 원격 세션에서 사용자가 보내기를 허락했는지이다 (plan 25 G2, "세션 한 번 허용", D-19). 허락 전에는 읽기만
   * 한다. 허락하면 열린 스레드를 thread/resume 으로 다시 구독해 실시간으로 받고, 턴을 보낼 수 있다.
   */
  private sendingAllowed = false;
  /** 쓰기를 허용한 원격 host 의 세션이다 (plan 37 A2). `LIMITED_WRITE_METHODS` 만 보내고 승인 요청은 거절한다. */
  private limitedWrites = false;
  /** ChatGPT 도구 승인 카드에 답하는 capability 이다 (plan 37 §5.3, C3). 제한된 쓰기와 함께일 때만 답한다. */
  private limitedApprovals: ReadonlySet<string> = new Set();
  /** 다른 Codex 프로세스가 쓰기 잠금을 가져서 구독하지 못하고 읽기만 한 스레드이다. 이 스레드에는 보내지 않는다. */
  private writerElsewhereThreadId: string | null = null;
  private leftoverReads = 0;
  /** 구독하지 않고 읽기만 하는 열린 대화이다. 쓰기 잠금이 없으므로 다른 앱이 이어 갈 수 있다. `hold` 가 구독한다. */
  private viewedThreadId: string | null = null;
  /** 대화를 여는 처음 읽기이다. 연결은 이것이 끝난 뒤에 한다. */
  private opening: Promise<void> = Promise.resolve();
  /** 새 글을 읽은 차례이다. 나중에 시작한 읽기가 있으면 앞의 답은 옛 기록이라서 버린다. */
  private newTurnsRead = 0;
  private holding: { generation: number; done: Promise<void> } | null = null;
  /** 보낼 글이 연결을 기다리는 대화이다. */
  private readonly sendsWaiting = new Map<string, OpenedThread | null>();
  /** 떠났지만 할 일이 남아서 구독을 끝내지 않은 대화이다. */
  private readonly keptLeft = new Set<string>();
  private keptLeftTimer: ReturnType<typeof setTimeout> | undefined;
  /** 이 접속의 app-server 가 열지 않은 스레드이다. 목록과 상태 알림에서 안다. */
  private readonly unloaded = new Set<string>();
  private followed: { threadId: string; updatedAt: number; at: number } | null = null;
  /** 접속마다 늘어난다. 이전 접속에서 늦게 끝난 전체 검사는 반영하지 않는다. */
  private listGeneration = 0;
  private readonly chatHistory: ChatHistory | undefined;
  /** 이 접속에서 실시간 상태를 보는 dot 의 방이다. 보기 시작한 순서이다. */
  private watchedDotRooms = new Set<string>();
  private readonly dotWatchQueue = new SerialQueue();
  /**
   * 이 접속에서 받은 보관·삭제와 제목 변경이다. 목록 요청보다 늦게 온 알림이 더 새롭다. 그래서 늦게 끝난 목록
   * 결과(첫 목록, rollout 전체 검사)에 덮어 쓴다. 접속마다 비운다.
   */
  private removedThreadIds = new Set<string>();
  /** 이 연결에서 보관을 되돌린 대화이다. */
  private readonly restoredThreadIds = new Set<string>();
  private renamedThreads = new Map<string, string>();
  // List/resume responses cannot overwrite names learned or edited after the request started.
  private titleRevision = 0;
  /**
   * 스레드의 기록을 읽다가 이어서 끊긴 횟수이다. 메시지 하나가 256MB 를 넘으면 접속이 끊긴다. 다시 붙어 같은 것을 청하면 끝없이
   * 되풀이되므로, 한 번 끊긴 스레드는 요약을 읽는다.
   */
  private readonly pageDrops = new Map<string, number>();
  private readonly titleRevisions = new Map<string, number>();
  private readonly pendingThreadRenames = new Map<string, number>();
  private readonly provisionalTitles = new ProvisionalThreadTitles();
  private auxiliaryCapabilities: GatewayInfo["conversationAuxiliary"];
  /** #3391: the latest completed turn this window sent, per thread. A title regeneration uses it once. */
  private readonly titleSources = new Map<string, PromptSource>();
  /** 이 접속에서 생기거나 보관을 푼 스레드이다. 그 전에 읽기 시작한 목록에는 없을 수 있다. */
  private addedThreads = new Map<string, Thread>();
  /** 원본 id → 진행 중인 분기이다. 같은 원본의 두 번째 요청은 같은 결과를 기다린다. */
  private readonly forksInFlight = new Map<string, { outcome: Promise<ForkThreadOutcome>; onCreated: Array<(threadId: string) => void> }>();
  /** 요청 전 기록하여 renderer 재시작 뒤에도 결과 불명 경고를 유지한다. */
  private readonly forkOutcomes: ForkOutcomeJournal;
  /** 사용자의 답을 기다리는 승인 요청의 응답 함수이다. 키는 요청 id 이다. */
  private readonly approvalAnswers = new Map<string, { approval: PendingApproval; answer: (answer: unknown) => void }>();
  /** 커널 패널의 연결이다 (plan 18 K3-6). 같은 Gateway 접속을 쓴다. */
  private readonly kernel: KernelConnection;
  /** AI 화면 조작의 설정이다 (plan 36 §5.9). 로컬 창의 세션만 App 이 넣는다. 등록 상태는 main 이 가진다. */
  agentUi: { enabled(): boolean } | null = null;
  /** 예약을 보내지 못하고 멈췄다. App 이 넣는다. */
  onQueueStopped: ((threadId: string, reason: string) => void) | null = null;
  /** 그림 없이 기록을 읽는 둘째 접속이다. 처음 부를 때 연다. 로컬 창의 세션만 App 이 넣는다. */
  history: (() => Pick<ExperimentalConnection, "ready" | "request">) | null = null;
  /** 창이 성공적으로 연 대화의 UI 등록. 다른 창의 claim은 main이 따로 보유한다. */
  private readonly uiRegistrationClaims = new Map<string, string>();
  readonly taskAuthoring: TaskAuthoringController;
  private taskAuthoringEpoch = 0;
  private taskAuthoringWorkspace: string | null = null;

  constructor(
    private readonly bridge: SessionBridge,
    private readonly store: SessionStore,
    private readonly clientVersion: string,
    scheduler?: FrameScheduler,
    /** 원격 호스트의 세션이다 (plan 25). 기본은 읽기만 한다: 턴, 새 스레드, 승인 응답을 보내지 않는다. */
    private readonly readOnly = false,
    forkOutcomes = new ForkOutcomeJournal(),
  ) {
    this.forkOutcomes = forkOutcomes;
    this.client = new JsonRpcClient((text) => bridge.send(text));
    this.engineSettings = new EngineSettingsController((method, params) => {
      if (this.readOnly) return Promise.reject(new JsonRpcError(-32601, "Engine settings require the local Gateway"));
      // Catalog verification is bounded to 8s by the Gateway; leave time for its fallback reply.
      return this.client.requestBounded(method, params, 25_000);
    });
    this.nextPrompt = new NextPromptController(({ threadId, turnId, user, assistant, native }) =>
      native !== undefined ? Promise.resolve({ status: "completed", candidate: native }) : this.client.request("akra/auxiliary/generate", {
        kind: "nextPrompt", threadId, turnId, user, assistant,
        ...(this.auxiliaryCapabilities?.checkTaskEvidence === true ? { checkTaskEvidence: true } : {}),
      }), undefined, async contextToken =>
      (await this.client.request("akra/auxiliary/checkContext", { contextToken })) === true);
    this.isolatedWorkspace = new IsolatedWorkspaceStarter((method, params) => this.client.request(method, params));
    this.nextTurnSettings = new NextTurnSettingsController((params) => this.client.request("model/list", params),
      (cwd) => this.client.request("config/read", { cwd, includeLayers: false }));
    this.nextTurnQueue = new NextTurnQueue(async (threadId, text, beforeSend, images) => {
      try {
        this.assertWritable("turn/start");
        this.assertSubscribed(threadId);
        this.assertTurnSubmissionAvailable(threadId, true);
        if (this.viewedThreadId === threadId) await this.hold();
      } catch (error) {
        // 보내지 않은 것이 분명하다. 결과를 모르는 예약으로 보이지 않게 한다.
        throw new JsonRpcError(-32600, errorMessage(error));
      }
      const response = await this.startTextTurn(threadId, text, { images, beforeSend });
      return response?.turn?.id ?? "";
      // 떠난 대화의 예약도 보낸다. 턴이 도는 대화는 떠나도 구독이 남아서 끝난 것을 안다.
    }, (threadId) => this.connected && this.canSend() && !this.pendingTurnStarts.has(threadId) && !this.compaction.isBlocking(threadId)
      && !(this.store.getOpenThreadId() === threadId && this.loading) && this.writerElsewhereThreadId !== threadId,
      (threadId) => this.nextTurnSettings.validationReason(threadId),
      (threadId, reason) => { this.onQueueStopped?.(threadId, reason); this.releaseLeft(threadId); });
    this.compaction = new ThreadCompactionController({
      prepare: () => this.hold(),
      request: (method, params) => this.client.request(method, params),
      reload: async (threadId, turnId, status) => {
        if (!this.connected || this.store.getOpenThreadId() !== threadId) return false;
        const generation = this.conversationGeneration + 1;
        await this.reopenThread();
        if (!this.connected || this.conversationGeneration !== generation || this.loading || this.store.getOpenThreadId() !== threadId) return false;
        const transcript = this.store.getTranscript();
        const turn = transcript?.threadId === threadId ? transcript.turns.find(turn => turn.id === turnId) : undefined;
        // 압축 항목은 controller 가 이미 확인했다. 요약으로 읽은 대화에는 그 항목이 없다.
        return turn?.status === status;
      },
      context: () => {
        const threadId = this.store.getOpenThreadId();
        const transcript = this.store.getTranscript();
        const queued = threadId ? this.nextTurnQueue.snapshot(threadId) : null;
        return {
          threadId, connected: this.connected, writable: this.canWrite("thread/compact/start") && this.writerElsewhereThreadId !== threadId,
          loaded: !this.loading && !!threadId && transcript?.threadId === threadId,
          // status/active 알림은 controller가 즉시 추적하고 terminal로 해제한다.
          turnInProgress: isTurnInProgress(transcript),
          submissionInFlight: !!threadId && (this.isTurnSubmissionPending(threadId) || this.acknowledgedTurnStarts.has(threadId) || !!queued?.items.some(item => item.state === "unknown")),
          knownTurnIds: transcript?.turns.map(turn => turn.id) ?? [],
        };
      },
    });
    this.taskAuthoring = new TaskAuthoringController(this.client, () => {
      const kernel = this.store.getKernel();
      return { workspace: kernel.workspace, kernel: kernel.kernel,
        attached: !this.readOnly && this.connected && kernel.phase === "attached",
        epoch: this.taskAuthoringEpoch };
    });
    this.chatHistory = readOnly && bridge.chatHistory ? new ChatHistory(this.client, store) : undefined;
    this.batcher = new FrameBatcher((batch) => this.store.updateTranscript((transcript) => applyNotifications(transcript, batch)), scheduler);
    this.client.setServerRequestHandler((method, params, id) => this.handleServerRequest(method, params, id));
    this.kernel = new KernelConnection(this.client, store, readOnly ? undefined : bridge.confirmIssueAutomationMode, readOnly ? {} : {
      confirmIssueDecision: bridge.confirmIssueDecision,
      confirmIssueAutonomy: bridge.confirmIssueAutonomy,
      confirmIssueBindingResume: bridge.confirmIssueBindingResume,
      confirmIssueCommentRequest: bridge.confirmIssueCommentRequest,
      confirmTaskCriterionWaiver: bridge.confirmTaskCriterionWaiver,
    });
  }

  start(): void {
    this.unsubscribers.push(this.bridge.onMessage((text) => this.client.handleText(text)));
    this.unsubscribers.push(this.client.onNotification((method, params) => this.handleNotification(method, params)));
    this.unsubscribers.push(
      this.bridge.onConnectionState((state) => {
        this.providerVersionScope = "";
        if (state.phase === "connected" && state.endpoint !== this.akraEndpoint) {
          this.akraDraft = { text: "", revision: 0 };
          this.akraEndpoint = state.endpoint;
        }
        this.watchedDotRooms = new Set();
        this.stopAkra?.();
        this.stopAkra = undefined;
        this.store.setConnection(state);
        this.connected = state.phase === "connected";
        // 새 접속은 남은 문제를 다시 알린다.
        if (!this.readOnly) useConfigProblem.setState({ problem: null });
        this.auxiliaryCapabilities = undefined;
        this.invalidatePrediction();
        this.isolatedWorkspace.beginResume(this.store.getOpenThreadId());
        this.forkConnectionEpoch++;
        // 구독이 끊겼으므로 떠난 대화의 명령도 끝난다.
        for (const threadId of this.keptLeft) if (this.store.getOpenThreadId() !== threadId) setRunningCommands(threadId, []);
        this.keptLeft.clear();
        // A new connection has new Gateway sources: a saved title source cannot be authorized again.
        this.titleSources.clear();
        if (!this.connected) this.provisionalTitles.clear();
        this.compaction.connectionChanged(this.connected);
        if (this.connected) {
          void this.initialize();
        } else {
          this.nextTurnSettings.connectionChanged(false);
          this.engineSettings.connectionChanged(false);
          this.chatHistory?.disconnected();
          this.invalidateConversation();
          this.nextTurnQueue.pauseAll(t("session.queueDisconnected"));
          this.taskAuthoringEpoch++;
          this.client.reset(state.phase);
          this.kernel.connectionChanged(false);
          // 끊긴 접속의 승인 요청에는 답할 수 없다. 다시 구독하면 app-server 가 다시 보낸다 (replay).
          this.dropPendingApprovals();
        }
      }),
    );
    // 수신 함수를 모두 등록한 뒤에 접속을 시작하게 한다 (빠른 접속의 connected 알림을 놓치지 않는다).
    // 바로 멈춘 세션은 접속을 열지 않는다. StrictMode 는 앱을 두 번 붙인다: 첫 접속의 늦은 connected 를 둘째 세션이 받으면
    // 둘째 접속에 initialize 를 두 번 보낸다.
    queueMicrotask(() => {
      if (this.unsubscribers.length > 0) this.bridge.ready();
    });
  }

  stop(): void {
    this.stopAkra?.();
    this.stopAkra = undefined;
    this.connected = false;
    clearTimeout(this.limitResetTimer);
    clearTimeout(this.keptLeftTimer);
    this.auxiliaryCapabilities = undefined;
    this.provisionalTitles.clear();
    this.titleSources.clear();
    this.forkConnectionEpoch++;
    this.compaction.dispose();
    this.nextTurnSettings.dispose();
    this.nextTurnQueue.dispose();
    this.providerVersionScope = "";
    for (const unsubscribe of this.unsubscribers.splice(0)) {
      unsubscribe();
    }
    this.invalidateConversation();
    this.batcher.clear();
    this.chatHistory?.invalidate(null);
    this.kernel.connectionChanged(false);
    this.taskAuthoringEpoch++;
    this.client.reset("closed");
    for (const claimId of this.uiRegistrationClaims.values()) {
      void this.bridge.browser?.agent.releaseUiClaim(claimId).catch(() => undefined);
    }
    this.uiRegistrationClaims.clear();
    this.dropPendingApprovals();
  }

  /** 커널 패널이 보여 줄 폴더를 정한다. 그 폴더의 저장소 커널에 붙고, null 이면 뗀다. */
  showKernel(workspace: string | null, interests: readonly KernelInterest[] = ["overview"]): Promise<void> {
    if (this.taskAuthoringWorkspace !== workspace) {
      this.taskAuthoringWorkspace = workspace;
      this.taskAuthoringEpoch++;
    }
    return this.kernel.show(workspace, interests);
  }

  requestDelegation<T>(method: typeof KERNEL_METHOD.query | typeof KERNEL_METHOD.command, params: unknown): Promise<T> {
    if (!this.connected) return Promise.reject(new Error(GATEWAY_OFFLINE));
    return this.client.request<T>(method, params);
  }

  /** 커널 패널의 상태를 다시 읽는다. */
  refreshKernel(): Promise<void> {
    return this.kernel.refresh();
  }

  /** 확인 목록을 다시 읽는다 (plan 43: 맡긴 dot 일이 끝난 뒤). */
  refreshAttention(): void {
    this.kernel.refreshAttention();
  }

  reviewKernelEvidence(confirm: () => Promise<void>): Promise<void> {
    return this.kernel.reviewEvidence(confirm);
  }

  waiveTaskCriterion(target: import("../kernel/taskCriterionWaiver").TaskCriterionWaiverTarget, reason: string): Promise<import("../kernel/taskCriterionWaiver").TaskCriterionWaiverOutcome> {
    return this.kernel.waiveTaskCriterion(target, reason);
  }

  requestTaskVerification(target: import("../kernel/taskVerificationActions").TaskVerificationTarget): Promise<void> {
    return this.kernel.requestTaskVerification(target);
  }

  setParallelEnabled(enabled: boolean): Promise<void> {
    return this.kernel.setParallelEnabled(enabled);
  }

  refreshIssues(): Promise<void> {
    return this.kernel.refreshIssues();
  }

  nextIssuesPage(): Promise<void> {
    return this.kernel.nextIssuesPage();
  }

  previousIssuesPage(): Promise<void> {
    return this.kernel.previousIssuesPage();
  }

  selectIssue(issue: IssueEventReference): Promise<void> {
    return this.kernel.selectIssue(issue);
  }

  selectIssueFromAttention(attention: IssueDecisionAttention): Promise<void> {
    return this.kernel.selectIssueFromAttention(attention);
  }

  clearIssueSelection(): void {
    this.kernel.clearIssueSelection();
  }

  refreshIssueDetail(): Promise<void> {
    return this.kernel.refreshIssueDetail();
  }

  refreshIssueAutomationPolicy(): Promise<void> {
    return this.kernel.refreshIssueAutomationPolicy();
  }

  setIssueAutomationMode(mode: IssueAutomationModeRecord): Promise<void> {
    return this.kernel.setIssueAutomationMode(mode);
  }

  syncIssues(): Promise<void> {
    return this.kernel.syncIssues();
  }

  setIssueBindingPaused(paused: boolean): Promise<void> {
    return this.kernel.setIssueBindingPaused(paused);
  }

  decidePrCreationOffer(item: import("../../shared/kernel-protocol/generated").AttentionItem, decision: import("../kernel/kernelConnection").PrCreationOfferDecision): Promise<import("../kernel/kernelConnection").PrCreationOfferOutcome> {
    return this.kernel.decidePrCreationOffer(item, decision);
  }

  retryIssueAccountQuota(lane: import("../kernel/protocol").IssueQuotaLane, revision: number): Promise<void> {
    return this.kernel.retryIssueAccountQuota(lane, revision);
  }

  setIssueAutonomy(level: IssueAutonomyLevel): Promise<void> {
    return this.kernel.setIssueAutonomy(level);
  }

  answerIssueDecision(decisionId: string, option: string, note: string, criteria?: import("../kernel/protocol").TaskAcceptanceCriterion[]): Promise<void> {
    return this.kernel.answerIssueDecision(decisionId, option, note, criteria);
  }

  interveneIssue(action: IssueInterventionName, message?: string, confirm = false): Promise<IssueCommandOutcome> {
    return this.kernel.interveneIssue(action, message, confirm);
  }

  confirmCommentRequest(commentId: string): Promise<IssueCommandOutcome> {
    return this.kernel.confirmCommentRequest(commentId);
  }

  readIssueConversation(): Promise<IssueConversationTarget | null> {
    return this.kernel.readIssueConversation();
  }

  /** Codex 가 찾은 스킬을 읽는다 (#2383). `forceReload` 이면 캐시 대신 디스크를 다시 읽는다. 턴을 쓰지 않는다. */
  listSkills(cwd: string | null, forceReload: boolean): Promise<SkillsListResponse> {
    if (!this.connected) {
      return Promise.reject(new Error(GATEWAY_OFFLINE));
    }
    const params: SkillsListParams = { cwds: cwd ? [cwd] : [], forceReload };
    return this.client.request<SkillsListResponse>("skills/list", params);
  }

  /** `skills/changed` 알림을 듣는다. 로컬 스킬 파일이 바뀌었다는 신호이다: 목록을 다시 읽는다. */
  onSkillsChanged(listener: () => void): () => void {
    this.skillsChangedListeners.add(listener);
    return () => this.skillsChangedListeners.delete(listener);
  }

  /** 업무 패널이 같은 Gateway 접속으로 보내는 요청이다: MCP hub(plan 21)와 작업 컨텍스트(plan 22). */
  onExtensionChanged(event: string, listener: (kernel: string, change?: import("../extensions/extensionState").ExtensionChange) => void): () => void {
    return this.client.onNotification((method, params) => {
      if (method === event && params && typeof params === "object" && "kernel" in params && typeof params.kernel === "string") listener(params.kernel, params as import("../extensions/extensionState").ExtensionChange);
    });
  }

  requestGatewayService<T>(method: string, params: unknown): Promise<T> {
    if (this.readOnly && method === "akra/kernel/fleet_attention") {
      return Promise.reject(new Error(t("session.remoteNoAttention")));
    }
    if (this.readOnly && (method.startsWith("akra/providerCredentials/") || method.startsWith("akra/providers/"))) {
      return Promise.reject(new Error(t("session.remoteNoAccounts")));
    }
    if (!["akra/kernel/fleet_attention", "akra/kernel/extensions/list", "akra/kernel/extensions/call", "akra/kernel/extensions/attach", "akra/kernel/extensions/detach", "akra/conversationWorkspace/inventory"].includes(method) && !GATEWAY_SERVICE_PREFIXES.some((prefix) => method.startsWith(prefix))) {
      return Promise.reject(new Error(t("session.methodNotAllowed", { method })));
    }
    if (!this.connected) {
      return Promise.reject(new Error(GATEWAY_OFFLINE));
    }
    return this.client.request<T>(method, params);
  }

  /** 메시지를 보낸다. 진행 중인 턴이 있으면 steer, 없으면 새 턴이다 (P3 §6.2). */
  async proposeTurnContext(scope: TurnContextScope): Promise<TurnContextProposal> {
    this.assertWritable("turn/start");
    this.assertSubscribed(scope.threadId);
    if (!this.connected || this.store.getOpenThreadId() !== scope.threadId) throw new Error(t("session.checkOpenLocal"));
    if (this.viewedThreadId === scope.threadId) await this.hold();
    const generation = this.conversationGeneration;
    const epoch = this.forkConnectionEpoch;
    const result = await this.client.requestBounded<unknown>("akra/context/turnProposal", scope, 5_000);
    if (!this.connected || this.forkConnectionEpoch !== epoch || this.conversationGeneration !== generation
        || this.store.getOpenThreadId() !== scope.threadId) throw new Error(t("session.conversationChanged"));
    return parseTurnContextProposal(result);
  }

  async sendMessage(text: string, images: readonly string[] = [], beforeSend?: (id: number) => void,
    approval?: TurnContextApproval): Promise<string | undefined> {
    this.assertWritable("turn/start");
    const threadId = this.store.getOpenThreadId();
    this.assertSubscribed(threadId);
    const trimmed = text.trim();
    if (!threadId || (trimmed.length === 0 && images.length === 0)) {
      return;
    }
    if (this.viewedThreadId === threadId) {
      const generation = this.conversationGeneration, epoch = this.forkConnectionEpoch;
      // 끊긴 접속도 세대를 바꾼다. 그것은 이동이 아니므로 연결의 오류를 그대로 알린다.
      const moved = () => generation !== this.conversationGeneration && epoch === this.forkConnectionEpoch;
      this.sendsWaiting.set(threadId, null);
      try {
        await this.hold().catch((error: unknown) => { if (!moved()) throw error; });
        if (moved()) return await this.sendAfterLeaving(threadId, trimmed, images, beforeSend, approval);
      } finally {
        this.sendsWaiting.delete(threadId);
      }
    }
    this.assertTurnSubmissionAvailable(threadId);
    const transcript = this.store.getTranscript();
    const activeTurn = isTurnInProgress(transcript) ? transcript?.turns.at(-1) : undefined;
    const expectedTurnId = activeTurn?.id ?? this.acknowledgedTurnStarts.get(threadId);
    if (approval && (approval.threadId !== threadId || expectedTurnId)) throw new Error(t("session.turnChanged"));
    this.invalidatePrediction();
    if (!expectedTurnId) return (await this.startTextTurn(threadId, trimmed, {
      images, beforeSend, allowPrediction: !approval,
      ...(approval && { proposalId: approval.proposalId }),
    })).turn?.id;
    this.assertWritable("turn/steer");
    const item = { type: "userMessage" as const, id: crypto.randomUUID(), clientId: null, content: userInput(trimmed, images) };
    const response = await this.client.request<{ turnId: string }>("turn/steer",
      { threadId, clientUserMessageId: item.id, input: item.content, expectedTurnId }, beforeSend);
    if (beforeSend && response?.turnId !== expectedTurnId) return undefined;
    this.store.addSteer({ threadId, turnId: expectedTurnId, item });
    this.displayAcceptedTitle(threadId, trimmed);
    return response?.turnId;
  }

  /**
   * 연결을 기다리는 동안 사용자가 다른 대화로 옮겼다. 긴 대화의 연결은 몇 초 걸린다. 보던 화면은 그대로 두고 글만 보낸다. 첨부한 파일과
   * 승인은 그 대화의 화면을 보고 정한 것이라서 보내지 않는다.
   */
  private async sendAfterLeaving(threadId: string, text: string, images: readonly string[], beforeSend?: (id: number) => void,
    approval?: TurnContextApproval): Promise<string | undefined> {
    if (this.store.getOpenThreadId() === threadId) return this.sendMessage(text, images, beforeSend, approval);
    try {
      if (beforeSend || approval) throw new Error(t("session.movedNotSent"));
      const { thread, writerElsewhere } = this.sendsWaiting.get(threadId) ?? await this.subscribeLeft(threadId);
      if (writerElsewhere) throw new Error(WRITER_ELSEWHERE_SEND_ERROR);
      if (thread.status.type === "active") throw new Error(t("session.turnChanged"));
      this.assertTurnSubmissionAvailable(threadId);
      this.keptLeft.add(threadId);
      return (await this.startTextTurn(threadId, text, { images, beforeSend: undefined })).turn?.id;
    } catch (error) {
      // 턴이 시작했는지 모르면 구독을 남긴다. 보내지 않은 것이 분명하면 잠금을 돌려준다.
      this.sendsWaiting.delete(threadId);
      if (!(error instanceof JsonRpcError) || isDefiniteRejection(error)) void this.release(threadId);
      throw error;
    }
  }

  /**
   * 구독을 요청하기 전에 떠났다. Gateway 는 마지막에 구독한 대화를 이 창의 대화로 알고, 문서와 작업 문맥은 그 대화에만 준다. 그래서 지금
   * 화면의 대화를 구독했으면 그 뒤에 떠난 대화를 구독하지 않는다.
   */
  private async subscribeLeft(threadId: string): Promise<OpenedThread> {
    if (await this.readLeftoverOf(threadId)) throw new Error(t("session.leftoverFirst"));
    await this.opening.catch(() => undefined);
    const shown = this.store.getOpenThreadId();
    if (!this.connected || shown && shown !== this.viewedThreadId) throw new Error(t("session.movedNotSent"));
    return this.subscribeOrRead(threadId);
  }

  /** 방금 만든 대화의 첫 메시지이다. 사용자가 그사이 옮겨 열지 않은 대화에도 보낸다. */
  async sendFirstMessage(threadId: string, text: string, images: readonly string[] = []): Promise<void> {
    if (this.store.getOpenThreadId() === threadId) {
      await this.sendMessage(text, images);
      return;
    }
    this.assertWritable("turn/start");
    this.keptLeft.add(threadId);
    await this.startTextTurn(threadId, text.trim(), { images, beforeSend: undefined });
  }

  async readAuxiliaryUsage(signal?: AbortSignal): Promise<AuxiliaryUsageSnapshot | null> {
    if (this.readOnly || !this.connected || !(this.auxiliaryCapabilities?.title || this.auxiliaryCapabilities?.nextPrompt)) return null;
    const epoch = this.forkConnectionEpoch;
    try {
      const result = await this.client.requestBounded("akra/auxiliary/usage", {}, 5_000, signal);
      return !signal?.aborted && this.connected && this.forkConnectionEpoch === epoch ? parseAuxiliaryUsage(result) : null;
    } catch { return null; }
  }

  titleCandidate(threadId: string): string | undefined { return this.provisionalTitles.candidate(threadId); }

  /** #3391: a person may ask once per completed turn this window sent. The name is not changed here. */
  canSuggestTitle(threadId: string): boolean {
    return !this.readOnly && this.connected && this.auxiliaryCapabilities?.title === true && this.titleSources.has(threadId)
      && this.writerElsewhereThreadId !== threadId;
  }

  async suggestTitle(threadId: string): Promise<string | null> {
    const source = this.titleSources.get(threadId);
    if (!source || !this.canSuggestTitle(threadId)) return null;
    this.titleSources.delete(threadId);
    const result = await this.client.request<{ status?: unknown; candidate?: unknown }>("akra/auxiliary/generate", {
      kind: "title", threadId, turnId: source.turnId, user: source.user, assistant: source.assistant,
    });
    // Busy did not use the one try (#3402 review): keep the source unless something newer replaced it.
    if (result?.status === "busy" && !this.titleSources.has(threadId)) this.titleSources.set(threadId, source);
    return result?.status === "completed" ? validTitleCandidate(result.candidate) : null;
  }

  private displayAcceptedTitle(threadId: string, text: string, turnId?: string): void {
    const title = this.provisionalTitles.accepted(threadId, text);
    if (title === null) return;
    this.applyTitleCandidate(threadId, title);
    // Separate, optional API route; never create another Codex turn or set a server name automatically.
    if (!turnId || this.readOnly || this.auxiliaryCapabilities?.title !== true
        || text.length > 4096 || /^\s*[\[{]/u.test(text) || !this.connected) return;
    const ticket = this.provisionalTitles.beginGeneration(threadId);
    if (!ticket) return;
    void this.client.request<{status?: unknown; candidate?: unknown}>("akra/auxiliary/generate", {
      kind: "title", threadId, turnId, user: text, assistant: null,
    }).then(result => {
      const candidate = this.provisionalTitles.finishGeneration(threadId, ticket, result?.status === "completed" ? result.candidate : null);
      if (candidate !== null && this.connected && this.writerElsewhereThreadId !== threadId) this.applyTitleCandidate(threadId, candidate);
    }, () => { this.provisionalTitles.finishGeneration(threadId, ticket, null); });
  }

  private applyTitleCandidate(threadId: string, title: string): void {
    this.store.renameThread(threadId, title);
    this.store.updateTranscript(current => current.threadId === threadId ? { ...current, title } : current);
  }

  queueMessage(text: string, attachment?: QueuedAttachment, images: readonly string[] = []): void {
    this.invalidatePrediction();
    this.assertWritable("turn/start");
    const threadId = this.store.getOpenThreadId();
    this.assertSubscribed(threadId);
    if (!threadId || !this.connected) throw new Error(t("session.queueNeedsConnection"));
    if (this.compaction.isBlocking(threadId)) throw new Error(t("session.queueAfterCompaction"));
    if (this.pendingTurnStarts.has(threadId) && !this.nextTurnQueue.hasInFlight(threadId)) throw new Error(t("session.queueAfterTurn"));
    if (this.loading) throw new Error(t("session.queueWhileLoading"));
    this.nextTurnQueue.enqueue(threadId, text, this.runningTurnId(threadId), attachment, images);
  }

  /** 접수된 턴은 시작 알림이 화면에 반영되기 전에도 진행 중이다. */
  private runningTurnId(threadId: string): string | null {
    const transcript = this.store.getTranscript();
    return this.acknowledgedTurnStarts.get(threadId) ?? (isTurnInProgress(transcript) ? transcript?.turns.at(-1)?.id ?? null : null);
  }

  resumeQueuedMessages(): void {
    this.invalidatePrediction();
    this.assertWritable("turn/start");
    const threadId = this.store.getOpenThreadId();
    this.assertSubscribed(threadId);
    if (!threadId) return;
    this.nextTurnQueue.resume(threadId, this.runningTurnId(threadId));
  }

  private assertTurnSubmissionAvailable(threadId: string, fromQueue = false): void {
    if (this.compaction.isBlocking(threadId)) throw new Error(t("session.sendAfterCompaction"));
    if (this.pendingTurnStarts.has(threadId) || (!fromQueue && this.nextTurnQueue.hasInFlight(threadId))) {
      throw new Error(t("session.sendAfterTurn"));
    }
    if (this.nextTurnQueue.snapshot(threadId).items.some((item) => item.state === "unknown")) {
      throw new Error(t("session.sendAfterUnknown"));
    }
  }

  isTurnSubmissionPending(threadId: string): boolean {
    return this.pendingTurnStarts.has(threadId) || this.nextTurnQueue.hasInFlight(threadId);
  }

  private async startTextTurn(threadId: string, text: string, options?: Readonly<{
    images: readonly string[]; beforeSend: ((id: number) => void) | undefined; allowPrediction?: boolean; proposalId?: string;
  }>): Promise<TurnStartResponse> {
    // 떠난 대화의 예약은 지금 보는 대화의 추천을 지우지 않는다.
    if (this.store.getOpenThreadId() === threadId) this.invalidatePrediction();
    const generation = this.conversationGeneration;
    let settings = this.nextTurnSettings.prepare(threadId);
    this.pendingTurnStarts.add(threadId);
    try {
      // 방식을 바꾸지 못하면 턴도 시작하지 않는다. 계획만 부탁한 글로 파일을 고치지 않는다. 보내지 않은 것이 분명하므로 예약도 그대로 남는다.
      if (settings.collaborationMode) {
        await this.askExperimental("thread/settings/update", { threadId, collaborationMode: settings.collaborationMode }).catch((error: unknown) => {
          // 서버가 거절했으면 방식은 그대로이다. 답이 없으면 늦게 바뀔 수 있다.
          if (!(error instanceof JsonRpcError)) this.nextTurnSettings.modeUnanswered(settings);
          throw new JsonRpcError(-32600, t("session.modeNotChanged", { reason: error instanceof Error ? error.message : String(error) }));
        });
        settings = this.nextTurnSettings.modeApplied(settings);
      }
      const input = userInput(text, options?.images ?? []);
      const response = await this.client.request<TurnStartResponse>("turn/start", {
        threadId, input, ...settings.params, ...(options?.proposalId && { akraContextProposal: options.proposalId }),
      }, options?.beforeSend);
      if (typeof response?.turn?.id === "string" && response.turn.id.length > 0) {
        this.nextTurnSettings.accepted(settings);
        this.displayAcceptedTitle(threadId, text, generation === this.conversationGeneration && options?.allowPrediction && !options.images.length && !options.beforeSend ? response.turn.id : undefined);
        this.nextTurnQueue.started(threadId, response.turn.id);
        if (generation === this.conversationGeneration && this.nextTurnQueue.snapshot(threadId).waitingTurnId === response.turn.id) {
          this.acknowledgedTurnStarts.set(threadId, response.turn.id);
          this.titleSources.delete(threadId);
          if (options?.allowPrediction && !this.readOnly
              && (this.auxiliaryCapabilities?.nextPrompt === true || this.auxiliaryCapabilities?.title === true)
              && !options.images.length && !options.beforeSend && text.length <= 4096 && !/^\s*[\[{]/u.test(text)
              && this.nextTurnQueue.snapshot(threadId).items.length === 0) {
            this.predictionTurn = { threadId, turnId: response.turn.id, user: text, generation };
          }
        }
      }
      return response;
    } finally {
      this.pendingTurnStarts.delete(threadId);
      // 떠난 대화의 턴이 이 답보다 먼저 끝났거나, 시작하지 못했다.
      if (this.nextTurnQueue.snapshot(threadId).waitingTurnId === null) this.releaseLeft(threadId);
    }
  }

  /** 진행 중인 턴을 중단한다. */
  async interrupt(): Promise<void> {
    this.invalidatePrediction();
    this.assertWritable("turn/interrupt");
    const threadId = this.store.getOpenThreadId();
    this.assertSubscribed(threadId);
    if (threadId) this.nextTurnQueue.pause(threadId, t("session.queueStopped"));
    const transcript = this.store.getTranscript();
    const turn = transcript?.turns.at(-1);
    if (!threadId || !turn || turn.status !== "inProgress") {
      return;
    }
    await this.client.request("turn/interrupt", { threadId, turnId: turn.id });
    // Codex 는 턴만 멈춘다. 켜진 목표는 다음 턴이 끝나면 스스로 이어 가므로, 공식 TUI 처럼 목표도 멈춘다. 그사이 다른 대화로 옮겼을 수
    // 있으므로 화면의 목표가 아니라 서버에 묻는다.
    if (!this.readOnly && (await this.askCodexGoal(threadId))?.status === "active") await this.changeCodexGoal(threadId, "paused");
  }

  /** 옛 Codex 는 이 요청을 모른다. 읽지 못하면 보일 목표가 없다. */
  private async askCodexGoal(threadId: string): Promise<ThreadGoal | null> {
    return (await this.client.requestBounded<ThreadGoalGetResponse>("thread/goal/get", { threadId }, EXPERIMENTAL_TIMEOUT_MS).catch(() => null))?.goal ?? null;
  }

  private async readCodexGoal(threadId: string): Promise<void> {
    const before = useCodexGoal.getState();
    const goal = await this.askCodexGoal(threadId);
    // 기다리는 동안 온 알림이 더 새것이다.
    if (this.store.getOpenThreadId() === threadId && useCodexGoal.getState() === before) showCodexGoal(threadId, goal);
  }

  /** Codex 목표를 멈추거나, 이어 가거나, 지운다(`null`). */
  async changeCodexGoal(threadId: string, status: "active" | "paused" | null): Promise<void> {
    this.assertSubscribed(threadId);
    // 구독하면 예약한 말도 시작한다. 목표를 이어 가라는 말은 그것까지 시작하라는 말이 아니다.
    if (status === "active" && this.viewedThreadId === threadId && await this.findLeftover(threadId)) throw new Error(t("session.leftoverFirst"));
    const goal = status === null
      ? await this.client.requestBounded<unknown>("thread/goal/clear", { threadId, origin: "user" }, EXPERIMENTAL_TIMEOUT_MS).then(() => null)
      : (await this.client.requestBounded<ThreadGoalSetResponse>("thread/goal/set", { threadId, status, origin: "user" }, EXPERIMENTAL_TIMEOUT_MS)).goal;
    if (this.store.getOpenThreadId() !== threadId) return;
    showCodexGoal(threadId, goal);
    if (this.viewedThreadId !== threadId) return;
    // 구독하지 않은 대화의 목표는 구독해야 이어 간다.
    if (status === "active") await this.hold(true);
    else await this.findLeftover(threadId);
  }

  /** 지운 Codex 목표를 멈춘 채로 되살린다. 켜서 되살리면 부탁하지 않은 턴을 시작한다. */
  async restoreCodexGoal({ threadId, objective, tokenBudget }: ThreadGoal): Promise<void> {
    this.assertSubscribed(threadId);
    // 읽지 못하면 되살리지 않는다. 새 목표가 있는지 모르기 때문이다.
    const now = await this.client.requestBounded<ThreadGoalGetResponse>("thread/goal/get", { threadId }, EXPERIMENTAL_TIMEOUT_MS);
    if (now.goal) throw new Error(t("session.goalReplaced"));
    const { goal } = await this.client.requestBounded<ThreadGoalSetResponse>("thread/goal/set", { threadId, objective, tokenBudget, status: "paused", origin: "user" }, EXPERIMENTAL_TIMEOUT_MS);
    if (this.store.getOpenThreadId() === threadId) showCodexGoal(threadId, goal);
  }

  private requireGoalAccess(threadId?: string): void {
    if (!this.limitedWrites || !this.limitedApprovals.has(CHATGPT_APPROVAL_METHOD)) throw new Error(t("session.pocOnly"));
    if (threadId !== undefined) {
      if (threadId !== this.store.getOpenThreadId()) throw new Error(t("session.conversationMoved"));
      this.assertSubscribed(threadId);
      if (this.nextTurnQueue.snapshot(threadId).items.length > 0 || this.isTurnSubmissionPending(threadId)) {
        throw new Error(t("session.checkSends"));
      }
    }
  }

  async goalReadiness(threadId: string): Promise<GoalReadiness> {
    this.requireGoalAccess();
    return parseGoalReadiness(await this.client.requestBounded("goal/readiness", { threadId }, 10_000));
  }

  async goalControl(input: GoalCommand): Promise<Goal[]> {
    this.requireGoalAccess("threadId" in input ? input.threadId : undefined);
    // 이 선택을 모르는 이전 Gateway 는 직접 확인할 기준을 통과 처리한다. 그래서 목표를 만들기 전에 묻는다 (#3706).
    if (input.action === "plan" && input.verified && !(await this.goalCapability("verifiedGoals"))) {
      throw new Error(t("session.gatewayNoCriteria"));
    }
    const reply = await (input.action === "list"
      ? this.client.requestBounded<unknown>("goal/control", input, 10_000)
      // Pin the verified Web Host/account at admission, not at the first tick: the
      // last window may close immediately after this acknowledgement. Never fall back.
      : this.client.request<unknown>(input.action === "plan" ? "goal/plan" : "goal/control", input))
      .catch((error: unknown) => { throw goalError(error); });
    return displayGoals(parseGoalSnapshot(reply));
  }

  /** 목표가 바뀌면 `goal/changed` 를 보내는 Gateway 인가 (#3929). 이전 Gateway 는 이 값이 없거나 요청을 거절한다. */
  async announcesGoalChanges(): Promise<boolean> {
    return this.goalCapability("announcesChanges");
  }

  private goalCapability(name: "announcesChanges" | "verifiedGoals"): Promise<boolean> {
    return this.client.requestBounded<Record<string, unknown> | null>("goal/capabilities", {}, 10_000)
      .then(reply => reply?.[name] === true, () => false);
  }

  /** 목표가 바뀌었다는 신호이다. 내용이 없으므로 받은 쪽이 목록을 다시 읽는다. */
  onGoalsChanged(listener: () => void): () => void {
    return this.client.onNotification(method => { if (method === "goal/changed") listener(); });
  }

  async publishGoal(input: GoalPublish): Promise<GoalPublication> {
    this.requireGoalAccess();
    return this.client.request<GoalPublication>("goal/publish", input).catch((error: unknown) => { throw goalError(error); });
  }

  /** ChatGPT PoC host 의 tool host 목록이다 (plan 38 Q-38-6). 다른 host 는 이 메서드를 모른다. */
  async listToolHosts(): Promise<ToolHostList> {
    return toolHostList(await this.client.request("toolHost/list", {}));
  }

  /** 작업 폴더에서 새 스레드를 시작하고 연다. 첫 메시지는 열린 스레드에 보낸다 (P3 §6.2). */
  /** `wanted` 가 거짓이면 사용자가 취소한 것이다. 대화를 만들지 않는다. `watched` 가 거짓이면 다른 화면을 본다. 만들고 열지 않는다. */
  async startIsolatedThread(cwd: string, baseCommit?: string, wanted: () => boolean = () => true, watched: () => boolean = () => true): Promise<string> {
    if (this.readOnly) throw new Error(t("session.spaceLocalOnly"));
    this.assertWritable("thread/start");
    return this.isolatedWorkspace.start(cwd, (workspace, markStartRequested) =>
      this.startThread(workspace.workspaceDir, { source: cwd, workspace, isActive: wanted, markStartRequested }, undefined, watched), baseCommit);
  }

  /** `cwd` 가 null 이면 보내지 않는다: Claude 를 뺀 원격 host 는 로컬 폴더를 모른다 (plan 37 A2). */
  /** `toolHost` 는 ChatGPT PoC host 의 tool host id 이다. null 은 도구 없음, undefined 는 보내지 않는다 (기본값, plan 38 §5.2). */
  /** 답이 왔을 때 `stayed` 가 거짓이면 사용자가 옮긴 것이다. 목록에만 넣고 열린 대화를 바꾸지 않는다. */
  async startThread(cwd: string | null, isolated?: {
    source: string; workspace: PreparedWorkspace; isActive(): boolean; markStartRequested(): void;
  }, toolHost?: string | null, stayed: () => boolean = () => true): Promise<string> {
    this.assertWritable("thread/start");
    const checkScope = () => {
      if (isolated && !isolated.isActive()) throw new Error(t("session.spaceMoved"));
    };
    checkScope();
    const agent = this.bridge.browser?.agent;
    // 꺼져 있으면 기다리지 않고 바로 보낸다.
    const registration = agent && !this.readOnly && this.agentUi?.enabled() ? await this.prepareAgentUi(agent) : null;
    let response: ThreadStartResponse;
    try {
      checkScope();
      isolated?.markStartRequested();
      response = await this.client.request<ThreadStartResponse>("thread/start", { ...(cwd === null ? {} : { cwd }), ...(toolHost === undefined ? {} : { akraToolHost: toolHost }), ...(registration ? { config: agentToolConfig(registration) } : {}) });
    } catch (error) {
      if (registration) await agent!.release(registration.registrationId).catch(() => undefined);
      throw error;
    }
    if (registration) await this.bindAgentUi(agent!, registration, response.thread.id);
    if (isolated) this.isolatedWorkspace.bind(response.thread, isolated.workspace);
    this.nextTurnSettings.observeSnapshot(response.thread.id, response.model ?? response.thread.model, response.reasoningEffort ?? response.thread.reasoningEffort,
      undefined, { approvalPolicy: response.approvalPolicy, sandbox: response.sandbox });
    const transcript = transcriptFromThread(response.thread);
    if (stayed()) {
      this.leaveOpenThread(response.thread.id);
      this.invalidateConversation();
      this.batcher.clear();
      this.store.setOpenThread(response.thread.id);
      this.store.setTranscript(transcript);
    }
    this.store.addThreadToFolder(response.thread.cwd, {
      ...workspaceThread(response.thread, transcript.title),
      branch: isolated?.workspace.branch ?? response.thread.gitInfo?.branch ?? null,
    }, isolated?.source);
    if (!response.thread.ephemeral && !response.thread.parentThreadId && !isAgentThreadSource(response.thread.threadSource)
        && !this.renamedThreads.has(response.thread.id)) {
      this.provisionalTitles.register(response.thread.id, response.thread.name, response.thread.preview);
    }
    return response.thread.id;
  }

  /**
   * AI 화면 조작이 켜져 있으면 UI 도구 묶음만 가진 등록을 준비한다 (plan 36 §5.9). 원격 호스트의 대화는 하지 않는다.
   * 준비하지 못해도 대화는 도구 없이 시작한다.
   */
  private async prepareAgentUi(agent: BrowserAgentBridge): Promise<BrowserRegistration | null> {
    try {
      return await agent.prepare(["ui"]);
    } catch (error) {
      console.warn("AI screen control is unavailable for this conversation", error instanceof Error ? error.message : String(error));
      return null;
    }
  }

  private async bindAgentUi(agent: BrowserAgentBridge, registration: BrowserRegistration, threadId: string): Promise<void> {
    try {
      await agent.bind(registration.registrationId, threadId);
    } catch (error) {
      console.warn("AI screen control is unavailable for this conversation", error instanceof Error ? error.message : String(error));
      await agent.release(registration.registrationId).catch(() => undefined);
    }
  }

  async startBrowserThread(cwd: string, agent: BrowserAgentBridge): Promise<string> {
    if (this.readOnly) throw new Error(t("session.browserLocalOnly"));
    // 브라우저 대화도 MCP 프로세스는 하나이다. 설정이 켜져 있으면 같은 등록이 UI 묶음도 가진다.
    const bundles: ToolBundle[] = this.agentUi?.enabled() ? ["browser", "ui"] : ["browser"];
    const registration = await agent.prepare(bundles);
    try {
      const response = await this.client.request<ThreadStartResponse>("thread/start", { cwd, config: agentToolConfig(registration) });
      const threadId = response.thread.id;
      this.nextTurnSettings.observeSnapshot(threadId, response.model ?? response.thread.model, response.reasoningEffort ?? response.thread.reasoningEffort,
        undefined, { approvalPolicy: response.approvalPolicy, sandbox: response.sandbox });
      await agent.setActiveThread(threadId);
      await agent.bind(registration.registrationId, threadId);
      let cursor: string | null = null;
      let verified = false;
      do {
        const status: ListMcpServerStatusResponse = await this.client.request("mcpServerStatus/list", {
          threadId, detail: "toolsAndAuthOnly", ...(cursor ? { cursor } : {}),
        } satisfies ListMcpServerStatusParams);
        const browser = status.data.find((server) => server.name === AGENT_MCP_SERVER);
        if (browser) {
          verified = browser.runtimeStatus === "connected" && !browser.toolsError
            && bundles.every((bundle) => TOOL_BUNDLES[bundle].every((name) => browser.tools[name] !== undefined));
          break;
        }
        cursor = status.nextCursor;
      } while (cursor);
      if (!verified) throw new Error(t("session.browserToolsUnknown"));
      const transcript = transcriptFromThread(response.thread);
      this.leaveOpenThread(threadId);
      this.invalidateConversation();
    this.batcher.clear();
      this.store.setOpenThread(threadId);
      this.store.setTranscript(transcript);
      this.store.addThreadToFolder(response.thread.cwd, workspaceThread(response.thread, transcript.title));
      return threadId;
    } catch (error) {
      await agent.release(registration.registrationId);
      await agent.setActiveThread(this.store.getOpenThreadId());
      throw error;
    }
  }

  /** 승인 시점의 불명 시도 집합을 전송 직전에 다시 확인한다. */
  forkOutcomeSnapshot(sourceThreadId: string): string | null {
    try { return this.forkOutcomes.snapshot(sourceThreadId); }
    catch { return null; }
  }

  /** 이 원본의 지난 분기 결과를 모른다. 다시 분기하면 대화가 하나 더 생길 수 있다. */
  forkOutcomeUnknown(sourceThreadId: string): boolean {
    return this.forkOutcomes.has(sourceThreadId);
  }

  /**
   * 로컬 스레드를 공식 `thread/fork` 로 한 번 분기한다 (#2625). 원본에는 resume, 턴, unsubscribe 를 보내지 않는다.
   * 경계는 고른 턴이나, 지금 읽은 가장 새 끝난 턴(completed, interrupted, failed)이고 `lastTurnId` 로 고정한다. 그 뒤에 다른 앱이
   * 시작한 턴은 새 대화에 들어가지 않는다. 응답이 왔을 때 원본이 아직 열려 있으면 `claimSelection` 을 부른다. 그것이
   * 화면을 새 대화로 옮기고 true 를 돌려주면 새 대화를 연다. 아니면 목록에만 넣고 fork 가 건 구독을 끝낸다.
   * `onCreated` 는 새 대화를 확인하면 열기 전에 부른다. 시간 초과 뒤에 늦게 온 성공과, 합쳐진 요청에서도 부른다.
   */
  forkThread(sourceThreadId: string, claimSelection: (threadId: string) => boolean, approvedSnapshot = EMPTY_FORK_SNAPSHOT, chosenTurnId?: string, onCreated?: (threadId: string) => void): Promise<ForkThreadOutcome> {
    const key = JSON.stringify([sourceThreadId, chosenTurnId]);
    const inFlight = this.forksInFlight.get(key);
    if (inFlight) {
      if (onCreated) inFlight.onCreated.push(onCreated);
      return inFlight.outcome;
    }
    const listeners = onCreated ? [onCreated] : [];
    const outcome = this.runFork(sourceThreadId, claimSelection, approvedSnapshot, (threadId) => listeners.forEach((listener) => listener(threadId)), chosenTurnId)
      .finally(() => this.forksInFlight.delete(key));
    this.forksInFlight.set(key, { outcome, onCreated: listeners });
    return outcome;
  }

  private async runFork(sourceThreadId: string, claimSelection: (threadId: string) => boolean, approvedSnapshot: string, onCreated: (threadId: string) => void, chosenTurnId?: string): Promise<ForkThreadOutcome> {
    if (this.readOnly) return { kind: "refused", reason: t("session.forkRemote") };
    if (!this.connected) return { kind: "refused", reason: GATEWAY_OFFLINE };
    const connectionEpoch = this.forkConnectionEpoch;
    const sameConnection = () => this.connected && connectionEpoch === this.forkConnectionEpoch;
    const connectionChanged = { kind: "refused", reason: t("session.forkConnectionChanged") } as const;
    let lastTurnId: string;
    let sourceCwd: string;
    try {
      const source = await this.readThread(sourceThreadId);
      if (!sameConnection()) return connectionChanged;
      if (source.id !== sourceThreadId || typeof source.cwd !== "string" || !source.cwd) {
        return { kind: "refused", reason: t("session.forkSourceUnknown") };
      }
      sourceCwd = source.cwd;
      const blocked = forkBlockReason(source, this.store.getTranscript());
      if (blocked) return { kind: "refused", reason: blocked };
      if (chosenTurnId) {
        lastTurnId = chosenTurnId;
      } else {
        const page = await this.client.request<ThreadTurnsListResponse>("thread/turns/list", {
          threadId: sourceThreadId, limit: FORK_BOUNDARY_PAGE_SIZE, sortDirection: "desc", itemsView: "notLoaded",
        });
        if (!sameConnection()) return connectionChanged;
        const boundary = page.data.find((turn) => turn.status !== "inProgress");
        if (!boundary) return { kind: "refused", reason: FORK_NO_FINISHED_TURN };
        lastTurnId = boundary.id;
      }
    } catch (error) {
      if (error instanceof JsonRpcError && NO_ROLLOUT_ERROR.test(error.message)) return { kind: "refused", reason: FORK_NO_FINISHED_TURN };
      return { kind: "refused", reason: t("session.forkNotDone", { reason: errorMessage(error) }) };
    }
    // 여기부터 서버가 대화를 만들 수 있다. 결과를 모르면 다시 보내지 않는다.
    let attemptId: string;
    try {
      const admitted = await this.forkOutcomes.begin(sourceThreadId, approvedSnapshot);
      if (admitted === null) return { kind: "refused", reason: t("session.forkOtherChanged") };
      attemptId = admitted;
    } catch {
      return { kind: "refused", reason: t("session.forkNotRecorded") };
    }
    if (!sameConnection() || this.removedThreadIds.has(sourceThreadId)) {
      this.forkOutcomes.resolve(sourceThreadId, attemptId);
      return !sameConnection() ? connectionChanged : { kind: "refused", reason: t("session.forkSourceGone") };
    }
    const params: ThreadForkParams = { threadId: sourceThreadId, lastTurnId, excludeTurns: true, ephemeral: false };
    const request = this.client.request<ThreadForkResponse>("thread/fork", params);
    let response: ThreadForkResponse | typeof FORK_TIMED_OUT;
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      response = await Promise.race([request, new Promise<typeof FORK_TIMED_OUT>((resolve) => { timer = setTimeout(() => resolve(FORK_TIMED_OUT), FORK_RESPONSE_TIMEOUT_MS); })]);
    } catch (error) {
      if (isDefiniteRejection(error)) {
        this.forkOutcomes.resolve(sourceThreadId, attemptId);
        return { kind: "refused", reason: error.code === -32601 ? t("session.forkUnsupported") : t("session.forkFailed", { reason: error.message }) };
      }
      return this.forkOutcomeLost();
    } finally {
      clearTimeout(timer);
    }
    if (response === FORK_TIMED_OUT) {
      // 늦게 온 성공은 목록에만 넣는다. 그동안 사용자가 본 화면을 덮지 않는다.
      void request.then((late) => {
        if (!sameConnection()) return;
        const forked = forkedThreadOf(late, sourceThreadId, sourceCwd);
        if (forked) {
          this.forkOutcomes.resolve(sourceThreadId, attemptId);
          if (this.listFork(forked)) {
            onCreated(forked.id);
            void this.release(forked.id);
          }
        }
      }, error => {
        if (isDefiniteRejection(error)) this.forkOutcomes.resolve(sourceThreadId, attemptId);
      });
      return this.forkOutcomeLost();
    }
    if (!sameConnection()) return this.forkOutcomeLost();
    const forked = forkedThreadOf(response, sourceThreadId, sourceCwd);
    if (!forked) return this.forkOutcomeLost();
    this.forkOutcomes.resolve(sourceThreadId, attemptId);
    if (!this.listFork(forked)) return { kind: "created", threadId: forked.id };
    onCreated(forked.id);
    if (this.store.getOpenThreadId() === sourceThreadId && claimSelection(forked.id)) {
      this.leaveOpenThread(forked.id);
      this.batcher.clear();
      this.store.setOpenThread(forked.id);
      // fork 가 이미 구독했다. 다시 resume 하지 않고 기록만 읽는다.
      await this.resumeOpenThread({ thread: forked, writerElsewhere: false });
      return { kind: "opened", threadId: forked.id };
    }
    void this.release(forked.id);
    return { kind: "created", threadId: forked.id };
  }

  /** 서버가 대화를 만들었는지 모른다. 이 원본을 다시 분기하기 전에 사용자에게 묻는다. */
  private forkOutcomeLost(): ForkThreadOutcome {
    return { kind: "unknown", reason: FORK_UNKNOWN };
  }

  /** `thread/started` 알림이 먼저 왔어도 목록에는 한 번만 들어간다. */
  private listFork(forked: Thread): boolean {
    if (this.removedThreadIds.has(forked.id)) return false;
    this.addedThreads.set(forked.id, forked);
    this.store.mergeFolders(groupThreadsByCwd([forked]));
    return true;
  }

  /**
   * 사용자가 보고 있지 않은 대화의 구독을 끝낸다. 구독하는 동안에는 다른 앱이 그 대화를 이어서 쓰지 못한다. 할 일이 남은 대화는 그 일이
   * 끝난 뒤에 끝낸다: 아무도 구독하지 않으면 Codex 는 1분 뒤에 대화를 내리고, 에이전트가 켜 둔 명령(개발 서버)도 함께 끝낸다.
   */
  private async release(threadId: string): Promise<void> {
    const waits = this.fullWrites();
    if (waits) this.keptLeft.add(threadId);
    await null; // 부른 쪽이 화면의 대화를 바꾼 뒤에 본다.
    const done = !waits || await this.nothingLeft(threadId);
    // 묻는 동안 다시 열었거나, 일이 생겼거나, 접속이 바뀌었다.
    if (!this.connected || waits && !this.keptLeft.has(threadId) || this.store.getOpenThreadId() === threadId || this.hasWork(threadId)) return;
    if (!done) {
      this.keptLeftTimer ??= setTimeout(() => {
        this.keptLeftTimer = undefined;
        for (const id of this.keptLeft) this.releaseLeft(id);
      }, KEPT_LEFT_MS);
      return;
    }
    this.keptLeft.delete(threadId);
    setRunningCommands(threadId, []);
    await this.client.request("thread/unsubscribe", { threadId }).catch(() => undefined);
  }

  /** 떠난 대화의 일이 끝났을 수 있다. 알림과 예약의 상태를 모두 반영한 뒤에 본다. */
  private releaseLeft(threadId: string): void {
    if (this.keptLeft.has(threadId)) queueMicrotask(() => { if (this.store.getOpenThreadId() !== threadId && !this.hasWork(threadId)) void this.release(threadId); });
  }

  private hasWork(threadId: string): boolean {
    return this.pendingTurnStarts.has(threadId) || this.sendsWaiting.has(threadId) || this.nextTurnQueue.isDue(threadId)
      || this.compaction.isBlocking(threadId) || this.store.getActiveThreadIds().includes(threadId);
  }

  /** 서버가 아는 일이 떠난 대화에 없다: 도는 명령, 켜진 Codex 목표, Codex 대기열의 말. 확인하지 못했으면 있다고 보고 나중에 다시 묻는다. */
  private async nothingLeft(threadId: string): Promise<boolean> {
    const history = this.history?.();
    if (!history) return true;
    try {
      const commands = await this.runningCommands(threadId).catch(refused) ?? [];
      if (this.keptLeft.has(threadId)) setRunningCommands(threadId, commands);
      if (commands.length > 0) return false;
      return await within(EXPERIMENTAL_TIMEOUT_MS, readLeftover(history.request, threadId), "thread/queue/list") === null;
    } catch {
      return false;
    }
  }

  /** 스레드 이름을 바꾼다 (#2841). app-server 가 모든 창에 `thread/name/updated` 를 보낸다. */
  async renameThread(threadId: string, name: string): Promise<void> {
    this.assertWritable("thread/name/set");
    const trimmed = name.trim();
    if (!trimmed) throw new Error(t("session.nameEmpty"));
    this.provisionalTitles.stopGenerating(threadId);
    const revision = this.advanceTitleRevision(threadId);
    this.pendingThreadRenames.set(threadId, revision);
    try {
      await this.client.request("thread/name/set", { threadId, name: trimmed });
      if (this.pendingThreadRenames.get(threadId) === revision
          && this.titleRevisions.get(threadId) === revision) this.recordThreadName(threadId, trimmed);
    } finally {
      if (this.pendingThreadRenames.get(threadId) === revision) {
        this.pendingThreadRenames.delete(threadId);
        this.advanceTitleRevision(threadId);
      }
    }
  }

  /** 스레드를 보관한다. 목록에서 빠지고 다른 창에는 `thread/archived` 로 알려진다. */
  async archiveThread(threadId: string): Promise<void> {
    this.assertWritable("thread/archive");
    if ([...this.store.getActiveThreadIds(), ...this.store.getElsewhereThreadIds()].includes(threadId)) throw new Error(t("session.archiveRunning"));
    await this.client.request("thread/archive", { threadId }).catch((error: unknown) => { throw archiveError(error); });
    this.nextTurnQueue.pause(threadId, t("session.queueArchived"));
    this.removeThreadProjection(threadId);
  }

  /** 스레드를 고정하거나 푼다. Codex 앱의 고정과 같은 것이다. 다른 앱이 잠근 대화에도 된다. */
  async pinThread(threadId: string, pinned: boolean): Promise<void> {
    this.assertWritable("thread/section/move");
    const sectionId = pinned ? PINNED_SECTION : null;
    await this.client.request("thread/section/move", { threadId, sectionId });
    this.recordSection(threadId, sectionId);
  }

  private recordSection(threadId: string, sectionId: string | null): void {
    this.sectionRevision += 1;
    this.movedThreads.set(threadId, sectionId);
    this.store.moveThread(threadId, sectionId);
  }

  private removeThreadProjection(threadId: string): void {
    this.removedThreadIds.add(threadId);
    this.restoredThreadIds.delete(threadId);
    // Invalidate only the in-flight resume of the removed thread, even if it is
    // unarchived again before the outstanding registration RPC completes.
    const open = this.store.getOpenThreadId() === threadId;
    if (open || this.loading?.threadId === threadId) this.invalidateConversation();
    // 서버는 보관한 대화의 구독을 끊는다. 기록을 남기면 되돌린 뒤에도 다시 구독하지 않아 보내기가 실패한다.
    if (open) this.store.setTranscript(null, t("session.archivedConversation"));
    const claimId = this.uiRegistrationClaims.get(threadId);
    this.uiRegistrationClaims.delete(threadId);
    if (claimId) void this.bridge.browser?.agent.releaseUiClaim(claimId).catch(() => undefined);
    this.provisionalTitles.forget(threadId);
    this.addedThreads.delete(threadId);
    this.keptLeft.delete(threadId);
    setRunningCommands(threadId, []);
    this.store.removeThread(threadId);
  }

  /** 보관을 되돌린다. 응답의 스레드를 목록에 다시 넣는다. */
  async unarchiveThread(threadId: string): Promise<void> {
    this.assertWritable("thread/unarchive");
    const response = await this.client.request<ThreadUnarchiveResponse>("thread/unarchive", { threadId }).catch((error: unknown) => { throw archiveError(error); });
    this.removedThreadIds.delete(threadId);
    this.addedThreads.set(threadId, response.thread);
    this.store.mergeFolders(groupThreadsByCwd([response.thread]));
  }

  /** 보관한 대화의 기록을 지운다. 서버는 그 대화가 시킨 에이전트의 기록도 함께 지우고, 되돌리는 요청은 없다. */
  async deleteThread(threadId: string): Promise<void> {
    this.assertWritable("thread/delete");
    // 서버는 보관하지 않은 대화도 지운다. 목록을 다시 읽기 전이라도 되돌린 대화는 지우지 않는다.
    if (this.restoredThreadIds.has(threadId)) throw new Error(t("sidebar.deleteRestored"));
    await this.client.request("thread/delete", { threadId }).catch((error: unknown) => { throw archiveError(error); });
  }

  /** 보관한 스레드를 최근 순서로 한 쪽 읽는다. 사이드바의 목록에는 넣지 않는다. */
  async listArchivedThreads(cursor: string | null): Promise<{ folders: WorkspaceFolder[]; nextCursor: string | null }> {
    const response = await this.client.request<ThreadListResponse>("thread/list", {
      archived: true, limit: ARCHIVED_LIST_LIMIT, sortKey: "recency_at", ...(cursor ? { cursor } : {}),
    });
    return { folders: groupThreadsByCwd(response.data), nextCursor: response.nextCursor };
  }

  /** 대화 폴더의 파일을 찾는다 (#2837). 상위 20개의 폴더 기준 경로이다. */
  async searchFiles(cwd: string, query: string): Promise<string[]> {
    const response = await this.client.request<FuzzyFileSearchResponse>("fuzzyFileSearch", { query, roots: [cwd], cancellationToken: null });
    return response.files.slice(0, FILE_SEARCH_LIMIT).map((file) => file.path);
  }

  /** 승인 요청에 답한다. 다른 창이 먼저 답했으면 이미 닫혀 있으므로 아무것도 하지 않는다. */
  answerApproval(requestId: JsonRpcId, decision: ApprovalDecision): void {
    const pending = this.approvalAnswers.get(approvalKey(requestId));
    const { permissions, tool } = pending?.approval ?? {};
    this.answerServerRequest(requestId, permissions ? permissionsResponse(permissions, decision) : tool ? mcpToolResponse(decision) : { decision });
  }

  /** The dashboard can only answer the exact request it displayed on this connection. A session keeps only requests that it may answer. */
  answerDashboardApproval(approval: PendingApproval, decision: "accept" | "decline"): boolean {
    if (!this.connected || !answersWithDecision(approval.kind)
      || this.approvalAnswers.get(approvalKey(approval.requestId))?.approval !== approval) return false;
    this.answerApproval(approval.requestId, decision);
    return true;
  }

  /** 서버 요청에 그 요청의 응답 형식으로 답한다 (#2836). 이미 닫힌 요청이면 아무것도 하지 않는다. */
  answerServerRequest(requestId: JsonRpcId, result: unknown): void {
    const key = approvalKey(requestId);
    const pending = this.approvalAnswers.get(key);
    this.approvalAnswers.delete(key);
    this.store.removeApproval(requestId);
    pending?.answer(result);
  }

  /** 이 세션에서 지금 보낼 수 있는지이다. 로컬은 늘 보낼 수 있고, 원격은 사용자가 허락한 뒤에만 보낸다. */
  canSend(): boolean {
    return this.canWrite("turn/start");
  }

  /** 모든 쓰기를 할 수 있는지이다. 로컬과, 보내기를 허락한 원격 세션이다. 승인 응답은 이때만 보낸다. */
  private fullWrites(): boolean {
    return !this.readOnly || this.sendingAllowed;
  }

  private canWrite(method: string): boolean {
    return this.fullWrites() || (this.limitedWrites && LIMITED_WRITE_METHODS.has(method));
  }

  /**
   * 원격 세션에 제한된 쓰기를 허용한다 (plan 37 A2). 사용자가 설정에서 그 host 를 골랐을 때만 App 이 부른다.
   * 세션을 시작하기 전에 부른다: 열 스레드를 thread/read 가 아니라 thread/resume 으로 구독한다.
   */
  allowLimitedWrites(): void {
    if (this.readOnly) this.limitedWrites = true;
  }

  /**
   * ChatGPT PoC host 의 도구 승인 카드에 답하게 한다 (plan 37 §5.3, C3). App 이 그 host 에만 부른다. 쓰기 허용만으로는
   * 열리지 않고, 쓰기를 끄면 답하지 않는다. 명령·파일 승인 같은 Codex 의 다른 서버 요청은 그대로 거절한다.
   */
  allowChatgptApprovals(): void {
    if (this.readOnly) this.limitedApprovals = new Set([CHATGPT_APPROVAL_METHOD]);
  }

  /** Claude host 의 명령·파일 승인 카드에 답하게 한다 (plan 17 R7 C3). 쓰기를 끄면 답하지 않는다. */
  allowClaudeApprovals(): void {
    if (this.readOnly) this.limitedApprovals = new Set(CLAUDE_APPROVAL_METHODS);
  }

  /** Revoke new writes immediately, but keep accepted requests and their notifications on the same connection. */
  updateLimitedWrites(allowed: boolean): void {
    if (!this.readOnly || this.limitedWrites === allowed) return;
    this.limitedWrites = allowed;
    // 쓰기를 끄면 열린 도구 승인 카드에도 답하지 않는다.
    if (!allowed) this.dropPendingApprovals();
    const threadId = this.store.getOpenThreadId();
    if (allowed && this.connected && threadId) {
      if (this.limitedApprovals.size > 0 && (this.isTurnSubmissionPending(threadId)
          || isTurnInProgress(this.store.getTranscript()) || this.acknowledgedTurnStarts.has(threadId))) {
        // Renew the pending approval generation without replacing the live transcript.
        void this.client.request("thread/resume", { threadId, excludeTurns: true }).catch(() => undefined);
      } else if (!this.isTurnSubmissionPending(threadId)
          && !isTurnInProgress(this.store.getTranscript()) && !this.acknowledgedTurnStarts.has(threadId)) {
        void this.resumeOpenThread();
      }
    }
  }

  /**
   * 원격 세션에서 보내기를 허락한다 (plan 25 "세션 한 번 허용"). 열린 스레드를 thread/resume 으로 다시 구독해
   * 실시간으로 받는다. 로컬 세션이나 이미 허락한 세션에서는 아무것도 하지 않는다.
   */
  async allowSending(): Promise<void> {
    if (!this.readOnly || this.sendingAllowed) return;
    this.sendingAllowed = true;
    await this.resumeOpenThread();
  }

  private assertWritable(method: string): void {
    if (!this.canWrite(method)) {
      throw new Error(this.limitedWrites ? t("session.limitedMethod", { method }) : READ_ONLY_ERROR);
    }
  }

  private assertSubscribed(threadId: string | null): void {
    if (threadId !== null) this.isolatedWorkspace.assertVerified(threadId);
    if (threadId !== null && threadId === this.writerElsewhereThreadId) {
      throw new Error(WRITER_ELSEWHERE_SEND_ERROR);
    }
  }

  /**
   * 열린 스레드를 다시 연다. 다른 Codex 앱이 쓰기 잠금을 놓았으면 구독해서 보낼 수 있게 되고, 아직 가지고
   * 있으면 최신 기록을 다시 읽는다.
   */
  reopenThread(): Promise<void> {
    return this.resumeOpenThread();
  }

  /**
   * 보기만 하던 열린 대화를 구독해서 쓸 수 있게 한다. 글을 쓰기 시작할 때와 보내기 전에 부른다. 화면의 글과 자리는 그대로 둔다. 다른
   * 앱이 쓰기 잠금을 가지고 있으면 그렇다고 알리고 던진다. 구독하면 Codex 가 스스로 시작할 일이 있으면, `startLeftover` 일 때만 구독한다.
   */
  async hold(startLeftover = false): Promise<void> {
    const threadId = this.viewedThreadId;
    if (!threadId || !this.connected || !this.canSend() || this.store.getOpenThreadId() !== threadId) return;
    const generation = this.conversationGeneration;
    if (this.holding?.generation !== generation) this.holding = { generation, done: this.subscribeViewed(threadId, startLeftover) };
    const holding = this.holding;
    try { await holding.done; } finally { if (this.holding === holding) this.holding = null; }
    if (this.store.getOpenThreadId() !== threadId) throw new Error(t("session.movedNotSent"));
    if (this.viewedThreadId === threadId) throw new Error(t("session.connectFailed"));
  }

  /**
   * 구독하면 Codex 가 스스로 시작할 일이 있는지 읽어서 화면에 알린다. 있으면 참이다. 실험 접속이 끊겨서 모르면 막지 않는다: 그 접속의
   * 문제로 말을 걸지 못하면 안 된다.
   */
  private async findLeftover(threadId: string): Promise<boolean> {
    const read = ++this.leftoverReads;
    // `undefined` 는 읽지 못한 것이다. 이미 보인 카드는 사람이 정하거나 다시 읽을 때까지 그대로 둔다.
    const leftover = await this.readLeftoverOf(threadId);
    if (this.store.getOpenThreadId() !== threadId || this.viewedThreadId !== threadId) return false;
    // 늦게 온 앞의 답이 새 답을 덮지 않는다. 앞의 답이 "없음" 이어도 새 답이 찾은 것이 있으면 있는 것이다.
    if (leftover !== undefined && read === this.leftoverReads) this.store.setLeftover(leftover);
    return (leftover ?? this.store.getLeftover()) !== null;
  }

  private async readLeftoverOf(threadId: string): Promise<Leftover | null | undefined> {
    const history = this.history?.();
    return history && await history.ready()
      ? await within(EXPERIMENTAL_TIMEOUT_MS, readLeftover(history.request, threadId), "thread/queue/list").catch(() => undefined) : undefined;
  }

  /** Codex 앱에서 예약한 말을 지운다. */
  async clearLeftoverQueue(ids: readonly string[]): Promise<void> {
    const threadId = this.viewedThreadId;
    if (!threadId) return;
    for (const queuedSubmissionId of ids) await this.askExperimental("thread/queue/delete", { threadId, queuedSubmissionId });
    await this.findLeftover(threadId);
  }

  private async subscribeViewed(threadId: string, startLeftover: boolean): Promise<void> {
    const generation = this.conversationGeneration;
    const isCurrent = () => this.connected && this.conversationGeneration === generation && this.store.getOpenThreadId() === threadId;
    // 처음 읽은 옛 기록이 연결한 뒤의 기록과 상태를 덮지 않게 한다.
    await this.opening.catch(() => undefined);
    if (!isCurrent()) return;
    const settingsRevision = this.nextTurnSettings.snapshot(threadId).currentRevision;
    const claim = this.usesAgentUi() ? await this.claimUi(threadId) : null;
    let kept = false;
    // 구독하면 알림이 온다. 기록보다 먼저 온 알림을 옛 기록이 덮지 않도록 모았다가 기록 뒤에 반영한다.
    const loading: ResumeLoading = { threadId, buffer: [] };
    const flush = () => {
      if (this.loading !== loading) return;
      this.loading = null;
      this.store.updateTranscript((current) => current.threadId === threadId ? applyNotifications(current, loading.buffer) : current);
    };
    // 연결하는 동안 떠난 대화의 잠금을 돌려준다. 떠날 때에는 아직 보기만 한 대화라서 구독을 끝내지 않았다. 보낼 글이 있으면 그 글이 쓴다.
    const leave = async (opened: OpenedThread) => {
      if (this.sendsWaiting.has(threadId)) {
        this.sendsWaiting.set(threadId, opened);
        if (claim && !opened.writerElsewhere) kept = await this.commitUi(threadId, claim);
      } else if (this.connected && !opened.writerElsewhere) void this.release(threadId);
    };
    try {
      if (!isCurrent()) return;
      if (!startLeftover && await this.findLeftover(threadId)) {
        // 잠금 카드의 "다시 시도" 로 왔어도 다음에 할 일은 남은 일을 정하는 것이다.
        if (isCurrent()) this.store.setLockedElsewhere(false);
        throw new Error(t("session.leftoverFirst"));
      }
      if (!isCurrent()) return;
      this.loading = loading;
      const opened = await this.subscribeOrRead(threadId, claim);
      if (!isCurrent()) return await leave(opened);
      if (opened.writerElsewhere) {
        if (!runsElsewhere(this.store.getTranscript()?.turns.at(-1))) this.store.setLockedElsewhere(true);
        throw new Error(WRITER_ELSEWHERE_SEND_ERROR);
      }
      this.setWriterElsewhere(null);
      this.store.setLockedElsewhere(false);
      this.store.setLeftover(null);
      this.nextTurnSettings.observeSnapshot(threadId, opened.model, opened.effort, settingsRevision, opened);
      // 보는 동안 다른 앱이 이어 갔을 수 있다. 읽지 못해도 구독은 되었다.
      await this.readNewTurns(loading).catch(() => undefined);
      if (!isCurrent()) return await leave(opened);
      flush();
      // 새 글까지 읽은 뒤에 보낸다. 그 전에 보내는 것은 이 연결을 기다린다.
      this.viewedThreadId = null;
      if (claim) kept = await this.commitUi(threadId, claim);
    } finally {
      flush();
      if (claim && !kept) await this.releaseUi(claim);
    }
  }

  private setWriterElsewhere(threadId: string | null): void {
    this.writerElsewhereThreadId = threadId;
    this.store.setWriterElsewhere(threadId !== null);
  }

  private usesAgentUi(): boolean {
    return this.canSend() && !this.readOnly && this.agentUi?.enabled() === true && this.bridge.browser?.agent !== undefined;
  }

  /** AI 화면 조작을 쓰는 창이면 이 대화의 등록을 미리 받는다. 구독한 뒤에 `commitUi` 로 확정하고, 쓰지 않으면 놓는다. */
  private async claimUi(threadId: string): Promise<UiRegistrationClaim | null> {
    const agent = this.bridge.browser!.agent!;
    let claim: UiRegistrationClaim | null = null;
    try { claim = await agent.claimUi(threadId); }
    catch (error) { console.warn("AI screen control is unavailable for this conversation", error instanceof Error ? error.message : String(error)); }
    if (!claim || this.agentUi?.enabled()) return claim;
    await this.releaseUi(claim);
    return null;
  }

  private async commitUi(threadId: string, claim: UiRegistrationClaim): Promise<boolean> {
    const generation = this.conversationGeneration;
    const wanted = () => !this.removedThreadIds.has(threadId) && this.agentUi?.enabled() === true;
    if (!wanted()) return false;
    const committed = await this.bridge.browser!.agent!.commitUiClaim(claim.claimId).catch(() => false);
    if (!committed || !wanted() || this.conversationGeneration !== generation) return false;
    const previous = this.uiRegistrationClaims.get(threadId);
    this.uiRegistrationClaims.set(threadId, claim.claimId);
    if (previous) void this.bridge.browser!.agent!.releaseUiClaim(previous).catch(() => undefined);
    return true;
  }

  private async releaseUi(claim: UiRegistrationClaim): Promise<void> {
    await this.bridge.browser!.agent!.releaseUiClaim(claim.claimId).catch(() => undefined);
  }

  private handleServerRequest(method: string, params: unknown, id: JsonRpcId): Promise<unknown> {
    // 제한된 쓰기 세션은 App 이 그 host 에 허락한 승인에만 답한다 (plan 37 §5.3).
    const answers = this.fullWrites() || (this.limitedWrites && this.limitedApprovals.has(method));
    const approval = answers ? toPendingApproval(method, params, id) : null;
    if (!approval) {
      // 조용히 실패하지 않는다: 거절한 요청과 이유를 사용자에게 알린다.
      this.store.notice?.(answers
        ? t("session.refusedUnknown", { method })
        : this.limitedWrites
          ? t("session.refusedLimited", { method })
          : t("session.refusedReadOnly", { method }));
      return Promise.reject(new JsonRpcError(-32601, `Akra Desktop does not handle ${method} yet`));
    }
    this.store.addApproval(approval);
    return new Promise((resolve) => this.approvalAnswers.set(approvalKey(id), { approval, answer: resolve }));
  }

  /** 승인 요청이 다른 곳에서 닫혔다. 화면에서 지우고 응답은 보내지 않는다 (Q-03). */
  private resolveApprovalElsewhere(requestId: JsonRpcId): void {
    const key = approvalKey(requestId);
    const pending = this.approvalAnswers.get(key);
    this.approvalAnswers.delete(key);
    this.store.removeApproval(requestId);
    if (pending) keptAnswers.delete(answerKey(pending.approval));
    pending?.answer(NO_RESPONSE);
  }

  /** MCP hub 쓰기 도구 호출에 답한다 (#2830). 다른 창이 먼저 답했으면 Gateway 가 받지 않는다. 답이 닿기 전에는 요청을 남긴다. */
  async answerMcpWrite(id: string, approve: boolean): Promise<void> {
    await this.client.request(MCP_WRITE_APPROVAL_ANSWER, { id, approve });
    removeMcpWriteApproval(id);
  }

  private dropPendingApprovals(): void {
    if (!this.readOnly) clearMcpWriteApprovals();
    for (const pending of this.approvalAnswers.values()) {
      keptAnswers.delete(answerKey(pending.approval));
      pending.answer(NO_RESPONSE);
    }
    this.approvalAnswers.clear();
    this.store.clearApprovals();
  }

  /** 다음 프레임에 그릴 변경을 지금 반영한다. 뒤에 있던 창은 프레임이 오지 않아 끝난 턴이 아직 기록에 없을 수 있다. */
  catchUp(): void {
    this.batcher.drain();
  }

  /** 스레드를 연다. 이전 스레드는 진행 중인 턴이 없으면 구독을 끝낸다. */
  async openThread(threadId: string): Promise<void> {
    this.leaveOpenThread(threadId);
    this.viewedThreadId = null;
    this.invalidateConversation();
    this.batcher.clear();
    this.store.setOpenThread(threadId);
    await this.resumeOpenThread();
  }

  /** 다른 스레드로 옮기기 전에 이전 스레드의 구독을 끝낸다. 읽기만 한 스레드는 구독하지 않았다. 도는 턴이 있으면 그 턴이 끝난 뒤에 끝낸다. */
  private leaveOpenThread(nextThreadId: string): void {
    const previousId = this.store.getOpenThreadId();
    const previousSubscribed = previousId !== this.viewedThreadId;
    // The Gateway drops an unsubscribed thread's sources, so a saved title source cannot be used again.
    if (previousId && previousId !== nextThreadId) {
      this.titleSources.delete(previousId);
      this.nextTurnQueue.pauseAttached(t("session.queueAttachmentsMoved"));
    }
    if (this.canSend() && previousId && previousSubscribed && previousId !== nextThreadId) {
      if (this.fullWrites()) this.keptLeft.add(previousId);
      if (this.runningTurnId(previousId) === null && !this.hasWork(previousId)) void this.release(previousId);
    }
    if (!previousId || previousId === nextThreadId) return;
    // 떠난 대화의 목록은 구독을 남긴 동안에만 다시 읽는다. 구독이 없으면 아는 것이 없다.
    if (this.connected && this.keptLeft.has(previousId)) leaveRunningCommands(previousId, this.store.getTranscript()?.turns.at(-1));
    else setRunningCommands(previousId, []);
  }

  private connectWork(home: string): void {
    if (this.readOnly || !this.onAkraRoom || !this.connected) return;
    if (home !== this.akraHome) {
      this.akraDraft = { text: "", revision: 0 };
      this.akraHome = home;
    }
    const epoch = this.forkConnectionEpoch;
    const verify = async (dotId: string, roomId: string) => {
      const { dots } = await this.client.requestBounded<{ dots: DotSummary[] }>(DOTS_LIST_METHOD, {}, 25_000);
      if (!this.connected || this.forkConnectionEpoch !== epoch || !dots.some(dot => dot.id === dotId && dot.messagingRoomId === roomId)) {
        throw new Error("Unknown Akra room");
      }
      this.store.setDots(dots);
    };
    const stopWork = connectAkra(this.client, async ({ dotId, roomId }) => {
      await verify(dotId, roomId);
      this.onAkraRoom?.(dotId, roomId);
    }, localStorage, this.akraDraft, async (place) => await this.onAkraTalk?.(place) ?? false);
    const unlinkContext = linkContextSettings(this.client);
    this.stopAkra = () => { stopWork(); unlinkContext(); };
    const active = this.activeAkraRoom?.();
    if (active) {
      void verify(active.dotId, active.roomId).then(() => {
        if (this.activeAkraRoom?.()?.roomId === active.roomId) return this.watchOpenedDotRoom(active.roomId);
      }).catch(() => {
        if (this.forkConnectionEpoch === epoch && this.activeAkraRoom?.()?.roomId === active.roomId) this.store.setDots([]);
      });
    }
  }

  private async initialize(): Promise<void> {
    const settingsEpoch = this.nextTurnSettings.connectionChanged(false);
    const enginesEpoch = this.engineSettings.connectionChanged(false);
    this.client.reset("reconnected");
    // 커널 붙음은 접속마다 따로이다. 대기 중 요청을 정리한 뒤 다시 붙는다.
    this.kernel.connectionChanged(true);
    try {
      const { codexHome } = await this.client.request<InitializeResponse>("initialize", initializeParams(this.clientVersion));
      this.store.clearBlock();
      this.client.notify("initialized");
      // Gateway 가 떴다. 첫 대화를 열기 전에 둘째 접속을 연다.
      void this.history?.().ready();
      // 승인 카드를 띄우는 이 창만 MCP hub 쓰기 승인을 받겠다고 밝힌다 (#2830). 이전 Gateway 는 모르는 method 로 답한다.
      if (!this.readOnly) void this.client.request(MCP_WRITE_APPROVAL_SUBSCRIBE).catch(() => undefined);
      this.nextTurnSettings.connectionChanged(true, settingsEpoch);
      this.engineSettings.connectionChanged(!this.readOnly, enginesEpoch);
      this.connectWork(codexHome);
      const gateway = await this.client.request<GatewayInfo>("akra/gateway/info");
      this.auxiliaryCapabilities = this.readOnly ? undefined : gateway.conversationAuxiliary;
      // 목록을 읽는 동안 온 상태 변경은 목록의 상태보다 새롭다. 따로 모았다가 목록 결과 위에 덮는다.
      const statusChanges = new Map<string, boolean>();
      this.statusChangesWhileListing = statusChanges;
      const generation = ++this.listGeneration;
      this.removedThreadIds.clear();
      this.restoredThreadIds.clear();
      this.renamedThreads.clear();
      this.titleRevisions.clear();
      this.pendingThreadRenames.clear();
      this.titleRevision += 1;
      this.provisionalTitles.clear();
      this.titleSources.clear();
      this.addedThreads.clear();
      this.movedThreads.clear();
      const titleReadRevision = this.titleRevision;
      const threads = await this.listAllThreads(true).finally(() => {
        this.statusChangesWhileListing = null;
      });
      this.store.setSession({
        gateway,
        codexHome: codexHome ?? null,
        versionCheck: checkCodexVersion(GENERATED_CODEX_VERSION, gateway.codexVersion),
        folders: groupThreadsByCwd(this.withLifecycleChanges(threads, titleReadRevision)),
      });
      // 이 창이 아직 구독하지 않은 스레드도 목록의 상태로 진행 중 표시를 채운다.
      this.store.setActiveThreads(activeThreadIds(threads, statusChanges));
      // 원격 호스트는 목록을 한 번만 읽는다 (plan 25 §8).
      if (!this.readOnly) {
        void this.addThreadsFromRolloutScan(generation, titleReadRevision);
        void this.findRunningElsewhere(threads);
        void this.addLoadedCliThreads(generation, titleReadRevision, new Set(threads.map(thread => thread.id)));
        void this.readAccountLimits();
        // 앞 접속에서 연 로그인의 결과는 이 접속에 오지 않는다.
        useCodexLogin.setState({ loginId: null, error: null });
        void this.readCodexLogin();
      } else {
        if (this.bridge.dotCatalog) void this.loadDots();
        this.chatHistory?.connected();
      }
      if (this.store.getOpenThreadId()) {
        await this.resumeOpenThread();
      }
    } catch (error) {
      // 끊겨서 실패한 읽기는 연결 상태가 이미 말한다. 내부 요청의 이름을 보이지 않는다.
      if (this.connected) this.store.setSessionError(errorMessage(error));
    }
  }

  private accountLimitsReading = false;
  private limitResetTimer: ReturnType<typeof setTimeout> | undefined;

  /** 한도가 초기화되면 다시 읽는다. 그러지 않으면 다음 턴까지 옛 사용량이 보인다. */
  private readLimitsAfterReset(): void {
    clearTimeout(this.limitResetTimer);
    const wait = this.connected ? untilLimitReset(useAccountLimits.getState().snapshot) : null;
    if (wait === null) return;
    this.limitResetTimer = setTimeout(() => { if (this.connected) void this.readAccountLimits(); }, wait);
  }

  /** 계정 사용 한도를 읽는다 (#2821). 지원하지 않는 app-server 이면 표시하지 않는다. 읽기 실패는 "알 수 없음" 이다. */
  private async readAccountLimits(/** 읽지 못해도 마지막 값을 둔다. */ keep = false): Promise<boolean> {
    this.accountLimitsReading = true;
    try {
      applyAccountLimitsRead(await this.client.requestBounded(ACCOUNT_LIMITS_READ, { excludeResetCreditDetails: true }, EXPERIMENTAL_TIMEOUT_MS));
      const read = useAccountLimits.getState();
      // 답을 잃은 앞의 초기화가 통했다. 다음에 다 쓴 한도는 새 부탁이다.
      if (read.allowed === true && !limitUsedUp(read.snapshot)) this.limitResetKey = null;
      return read.status === "ready";
    } catch (error) {
      const unsupported = error instanceof JsonRpcError && error.code === -32601;
      // 초기화 뒤의 일시 실패는 곧 다시 읽는다. 그동안은 마지막 값을 둔다.
      if (unsupported || !(keep || limitResetPending(useAccountLimits.getState().snapshot))) setAccountLimitsStatus(unsupported ? "unsupported" : "unavailable");
      return false;
    } finally {
      this.accountLimitsReading = false;
      this.readLimitsAfterReset();
    }
  }

  private limitResetKey: string | null = null;

  /**
   * 계정(`accountId`)의 초기화권 하나로 다 쓴 한도를 지금 초기화한다. 되돌릴 수 없으므로 사람이 확인한 뒤에만 부르고, 보내기 직전에 다시
   * 읽는다: 묻는 동안 계정이 바뀌었거나, 답을 받지 못한 앞의 시도나 다른 창이 이미 풀었을 수 있다.
   */
  async resetLimit(accountId: string | null): Promise<LimitResetOutcome> {
    const method = "account/rateLimitResetCredit/consume";
    this.assertWritable(method);
    if (!await this.readAccountLimits(true)) return "unread";
    const now = useAccountLimits.getState();
    if (now.accountId !== accountId) return "accountChanged";
    if (!limitUsedUp(now.snapshot)) {
      // 답을 잃은 앞의 시도가 풀었을 수 있다. 다음에 다 쓴 한도는 새 부탁이므로 그 열쇠를 다시 쓰지 않는다.
      this.limitResetKey = null;
      return "nothingToReset";
    }
    // 답을 받지 못했으면 다음에도 같은 열쇠로 묻는다. 새 열쇠는 초기화권을 하나 더 쓸 수 있다.
    this.limitResetKey ??= crypto.randomUUID();
    let outcome: LimitResetOutcome;
    try {
      ({ outcome } = await this.client.requestBounded<ConsumeAccountRateLimitResetCreditResponse>(method, { idempotencyKey: this.limitResetKey }, EXPERIMENTAL_TIMEOUT_MS));
    } catch (error) {
      // 답만 잃었으면 같은 계정의 한도가 다시 열려 있다.
      if (!await this.readAccountLimits(true) || !limitReopened(useAccountLimits.getState(), now)) throw error;
      outcome = "reset";
    }
    this.limitResetKey = null;
    await this.readAccountLimits(true);
    return outcome;
  }

  /** 로그인 상태를 읽는다 (plan 57). 토큰을 새로 받게 하지 않는다. 로그인하지 않은 동안 읽지 못한 사용 한도를 다시 읽는다. */
  private async readCodexLogin(/** 계정이 바뀌었을 수 있다. */ changed = false): Promise<void> {
    const before = useCodexLogin.getState().state;
    applyAccountRead(await this.client.request("account/read", { refreshToken: false }).catch(() => undefined));
    if ((changed || before === "out") && useCodexLogin.getState().state === "in") void this.readAccountLimits();
  }

  private configChecks = 0;

  /**
   * 설정 파일을 지금 다시 읽게 한다. 이번에 문제가 없어졌으면 true, 묻지 못했으면 null 이다. `experimentalFeature/list` 는 요청마다
   * 파일을 읽고 오류의 파일과 줄을 준다. `config/read` 는 줄을 주지 않는다.
   */
  async checkConfig(): Promise<boolean | null> {
    const check = ++this.configChecks;
    const found = await this.client.request("experimentalFeature/list", { limit: 1 })
      .then(() => null, (error: unknown) => error instanceof JsonRpcError ? configProblem(error.message) : undefined);
    // 더 새로 확인한 것이 있으면 이 답은 옛 파일의 것이다.
    if (check !== this.configChecks) return false;
    if (found === undefined) return null;
    const repaired = found === null && useConfigProblem.getState().problem !== null;
    useConfigProblem.setState({ problem: found });
    return repaired;
  }

  /** 공식 ChatGPT 로그인을 시작하고 브라우저로 열 주소를 준다. 실패하면 까닭을 상태에 적고 null 이다. 사람이 누를 때만 부른다. */
  async startCodexLogin(): Promise<string | null> {
    try {
      const response = await this.client.request<LoginAccountResponse>("account/login/start", { type: "chatgpt" });
      if (response.type !== "chatgpt" || !isCodexLoginUrl(response.authUrl)) throw new Error(t("session.loginAddress"));
      useCodexLogin.setState({ loginId: response.loginId, error: null });
      return response.authUrl;
    } catch (error) {
      useCodexLogin.setState({ loginId: null, error: t("session.loginStartFailed", { reason: errorMessage(error) }) });
      return null;
    }
  }

  /** 원격 호스트의 dot 목록을 한 번 읽는다. 실패하면(dots 가 없는 호스트 등) 목록을 비운다. 대화 목록은 그대로 보인다. */
  private async loadDots(): Promise<void> {
    try {
      const response = await this.client.request<{ dots: DotSummary[] }>(DOTS_LIST_METHOD);
      this.store.setDots(response.dots);
      // dot 마다 방의 실시간 상태를 본다. 보는 화면이 없어도 본다: 답이 오면 알림과 안 읽음 표시를 만든다.
      // 접속마다 다시 요청한다. 실패해도(이전 Gateway, 접속마다 8개인 한도 등) 대화 읽기는 된다.
      this.watchedDotRooms = new Set();
      void this.dotWatchQueue.run(() => Promise.all(response.dots.map((dot) => dot.messagingRoomId !== null && this.watchDotRoom(dot.messagingRoomId))));
    } catch {
      this.store.setDots([]);
    }
  }

  private async watchDotRoom(roomId: string): Promise<boolean> {
    const watched = this.watchedDotRooms;
    try {
      await this.client.request(DOTS_WATCH_METHOD, { roomId });
      watched.add(roomId);
      return true;
    } catch {
      return false;
    }
  }

  /** 사용자가 연 dot 의 방은 한도를 넘어도 실시간으로 본다: 가장 나중에 보기 시작한 다른 방 하나를 놓는다. */
  watchOpenedDotRoom(roomId: string): Promise<void> {
    return this.dotWatchQueue.run(async () => {
      const watched = this.watchedDotRooms;
      if (!this.connected || watched.has(roomId) || (await this.watchDotRoom(roomId))) return;
      const released = [...watched].at(-1);
      if (released === undefined) return;
      await this.client.request(DOTS_UNWATCH_METHOD, { roomId: released }).catch(() => undefined);
      watched.delete(released);
      if (await this.watchDotRoom(roomId)) {
        this.store.applyDotLive({ roomId: released, connected: false, working: false, activityLabel: null, usingComputer: false });
      } else {
        // 한도가 아닌 까닭으로 거절되었다. 놓은 방을 다시 본다.
        await this.watchDotRoom(released);
      }
    });
  }

  /** 목록에 없던 대화를 더한다. 터미널의 Claude 대화는 알림 없이 생긴다 (plan 17 R7 C4). */
  async reloadThreads(): Promise<void> {
    if (this.connected) await this.addThreadsFromRolloutScan(this.listGeneration, this.titleRevision);
  }

  /**
   * Codex 앱이나 터미널이 새로 만들거나 이어 간 대화를 목록에 더한다. 그쪽은 다른 app-server 라서 이 접속에 알림이 오지 않는다.
   * 최근 순서의 첫 쪽을 상태 DB 에서만 읽는다. shortcut: 그 사이에 바뀐 대화가 한 쪽보다 많으면 나머지는 다시 연결할 때 읽는다.
   */
  async addRecentThreads(): Promise<void> {
    if (!this.connected || this.readOnly || this.statusChangesWhileListing || this.readingRecent) return;
    const generation = this.listGeneration, titleReadRevision = this.titleRevision, archivedBefore = new Set(this.removedThreadIds), sectionRevision = this.sectionRevision;
    this.readingRecent = true;
    this.endedWhileListing.clear();
    try {
      const { data, readStates } = await this.client.requestBounded<ListedThreads>("thread/list",
        { limit: THREAD_LIST_LIMIT, sortKey: "updated_at", useStateDbOnly: true }, RECENT_READ_TIMEOUT_MS);
      if (generation !== this.listGeneration || !this.connected) return;
      this.syncReceipts(readStates);
      for (const thread of data) this.rememberLoaded(thread.id, thread.status?.type);
      // 서버가 보관한 뒤에 물은 목록에 있으면 다른 앱이 보관을 푼 것이다. 읽는 동안 보관한 것은 그대로 뺀다.
      for (const { id } of data) if (archivedBefore.has(id)) this.removedThreadIds.delete(id);
      const changed = data.filter((thread) => {
        const listed = this.store.getWorkspaceThread(thread.id);
        return !listed || lastUsedAt(thread) > listed.updatedAt || (thread.name?.trim() && thread.name !== listed.title);
      });
      if (changed.length > 0) this.store.mergeFolders(groupThreadsByCwd(this.withLifecycleChanges(changed, titleReadRevision)));
      // 묻는 동안 여기서 고정을 바꿨으면 이 목록의 고정은 옛것이다. 다음 목록에서 읽는다.
      if (sectionRevision === this.sectionRevision) for (const thread of data) {
        const listed = this.store.getWorkspaceThread(thread.id), section = sectionOf(thread);
        if (listed && section !== undefined && section !== listed.section) this.recordSection(thread.id, section);
      }
      await this.findRunningElsewhere(data);
    } catch {
      // 지금 목록은 그대로 보인다. 다음에 돌아올 때 다시 읽는다.
    } finally {
      this.readingRecent = false;
    }
  }

  /**
   * 다른 앱이 지금 돌리는 스레드를 찾는다. 도는 턴은 `updatedAt` 을 계속 바꾼다. 이 접속이 열지 않았고 방금 바뀐 것만 마지막 턴을 묻는다.
   * shortcut: 10분 넘게 아무것도 적지 않는 턴은 끝난 것으로 본다. 그 앱이 죽은 턴이 계속 도는 것으로 보이지 않게 한다.
   */
  private async findRunningElsewhere(threads: readonly Thread[]): Promise<void> {
    const since = Date.now() / 1000 - ELSEWHERE_QUIET_S;
    const recent = (thread: Thread) => thread.updatedAt >= since && thread.status.type === "notLoaded";
    const listed = new Map(threads.map((thread) => [thread.id, thread]));
    const ids = new Set([...this.store.getElsewhereThreadIds(), ...threads.filter(recent).map(({ id }) => id)]);
    // 읽지 못한 스레드는 적지 않는다. 전에 알던 것이 그대로 남는다.
    await Promise.all([...ids].map((id) => this.askElsewhere(id, async () => {
      const thread = listed.get(id) ?? await this.readUnlisted(id);
      return thread !== null && recent(thread) ? this.readLastTurnState(id) : undefined;
    }).catch(() => undefined)));
  }

  /** 도는 것으로 알던 스레드가 최근 목록에 없다. 다른 앱이 보관했거나 오래된 것이다. 서버가 모르는 스레드이면 null 이다. */
  private async readUnlisted(threadId: string): Promise<Thread | null> {
    try {
      return (await this.client.requestBounded<ThreadReadResponse>("thread/read", { threadId, includeTurns: false }, RECENT_READ_TIMEOUT_MS)).thread;
    } catch (error) {
      // 없는 스레드의 답은 -32600 이다. 일시 오류이면 던져서 전에 알던 표시를 남긴다.
      if (error instanceof JsonRpcError && error.code === -32600) return null;
      throw error;
    }
  }

  /** 그 대화가 있는지 묻는다. 답을 받지 못하면 던진다. */
  async hasThread(threadId: string): Promise<boolean> {
    return await this.readUnlisted(threadId) !== null;
  }

  /**
   * 한 스레드의 마지막 턴을 물어서, 다른 앱에서 도는지와 끝난 때를 바로 적는다. 목록과 화면의 따라 읽기가 함께 묻는다. 나중에 물은 것이
   * 있으면 앞의 답은 버린다.
   */
  private async askElsewhere(threadId: string, ask: () => Promise<Pick<ProtocolTurn, "status" | "startedAt" | "durationMs"> | undefined>): Promise<void> {
    const generation = this.listGeneration, asked = Symbol();
    this.elsewhereAsks.set(threadId, asked);
    const last = await ask();
    const endedAt = last?.startedAt && last.durationMs ? Math.floor(last.startedAt + last.durationMs / 1_000) : null;
    if (generation === this.listGeneration && this.connected && this.elsewhereAsks.get(threadId) === asked) this.store.setElsewhere(threadId, runsElsewhere(last), endedAt);
  }

  private async readLastTurnState(threadId: string): Promise<ProtocolTurn | undefined> {
    const { data } = await this.client.requestBounded<ThreadTurnsListResponse>("thread/turns/list", { threadId, limit: 1, sortDirection: "desc", itemsView: "notLoaded" }, RECENT_READ_TIMEOUT_MS);
    return data[0];
  }

  private syncReceipts(states: ListedThreads["readStates"]): void {
    if (this.readOnly) return;
    const { unread, read } = this.receipts.changes(states);
    if (unread.length + read.length > 0) this.store.syncUnread(unread, read.filter((id) => !this.endedWhileListing.has(id)));
  }

  /**
   * 사용자가 이 턴의 끝까지 보았다. 지금의 읽음 기록을 물어서 적는다. 화면이 옛 기록일 수 있으므로, 기록을 받은 뒤에도 그 턴이
   * 마지막 턴이고 상태가 같을 때만 적는다. 그 사이에 나온 결과를 읽었다고 하지 않는다. Codex 에도 적어서 Codex 앱의 표시를 지운다.
   * 묻고 적는 사이에 기록이 바뀌었으면 서버가 거절한다.
   */
  async markSeen(threadId: string, turn: Pick<ProtocolTurn, "id" | "status">): Promise<void> {
    if (this.receipts.known && this.connected) await this.writeReceipt(threadId, () => this.writeSeen(threadId, turn));
  }

  /** 같은 대화의 읽음과 읽지 않음은 사람이 한 차례대로 적는다. 늦게 온 앞의 것이 나중에 한 일을 뒤집지 않게 한다. */
  private async writeReceipt(threadId: string, write: () => Promise<void>): Promise<void> {
    const before = this.receiptWrites.get(threadId);
    const written = before ? before.then(write) : write();
    const settled = written.catch(() => undefined);
    this.receiptWrites.set(threadId, settled);
    try {
      await written;
    } finally {
      if (this.receiptWrites.get(threadId) === settled) this.receiptWrites.delete(threadId);
    }
  }

  private async writeSeen(threadId: string, turn: Pick<ProtocolTurn, "id" | "status">): Promise<void> {
    const { readState } = await this.client.request<ThreadReadResponse & { readState?: ReadState | null }>("thread/read", { threadId, includeTurns: false });
    if (!readState || readState.firstUnread === null) return;
    const last = await this.readLastTurnState(threadId);
    if (last?.id !== turn.id || last.status !== turn.status) return;
    this.receipts.seen(threadId, readState.revision);
    const history = this.history?.();
    if (history && await history.ready()) await history.request("thread/readState/update", { threadId, operation: { type: "read" }, expectedRevision: readState.revision });
  }

  /** 턴이 끝난 뒤에도 이 스레드에서 도는 명령이다. 이 Codex 가 모르는 요청이거나 이 서버에 없는 스레드이면 `JsonRpcError` 로 던진다. */
  async runningCommands(threadId: string): Promise<RunningCommand[]> {
    return (await this.askExperimental<{ data: RunningCommand[] }>("thread/backgroundTerminals/list", { threadId, limit: 100 })).data;
  }

  /** 실험 접속에 묻는다. 답이 오지 않는 요청이 그다음 일을 막지 않게 한다. */
  private async askExperimental<T>(method: string, params: unknown): Promise<T> {
    const history = this.history?.();
    if (!history || !(await history.ready())) throw new Error(t("session.gatewayClosed"));
    return within(EXPERIMENTAL_TIMEOUT_MS, history.request<T>(method, params), method);
  }

  /** 도는 명령을 멈춘다. 서버는 이미 끝난 명령에도 `terminated: false` 로 답한다. 그래서 아직 도는지 다시 읽는다. */
  async stopCommand(threadId: string, processId: string): Promise<void> {
    const { terminated } = await this.askExperimental<{ terminated: boolean }>("thread/backgroundTerminals/terminate", { threadId, processId });
    if (!terminated && (await this.runningCommands(threadId)).some((command) => command.processId === processId)) throw new Error(t("session.commandStillRuns"));
  }

  /** 사람이 읽지 않음으로 표시했다. Codex 에도 적어서 Codex 앱에서도 보이게 한다. 적지 못하는 Codex 이면 이 PC 의 표시만 남는다. */
  async markUnread(threadId: string): Promise<void> {
    if (this.receipts.known && this.connected) await this.writeReceipt(threadId, () => this.writeUnread(threadId));
  }

  private async writeUnread(threadId: string): Promise<void> {
    const { readState } = await this.client.request<ThreadReadResponse & { readState?: ReadState | null }>("thread/read", { threadId, includeTurns: false });
    if (!readState) return;
    if (readState.firstUnread === null) {
      const history = this.history?.();
      if (!history || !(await history.ready())) return;
      await history.request("thread/readState/update", { threadId, operation: { type: "unread" }, expectedRevision: readState.revision });
    } else this.receipts.forget(threadId);
    // 적기 전에 물은 목록이 늦게 와서 방금 붙인 표시를 지우지 않게 한다.
    this.endedWhileListing.add(threadId);
    // 다음 목록을 읽기 전에 그쪽에서 읽을 수 있다. 적은 때부터 함께 쓰는 표시이다.
    this.store.shareUnread(threadId);
  }

  async reloadChats(): Promise<void> {
    if (this.connected) await this.chatHistory?.reload();
  }

  async readChat(id: string): Promise<void> {
    if (!this.connected) {
      this.chatHistory?.invalidate(GATEWAY_OFFLINE);
      return;
    }
    await this.chatHistory?.read(id);
  }

  /**
   * 상태 DB 에 아직 반영되지 않은 스레드를 rollout 전체 검사로 찾아 사이드바에 더한다. 화면은 상태 DB 목록으로
   * 먼저 보여 준다. 2026-11-06 실측 (rollout 1,465개, 18 GB): 상태 DB 67ms, 전체 검사 27s. 검사 중에는 스레드
   * 열기가 0.8s 에서 3.4s 로 느려진다.
   */
  private async addThreadsFromRolloutScan(generation: number, titleReadRevision: number): Promise<void> {
    try {
      const threads = await this.listAllThreads(false);
      if (generation === this.listGeneration && this.connected) {
        this.store.mergeFolders(groupThreadsByCwd(this.withLifecycleChanges(threads, titleReadRevision)));
      }
    } catch {
      // 상태 DB 목록은 이미 보인다. 접속이 끊겨서 실패했으면 다시 연결할 때 다시 검사한다.
    }
  }

  /** Codex omits empty CLI conversations from its saved history listing. */
  private async addLoadedCliThreads(generation: number, titleReadRevision: number, listed: ReadonlySet<string>): Promise<void> {
    try {
      const { data } = await this.client.request<ThreadLoadedListResponse>("thread/loaded/list", { limit: 50 });
      const ids = [...new Set(data)].slice(0, 50).filter(id => !listed.has(id));
      for (let offset = 0; offset < ids.length; offset += 8) {
        if (generation !== this.listGeneration || !this.connected) return;
        const batch = await Promise.all(ids.slice(offset, offset + 8).map(async id => {
          const thread = await this.readThread(id).catch(() => null);
          return thread?.id === id && isCliEmptyThread(thread) ? thread : null;
        }));
        if (generation !== this.listGeneration || !this.connected) return;
        const threads = batch.filter((thread): thread is Thread => thread !== null && !this.removedThreadIds.has(thread.id));
        for (const thread of threads) {
          if (!this.addedThreads.has(thread.id)) this.addedThreads.set(thread.id, thread);
        }
        if (threads.length) this.store.mergeFolders(groupThreadsByCwd(this.withLifecycleChanges(threads, titleReadRevision)));
      }
    } catch {
      // Older upstreams can omit the loaded-thread API.
    }
  }

  /**
   * `nextCursor` 를 따라 모든 페이지를 읽는다. 첫 페이지만 쓰면 오래된 작업 폴더가 목록에서 빠진다.
   * stateDbOnly 이면 rollout 파일을 검사하지 않고 상태 DB 만 읽는다.
   */
  private async listAllThreads(stateDbOnly: boolean): Promise<Thread[]> {
    const threads: Thread[] = [];
    let cursor: string | null = null;
    if (stateDbOnly) this.endedWhileListing.clear();
    for (let page = 0; page < THREAD_LIST_MAX_PAGES; page += 1) {
      const response: ListedThreads = await this.client.request<ListedThreads>("thread/list", {
        limit: THREAD_LIST_LIMIT,
        useStateDbOnly: stateDbOnly,
        ...(cursor ? { cursor } : {}),
      });
      // 전체 검사는 수십 초가 걸려서 그 사이에 읽은 대화의 옛 기록을 준다.
      if (stateDbOnly) {
        this.syncReceipts(response.readStates);
        for (const thread of response.data) this.rememberLoaded(thread.id, thread.status?.type);
      }
      threads.push(...response.data);
      cursor = response.nextCursor;
      if (!cursor) {
        break;
      }
    }
    return threads;
  }

  private invalidatePrediction(): void { this.predictionTurn = null; this.nextPrompt.invalidate(); }

  canPredict(threadId: string, turnId: string, source?: PromptSource): boolean {
    const current = this.store.getTranscript();
    const supported = source?.native === undefined
      ? !this.readOnly && this.auxiliaryCapabilities?.nextPrompt === true : this.readOnly && this.canSend();
    return supported && this.connected && !this.loading
      && this.store.getOpenThreadId() === threadId && this.writerElsewhereThreadId !== threadId
      && current?.threadId === threadId && current.turns.at(-1)?.id === turnId && current.turns.at(-1)?.status === "completed"
      && (!source || matchesPromptSource(source, threadId, current.turns.at(-1)))
      && this.approvalAnswers.size === 0 && !this.compaction.isBlocking(threadId)
      && !this.isTurnSubmissionPending(threadId) && this.nextTurnQueue.snapshot(threadId).items.length === 0;
  }

  /** Claude 의 제안만 쓴다. 이 host 에는 `akra/auxiliary/generate` 를 보내지 않으므로 후보는 하나이다. */
  private offerNativePrompt(threadId: string, params: unknown): void {
    if (this.loading) return;
    this.batcher.drain();
    const { turnId, suggestion } = params as { turnId?: unknown; suggestion?: unknown };
    const last = this.store.getTranscript()?.turns.at(-1);
    const asked = last?.items.find((item) => item.type === "userMessage");
    const input = asked?.type === "userMessage" ? asked.content[0] : undefined;
    if (typeof suggestion !== "string" || !last || last.id !== turnId || input?.type !== "text") return;
    const source = completedPromptSource(threadId, last, input.text, suggestion);
    if (source && this.canPredict(threadId, last.id, source)) this.nextPrompt.offer(source);
  }

  private invalidateConversation(): number {
    this.invalidatePrediction();
    this.acknowledgedTurnStarts.clear();
    this.loading = null;
    const generation = ++this.conversationGeneration;
    this.nextTurnQueue.wake();
    return generation;
  }

  /** `alreadyOpened` 는 이미 구독한 스레드(예: 방금 분기한 대화)이다. 그때는 resume 하지 않고 턴만 읽는다. */
  private resumeOpenThread(alreadyOpened?: OpenedThread): Promise<void> {
    return this.opening = this.readOpenThread(alreadyOpened);
  }

  private async readOpenThread(alreadyOpened?: OpenedThread): Promise<void> {
    const generation = this.invalidateConversation();
    const threadId = this.store.getOpenThreadId();
    if (!threadId || !this.connected) {
      return;
    }
    // 창이 숨어 있으면 끊기기 전의 알림이 프레임을 기다린다. 다시 읽는 기록에 이미 있으므로 버린다.
    this.batcher.clear();
    this.isolatedWorkspace.beginResume(threadId);
    const settingsRevision = this.nextTurnSettings.snapshot(threadId).currentRevision;
    const titleReadRevision = this.titleRevision;
    // 요청마다 버퍼를 따로 둔다. 빠르게 스레드를 바꿔 resume 이 겹쳐도 먼저 끝난 요청이 다음 요청의 버퍼를 지우지 않는다.
    const loading: ResumeLoading = { threadId, buffer: [] };
    this.loading = loading;
    // Thread ids can repeat in an A → B → A navigation, so compare this request's identity too.
    const isCurrent = () => this.conversationGeneration === generation && this.loading === loading && this.store.getOpenThreadId() === threadId;
    let uiClaim: UiRegistrationClaim | null = null;
    let retainedUiClaim = false;
    try {
      const viewed = alreadyOpened || this.readOnly || !this.unloaded.has(threadId) ? null : await this.readUnloaded(threadId);
      if (!isCurrent()) return;
      if (!alreadyOpened && !viewed && this.usesAgentUi()) uiClaim = await this.claimUi(threadId);
      if (!isCurrent()) return;
      const candidate = !this.readOnly && !alreadyOpened && this.addedThreads.get(threadId);
      if (candidate && isCliEmptyThread(candidate)) {
        // Empty CLI threads have no materialized history; only metadata can be read before the first message.
        const thread = await this.readThread(threadId);
        if (!isCurrent()) return;
        if (thread.id !== threadId || thread.cwd !== candidate.cwd) throw new Error(t("session.folderChanged"));
      }
      // 긴 스레드의 전체 resume 은 수십 MB 가 된다. 턴 없이 구독만 하고 최근 턴부터 페이지로 읽는다.
      // 허락 전 원격 호스트는 구독하지 않고 thread/read 로 한 번만 읽는다. 허락하면 로컬과 같이 thread/resume 으로
      // 구독해 실시간으로 받는다 (plan 25 "세션 한 번 허용").
      const opened = alreadyOpened ?? viewed ?? (this.canSend() ? await this.subscribeOrRead(threadId, uiClaim) : { thread: await this.readThread(threadId), writerElsewhere: false });
      if (!isCurrent()) {
        return;
      }
      this.isolatedWorkspace.completeResume(threadId, opened.thread);
      // thread/list 는 분기 계보를 생략할 수 있다. 재연결/재시작 뒤 실제로 연 대화의 서버 응답으로 복원한다.
      if (opened.thread.id === threadId && opened.thread.forkedFromId && !this.removedThreadIds.has(threadId)) {
        this.store.mergeFolders(groupThreadsByCwd([opened.thread]));
      }
      if (uiClaim && opened.writerElsewhere) {
        await this.releaseUi(uiClaim);
        uiClaim = null;
        if (!isCurrent()) return;
      }
      this.setWriterElsewhere(opened.writerElsewhere ? threadId : null);
      this.viewedThreadId = viewed || opened.writerElsewhere ? threadId : null;
      if (this.viewedThreadId) this.followed = { threadId, updatedAt: opened.thread.updatedAt, at: Date.now() / 1000 };
      this.nextTurnSettings.observeSnapshot(threadId, opened.model ?? opened.thread.model,
        opened.effort ?? opened.thread.reasoningEffort, settingsRevision, opened);
      if (opened.writerElsewhere) this.provisionalTitles.forget(threadId);
      let transcript = transcriptFromThread({ ...opened.thread, preview: this.provisionalTitles.preview(threadId, null, opened.thread.preview) });
      // 서버가 턴을 함께 보냈으면(예: 녹화 재생) 그대로 쓴다.
      if (transcript.turns.length === 0) {
        const page = await this.readTurnPage(threadId, null).catch((error: unknown) => {
          // 창의 접속은 남고 둘째 접속만 끊겼으면, 창의 접속으로 요약을 읽는다.
          if (!this.history || !this.connected || !isCurrent() || this.pageDrops.has(threadId) || error instanceof JsonRpcError) throw error;
          this.pageDrops.set(threadId, 1);
          return this.readTurnPage(threadId, null);
        });
        if (!isCurrent()) {
          return;
        }
        transcript = { ...prependOlderTurns(transcript, page.data, page.nextCursor), ...(this.pageDrops.has(threadId) ? { summaryOnly: true } : {}) };
      }
      // Reconcile the authoritative name only after the complete resume is still current.
      const summary = this.store.getWorkspaceThread(threadId);
      // Recovery of a missing fork origin must not overwrite a newer sidebar title
      // with metadata from an older thread/read or thread/resume response.
      const olderThanSummary = summary !== undefined && (summary.titleAt ?? summary.updatedAt) > opened.thread.updatedAt;
      if (opened.thread.id === threadId && !olderThanSummary) this.observeThreadName(opened.thread, titleReadRevision);
      const title = this.renamedThreads.get(threadId) ?? (olderThanSummary ? summary.title : undefined);
      if (uiClaim && opened.thread.id === threadId) retainedUiClaim = await this.commitUi(threadId, uiClaim);
      if (!isCurrent()) return;
      // 다른 앱이 지금 턴을 돌리고 있다. 보낼 수 없으므로 잠금 카드를 보인다.
      if (viewed && viewed.thread.updatedAt >= Date.now() / 1000 - ELSEWHERE_QUIET_S && runsElsewhere(transcript.turns.at(-1))) this.setWriterElsewhere(threadId);
      const loaded = applyNotifications(transcript, loading.buffer);
      // A title candidate or an authoritative name may arrive while history/claim
      // completion is pending. Reconcile at the actual projection commit.
      const authoritative = this.renamedThreads.get(threadId)
        ?? (opened.thread.name?.trim() ? title ?? opened.thread.name : undefined);
      const resolvedTitle = authoritative ?? this.provisionalTitles.candidate(threadId) ?? title;
      this.store.setTranscript(resolvedTitle === undefined ? loaded : { ...loaded, title: resolvedTitle });
      if (viewed) void this.findLeftover(threadId);
      if (!this.readOnly) void this.readCodexGoal(threadId);
    } catch (error) {
      if (isCurrent()) {
        this.store.setTranscript(null, errorMessage(error));
      }
    } finally {
      if (uiClaim && !retainedUiClaim) await this.releaseUi(uiClaim);
      if (this.loading === loading) {
        this.loading = null;
        this.nextTurnQueue.wake();
      }
    }
  }

  /**
   * 아무도 열지 않은 대화는 읽기만 한다. 구독하면 app-server 가 쓰기 잠금을 잡아서, 여기서 보기만 해도 Codex 앱과 터미널이 그 대화를 잇지
   * 못한다. 떠난 뒤에도 1분을 더 잡는다.
   */
  private async readUnloaded(threadId: string): Promise<OpenedThread | null> {
    const thread = await this.readThread(threadId).catch(() => null);
    return thread?.id === threadId && thread.status.type === "notLoaded" ? { thread, writerElsewhere: false } : null;
  }

  private rememberLoaded(threadId: string, status: ThreadStatus["type"] | undefined): void {
    if (status === "notLoaded") this.unloaded.add(threadId);
    else this.unloaded.delete(threadId);
  }

  /** 구독해서 연다. 다른 Codex 프로세스가 쓰기 잠금을 가지고 있으면 구독하지 않고 읽기만 한다. */
  private async subscribeOrRead(threadId: string, registration: BrowserRegistration | null = null): Promise<OpenedThread> {
    try {
      const response = await this.client.request<ThreadResumeResponse>("thread/resume", { threadId, excludeTurns: true,
        ...(registration ? { config: agentToolConfig(registration) } : {}) });
      return { thread: response.thread, writerElsewhere: false, model: response.model, effort: response.reasoningEffort,
        approvalPolicy: response.approvalPolicy, sandbox: response.sandbox, collaborationMode: response.collaborationMode };
    } catch (error) {
      if (!(error instanceof JsonRpcError && WRITER_ELSEWHERE_ERROR.test(error.message))) {
        throw error;
      }
      return { thread: await this.readThread(threadId), writerElsewhere: true };
    }
  }

  /** 목록 결과에 이 접속 중 생기거나 보관을 푼 스레드를 더하고, 보관·삭제된 스레드를 빼고, 바뀐 제목을 넣는다. */
  private withLifecycleChanges(threads: readonly Thread[], titleReadRevision: number): Thread[] {
    for (const thread of threads) this.observeThreadName(thread, titleReadRevision);
    return [...threads, ...this.addedThreads.values()]
      .filter((thread) => !this.removedThreadIds.has(thread.id))
      .map((thread) => {
        const name = this.renamedThreads.get(thread.id);
        const observed = name ?? thread.name;
        const branch = this.isolatedWorkspace.branchFor(thread);
        const section = this.movedThreads.get(thread.id);
        return { ...thread, ...(section === undefined ? {} : { section: section === null ? null : { id: section, name: "", appearance: null } }), ...(branch && !thread.gitInfo?.branch
          ? { gitInfo: { sha: null, originUrl: null, ...thread.gitInfo, branch } } : {}),
          name: observed, preview: this.provisionalTitles.preview(thread.id, observed, thread.preview) };
      });
  }

  private advanceTitleRevision(threadId: string): number {
    const revision = ++this.titleRevision;
    this.titleRevisions.set(threadId, revision);
    return revision;
  }

  private recordThreadName(threadId: string, name: string): void {
    this.advanceTitleRevision(threadId);
    this.provisionalTitles.forget(threadId);
    this.renamedThreads.set(threadId, name);
    this.store.renameThread(threadId, name);
    this.store.updateTranscript(current => current.threadId === threadId ? { ...current, title: name } : current);
  }

  private observeThreadName(thread: Thread, readRevision: number): void {
    if (!thread.name?.trim() || this.removedThreadIds.has(thread.id)
        || this.pendingThreadRenames.has(thread.id)
        || (this.titleRevisions.get(thread.id) ?? 0) > readRevision) return;
    this.recordThreadName(thread.id, thread.name);
  }

  /** 다른 곳에서 보관을 푼 스레드를 읽어 사이드바에 다시 넣는다. 알림에는 스레드 id 만 있다. */
  private async addUnarchivedThread(threadId: string): Promise<void> {
    try {
      const thread = await this.readThread(threadId);
      // 읽는 동안 다시 보관했으면 넣지 않는다.
      if (this.removedThreadIds.has(threadId)) return;
      this.addedThreads.set(threadId, thread);
      this.store.mergeFolders(groupThreadsByCwd([thread]));
    } catch {
      // 다시 연결할 때 읽는 목록이 채운다.
    }
  }

  async readThread(threadId: string): Promise<Thread> {
    const response = await this.client.request<ThreadReadResponse>("thread/read", { threadId, includeTurns: false });
    return response.thread;
  }

  /** 서버가 열고 있는 스레드이다. Claude host 는 터미널에서 연 대화와 그 상태를 함께 준다. */
  readLoaded(): Promise<unknown> {
    return this.client.request("thread/loaded/list", { limit: 50 });
  }

  /** 대화의 글에서 찾는다. Claude host 만 이 접속에서 답한다. Codex 는 따로 연 접속에서 찾는다 (`experimentalConnection.ts`). */
  async searchThreads(searchTerm: string): Promise<ThreadSearchResult[]> {
    const answer = await this.client.requestBounded<{ data: ThreadSearchResult[] }>("thread/search", { searchTerm, limit: 20, sortKey: "updated_at" }, 15_000);
    return answer.data;
  }

  /** Read only the failed turn identified by the kernel item, without opening or subscribing to its thread. */
  async readAttentionFailure(threadId: string, turnId: string): Promise<AttentionFailure | null> {
    if (this.readOnly || !this.connected) return null;
    const epoch = this.forkConnectionEpoch;
    const current = () => this.connected && epoch === this.forkConnectionEpoch && !this.removedThreadIds.has(threadId);
    const saved = this.store.getTranscript();
    const localTurn = saved?.threadId === threadId ? saved.turns.find(turn => turn.id === turnId) : undefined;
    if (saved && localTurn && current()) return failedTurnDetails(threadId, saved.cwd, localTurn, localTurn.errorMessage);
    const thread = await this.readThread(threadId);
    if (!current() || thread.id !== threadId || !thread.cwd) return null;
    let cursor: string | null = null;
    for (let pageIndex = 0; pageIndex < 5; pageIndex++) {
      const page = await this.readTurnPage(threadId, cursor);
      if (!current()) return null;
      const turn = page.data.find(candidate => candidate.id === turnId);
      if (turn) return failedTurnDetails(threadId, thread.cwd, turn, turnErrorText(turn.error));
      if (!page.nextCursor || page.nextCursor === cursor) return null;
      cursor = page.nextCursor;
    }
    return null;
  }

  /** 하위 작업의 마지막 턴을 요약(부탁과 마지막 글)으로 읽는다. 그 대화를 열거나 구독하지 않는다. */
  async readLastTurn(threadId: string): Promise<ProtocolTurn | null> {
    const page = await this.client.request<ThreadTurnsListResponse>("thread/turns/list", { threadId, limit: 1, sortDirection: "desc", itemsView: "summary" });
    return page.data[0] ?? null;
  }

  private listTurns(params: TurnPageParams, itemsView: TurnItemsView): Promise<ThreadTurnsListResponse> {
    return this.client.request<ThreadTurnsListResponse>("thread/turns/list", { ...params, sortDirection: "desc", itemsView });
  }

  /** 턴과 그 아이템을 읽는다. 둘째 접속이 있으면 그림 없이 읽는다. `known` 은 이미 읽은 마지막 턴이다. */
  private readWholeTurns(params: TurnPageParams, known?: TurnView): Promise<ThreadTurnsListResponse> {
    const history = this.history?.();
    if (!history) return this.listTurns(params, "full");
    const generation = this.conversationGeneration;
    return history.ready().then((ready) => ready
      ? readTurns(history.request, params, () => this.conversationGeneration === generation, known) : this.listTurns(params, "full"));
  }

  /** 기록에서 번호만 받은 그림을 읽는다. */
  readImage(threadId: string, image: ThreadImageRef): Promise<string> {
    const history = this.history?.();
    // 끊긴 접속에 보낸 요청에는 답이 오지 않는다.
    return Promise.resolve(history?.ready()).then((ready) => {
      if (!history || !ready) throw new Error(t("session.noImageConnection"));
      return readThreadImage(history.request, threadId, image);
    });
  }

  /** 열린 스레드의 이전 턴을 한 페이지 더 읽어 앞에 붙인다. */
  async loadOlderTurns(): Promise<void> {
    const transcript = this.store.getTranscript();
    const cursor = transcript?.olderTurnsCursor;
    const generation = this.conversationGeneration;
    if (!transcript || !cursor || this.loading !== null) {
      return;
    }
    const page = await this.readTurnPage(transcript.threadId, cursor);
    // 같은 세대의 현재 transcript에 병합한다. 같은 커서의 늦은 중복 응답은 적용하지 않는다.
    if (this.conversationGeneration === generation && this.store.getOpenThreadId() === transcript.threadId) {
      this.store.updateTranscript((current) =>
        current.threadId === transcript.threadId && current.olderTurnsCursor === cursor
          ? prependOlderTurns(current, page.data, page.nextCursor)
          : current);
    }
  }

  /** 다른 프로그램이 이어 가는 대화의 새 글을 읽는다. 대화를 다시 열지 않으므로 화면의 자리와 펼친 것이 남는다. */
  async readNewTurns(loading: ResumeLoading | null = null): Promise<void> {
    const transcript = this.store.getTranscript();
    const generation = this.conversationGeneration;
    if (!transcript || transcript.summaryOnly || this.loading !== loading) return;
    const { threadId } = transcript;
    const read = ++this.newTurnsRead;
    const page = await this.readWholeTurns({ threadId, limit: 2 }, transcript.turns.at(-1));
    const current = this.store.getTranscript();
    if (this.conversationGeneration !== generation || this.newTurnsRead !== read || current?.threadId !== threadId) return;
    const next = appendNewerTurns(current, page.data);
    if (next) {
      this.store.updateTranscript(() => next);
      return;
    }
    // 그 사이에 턴이 여러 개 지나갔다. 최근 쪽을 다 읽은 뒤에 바꾼다. 읽지 못하면 지금 글이 그대로 남는다.
    const latest = await this.readTurnPage(threadId, null);
    if (this.conversationGeneration !== generation || this.newTurnsRead !== read) return;
    this.store.updateTranscript((shown) => shown.threadId === threadId ? prependOlderTurns({ ...shown, turns: [] }, latest.data, latest.nextCursor) : shown);
  }

  /**
   * 다른 앱이 쓰는 대화의 기록이 바뀌었으면 새 글을 읽는다. 알림이 오지 않으므로 화면이 되풀이해서 부른다. 쓰는 앱은 도는 동안
   * `updatedAt` 을 몇 초마다 새로 쓴다. 단위가 초라서, 읽은 때와 같은 초에 바뀐 기록은 한 번 더 읽는다.
   */
  async followOtherWriter(): Promise<void> {
    const threadId = this.viewedThreadId;
    if (!threadId || !this.connected || !this.store.getTranscript()) return;
    // 읽는 동안 다른 대화로 옮겼으면 그 대화의 기록을 건드리지 않는다. 이 대화에 연결했으면 알림이 오므로 이 답으로 판단하지 않는다.
    const generation = this.conversationGeneration;
    const isFollowing = () => this.conversationGeneration === generation && this.viewedThreadId === threadId && this.loading === null;
    const { updatedAt } = await this.readThread(threadId);
    if (!isFollowing()) return;
    const read = this.followed;
    if (read?.threadId === threadId && read.updatedAt === updatedAt && read.at > updatedAt + 1) return;
    const at = Date.now() / 1000;
    await this.askElsewhere(threadId, async () => {
      await this.readNewTurns();
      if (!isFollowing()) throw new Error(t("session.movedOrConnected"));
      this.followed = { threadId, updatedAt, at };
      const last = this.store.getTranscript()?.turns.at(-1);
      // 턴이 끝나면 다시 쓸 수 있는지는 글을 쓰기 시작할 때 안다.
      if (this.viewedThreadId === threadId) this.setWriterElsewhere(runsElsewhere(last) ? threadId : null);
      // 그 앱이 예약한 말을 보냈거나 목표를 끝냈을 수 있다.
      void this.findLeftover(threadId);
      return last;
    });
  }

  /** 요약만 읽은 대화를 처음부터 모두 읽는다. 다시 끊기면 요약으로 돌아온다. */
  readWholeThread(): Promise<void> {
    const threadId = this.store.getOpenThreadId();
    if (threadId) this.pageDrops.delete(threadId);
    return this.resumeOpenThread();
  }

  /** 최신순으로 턴 한 페이지를 읽는다. 아직 기록이 없는 새 스레드는 빈 페이지로 본다. */
  private async readTurnPage(threadId: string, cursor: string | null): Promise<ThreadTurnsListResponse> {
    const drops = this.pageDrops.get(threadId) ?? 0;
    if (drops > SUMMARY_DROP_LIMIT) {
      this.pageDrops.set(threadId, 1);
      throw new Error(t("session.historyDrops"));
    }
    try {
      const params = { threadId, limit: TURN_PAGE_SIZE, ...(cursor ? { cursor } : {}) };
      const page = await (drops > 0 ? this.listTurns(params, "summary") : this.readWholeTurns(params));
      if (drops > 1) this.pageDrops.set(threadId, 1);
      return page;
    } catch (error) {
      if (!this.connected) this.pageDrops.set(threadId, drops + 1);
      // 첫 턴 전의 새 스레드에는 기록(rollout)이 없다. 이 오류만 빈 기록으로 보고, 나머지는 화면에 보여 준다.
      if (cursor === null && error instanceof JsonRpcError && NO_ROLLOUT_ERROR.test(error.message)) {
        return { data: [], nextCursor: null, backwardsCursor: null };
      }
      throw error;
    }
  }

  private handleNotification(method: string, params: unknown): void {
    if (method === NATIVE_PREDICTION) return; // Older servers can ignore the connection opt-out.
    // The Gateway alone can see that its bounded prior-context evidence was lost.
    // Invalidate offered, pending and already-ready candidates before processing
    // the next frame; the controller also rejects any late promise resolution.
    if (method === "akra/auxiliary/sourceInvalidated") {
      const change = params as { all?: unknown; threadId?: unknown } | null;
      if (change?.all === true) this.titleSources.clear();
      else if (typeof change?.threadId === "string") this.titleSources.delete(change.threadId);
      if (change?.all === true || change?.threadId === this.store.getOpenThreadId()) this.invalidatePrediction();
      return;
    }
    // 압축 턴의 최종 결과를 먼저 반영한 뒤 예약 입력의 다음 dispatch 여부를 판단한다.
    this.compaction.observe(method, params);
    if (!this.readOnly && applyAccountLimitsNotification(method, params)) {
      // 처음 읽기가 실패했으면 알림이 올 때 기본 버킷을 다시 읽는다. 알림의 버킷을 임의로 보이지 않는다.
      if (useAccountLimits.getState().status === "unavailable" && !this.accountLimitsReading) void this.readAccountLimits();
      else this.readLimitsAfterReset();
      return;
    }
    if (!this.readOnly && applyLoginNotification(method, params)) {
      if (this.onAkraRoom) {
        this.stopAkra?.();
        this.akraDraft = { text: "", revision: 0 };
        this.store.setDots([]);
        this.connectWork(this.akraHome);
      }
      void this.readCodexLogin(true);
      return;
    }
    if (!this.readOnly && method === "configWarning") {
      // app-server 는 켤 때 본 문제를 접속마다 알린다. 그 뒤에 고쳤을 수 있으므로 알림의 내용이 아니라 지금의 파일을 본다.
      void this.checkConfig();
      return;
    }
    // MCP hub 쓰기 승인은 이 기기의 Gateway(local 접속)만 보낸다 (#2830).
    if (!this.readOnly && applyMcpWriteApprovalNotification(method, params)) return;
    if (method === "akra/providerCredentials/changed") {
      if (!this.readOnly && params && typeof params === "object") {
        const change = params as { provider?: unknown; profileId?: unknown; revision?: unknown; lagged?: unknown };
        if (change.provider === "jira" && typeof change.profileId === "string" && Number.isSafeInteger(change.revision)) {
          const scope = change.profileId + ":" + String(change.revision);
          if (scope !== this.providerVersionScope || change.lagged === true) {
            this.providerVersionScope = scope;
            for (const listener of this.versionProviderListeners) listener();
          }
        }
      }
      return;
    }
    if (method === KERNEL_METHOD.event) {
      this.kernel.handleEvent(params);
      return;
    }
    if (method === "skills/changed") {
      for (const listener of this.skillsChangedListeners) listener();
      return;
    }
    if (method === DOTS_LIVE_NOTIFICATION) {
      const state = params as Partial<DotLiveState> | null;
      if (!this.bridge.dotCatalog && this.activeAkraRoom?.()?.roomId !== state?.roomId) return;
      if (typeof state?.roomId === "string") {
        this.store.applyDotLive({ roomId: state.roomId, connected: state.connected === true, working: state.working === true, activityLabel: state.activityLabel ?? null, usingComputer: state.usingComputer === true });
      }
      return;
    }
    if (method === "thread/started") {
      const thread = (params as { thread?: Thread } | null)?.thread;
      if (typeof thread?.id === "string") this.nextTurnSettings.observeSnapshot(thread.id, thread.model, thread.reasoningEffort);
      // thread/list 처럼 하위 에이전트와 디스크에 남지 않는 스레드는 목록에 넣지 않는다. 이미 있는 스레드는 그대로 둔다.
      if (thread && !thread.ephemeral && !thread.parentThreadId) {
        this.addedThreads.set(thread.id, thread);
        this.store.mergeFolders(groupThreadsByCwd([thread]));
      }
      return;
    }
    const threadId = notificationThreadId(params);
    if (!threadId) {
      return;
    }
    if (method === "turn/completed") endTurnOfCommands(threadId);
    if (method === "turn/completed" || method === "thread/status/changed") this.releaseLeft(threadId);
    if (applyThreadNotice(threadId, method, params)) return;
    if (!this.readOnly && applyCodexGoal(this.store.getOpenThreadId(), method, params)) return;
    this.store.updateQuestions(threadId, (waiting) => notedQuestions(waiting, method, params));
    if (method === "turn/started" && threadId
      && this.titleSources.get(threadId)?.turnId !== (params as { turn?: { id?: unknown } }).turn?.id) {
      // A newer turn, from any client, makes the saved source no longer the latest completed turn.
      this.titleSources.delete(threadId);
    }
    if (threadId === this.store.getOpenThreadId() && method === "turn/started") {
      this.nextPrompt.invalidate();
      const turn = (params as { turn?: { id?: unknown } }).turn;
      if (this.predictionTurn?.turnId !== turn?.id) this.predictionTurn = null;
    }
    if (method === "thread/settings/updated") {
      if (threadId === this.store.getOpenThreadId()) this.invalidatePrediction();
      const settings = (params as { threadSettings?: { model?: unknown; effort?: unknown; approvalPolicy?: unknown; sandboxPolicy?: unknown; collaborationMode?: unknown } } | null)?.threadSettings;
      if (settings && typeof settings === "object") this.nextTurnSettings.observeNotification(threadId, settings.model, settings.effort,
        { approvalPolicy: settings.approvalPolicy, sandbox: settings.sandboxPolicy, collaborationMode: settings.collaborationMode });
      return;
    }
    if (method === "turn/completed") {
      const { turn, akraGoalManaged } = params as { turn?: { id?: unknown; status?: unknown; error?: { codexErrorInfo?: unknown } | null }; akraGoalManaged?: boolean };
      // 갱신 알림에는 초기화권의 수가 없다. 막힌 때에 다시 읽어서 지금 쓸 수 있는지 안다.
      if (turn?.error?.codexErrorInfo === "usageLimitExceeded" && !this.readOnly) void this.readAccountLimits(true);
      if (typeof turn?.id === "string" && (turn.status === "completed" || turn.status === "failed" || turn.status === "interrupted")) {
        if (this.acknowledgedTurnStarts.get(threadId) === turn.id) this.acknowledgedTurnStarts.delete(threadId);
        this.nextTurnQueue.terminal(threadId, turn.id, turn.status, akraGoalManaged === true);
      }
    }
    if (method === "thread/name/updated") {
      const name = (params as { threadName?: string }).threadName;
      if (name) this.recordThreadName(threadId, name);
      // The name was applied immediately to both projections. Do not batch it again:
      // a delayed frame could otherwise overwrite a newer manual rename.
      return;
    }
    if (method === "thread/section/changed") {
      this.recordSection(threadId, (params as { sectionId?: string | null }).sectionId ?? null);
      return;
    }
    if (method === "thread/archived" || method === "thread/deleted") {
      if (threadId === this.store.getOpenThreadId()) this.invalidatePrediction();
      if (method === "thread/deleted") this.nextTurnQueue.forget(threadId);
      else this.nextTurnQueue.pause(threadId, t("session.queueArchived"));
      this.removeThreadProjection(threadId);
    }
    if (method === "thread/unarchived") {
      this.removedThreadIds.delete(threadId);
      this.restoredThreadIds.add(threadId);
      void this.addUnarchivedThread(threadId);
    }
    if (method === "thread/status/changed") {
      const status = (params as { status: ThreadStatus }).status.type;
      const active = status === "active";
      this.statusChangesWhileListing?.set(threadId, active);
      this.rememberLoaded(threadId, status);
      // 같은 app-server 의 다른 클라이언트가 보던 대화에서 턴을 시작했다. 구독해야 글이 온다.
      if (active && threadId === this.viewedThreadId) void this.hold(true).catch(() => undefined);
      if (!active) this.endedWhileListing.add(threadId);
      // 구독하지 않은 스레드는 `turn/started` 가 오지 않는다. 다른 앱에서 새 턴을 시작했으면 지나간 질문이다.
      if (active && !this.store.getActiveThreadIds().includes(threadId)) this.store.updateQuestions(threadId, () => []);
      // 실패를 먼저 적는다: "진행 중"이 끝나는 순간에 화면과 알림이 실패인지 안다.
      this.store.setThreadFailed(threadId, status === "systemError");
      this.store.setThreadActive(threadId, active);
    }
    if (method === "serverRequest/resolved") {
      this.resolveApprovalElsewhere((params as { requestId: JsonRpcId }).requestId);
    }
    if (threadId !== this.store.getOpenThreadId()) {
      return;
    }
    if (method === CLAUDE_PROMPT_SUGGESTION) {
      this.offerNativePrompt(threadId, params);
      return;
    }
    if (this.loading?.threadId === threadId) {
      this.loading.buffer.push({ method, params });
    } else {
      this.batcher.push({ method, params });
      // Source-changing notifications must be reduced before the next click or
      // async result, even when the frame batch has not yet painted.
      const activeSuggestion = this.nextPrompt.snapshot();
      if (activeSuggestion?.source.threadId === threadId
          && (method === "turn/completed" || method === "item/started" || method === "item/completed" || method === "item/agentMessage/delta")) {
        this.batcher.drain();
        if (!matchesPromptSource(activeSuggestion.source, threadId, this.store.getTranscript()?.turns.at(-1))) {
          this.nextPrompt.invalidate();
        }
      }
      if (method === "turn/completed") {
        const terminal = (params as { turn?: { id?: unknown; status?: unknown } }).turn;
        const accepted = this.predictionTurn;
        if (accepted && accepted.threadId === threadId && terminal?.id === accepted.turnId) {
          this.predictionTurn = null; // consume only a live completion for this client's accepted turn
          if (terminal.status !== "completed" || accepted.generation !== this.conversationGeneration) return;
          this.batcher.drain();
          const last = this.store.getTranscript()?.turns.at(-1);
          if (last?.id !== accepted.turnId) return;
          const source = completedPromptSource(threadId, last, accepted.user);
          if (!source) return;
          if (this.auxiliaryCapabilities?.title === true) this.titleSources.set(threadId, source);
          if (this.canPredict(threadId, accepted.turnId)) this.nextPrompt.offer(source);
        }
      }
    }
  }
}

const FILE_SEARCH_LIMIT = 20;

/** 글과 첨부 이미지(#2838)를 턴 입력으로 만든다. 이미지는 글 뒤에 붙는다. 원본은 로그에 남기지 않는다(Gateway 녹화도 가린다). */
function userInput(text: string, images: readonly string[] = []): UserInput[] {
  return [
    ...(text ? [{ type: "text" as const, text, text_elements: [] }] : []),
    ...images.map((url) => ({ type: "image" as const, url })),
  ];
}
