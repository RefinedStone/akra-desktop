// renderer 에 노출하는 것은 AkraBridge 의 함수뿐이다. Node API 와 ipcRenderer 자체는 노출하지 않는다.
import { contextBridge, ipcRenderer, type IpcRendererEvent, webUtils } from "electron";
import type { DelegatedChatSettingsState } from "../shared/delegatedChatSettings";
import type { GitHunkAction, GitHunkDiff } from "../shared/gitHunks";
import type { BrowserAgentState } from "../shared/browserAgent";
import type { AgentUiThreadState, UiCallRequest } from "../shared/agentUi";
import type { ZoomDirection, ZoomFactors, ZoomScope } from "../shared/zoom";

import {
  type AkraBridge,
  type BrowserBounds,
  type BrowserCommand,
  type BrowserSettings,
  type BrowserState,
  type ConnectionState,
  type GitHubProject,
  type GitHubSummary,
  type GitActionResult,
  type GitBranchSummary,
  type GitCommitDiff,
  type GitPublishResult,
  type PullRequestDraft,
  type GitFileAction,
  type GitFileDiff,
  type GitStatusResult,
  type IssueAutomationPolicyFileRequest,
  type PullRequestHandoff,
  IPC_CHANNELS,
  type TerminalOpenRequest,
  type TerminalOpenResult,
} from "../shared/bridge";

/** Electron 이 main 의 오류 앞에 붙이는 channel 이름을 뺀다. 화면은 오류의 글을 그대로 보인다. */
const invoke: typeof ipcRenderer.invoke = (channel, ...args) => ipcRenderer.invoke(channel, ...args).catch((error: unknown) => {
  throw new Error((error instanceof Error ? error.message : String(error)).replace(/^Error invoking remote method '[^']+': (?:Error: )?/, ""));
});

function listen<T extends unknown[]>(channel: string, listener: (...args: T) => void): () => void {
  const handler = (_event: IpcRendererEvent, ...args: unknown[]) => listener(...(args as T));
  ipcRenderer.on(channel, handler);
  return () => ipcRenderer.removeListener(channel, handler);
}

const bridge: AkraBridge = {
  diagnostics: {
    preview: (versions) => invoke(IPC_CHANNELS.diagnosticsPreview, versions),
    save: (id) => invoke(IPC_CHANNELS.diagnosticsSave, id),
    discard: (id) => invoke(IPC_CHANNELS.diagnosticsDiscard, id),
  },
  revealStoragePath: (request) => invoke(IPC_CHANNELS.storageReveal, request),
  restartGateway: () => invoke(IPC_CHANNELS.gatewayRestart),
  send(text: string): void {
    ipcRenderer.send(IPC_CHANNELS.send, text);
  },
  onMessage(listener: (text: string) => void): () => void {
    const handler = (_event: IpcRendererEvent, text: string) => listener(text);
    ipcRenderer.on(IPC_CHANNELS.message, handler);
    return () => ipcRenderer.removeListener(IPC_CHANNELS.message, handler);
  },
  onConnectionState(listener: (state: ConnectionState) => void): () => void {
    const handler = (_event: IpcRendererEvent, state: ConnectionState) => listener(state);
    ipcRenderer.on(IPC_CHANNELS.connectionState, handler);
    return () => ipcRenderer.removeListener(IPC_CHANNELS.connectionState, handler);
  },
  ready(): void {
    ipcRenderer.send(IPC_CHANNELS.ready);
  },
  newWindow: () => ipcRenderer.send(IPC_CHANNELS.newWindow),
  remote: {
    open: (host) => ipcRenderer.send(IPC_CHANNELS.remoteOpen, host),
    close: (host) => ipcRenderer.send(IPC_CHANNELS.remoteClose, host),
    send: (host, text) => ipcRenderer.send(IPC_CHANNELS.remoteSend, host, text),
    onMessage: (listener) => listen<[string, string]>(IPC_CHANNELS.remoteMessage, listener),
    onConnectionState: (listener) => listen<[string, ConnectionState]>(IPC_CHANNELS.remoteState, listener),
  },
  freeSpace: (path) => invoke(IPC_CHANNELS.freeSpace, path),
  async folderExists(path: string): Promise<boolean> {
    return (await invoke(IPC_CHANNELS.folderExists, path)) === true;
  },
  async chooseFolder(): Promise<string | null> {
    const folder: unknown = await invoke(IPC_CHANNELS.chooseFolder);
    return typeof folder === "string" ? folder : null;
  },
  async filePath(file: File): Promise<string> {
    return webUtils.getPathForFile(file);
  },
  async openFolder(path: string): Promise<boolean> {
    return (await invoke(IPC_CHANNELS.openFolder, path)) === true;
  },
  codexAppKnows(codexHome: string): Promise<boolean> {
    return invoke(IPC_CHANNELS.codexAppKnows, codexHome) as Promise<boolean>;
  },
  openCodexThread(threadId: string): Promise<boolean> {
    return invoke(IPC_CHANNELS.openCodexThread, threadId) as Promise<boolean>;
  },
  gitRoots(paths: readonly string[]): Promise<(string | null)[]> {
    return invoke(IPC_CHANNELS.gitRoots, paths) as Promise<(string | null)[]>;
  },
  realFolders(folders: readonly string[]): Promise<string[]> {
    return invoke(IPC_CHANNELS.realFolders, folders) as Promise<string[]>;
  },
  gitStatus(cwd: string, localOnly?: boolean): Promise<GitStatusResult> {
    return invoke(IPC_CHANNELS.gitStatus, cwd, localOnly) as Promise<GitStatusResult>;
  },
  gitFileDiff(cwd: string, path: string, untracked: boolean, source?: Parameters<AkraBridge["gitFileDiff"]>[3], localOnly?: boolean): Promise<GitFileDiff> {
    return invoke(IPC_CHANNELS.gitFileDiff, cwd, path, untracked, source, localOnly) as Promise<GitFileDiff>;
  },
  gitFileAction(cwd: string, action: GitFileAction, path: string): Promise<GitActionResult> {
    return invoke(IPC_CHANNELS.gitFileAction, cwd, action, path) as Promise<GitActionResult>;
  },
  gitDiffContext: (cwd, request) => invoke(IPC_CHANNELS.gitDiffContext, cwd, request),
  gitHunks(cwd: string, path: string): Promise<GitHunkDiff> {
    return invoke(IPC_CHANNELS.gitHunks, cwd, path);
  },
  gitHunkAction(cwd: string, action: GitHunkAction, path: string, hunkId: string): Promise<GitActionResult> {
    return invoke(IPC_CHANNELS.gitHunkAction, cwd, action, path, hunkId);
  },
  gitOpenFile(cwd: string, path: string): Promise<void> {
    return invoke(IPC_CHANNELS.gitOpenFile, cwd, path) as Promise<void>;
  },
  openAnswerFile(folder: string, path: string, line: number | null): Promise<void> {
    return invoke(IPC_CHANNELS.openAnswerFile, folder, path, line) as Promise<void>;
  },
  readAnswerImage: (folder, path) => invoke(IPC_CHANNELS.readAnswerImage, folder, path),
  readAnswerDocument: (folder, path) => invoke(IPC_CHANNELS.readAnswerDocument, folder, path),
  findAnswerFiles: (folder, names) => invoke(IPC_CHANNELS.findAnswerFiles, folder, names),
  answerMediaUrl: (folder, path) => invoke(IPC_CHANNELS.answerMediaUrl, folder, path),
  openIssueAutomationPolicyFile(request: IssueAutomationPolicyFileRequest): Promise<void> {
    return invoke(IPC_CHANNELS.issueAutomationPolicyOpenFile, request) as Promise<void>;
  },
  confirmIssueDecision: (request) => invoke(IPC_CHANNELS.confirmIssueDecision, request),
  confirmIssueAutomationMode: (request) => invoke(IPC_CHANNELS.confirmIssueAutomationMode, request),
  confirmIssueAutonomy: (request) => invoke(IPC_CHANNELS.confirmIssueAutonomy, request),
  confirmIssueBindingResume: (request) => invoke(IPC_CHANNELS.confirmIssueBindingResume, request),
  confirmIssueCommentRequest: (request) => invoke(IPC_CHANNELS.confirmIssueCommentRequest, request),
  confirmTaskCriterionWaiver: (request) => invoke(IPC_CHANNELS.confirmTaskCriterionWaiver, request),
  gitBranchSummary(cwd: string, fresh: boolean, localOnly?: boolean): Promise<GitBranchSummary> {
    return invoke(IPC_CHANNELS.gitBranchSummary, cwd, fresh, localOnly) as Promise<GitBranchSummary>;
  },
  gitCommitDiff(cwd: string, sha: string): Promise<GitCommitDiff> {
    return invoke(IPC_CHANNELS.gitCommitDiff, cwd, sha) as Promise<GitCommitDiff>;
  },
  gitOperator(cwd, action, branch) { return invoke(IPC_CHANNELS.gitOperator, cwd, action, branch); },
  gitStageAll(cwd, stage) { return invoke(IPC_CHANNELS.gitStageAll, cwd, stage); },
  gitCommit(cwd, message, stagedId) { return invoke(IPC_CHANNELS.gitCommit, cwd, message, stagedId); },
  gitPush(cwd: string): Promise<GitPublishResult> {
    return invoke(IPC_CHANNELS.gitPush, cwd) as Promise<GitPublishResult>;
  },
  gitFetch(cwd) { return invoke(IPC_CHANNELS.gitFetch, cwd); },
  gitFetchedAt(cwd) { return invoke(IPC_CHANNELS.gitFetchedAt, cwd); },
  gitFastForward(cwd, target) { return invoke(IPC_CHANNELS.gitFastForward, cwd, target); },
  gitChangedText(cwd, source) { return invoke(IPC_CHANNELS.gitChangedText, cwd, source); },
  gitCommitPictures(cwd, sha, before, after) { return invoke(IPC_CHANNELS.gitCommitPictures, cwd, sha, before, after); },
  gitPictures(cwd, snapshotId) { return invoke(IPC_CHANNELS.gitPictures, cwd, snapshotId); },
  gitNewBranch(cwd, target) { return invoke(IPC_CHANNELS.gitNewBranch, cwd, target); },
  gitReturnToBase(cwd, target) { return invoke(IPC_CHANNELS.gitReturnToBase, cwd, target); },
  gitMergedBranches(cwd) { return invoke(IPC_CHANNELS.gitMergedBranches, cwd); },
  gitDeleteBranches(cwd, branches) { return invoke(IPC_CHANNELS.gitDeleteBranches, cwd, branches); },
  gitCreatePullRequest(cwd: string, draft: PullRequestDraft): Promise<GitPublishResult> {
    return invoke(IPC_CHANNELS.gitCreatePullRequest, cwd, draft) as Promise<GitPublishResult>;
  },
  terminal: {
    open(request: TerminalOpenRequest): Promise<TerminalOpenResult> {
      return invoke(IPC_CHANNELS.terminalOpen, request) as Promise<TerminalOpenResult>;
    },
    write(id: number, data: string): void {
      ipcRenderer.send(IPC_CHANNELS.terminalWrite, id, data);
    },
    resize(id: number, cols: number, rows: number): void {
      ipcRenderer.send(IPC_CHANNELS.terminalResize, id, cols, rows);
    },
    close(id: number): void {
      ipcRenderer.send(IPC_CHANNELS.terminalClose, id);
    },
    onData: (listener) => listen<[number, string]>(IPC_CHANNELS.terminalData, listener),
    onExit: (listener) => listen<[number, number]>(IPC_CHANNELS.terminalExit, listener),
  },
  browser: {
    agent: {
      prepare: (bundles) => invoke(IPC_CHANNELS.browserAgentPrepare, bundles),
      bind: (id, thread) => invoke(IPC_CHANNELS.browserAgentBind, id, thread),
      claimUi: (thread) => invoke(IPC_CHANNELS.browserAgentClaimUi, thread),
      commitUiClaim: (id) => invoke(IPC_CHANNELS.browserAgentCommitUiClaim, id),
      releaseUiClaim: (id) => invoke(IPC_CHANNELS.browserAgentReleaseUiClaim, id),
      release: (id) => invoke(IPC_CHANNELS.browserAgentRelease, id),
      setActiveThread: (thread) => invoke(IPC_CHANNELS.browserAgentActiveThread, thread),
      pause: () => invoke(IPC_CHANNELS.browserAgentPause),
      resume: () => invoke(IPC_CHANNELS.browserAgentResume),
      status: () => invoke(IPC_CHANNELS.browserAgentStatus),
      onState: (listener) => listen<[BrowserAgentState]>(IPC_CHANNELS.browserAgentState, listener),
    },
    show(profileId: string, bounds: BrowserBounds, url: string | null): Promise<BrowserState> {
      return invoke(IPC_CHANNELS.browserShow, profileId, bounds, url) as Promise<BrowserState>;
    },
    setBounds(bounds: BrowserBounds): void {
      ipcRenderer.send(IPC_CHANNELS.browserBounds, bounds);
    },
    hide(): void {
      ipcRenderer.send(IPC_CHANNELS.browserHide);
    },
    navigate(input: string): Promise<boolean> {
      return invoke(IPC_CHANNELS.browserNavigate, input) as Promise<boolean>;
    },
    command(command: BrowserCommand): void {
      ipcRenderer.send(IPC_CHANNELS.browserCommand, command);
    },
    onState: (listener) => listen<[BrowserState]>(IPC_CHANNELS.browserState, listener),
    loadSettings(): Promise<BrowserSettings> {
      return invoke(IPC_CHANNELS.browserLoadSettings) as Promise<BrowserSettings>;
    },
    saveSettings(settings: BrowserSettings): Promise<BrowserSettings> {
      return invoke(IPC_CHANNELS.browserSaveSettings, settings) as Promise<BrowserSettings>;
    },
    removeProfile: (profileId) => invoke(IPC_CHANNELS.browserRemoveProfile, profileId),
  },
  github: {
    summary(): Promise<GitHubSummary> {
      return invoke(IPC_CHANNELS.githubSummary) as Promise<GitHubSummary>;
    },
    reviewPrompt(url: string, cwd: string | null): Promise<PullRequestHandoff> {
      return invoke(IPC_CHANNELS.githubReviewPrompt, url, cwd) as Promise<PullRequestHandoff>;
    },
    failedChecks: (prUrl, headOid) => invoke(IPC_CHANNELS.githubFailedChecks, prUrl, headOid),
    checkExcerpt: (prUrl, headOid, checkId) => invoke(IPC_CHANNELS.githubCheckExcerpt, prUrl, headOid, checkId),
    reviewComments: (prUrl, headOid) => invoke(IPC_CHANNELS.githubReviewComments, prUrl, headOid),
    project(project: string): Promise<GitHubProject> {
      return invoke(IPC_CHANNELS.githubProject, project) as Promise<GitHubProject>;
    },
    repository(cwd: string): Promise<string | null> {
      return invoke(IPC_CHANNELS.githubRepository, cwd) as Promise<string | null>;
    },
    openExternal(url: string): void {
      ipcRenderer.send(IPC_CHANNELS.openExternal, url);
    },
  },
  providerCredentials: {
    legacyStatus: provider => invoke(IPC_CHANNELS.providerLegacyStatus, provider),
    migrateLegacy: target => invoke(IPC_CHANNELS.providerMigrateLegacy, target),
    prepareLegacyDisconnect: request => invoke(IPC_CHANNELS.providerPrepareDisconnect, request),
    cleanupLegacy: request => invoke(IPC_CHANNELS.providerCleanupLegacy, request),
    openExternal: request => invoke(IPC_CHANNELS.providerOpenExternal, request),
  },
  notion: {
    openExternal(url: string): void {
      ipcRenderer.send(IPC_CHANNELS.openExternal, url);
    },
  },
  dots: {
    getEnabled(): Promise<boolean> {
      return invoke(IPC_CHANNELS.dotsGetEnabled) as Promise<boolean>;
    },
    setEnabled(enabled: boolean): Promise<boolean> {
      return invoke(IPC_CHANNELS.dotsSetEnabled, enabled) as Promise<boolean>;
    },
    openWindow(host: string, dotId: string, draft?: string): Promise<boolean> {
      return invoke(IPC_CHANNELS.dotsOpenWindow, host, dotId, draft) as Promise<boolean>;
    },
    takeDraft(host: string, dotId: string): Promise<string | null> {
      return invoke(IPC_CHANNELS.dotsTakeDraft, host, dotId) as Promise<string | null>;
    },
    hasWindow(host: string, dotId: string): Promise<boolean> {
      return invoke(IPC_CHANNELS.dotsHasWindow, host, dotId) as Promise<boolean>;
    },
    dock(host: string, dotId: string, draft: string): void {
      ipcRenderer.send(IPC_CHANNELS.dotsDock, host, dotId, draft);
    },
    onDock(listener: (host: string, dotId: string, draft: string) => void): () => void {
      const handler = (_event: IpcRendererEvent, host: string, dotId: string, draft: string) => listener(host, dotId, draft);
      ipcRenderer.on(IPC_CHANNELS.dotsDocked, handler);
      return () => ipcRenderer.removeListener(IPC_CHANNELS.dotsDocked, handler);
    },
    reportSeen(host: string, dotId: string): void {
      ipcRenderer.send(IPC_CHANNELS.dotsReportSeen, host, dotId);
    },
    onSeen(listener: (host: string, dotId: string) => void): () => void {
      const handler = (_event: IpcRendererEvent, host: string, dotId: string) => listener(host, dotId);
      ipcRenderer.on(IPC_CHANNELS.dotsSeen, handler);
      return () => ipcRenderer.removeListener(IPC_CHANNELS.dotsSeen, handler);
    },
    isSendAllowed(dotId: string): Promise<boolean> {
      return invoke(IPC_CHANNELS.dotsSendAllowed, dotId) as Promise<boolean>;
    },
    allowSend(dotId: string): void {
      ipcRenderer.send(IPC_CHANNELS.dotsAllowSend, dotId);
    },
  },
  isAppFocused: (scope) => invoke(IPC_CHANNELS.appFocused, scope) as Promise<boolean>,
  zoom: {
    get(): Promise<ZoomFactors> {
      return invoke(IPC_CHANNELS.zoomGet) as Promise<ZoomFactors>;
    },
    step: (scope, direction) => ipcRenderer.send(IPC_CHANNELS.zoomStep, scope, direction),
    onChanged: (listener) => listen<[ZoomFactors, ZoomScope, boolean]>(IPC_CHANNELS.zoomChanged, listener),
    onCommand: (listener) => listen<[ZoomDirection]>(IPC_CHANNELS.zoomCommand, listener),
  },
  searchModel: {
    get: () => invoke(IPC_CHANNELS.searchModelGet),
    download: () => ipcRenderer.send(IPC_CHANNELS.searchModelDownload),
    stop: () => ipcRenderer.send(IPC_CHANNELS.searchModelStop),
    discard: () => invoke(IPC_CHANNELS.searchModelDiscard),
    remove: () => invoke(IPC_CHANNELS.searchModelRemove),
    onChanged: (listener) => listen(IPC_CHANNELS.searchModelChanged, listener),
  },
  settings: {
    get: () => invoke(IPC_CHANNELS.settingsGet),
    set: (settings) => invoke(IPC_CHANNELS.settingsSet, settings),
    editors: () => invoke(IPC_CHANNELS.settingsEditors),
    onChanged: (listener) => listen(IPC_CHANNELS.settingsChanged, listener),
    onOpen: (listener) => listen(IPC_CHANNELS.settingsOpen, listener),
    reportWorking: (working, threads, elsewhere) => ipcRenderer.send(IPC_CHANNELS.reportWorking, working, threads, elsewhere),
    reportTheme: (choice, background) => ipcRenderer.send(IPC_CHANNELS.reportTheme, choice, background),
    reportUnsaved: texts => ipcRenderer.send(IPC_CHANNELS.reportUnsaved, texts),
    reportReservations: (count, commands) => ipcRenderer.send(IPC_CHANNELS.reportReservations, count, commands),
    reportAttention: (kernel, count) => ipcRenderer.send(IPC_CHANNELS.reportAttention, kernel, count),
  },
  openEvidencePreview: (target, review) => invoke(IPC_CHANNELS.evidencePreview, target, review),
  vaultRestore: {
    open: (target) => invoke(IPC_CHANNELS.vaultRestoreOpen, target),
    projectChanged: () => ipcRenderer.send(IPC_CHANNELS.vaultRestoreProjectChanged),
  },
  reportDesktopAgentScope: (scope) => ipcRenderer.send(IPC_CHANNELS.desktopAgentScope, scope),
  onDesktopAgentAction: (listener) => listen<[import("../shared/desktopAgent").DesktopAgentAction]>(IPC_CHANNELS.desktopAgentAction, listener),
  answerDesktopAgentAction: (id, answer) => ipcRenderer.send(IPC_CHANNELS.desktopAgentAnswer, id, answer),
  agentUi: {
    claimReply: (threadId, target) => invoke(IPC_CHANNELS.agentUiClaimReply, threadId, target),
    finishReply: (token, dispatched) => invoke(IPC_CHANNELS.agentUiFinishReply, token, dispatched),
    onCall: (listener) => listen<[UiCallRequest]>(IPC_CHANNELS.agentUiCall, listener),
    answer: (callId, answer) => ipcRenderer.send(IPC_CHANNELS.agentUiAnswer, callId, answer),
    state: (threadId) => invoke(IPC_CHANNELS.agentUiThreadState, threadId),
    setEnabled: (threadId, enabled) => invoke(IPC_CHANNELS.agentUiSetEnabled, threadId, enabled),
    onState: (listener) => listen<[AgentUiThreadState]>(IPC_CHANNELS.agentUiStateChanged, listener),
    onAsked: (listener) => listen<[string]>(IPC_CHANNELS.agentUiAsked, listener),
    turn: (threadId, turnId) => ipcRenderer.send(IPC_CHANNELS.agentUiTurn, threadId, turnId),
  },
  tunnel: {
    toolHosts: () => invoke(IPC_CHANNELS.tunnelToolHosts),
    observe: () => invoke(IPC_CHANNELS.tunnelObserve),
    install: () => invoke(IPC_CHANNELS.tunnelInstall),
    control: request => invoke(IPC_CHANNELS.tunnelControl, request),
    images: () => invoke(IPC_CHANNELS.tunnelImages),
    preview: (id) => invoke(IPC_CHANNELS.tunnelPreview, id),
  },
  delegatedChat: {
    onManualClosed: listener => listen(IPC_CHANNELS.delegatedChatManualClosed, listener),
    enabled: () => invoke(IPC_CHANNELS.delegatedChatEnabled),
    state: () => invoke(IPC_CHANNELS.delegatedChatSettings),
    setEnabled: (enabled) => invoke(IPC_CHANNELS.delegatedChatSetEnabled, enabled),
    onChanged: (listener) => listen<[DelegatedChatSettingsState]>(IPC_CHANNELS.delegatedChatChanged, listener),
    open: (conversationUrl) => invoke(IPC_CHANNELS.delegatedChatOpen, conversationUrl),
  },
  skills: {
    list: (request) => invoke(IPC_CHANNELS.skillsList, request),
    link: (identity, source) => invoke(IPC_CHANNELS.skillsLink, identity, source),
    check: (identity) => invoke(IPC_CHANNELS.skillsCheck, identity),
    linkAll: (links) => invoke(IPC_CHANNELS.skillsLinkAll, links),
    checkAll: (identities) => invoke(IPC_CHANNELS.skillsCheckAll, identities),
    read: (identity) => invoke(IPC_CHANNELS.skillsRead, identity),
    find: (repository) => invoke(IPC_CHANNELS.skillsFind, repository),
    preview: (identity) => invoke(IPC_CHANNELS.skillsPreview, identity),
    apply: (identity, approval) => invoke(IPC_CHANNELS.skillsApply, identity, approval),
    rollback: (identity, localHash) => invoke(IPC_CHANNELS.skillsRollback, identity, localHash),
  },
};

contextBridge.exposeInMainWorld("akra", bridge);
