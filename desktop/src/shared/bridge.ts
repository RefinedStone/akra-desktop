// main 과 renderer 가 공유하는 메시지 버스 계약이다. main 은 메시지를 해석하지 않고 문자열 그대로 전달한다.
import type { GitHunkAction, GitHunkDiff } from "./gitHunks";
import type { ProviderConnectionBridge, ProviderCredentialBridge } from "./providerCredentials";
import type { BrowserAgentBridge } from "./browserAgent";
import type { AgentUiBridge } from "./agentUi";
import type { AppSettings, AppSettingsPatch, Editor } from "./settings";
import type { SkillsBridge } from "./skills";
import type { VaultApprovedMapping, VaultRestoreTarget, VaultRestoreViewState } from "./vaultRestore";
import type { EvidencePreview } from "./evidencePreview";
import type { ZoomDirection, ZoomFactors, ZoomScope } from "./zoom";
import type { ConfirmTaskCriterionWaiverRequest, ConfirmIssueBindingResumeRequest, ConfirmIssueAutonomyRequest, ConfirmIssueAutomationModeRequest, ConfirmIssueDecisionRequest, IssueConfirmationResponse } from "./issueConfirmation";
import type { ConfirmIssueCommentRequest } from "./issueConfirmation";
import type { DiagnosticsBridge } from "./diagnostics";
import type { GitHubHandoffBridge } from "./githubHandoff";

type ConnectionPhase = "connecting" | "connected" | "disconnected";

export interface ConnectionState {
  phase: ConnectionPhase;
  /** Gateway 접속 주소 (unix 소켓 경로 또는 Windows named pipe 이름) */
  endpoint: string;
  /** 다음 재접속까지 남은 시간 (밀리초). 연결 중이거나 연결되었으면 없다. */
  retryInMs?: number;
  /** 마지막 실패 이유 */
  detail?: string;
  /** 끊긴 동안 무엇이 막고 있는지이다. 잠깐 끊긴 것일 수 있으면 없다. `codex` 는 Gateway 가 Codex 를 실행하지 못한 것이다. */
  cause?: "gateway" | "codex";
}

/** 앱을 끄거나 화면을 새로 고치면 사라지는 글의 종류이다. 글 자체는 알리지 않는다. `taskSave` 는 결과를 아직 모르는 작업 저장이다. */
export const UNSAVED_TEXTS = ["issue", "task", "taskSave", "commit", "pullRequest", "image", "draft"] as const;
export type UnsavedText = (typeof UNSAVED_TEXTS)[number];

export const IPC_CHANNELS = {
  send: "akra:send",
  message: "akra:message",
  connectionState: "akra:connection-state",
  ready: "akra:ready",
  newWindow: "akra:new-window",
  diagnosticsPreview: "akra:diagnostics-preview",
  diagnosticsSave: "akra:diagnostics-save",
  diagnosticsDiscard: "akra:diagnostics-discard",
  remoteOpen: "akra:remote-open",
  remoteClose: "akra:remote-close",
  remoteSend: "akra:remote-send",
  remoteMessage: "akra:remote-message",
  remoteState: "akra:remote-state",
  chooseFolder: "akra:choose-folder",
  folderExists: "akra:folder-exists",
  freeSpace: "akra:free-space",
  searchModelGet: "akra:search-model-get",
  searchModelDownload: "akra:search-model-download",
  searchModelStop: "akra:search-model-stop",
  searchModelDiscard: "akra:search-model-discard",
  searchModelRemove: "akra:search-model-remove",
  searchModelChanged: "akra:search-model-changed",
  openFolder: "akra:open-folder",
  codexAppKnows: "akra:codex-app-knows",
  openCodexThread: "akra:open-codex-thread",
  gitStatus: "akra:git-status",
  gitRoots: "akra:git-roots",
  realFolders: "akra:real-folders",
  gitFileDiff: "akra:git-file-diff",
  gitChangedText: "akra:git-changed-text",
  gitPictures: "akra:git-pictures",
  gitCommitPictures: "akra:git-commit-pictures",
  gitDiffContext: "akra:git-diff-context",
  gitFileAction: "akra:git-file-action",
  gitHunks: "akra:git-hunks",
  gitHunkAction: "akra:git-hunk-action",
  gitOpenFile: "akra:git-open-file",
  openAnswerFile: "akra:open-answer-file",
  findAnswerFiles: "akra:find-answer-files",
  readAnswerImage: "akra:read-answer-image",
  readAnswerDocument: "akra:read-answer-document",
  answerMediaUrl: "akra:answer-media-url",
  storageReveal: "akra:storage-reveal",
  gatewayRestart: "akra:gateway-restart",
  issueAutomationPolicyOpenFile: "issueAutomationPolicy:openFile",
  confirmIssueDecision: "akra:confirm-issue-decision",
  confirmIssueAutomationMode: "akra:confirm-issue-automation-mode",
  confirmIssueAutonomy: "akra:confirm-issue-autonomy",
  confirmIssueBindingResume: "akra:confirm-issue-binding-resume",
  confirmIssueCommentRequest: "akra:confirm-issue-comment-request",
  confirmTaskCriterionWaiver: "akra:confirm-task-criterion-waiver",
  gitBranchSummary: "akra:git-branch-summary",
  gitCommitDiff: "akra:git-commit-diff",
  gitStageAll: "akra:git-stage-all",
  gitCommit: "akra:git-commit",
  gitPush: "akra:git-push",
  gitFetch: "akra:git-fetch",
  gitFetchedAt: "akra:git-fetched-at",
  gitFastForward: "akra:git-fast-forward",
  gitNewBranch: "akra:git-new-branch",
  gitReturnToBase: "akra:git-return-to-base",
  gitMergedBranches: "akra:git-merged-branches",
  gitDeleteBranches: "akra:git-delete-branches",
  gitOperator: "akra:git-operator",
  gitCreatePullRequest: "akra:git-create-pull-request",
  terminalOpen: "akra:terminal-open",
  terminalWrite: "akra:terminal-write",
  terminalResize: "akra:terminal-resize",
  terminalClose: "akra:terminal-close",
  terminalData: "akra:terminal-data",
  terminalExit: "akra:terminal-exit",
  browserShow: "akra:browser-show",
  browserBounds: "akra:browser-bounds",
  browserHide: "akra:browser-hide",
  browserNavigate: "akra:browser-navigate",
  browserCommand: "akra:browser-command",
  browserState: "akra:browser-state",
  browserLoadSettings: "akra:browser-load-settings",
  browserSaveSettings: "akra:browser-save-settings",
  browserRemoveProfile: "akra:browser-remove-profile",
  browserAgentPrepare: "akra:browser-agent-prepare",
  browserAgentBind: "akra:browser-agent-bind",
  browserAgentClaimUi: "akra:browser-agent-claim-ui",
  browserAgentCommitUiClaim: "akra:browser-agent-commit-ui-claim",
  browserAgentReleaseUiClaim: "akra:browser-agent-release-ui-claim",
  browserAgentRelease: "akra:browser-agent-release",
  browserAgentActiveThread: "akra:browser-agent-active-thread",
  browserAgentPause: "akra:browser-agent-pause",
  browserAgentResume: "akra:browser-agent-resume",
  browserAgentStatus: "akra:browser-agent-status",
  browserAgentState: "akra:browser-agent-state",
  desktopAgentScope: "akra:desktop-agent-scope",
  desktopAgentAction: "akra:desktop-agent-action",
  desktopAgentAnswer: "akra:desktop-agent-answer",
  agentUiCall: "akra:agent-ui-call",
  agentUiAnswer: "akra:agent-ui-answer",
  agentUiClaimReply: "akra:agent-ui-claim-reply",
  agentUiFinishReply: "akra:agent-ui-finish-reply",
  agentUiThreadState: "akra:agent-ui-thread-state",
  agentUiSetEnabled: "akra:agent-ui-set-enabled",
  agentUiStateChanged: "akra:agent-ui-state-changed",
  agentUiAsked: "akra:agent-ui-asked",
  agentUiTurn: "akra:agent-ui-turn",
  tunnelObserve: "akra:tunnel-observe",
  tunnelInstall: "akra:tunnel-install",
  tunnelControl: "akra:tunnel-control",
  tunnelToolHosts: "akra:tunnel-tool-hosts",
  tunnelImages: "akra:tunnel-images",
  tunnelPreview: "akra:tunnel-preview",
  delegatedChatManualClosed: "akra:delegated-chat-manual-closed",
  delegatedChatEnabled: "akra:delegated-chat-enabled",
  delegatedChatSettings: "akra:delegated-chat-settings",
  delegatedChatSetEnabled: "akra:delegated-chat-set-enabled",
  delegatedChatChanged: "akra:delegated-chat-changed",
  delegatedChatOpen: "akra:delegated-chat-open",
  githubSummary: "akra:github-summary",
  githubReviewPrompt: "akra:github-review-prompt",
  githubFailedChecks: "akra:github-failed-checks",
  githubCheckExcerpt: "akra:github-check-excerpt",
  githubReviewComments: "akra:github-review-comments",
  githubProject: "akra:github-project",
  githubRepository: "akra:github-repository",
  openExternal: "akra:open-external",
  providerLegacyStatus: "akra:provider-legacy-status",
  providerMigrateLegacy: "akra:provider-migrate-legacy",
  providerPrepareDisconnect: "akra:provider-prepare-disconnect",
  providerCleanupLegacy: "akra:provider-cleanup-legacy",
  providerOpenExternal: "akra:provider-open-external",
  dotsGetEnabled: "akra:dots-get-enabled",
  dotsSetEnabled: "akra:dots-set-enabled",
  dotsOpenWindow: "akra:dots-open-window",
  dotsHasWindow: "akra:dots-has-window",
  dotsDock: "akra:dots-dock",
  dotsDocked: "akra:dots-docked",
  dotsSendAllowed: "akra:dots-send-allowed",
  dotsAllowSend: "akra:dots-allow-send",
  dotsTakeDraft: "akra:dots-take-draft",
  dotsReportSeen: "akra:dots-report-seen",
  dotsSeen: "akra:dots-seen",
  zoomGet: "akra:zoom-get",
  zoomStep: "akra:zoom-step",
  zoomChanged: "akra:zoom-changed",
  zoomCommand: "akra:zoom-command",
  appFocused: "akra:app-focused",
  settingsGet: "akra:settings-get",
  settingsSet: "akra:settings-set",
  settingsEditors: "akra:settings-editors",
  settingsChanged: "akra:settings-changed",
  settingsOpen: "akra:settings-open",
  reportWorking: "akra:report-working",
  reportTheme: "akra:report-theme",
  reportReservations: "akra:report-reservations",
  reportUnsaved: "akra:report-unsaved",
  reportAttention: "akra:report-attention",
  vaultRestoreOpen: "akra:vault-restore-open",
  evidencePreview: "akra:evidence-preview",
  vaultRestoreProjectChanged: "akra:vault-restore-project-changed",
  skillsList: "akra:skills-list",
  skillsLink: "akra:skills-link",
  skillsCheck: "akra:skills-check",
  skillsLinkAll: "akra:skills-link-all",
  skillsCheckAll: "akra:skills-check-all",
  skillsRead: "akra:skills-read",
  skillsFind: "akra:skills-find",
  skillsPreview: "akra:skills-preview",
  skillsApply: "akra:skills-apply",
  skillsRollback: "akra:skills-rollback",
} as const;

export interface GitHubPullRequest {
  number: number;
  title: string;
  url: string;
  /** owner/name */
  repository: string;
  isDraft: boolean;
  updatedAt: string;
  /** 리뷰 요청 목록에서만 채운다. */
  author: string | null;
  /** 마지막 커밋의 CI 상태 (SUCCESS, FAILURE, PENDING 등). 없으면 null 이다. */
  checks: string | null;
  reviewDecision: string | null;
  /** 해결되지 않은 리뷰 스레드 수이다. 내 PR 목록에서만 채운다. */
  unresolvedThreads: number | null;
  /** 마지막 커밋 뒤에 사람이 쓴 리뷰와 댓글의 수이다. 봇의 상태 글은 뺀다. */
  newComments: number;
  /** 대상 브랜치와 충돌한다. GitHub 는 충돌한 PR 의 검사를 시작하지 않는다. */
  conflict: boolean;
}

/** 새 스레드의 첫 글과, PR 의 브랜치를 꺼내 둔 작업 폴더이다. 그런 폴더가 없으면 null 이다. */
export interface PullRequestHandoff {
  text: string;
  folder: string | null;
}

export interface GitHubSummary {
  login: string;
  myPullRequests: GitHubPullRequest[];
  /** 읽지 않은 내 PR 의 수이다. */
  morePullRequests?: number;
  reviewRequests: GitHubPullRequest[];
}

/** GitHub Project 의 항목 하나이다 (R11). 초안(draft issue)은 저장소, 번호, 주소가 없다. */
export interface GitHubProjectItem {
  kind: "issue" | "pullRequest" | "draft";
  title: string;
  /** github.com 주소이다. 초안이면 null 이다. */
  url: string | null;
  /** owner/name 이다. 초안이면 null 이다. */
  repository: string | null;
  number: number | null;
  /** Project 의 Status 필드 값이다. 없으면 null 이다. */
  status: string | null;
}

export interface GitHubProject {
  title: string;
  url: string;
  /** 열린 이슈·PR 과 초안이다. Project 에 들어 있는 순서이다. */
  items: GitHubProjectItem[];
  /** 닫혔거나 머지되어 뺀 항목 수이다. */
  closedCount: number;
  /** 읽는 한도를 넘어서 뒤의 항목을 읽지 않았다. */
  truncated: boolean;
}

/** GitHub 업무 패널이다 (R4). main 이 공식 CLI `gh` 로 읽는다. */
export interface GitHubBridge extends GitHubHandoffBridge {
  summary(): Promise<GitHubSummary>;
  /** PR 의 해결되지 않은 리뷰 코멘트로 만든 첫 메시지이다. */
  reviewPrompt(url: string, cwd: string | null): Promise<PullRequestHandoff>;
  /** Project 하나의 항목을 읽는다 (R11). `project` 는 `owner/번호` 또는 Project 주소이다. */
  project(project: string): Promise<GitHubProject>;
  /** 폴더의 `origin` 이 가리키는 GitHub `owner/name` 이다. git 저장소가 아니거나 GitHub 가 아니면 null 이다. */
  repository(cwd: string): Promise<string | null>;
  /** github.com 주소를 기본 브라우저로 연다. */
  openExternal(url: string): void;
}

/** cloud: Atlassian Cloud (이메일 + API 토큰). server: Server/Data Center (PAT). */
export type JiraDeployment = "cloud" | "server";

export interface JiraIssue {
  key: string;
  summary: string;
  /** `<사이트>/browse/<키>` */
  url: string;
  status: string | null;
  /** new, indeterminate, done */
  statusCategory: string | null;
  issueType: string | null;
  priority: string | null;
  updatedAt: string;
}

export interface JiraSummary {
  siteUrl: string;
  /** 나에게 배정된, 끝나지 않은 티켓이다. 최근 수정 순이다. */
  issues: JiraIssue[];
}

/** Jira 업무 패널의 renderer facade이다. 인증과 HTTP는 Gateway가 소유한다. */
export interface JiraDraftCoordinate { readonly connection:import("./providerCredentials").ConnectionRef; readonly cloudId:string; readonly projectId:string; readonly issueId:string }
export interface JiraBridge extends ProviderConnectionBridge {
  draftTarget(key:string): Promise<JiraDraftCoordinate>;
  currentVersion(request: { readonly key: string; readonly url: string }): Promise<{ version: string }>;
  summary(): Promise<JiraSummary>;
  issuePrompt(key: string): Promise<string>;
  openExternal(url: string): Promise<void>;
}

/** Notion 업무 패널이다 (plan 21). 데이터는 renderer 가 Gateway 의 MCP hub 로 읽는다. */
export interface NotionBridge {
  /** Notion 페이지 주소를 기본 브라우저로 연다. */
  openExternal(url: string): void;
}

/** 브라우저 보기를 놓을 자리이다. 창 안의 CSS 픽셀이다. */
export interface BrowserBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface BrowserState {
  profileId: string;
  url: string;
  title: string;
  loading: boolean;
  canGoBack: boolean;
  canGoForward: boolean;
  /** 지금 페이지를 열지 못한 까닭이다. 다시 읽기 시작하면 없어진다. */
  error: BrowserFailure | null;
}

/** `code` 는 Chromium 의 이름(`ERR_CONNECTION_REFUSED`)이나 페이지의 프로세스가 끝난 까닭(`crashed`)이다. */
export interface BrowserFailure { code: string; url: string }

/** 어느 창에서 프로필을 지우려고 그 페이지를 닫았다. 화면은 설정을 다시 읽고 보기를 다시 연다. */
export interface BrowserSettingsChanged { settingsChanged: true }

/** 페이지에서 Ctrl+W 를 눌렀다. 화면이 패널을 닫는다. */
export interface BrowserCloseRequested { closeRequested: true }

/** 프로필마다 쿠키, localStorage, 캐시가 따로 있다. */
export interface BrowserProfile {
  id: string;
  name: string;
}

/** 자주 여는 사이트와 프로필의 조합이다. */
export interface BrowserPreset {
  name: string;
  url: string;
  profileId: string;
}

export interface BrowserSettings {
  profiles: BrowserProfile[];
  presets: BrowserPreset[];
}

export type BrowserCommand = "back" | "forward" | "reload" | "stop";

/** 앱 창 안의 브라우저 보기이다 (R3). */
export interface BrowserBridge {
  readonly agent: BrowserAgentBridge;
  show(profileId: string, bounds: BrowserBounds, url: string | null): Promise<BrowserState>;
  setBounds(bounds: BrowserBounds): void;
  hide(): void;
  /** 열 수 없는 주소이면 false 이다. */
  navigate(input: string): Promise<boolean>;
  command(command: BrowserCommand): void;
  onState(listener: (state: BrowserState | BrowserSettingsChanged | BrowserCloseRequested) => void): () => void;
  loadSettings(): Promise<BrowserSettings>;
  saveSettings(settings: BrowserSettings): Promise<BrowserSettings>;
  /** 프로필과 그 즐겨찾기, 쿠키, 로그인을 지운다. 마지막 프로필은 거절한다. */
  removeProfile(profileId: string): Promise<void>;
}

export interface TerminalOpenRequest {
  /** 터미널의 작업 폴더이다. 없거나 지워졌으면 홈 폴더이다. */
  cwd: string | null;
  cols: number;
  rows: number;
}

export type TerminalOpenResult = { ok: true; id: number; cwd: string; shell: string } | { ok: false; message: string };

/** 앱 안 터미널이다 (R2). 대화 메시지 버스와 다른 IPC 통로를 쓴다. */
export interface TerminalBridge {
  open(request: TerminalOpenRequest): Promise<TerminalOpenResult>;
  write(id: number, data: string): void;
  resize(id: number, cols: number, rows: number): void;
  close(id: number): void;
  onData(listener: (id: number, data: string) => void): () => void;
  onExit(listener: (id: number, exitCode: number) => void): () => void;
}

/** 작업 트리의 바뀐 파일 하나이다 (`git status --porcelain=v1`). */
export interface GitChangedFile {
  /** 작업 폴더 기준 경로이다. untracked 폴더는 `/` 로 끝난다. */
  path: string;
  /** 이름을 바꾼 파일의 이전 경로이다. */
  originalPath: string | null;
  /** porcelain 의 두 글자 상태 (예: ` M`, `A `, `??`) */
  status: string;
  untracked: boolean;
  directory: boolean;
  /** 이 파일이 든 새 폴더이다. git 이 폴더 한 줄로 알린 것을 파일로 나눈 때에만 있다. */
  newFolder?: string;
  /** HEAD 대비 줄 수이다. 바이너리, 1 MB 를 넘는 새 파일, 첫 커밋 전에는 null 이다. */
  added: number | null;
  removed: number | null;
}

export type GitStatusResult =
  | { ok: true; branch: string | null; files: GitChangedFile[]; truncated: boolean; /** 브랜치, HEAD, 스테이지한 내용의 지문이다. */ stagedId?: string; /** 첫 커밋 전에는 없다. */ headOid?: string }
  | { ok: false; message: string; /** 읽기에 실패한 것이 아니라 저장소가 없는 폴더이다. */ outsideRepository?: true };

/** 파일 하나에 하는 git 동작이다. `discard` 는 변경을 버린다 (되돌릴 수 없다). */
export type GitFileAction = "stage" | "unstage" | "discard";

/** `cancelled` 는 사용자가 확인 창에서 취소했다는 뜻이다. */
export type GitActionResult = { ok: true } | { ok: false; message: string; cancelled?: boolean };
/** `skipped` 는 스테이지하지 않은 새 폴더이다 (파일이 아주 많거나 다른 저장소이다). */
/**
 * `headOid` 는 실행하기 전에 읽은 HEAD 이다. 화면이 본 뒤에 다른 커밋이 있었으면 화면의 것과 다르다. 첫 커밋 전이면 null 이고,
 * 저장소를 읽지 못했으면 없다.
 */
export interface GitCommitRefusal { ok: false; message: string; headOid?: string | null }
export type GitStageAllResult = { ok: true; skipped: string[] } | GitCommitRefusal;
export type GitCommitResult = { ok: true; shortSha: string } | GitCommitRefusal;

export type GitDiffSource = "head_worktree" | "head_index" | "index_worktree" | "untracked" | "worktree_file";

/** Identifies the captured view, not a promise that the worktree is still unchanged. */
export interface GitDiffSnapshot {
  source: GitDiffSource;
  snapshotId: string;
  headOid: string | null;
  path: string;
  originalPath: string | null;
  contentStatus: "patch_only" | "complete" | "truncated" | "binary";
  contents?: import("./gitDiffContext").GitSnapshotContents;
  worktreeId?: string;
  repositoryId?: string;
}

/** 바뀐 그림의 한쪽이다. 그쪽에 파일이 없으면 `absent` 이다. */
export type GitPicture = { readonly url: string } | { readonly missing: "absent" | "unreadable" };
export interface GitPictures { readonly before: GitPicture; readonly after: GitPicture }

/** 바뀐 줄에서 글자를 찾을 때 읽는다. `truncated` 이면 바뀐 글이 한도보다 커서 일부만 있다. */
export interface GitChangedText {
  readonly patch: string;
  /** 추적하지 않는 새 파일이다. */
  readonly created: readonly { readonly path: string; readonly text: string }[];
  readonly truncated: boolean;
}

export type GitFileDiff = (
  | { kind: "gitDiff"; text: string; truncated: boolean }
  | { kind: "content"; text: string; truncated: boolean }
  | { kind: "binary" }
) & { snapshot?: GitDiffSnapshot };

/** 브랜치가 기준 브랜치 뒤에 더한 커밋 하나이다. */
export interface GitCommit {
  sha: string;
  shortSha: string;
  subject: string;
  author: string;
  /** Unix 초이다. */
  committedAt: number;
  /** 원격 브랜치에 있다. 원격 브랜치가 없으면 false 이다. 알 수 없으면 null 이다 (머지한 뒤 지운 브랜치, 브랜치 없이 보는 커밋). */
  pushed: boolean | null;
}

export type GitChecksState = "SUCCESS" | "FAILURE" | "PENDING";

/** 현재 브랜치의 GitHub PR 이다. 같은 브랜치의 PR 이 여럿이면 가장 최근 것이다. */
export interface GitPullRequest {
  number: number;
  title: string;
  url: string;
  state: "OPEN" | "MERGED" | "CLOSED";
  isDraft: boolean;
  /** PR 의 대상 브랜치이다. */
  baseBranch: string;
  /** GitHub가 보고한 PR의 마지막 커밋이다. */
  headOid?: string;
  /** 검사가 없으면 null 이다. */
  checks: GitChecksState | null;
  /** 검사를 돌리지 않는 저장소이다. 검사 없이 병합할 수 있다. */
  withoutChecks?: boolean;
  /** 대상 브랜치와 충돌한다. GitHub 는 충돌한 PR 의 검사를 시작하지 않는다. */
  conflict?: boolean;
  /** 코드에 남긴 의견 가운데 해결하지 않은 것의 수이다. 없거나 읽지 못했으면 빠진다. */
  openComments?: number;
}

/**
 * `count` 는 원격 브랜치에만 있는 커밋의 수이고 `tip` 은 그 끝이다. `dropped` 는 그 가운데 이 브랜치가 rebase, amend, reset 으로 버린
 * 수이다. `unfetched` 는 PR 의 끝이 이 PC 에 없는 것이다.
 */
export type RemoteAhead = { kind: "commits"; tip: string; count: number; dropped: number } | { kind: "unfetched" };
/** 화면이 보여 준 상태이다. 실행할 때 그대로가 아니면 거절한다. */
export interface FastForwardTarget {
  branch: string;
  headOid: string;
  tip: string;
}

/** 새 브랜치로 옮긴다. `from` 과 `headOid` 는 화면이 보여 준 상태이다. 실행할 때 그대로가 아니면 거절한다. */
export interface NewBranch {
  name: string;
  /** 브랜치 없이 커밋을 보고 있으면 null 이다. */
  from: string | null;
  headOid: string;
  /** 떠난 브랜치를 원격의 자리로 되돌린다고 화면이 말했다. */
  restore: boolean;
}
/** `restored` 는 떠난 브랜치를 원격의 자리로 되돌렸다는 뜻이다. `warning` 은 옮긴 뒤에 실패한 hook 의 말이다. */
export type NewBranchResult = { ok: true; restored: boolean; warning?: string } | { ok: false; message: string };

/** 병합된 브랜치를 떠나 `base` 로 간다. `from` 과 `headOid` 는 화면이 보여 준 상태이다. */
export interface ReturnToBase {
  from: string;
  headOid: string;
  base: string;
}
/** `updated` 가 false 이면 이 PC 의 `base` 에 원격에 없는 커밋이 있어서 새 커밋을 받지 않았다. */
export type ReturnToBaseResult = { ok: true; updated: boolean; warning?: string } | { ok: false; message: string };

/** 지워도 잃는 커밋이 없는 로컬 브랜치이다. `number` 는 합쳐진 PR 이다. null 이면 모든 커밋이 기준 브랜치에 있다. */
export interface MergedBranch {
  name: string;
  oid: string;
  /** 마지막 커밋의 때이다 (Unix 초). */
  committedAt: number;
  number: number | null;
}
/** `different` 는 PR 이 합쳐졌지만 이 PC 의 커밋이 그 PR 과 달라서 뺀 브랜치의 수이다. */
export type MergedBranchesResult = { ok: true; branches: MergedBranch[]; base: string | null; different: number } | { ok: false; message: string };
export type DeleteBranchesResult = { ok: true; deleted: number; kept: number } | { ok: false; message: string };

export type GitBranchSummary =
  | {
      ok: true;
      /** 저장소의 맨 위 폴더이다. 브랜치를 바꾸거나 커밋을 받으면 이 폴더 전체가 바뀐다. */
      root?: string;
      /** 현재 브랜치이다. 브랜치 없이 커밋을 보고 있으면 null 이다. */
      branch: string | null;
      /** 이 브랜치를 push 한 원격 브랜치이다 (예: `origin/feat/x`). 없으면 null 이다. */
      remoteBranch: string | null;
      /** 이 저장소의 PR 을 받는 브랜치이다. 일은 새 브랜치에서 한다. */
      landing?: true;
      /** PR 이 병합된 이 브랜치를 떠나 갈 브랜치이다. 원본 폴더에서만, 그 브랜치를 다른 폴더가 쓰지 않을 때 있다. */
      returnTo?: { name: string; /** 저장소의 맨 위 폴더이다. 브랜치를 바꾸면 이 폴더 전체가 바뀐다. */ root: string };
      /** 커밋 목록과 별도로 읽은 브랜치 끝과 미푸시 여부다. */
      headOid?: string;
      hasUnpushedCommits?: boolean | null;
      /** 원격 브랜치에 있고 이 브랜치에 없는 커밋이 있어서 push 할 수 없다. 없으면 빠진다. */
      remoteAhead?: RemoteAhead;
      /** push 하는 곳이 가져오는 곳과 달라서 원격 브랜치와 비교하지 않았다. 그때에는 `remoteAhead` 가 없어도 최신인지 모른다. */
      pushesElsewhere?: true;
      /** `origin` 의 GitHub `owner/name` 이다. GitHub 가 아니면 null 이다. */
      repository: string | null;
      /** 커밋을 비교한 기준이다 (예: `origin/main`). 찾지 못했으면 null 이고 커밋 목록은 비어 있다. */
      base: string | null;
      /** 마지막으로 가져온 기준 브랜치에 있고 이 브랜치에 없는 커밋이다. 없으면 빠진다. */
      behind?: { count: number; /** 합치면 충돌할 때 있다. 폴더 이름이 엇갈린 충돌에는 파일이 없다. */ conflicts?: string[] };
      /** 이 브랜치에만 있는 커밋과 기준 브랜치에만 있는 커밋의 수이다. 기준이 없거나 세지 못했으면 빠진다. */
      distance?: { ahead: number; behind: number; /** `ahead` 가운데 push 하지 않은 수이다. 모르면 null 이다. */ unpushed: number | null };
      /** 최근 것부터이다. */
      commits: GitCommit[];
      truncated: boolean;
      /** 새 PR 의 본문으로 쓸 글이다: 저장소의 양식이나 하나뿐인 커밋의 본문. 없으면 빠진다. */
      newPullRequestBody?: string;
      pullRequest: GitPullRequest | null;
      /** PR 을 읽지 못한 이유이다 (gh 없음, 로그인 안 함 등). */
      /** PR 을 읽지 못한 까닭이다. 그때 `pullRequest` 는 마지막으로 읽은 것이다. */
      pullRequestError: string | null;
    }
  | { ok: false; message: string };

/** 사용자가 쓴 새 PR 의 내용이다. */
export interface PullRequestDraft {
  /** 한 줄이다. */
  title: string;
  body: string;
  /** 대상 브랜치의 이름이다 (`origin/` 없이). */
  base: string;
  draft: boolean;
}

/** push 와 PR 만들기의 결과이다. `url` 은 만든 PR 의 주소이다. `cancelled` 는 사용자가 확인 창에서 취소했다는 뜻이다. */
/** `unconfirmed` 는 요청을 보냈지만 결과를 모르는 것이다. 실패가 아니다. */
export type GitPublishResult = { ok: true; url: string | null } | { ok: false; message: string; cancelled?: boolean; unconfirmed?: boolean };

export interface GitCommitDiff {
  /** git diff 형식이다. */
  text: string;
  truncated: boolean;
}

/** Claude Code host 의 id 이다 (plan 17 R7, Gateway `CLAUDE_HOST_ID`). 이 PC 의 작업 폴더에서 실행하므로 `cwd` 를 보낸다. */
export const CLAUDE_HOST = "claude";
/** Gateway의 계정 단위 Dots 및 ChatGPT 기록을 소비하는 클라우드 호스트이다. */
export const DOTS_CLOUD_HOST = "cloud";

/** Gateway 의 호스트 id 이다. `local` 은 원격 호스트가 아니다. */
export function isRemoteHostId(host: unknown): host is string {
  return typeof host === "string" && host !== "local" && /^[A-Za-z0-9_-]{1,64}$/.test(host);
}

/** 창의 접속과 따로 열 수 있는 접속의 호스트이다. `local` 은 대화 내용을 찾는 둘째 접속이다. */
export function isRelayHostId(host: unknown): host is string {
  return host === "local" || isRemoteHostId(host);
}

/**
 * `local` 이 아닌 Gateway 호스트(클라우드 에이전트, plan 25)의 접속이다. `local` 로 열면 창의 접속과 별개인 둘째 접속이다. 호스트마다 접속이 하나이고, 메시지와 상태에
 * 호스트 id 가 붙는다. main 은 `open` 을 받기 전에는 접속하지 않는다.
 */
export interface RemoteHostBridge {
  open(host: string): void;
  close(host: string): void;
  send(host: string, text: string): void;
  onMessage(listener: (host: string, text: string) => void): () => void;
  onConnectionState(listener: (host: string, state: ConnectionState) => void): () => void;
}

/** preload 가 `window.akra` 로 노출하는 함수 전부이다. */

/** 서버가 반환한 정책 위치는 일치 확인에만 쓴다. 실제 대상은 main이 scope별로 다시 결정한다. */
export interface IssueAutomationPolicyFileRequest {
  workspace: string;
  scope: "user" | "project";
  expectedPath: string;
  host: { kind: "local" } | { kind: "remote"; id: string };
}

/** `busy`: 일하는 중이거나 다른 프로그램이 붙어 있어 Gateway 가 거절했다. `external`: 앱이 띄운 Gateway 가 아니다. */
export type GatewayRestart = "restarted" | "busy" | "external";

/** 드라이브 하나의 남은 공간(바이트)이다. `drive` 는 Windows 에서 "C:" 이고 다른 운영체제에서는 빈 글이다. */
export interface FreeSpace { drive: string; free: number }

/** 받지 못한 까닭이다: 연결, 디스크의 자리, 정한 것과 다른 파일, 파일을 적거나 지우지 못함. */
export type SearchModelFailure = "network" | "space" | "mismatch" | "files";
/** 이 PC 에 받은 검색 모델이다 (#4664). 수는 바이트이다. */
export interface SearchModelState {
  /** `removing` 은 지우기로 했지만 아직 남아 있는 것이다. */
  readonly state: "absent" | "downloading" | "ready" | "removing";
  readonly received: number;
  readonly total: number;
  /** 받으려면 비어 있어야 하는 디스크이다. */
  readonly needed: number;
  readonly failure: SearchModelFailure | null;
}
interface SearchModelBridge {
  get(): Promise<SearchModelState>;
  /** 정해진 곳에서 정해진 파일만 받는다. 사람이 받겠다고 답한 뒤에만 부른다. 결과는 `onChanged` 로 온다. */
  download(): void;
  /** 받던 것을 지운다. */
  stop(): void;
  /** 지우기로 했다고 적는다. Gateway 가 모델을 놓으면 `remove` 를 부른다. */
  discard(): Promise<void>;
  remove(): Promise<void>;
  onChanged(listener: (state: SearchModelState) => void): () => void;
}

export interface AkraBridge {
  readonly diagnostics: DiagnosticsBridge;
  revealStoragePath(request: { path: string; host: "local" }): Promise<void>;
  /** Gateway 를 끄고 새로 띄운다. 앱은 스스로 다시 붙는다. */
  restartGateway(): Promise<GatewayRestart>;
  /** JSON-RPC 메시지 한 개를 Gateway 로 보낸다. */
  send(text: string): void;
  onMessage(listener: (text: string) => void): () => void;
  onConnectionState(listener: (state: ConnectionState) => void): () => void;
  /**
   * 수신 함수를 모두 등록했다고 main 에 알린다. main 은 이때 Gateway 접속을 (다시) 연다. 그래서 빠른 접속의
   * `connected` 알림을 renderer 가 놓치지 않는다.
   */
  ready(): void;
  /** 기존 앱 메뉴의 새 창 동작을 한 번 요청한다. */
  newWindow(): void;
  /** 시스템 폴더 선택 대화상자를 연다. 고르지 않으면 null 이다. */
  chooseFolder(): Promise<string | null>;
  /** 이 PC 에 그 절대 경로의 폴더가 있는지이다. */
  folderExists(path: string): Promise<boolean>;
  /** 대화와 설정이 있는 폴더들과 `path` 의 드라이브 중 남은 공간이 가장 작은 쪽이다. 읽지 못하면 null 이다. */
  freeSpace(path: string | null): Promise<FreeSpace | null>;
  /** 사용자가 끌어 놓거나 붙여넣은 파일의 경로이다. 디스크에 없는 파일이면 빈 글이다. */
  filePath(file: File): Promise<string>;
  /** 있는 폴더를 운영체제의 파일 관리자로 연다. 열지 못하면 false 이다 (#2841). */
  openFolder(path: string): Promise<boolean>;
  /** 이 PC 의 Codex 앱이 그 `CODEX_HOME` 의 대화를 아는지이다. 앱이 없거나, 서버가 WSL 이나 다른 폴더를 쓰면 false 이다. */
  codexAppKnows(codexHome: string): Promise<boolean>;
  /** 이 PC 의 대화를 Codex 앱에서 연다. 앱이 없거나 스레드 id 가 아니면 false 이다. */
  openCodexThread(threadId: string): Promise<boolean>;
  /** 작업 폴더의 바뀐 파일 목록을 읽는다 (R1). */
  gitStatus(cwd: string, localOnly?: boolean): Promise<GitStatusResult>;
  /** 파일마다 그 파일이 있는 저장소(작업 트리)의 폴더이다. 저장소 밖이면 null 이다. */
  gitRoots(paths: readonly string[]): Promise<(string | null)[]>;
  /** 링크를 따라간 실제 폴더를 받은 차례대로 준다. 알 수 없는 폴더는 받은 글 그대로이다. */
  realFolders(folders: readonly string[]): Promise<string[]>;
  /** 바뀐 파일 하나의 diff 를 읽는다. 새 파일은 내용을 돌려준다. */
  gitFileDiff(cwd: string, path: string, untracked: boolean, source?: GitDiffSource | "review_untracked_origin", localOnly?: boolean): Promise<GitFileDiff>;
  /** 바뀐 줄에서 글자를 찾을 때 바뀐 글을 모두 읽는다. 둘레의 줄은 없다. */
  gitChangedText(cwd: string, source: Exclude<GitDiffSource, "untracked" | "worktree_file">): Promise<GitChangedText>;
  /** 읽은 diff(`snapshotId`)와 같은 상태의 그림을 읽는다. */
  gitPictures(cwd: string, snapshotId: string): Promise<GitPictures>;
  /** 커밋이 바꾼 그림이다. 첫 부모와 비교한다. 그쪽에 파일이 없으면 경로가 null 이다. */
  gitCommitPictures(cwd: string, sha: string, before: string | null, after: string | null): Promise<GitPictures>;
  gitDiffContext(cwd: string, request: import("./gitDiffContext").GitDiffContextRequest): Promise<import("./gitDiffContext").GitDiffContextResult>;
  /**
   * 바뀐 파일 하나를 스테이지하거나, 스테이지를 취소하거나, 변경을 버린다. 경로만 보낸다. main 이 그 파일의 상태를
   * git 에서 다시 읽고, 버리기 전에 사용자에게 확인한다.
   */
  gitFileAction(cwd: string, action: GitFileAction, path: string): Promise<GitActionResult>;
  /** 바뀐 파일을 모두 스테이지한다. `stage` 가 false 이면 모두 취소한다. 작업 파일은 바꾸지 않는다. */
  gitStageAll(cwd: string, stage: boolean): Promise<GitStageAllResult>;
  /** 스테이지한 변경을 커밋한다. `stagedId` 는 화면이 보여 준 목록의 것이다. 지금과 다르면 main 이 거절한다. */
  gitCommit(cwd: string, message: string, stagedId: string): Promise<GitCommitResult>;
  gitHunks(cwd: string, path: string): Promise<GitHunkDiff>;
  gitHunkAction(cwd: string, action: GitHunkAction, path: string, hunkId: string): Promise<GitActionResult>;
  /** 파일을 설정에서 고른 편집기로 연다. 편집기가 없으면 파일이 있는 폴더를 연다. */
  gitOpenFile(cwd: string, path: string): Promise<void>;
  /** 답의 링크가 가리키는 파일을 연다. `folder` 는 대화의 작업 폴더이다. 없는 파일과 네트워크 경로는 거절한다. */
  openAnswerFile(folder: string, path: string, line: number | null): Promise<void>;
  /** 답이 코드로 적은 이름의 파일이다. 받은 차례대로 `openAnswerFile` 이 받는 경로를 주고, 없거나 여럿이면 null 이다. 한 번에 200개까지이다. */
  /** 커밋의 해시에는 경로 대신 그 커밋의 전체 ID 를, `#123` 에는 GitHub 의 주소를 준다. */
  findAnswerFiles(folder: string, names: string[]): Promise<(string | null)[]>;
  /** 답에 있는 이 PC 의 그림(png, jpg, gif, webp)을 `data:` 주소로 읽는다. */
  readAnswerImage(folder: string, path: string): Promise<string>;
  /** 답이 가리키는 마크다운 문서의 글이다. */
  readAnswerDocument(folder: string, path: string): Promise<string>;
  /** 답이 가리키는 영상이나 소리를 재생할 `akra-media:` 주소이다. */
  answerMediaUrl(folder: string, path: string): Promise<string>;
  /** 로컬의 알려진 자동화 정책 파일을 편집기로 연다. 누락된 파일을 여기서 만들지 않는다. */
  openIssueAutomationPolicyFile(request: IssueAutomationPolicyFileRequest): Promise<void>;
  /** main의 별도 시스템 확인 창을 거친다. 확인 증거는 반환하지 않는다. */
  confirmIssueDecision(request: ConfirmIssueDecisionRequest): Promise<IssueConfirmationResponse>;
  confirmIssueAutomationMode(request: ConfirmIssueAutomationModeRequest): Promise<IssueConfirmationResponse>;
  confirmIssueAutonomy(request: ConfirmIssueAutonomyRequest): Promise<IssueConfirmationResponse>;
  confirmIssueBindingResume(request: ConfirmIssueBindingResumeRequest): Promise<IssueConfirmationResponse>;
  confirmIssueCommentRequest(request: ConfirmIssueCommentRequest): Promise<IssueConfirmationResponse>;
  confirmTaskCriterionWaiver(request: ConfirmTaskCriterionWaiverRequest): Promise<IssueConfirmationResponse>;
  /** 브랜치가 기준 브랜치 뒤에 더한 커밋과 그 브랜치의 PR 을 읽는다. `fresh` 이면 잠깐 저장해 둔 PR 을 쓰지 않고 다시 묻는다. */
  gitBranchSummary(cwd: string, fresh: boolean, localOnly?: boolean): Promise<GitBranchSummary>;
  /** 커밋 하나의 변경을 읽는다. */
  gitCommitDiff(cwd: string, sha: string): Promise<GitCommitDiff>;
  /** 현재 브랜치를 `origin` 의 같은 이름 브랜치로 push 한다. main 이 먼저 사용자에게 확인한다. 강제 push 는 하지 않는다. */
  gitPush(cwd: string): Promise<GitPublishResult>;
  /** `origin` 의 새 커밋을 가져온다. `origin` 의 원격 추적 브랜치만 바꾼다. */
  gitFetch(cwd: string): Promise<GitActionResult>;
  /** `origin` 을 마지막으로 가져온 때이다 (Unix 초). `origin` 이 없으면 null 이다. */
  gitFetchedAt(cwd: string): Promise<number | "unknown" | null>;
  /** 이미 가져온 원격 브랜치의 새 커밋을 받는다. 갈라졌거나 커밋하지 않은 변경과 겹치면 거절한다. */
  gitFastForward(cwd: string, target: FastForwardTarget): Promise<GitActionResult>;
  /** 커밋하지 않은 변경과 push 전 커밋을 새 브랜치로 옮긴다. 파일은 바뀌지 않는다. */
  gitNewBranch(cwd: string, target: NewBranch): Promise<NewBranchResult>;
  /** PR 이 병합된 브랜치를 떠나 이미 가져온 `origin` 의 기준 브랜치로 간다. 병합된 브랜치는 지우지 않는다. */
  gitReturnToBase(cwd: string, target: ReturnToBase): Promise<ReturnToBaseResult>;
  /** 이 PC 에 남은 합쳐진 브랜치를 찾는다. */
  gitMergedBranches(cwd: string): Promise<MergedBranchesResult>;
  /** 찾아서 보인 것 가운데 고른 브랜치를 지운다. 커밋이 그대로일 때만 지운다. 원격은 바꾸지 않는다. */
  gitDeleteBranches(cwd: string, branches: MergedBranch[]): Promise<DeleteBranchesResult>;
  gitOperator(cwd: string, action: "list" | "review" | "add" | "remove" | "force-push" | "group-preview" | "group-publish", branch?: string): Promise<string>;
  /** 현재 브랜치의 PR 을 gh 로 만든다. main 이 저장소, 브랜치, gh 계정을 보여 주고 사용자에게 확인한다. */
  gitCreatePullRequest(cwd: string, draft: PullRequestDraft): Promise<GitPublishResult>;
  remote: RemoteHostBridge;
  terminal: TerminalBridge;
  browser: BrowserBridge;
  /** 대화 안의 모델이 이 창을 다루는 UI 도구 호출이다 (plan 36). main 이 보내고 renderer 가 답한다. */
  reportDesktopAgentScope(scope: string | null): void;
  onDesktopAgentAction(listener: (action: import("./desktopAgent").DesktopAgentAction) => void): () => void;
  answerDesktopAgentAction(id: string, answer: import("./desktopAgent").DesktopAgentAnswer): void;
  agentUi: AgentUiBridge;
  tunnel: import("./tunnelMonitor").TunnelMonitorBridge;
  delegatedChat: import("./delegatedChatSettings").DelegatedChatSettingsBridge & {
    onManualClosed(listener: () => void): () => void;
    enabled(): Promise<boolean>;
    /** Opens the isolated ChatGPT window for manual use. */
    open(conversationUrl?: string): Promise<boolean>;
  };
  github: GitHubBridge;
  providerCredentials: ProviderCredentialBridge;
  notion: NotionBridge;
  dots: DotsBridge;
  searchModel: SearchModelBridge;
  zoom: ZoomBridge;
  /** 이 앱의 창 가운데 하나에 포커스가 있는지 묻는다. 브라우저 패널에 포커스가 있어도 true 이다. */
  isAppFocused(scope?: "window"): Promise<boolean>;
  settings: SettingsBridge;
  skills: SkillsBridge;
  /** 로컬 복원본 창을 연다 (#2427). 복원한 글은 이 버스로 오지 않는다. */
  vaultRestore: VaultRestoreOpenerBridge;
  openEvidencePreview?(target: EvidencePreview, review?: "pass" | "fail"): Promise<void>;
}

/** 앱 설정이다 (plan 26 U2). 값은 main 이 가지고 저장한다. */
interface SettingsBridge {
  get(): Promise<AppSettings>;
  /** 설정의 한 부분을 바꾼다. main 이 지금 값에 합치고, 검증하고, 저장한 값을 돌려준다. */
  set(patch: AppSettingsPatch): Promise<AppSettings>;
  /** 이 PC 에 있는 편집기이다. */
  editors(): Promise<Editor[]>;
  /** 설정이 바뀌면 부른다. 다른 창에서 바꾼 것도 온다. */
  onChanged(listener: (settings: AppSettings) => void): () => void;
  /** 앱 메뉴의 "설정…" 을 고르면 부른다. */
  onOpen(listener: () => void): () => void;
  /** 이 창에 실행 중인 턴이 있는지 알린다. main 이 "일할 때만 잠자기 방지"에 쓴다. `elsewhere` 는 터미널이나 Codex 앱이 일하는 것이고, 잠자기에만 쓴다. */
  reportWorking(working: boolean, activeThreadIds: readonly string[] | null, elsewhere: boolean): void;
  /** 창을 닫으면 끊기는 것의 수이다: 예약과, 이 창이 구독한 대화에서 에이전트가 켜 둔 명령. main 이 닫기 전에 묻는다. */
  reportReservations(count: number, commands: number): void;
  /** 사용자가 고른 밝기와 이 창의 바탕색(`rgb(…)`)이다. main 이 창의 바탕, 제목 막대, 운영체제의 메뉴에 쓴다. */
  reportTheme(choice: "system" | "light" | "dark", background: string): void;
  /** 이 창에 저장하지 않은 이슈 글이 있는지 알린다. main 이 창 닫기, 종료, 새로 고침 전에 묻는다. */
  reportUnsaved(texts: readonly UnsavedText[]): void;
  reportAttention(kernel: string | null, count: number): void;
}

/** 영역별 확대이다 (#2626). 값은 main 이 가지고 저장한다. renderer 가 영역마다 CSS `zoom` 으로 적용한다. */
interface ZoomBridge {
  get(): Promise<ZoomFactors>;
  /** 한 영역을 한 단계 확대하거나 축소하거나 100% 로 되돌린다. main 이 영역 이름을 검증한다. */
  step(scope: ZoomScope, direction: ZoomDirection): void;
  /** 확대 값이 바뀌면 부른다. 다른 창에서 바꾼 것도 온다. `scope` 는 바뀐 영역, `here` 는 이 창에서 바꿨는지이다. */
  onChanged(listener: (factors: ZoomFactors, scope: ZoomScope, here: boolean) => void): () => void;
  /** 메뉴나 단축키(⌘+ / ⌘− / ⌘0)이다. 어느 영역을 바꿀지는 이 창이 포커스로 정한다. */
  onCommand(listener: (direction: ZoomDirection) => void): () => void;
}

/** dots 클라우드 호스트의 활성화 설정이다 (plan 25 §3.2). Gateway 를 다시 시작해야 적용된다. */
interface DotsBridge {
  getEnabled(): Promise<boolean>;
  /** 플래그를 바꾸고 새 상태를 돌려준다. Gateway 재시작 전에는 적용되지 않는다. */
  setEnabled(enabled: boolean): Promise<boolean>;
  /**
   * 그 dot 과의 대화만 보이는 작은 창을 연다. 이미 열려 있으면 그 창을 앞으로 가져온다. `draft` 는 옆 칸에서 쓰던
   * 글이다: 새로 여는 창이 `takeDraft` 로 받는다. 답은 창을 새로 열었는지이다. 이미 있던 창은 `draft` 를 받지
   * 않으므로 false 이다: 부른 쪽이 자기 글을 지우면 안 된다.
   */
  openWindow(host: string, dotId: string, draft?: string): Promise<boolean>;
  /** dot 창이 부른다: 이 창을 열 때 넘겨받은 쓰던 글을 한 번 가져간다. 없으면 null 이다. */
  takeDraft(host: string, dotId: string): Promise<string | null>;
  /** 그 dot 의 창이 열려 있는지이다. */
  hasWindow(host: string, dotId: string): Promise<boolean>;
  /** dot 창이 부른다: 대화와 쓰던 글을 그 창을 연 본 창의 옆 칸으로 옮기고 dot 창을 닫는다. */
  dock(host: string, dotId: string, draft: string): void;
  /** 본 창이 듣는다: dot 창이 대화를 옆 칸으로 옮겼다. `draft` 는 그 창에서 쓰던 글이다. */
  onDock(listener: (host: string, dotId: string, draft: string) => void): () => void;
  /** dot 창이 부른다: 사용자가 이 창에서 그 dot 의 새 답을 봤다. 다른 창들이 안 읽음 표시를 지운다. */
  reportSeen(host: string, dotId: string): void;
  /** 본 창이 듣는다: 사용자가 dot 창에서 그 dot 의 새 답을 봤다. */
  onSeen(listener: (host: string, dotId: string) => void): () => void;
  /** 이 앱을 켠 동안 사용자가 그 dot 에 보내기를 허락했는지이다. 본 창과 dot 창이 같은 답을 받는다. */
  isSendAllowed(dotId: string): Promise<boolean>;
  /** 사용자가 그 dot 에 보내기를 허락했다고 적는다. 앱을 끄면 사라진다. */
  allowSend(dotId: string): void;
}

/** dot 창의 주소에 넣는 dot id 이다. 주소와 파일 이름에 안전한 글자만 받는다. */
export function isDotId(dotId: unknown): dotId is string {
  return typeof dotId === "string" && /^[A-Za-z0-9_-]{1,128}$/.test(dotId);
}


/** 복원본 창의 window.akra.vaultRestore 에만 허용하는 함수이다. 일반 창에는 이 권한이 없다. */
export interface VaultRestoreBridge {
  exportBackup(generation: number): Promise<import("./vaultRestore").VaultBackupExport>;
  previewBackup(generation: number, archive: Uint8Array, recoveryKey: string): Promise<import("./vaultRestore").VaultBackupPreview>;
  /** 수신 함수를 등록했다고 알린다. 처음이면 main 이 확인을 시작한다. 다시 오면 (화면을 다시 불러옴) 잠근다. */
  ready(): void;
  onState(listener: (state: VaultRestoreViewState, viewGeneration: number, backupAvailable: boolean) => void): () => void;
  /** 현재 화면의 세대에 묶어 다시 사용자 확인을 거쳐 연다. */
  unlock(viewGeneration: number): void;
  lock(): void;
  /** 현재 화면의 세대에 묶어 재연결 검토의 값을 읽는다. */
  review(viewGeneration: number): void;
  /** 이전 화면에서 지연된 승인을 새 검토에 적용하지 않는다. */
  reconnect(viewGeneration: number, mappings: VaultApprovedMapping[]): void;
}

/** 일반 창이 쓰는 함수이다. 창을 열고 닫게 할 뿐이다. 복원본의 상태와 글은 받지 못한다. */
interface VaultRestoreOpenerBridge {
  /** 이슈의 로컬 복원본 창을 연다. 열람은 그 창에서 사용자가 확인한 뒤에만 된다. */
  open(target: VaultRestoreTarget): Promise<void>;
  /** 이 창의 프로젝트(열린 스레드의 폴더)가 바뀌었다. 이 창이 연 복원본을 다시 잠근다. */
  projectChanged(): void;
}


/** 복원 전용 창의 window.akra 계약. 일반 창의 Gateway, 브라우저, 파일 접근 권한을 포함하지 않는다. */
export interface AkraVaultRestoreBridge {
  readonly vaultRestore: VaultRestoreBridge;
}
