// 화면 시나리오(plan 44)의 bridge 멤버 분류이다. `AkraBridge` 에 멤버가 더해지면 이 표가 tsc 에서 실패한다.
import type { AkraBridge } from "../../shared/bridge";

type AnyFunction = (...args: never[]) => unknown;

/**
 * 멤버 하나의 종류이다. 서명에서 정한다: 해제 함수를 돌려주면 구독, Promise 를 돌려주면 호출, 아무것도 돌려주지 않으면
 * 알림이다. 다른 모양이면 `never` 라서 표를 채울 수 없다. 그때는 이 분류를 먼저 넓힌다.
 */
type MemberKind<F extends AnyFunction> =
  ReturnType<F> extends () => void
    ? "subscribe"
    : ReturnType<F> extends Promise<unknown>
      ? "call"
      : [ReturnType<F>] extends [void]
        ? "notify"
        : never;

/** bridge 의 모든 멤버에 종류를 하나씩 요구한다. 객체 멤버는 그 안의 멤버를 요구한다. */
export type BridgeKinds<T> = {
  -readonly [K in keyof T]-?: NonNullable<T[K]> extends AnyFunction
    ? MemberKind<NonNullable<T[K]>>
    : BridgeKinds<NonNullable<T[K]>>;
};

/** 시나리오의 `bridge` 에 값을 줄 수 있는 멤버의 경로이다 (예: `settings.get`). 종류가 `call` 인 멤버만이다. */
export type CallPath<T, Prefix extends string = ""> = {
  [K in keyof T & string]-?: NonNullable<T[K]> extends AnyFunction
    ? MemberKind<NonNullable<T[K]>> extends "call"
      ? `${Prefix}${K}`
      : never
    : CallPath<NonNullable<T[K]>, `${Prefix}${K}.`>;
}[keyof T & string];

/** 경로가 가리키는 멤버의 서명이다. */
export type MemberAt<T, P extends string> = P extends `${infer Head}.${infer Rest}`
  ? Head extends keyof T
    ? MemberAt<NonNullable<T[Head]>, Rest>
    : never
  : P extends keyof T
    ? NonNullable<T[P]>
    : never;

export const BRIDGE_KINDS = {
  diagnostics: { preview: "call", save: "call", discard: "call" },
  revealStoragePath: "call",
  restartGateway: "call",
  send: "notify",
  onMessage: "subscribe",
  onConnectionState: "subscribe",
  ready: "notify",
  newWindow: "notify",
  chooseFolder: "call",
  folderExists: "call",
  freeSpace: "call",
  filePath: "call",
  openFolder: "call",
  codexAppKnows: "call",
  openCodexThread: "call",
  gitStatus: "call",
  gitRoots: "call",
  realFolders: "call",
  gitFileDiff: "call",
  gitChangedText: "call",
  gitPictures: "call",
  gitCommitPictures: "call",
  gitDiffContext: "call",
  gitFileAction: "call",
  gitHunks: "call",
  gitHunkAction: "call",
  gitOpenFile: "call",
  openAnswerFile: "call",
  findAnswerFiles: "call",
  readAnswerImage: "call",
  readAnswerDocument: "call",
  answerMediaUrl: "call",
  openIssueAutomationPolicyFile: "call",
  confirmIssueDecision: "call",
  confirmIssueAutomationMode: "call",
  confirmIssueAutonomy: "call",
  confirmIssueBindingResume: "call",
  confirmIssueCommentRequest: "call",
  confirmTaskCriterionWaiver: "call",
  gitBranchSummary: "call",
  gitCommitDiff: "call",
  gitStageAll: "call",
  gitCommit: "call",
  gitPush: "call",
  gitFetch: "call",
  gitFetchedAt: "call",
  gitFastForward: "call",
  gitNewBranch: "call",
  gitReturnToBase: "call",
  gitMergedBranches: "call",
  gitDeleteBranches: "call",
  gitOperator: "call",
  gitCreatePullRequest: "call",
  remote: { open: "notify", close: "notify", send: "notify", onMessage: "subscribe", onConnectionState: "subscribe" },
  terminal: { open: "call", write: "notify", resize: "notify", close: "notify", onData: "subscribe", onExit: "subscribe" },
  browser: {
    agent: {
      prepare: "call",
      bind: "call",
      claimUi: "call",
      commitUiClaim: "call",
      releaseUiClaim: "call",
      release: "call",
      setActiveThread: "call",
      pause: "call",
      resume: "call",
      status: "call",
      onState: "subscribe",
    },
    show: "call",
    setBounds: "notify",
    hide: "notify",
    navigate: "call",
    command: "notify",
    onState: "subscribe",
    loadSettings: "call",
    saveSettings: "call",
    removeProfile: "call",
  },
  reportDesktopAgentScope: "notify",
  onDesktopAgentAction: "subscribe",
  answerDesktopAgentAction: "notify",
  agentUi: {
    claimReply: "call",
    finishReply: "call",
    onCall: "subscribe",
    answer: "notify",
    state: "call",
    setEnabled: "call",
    onState: "subscribe",
    onAsked: "subscribe",
    turn: "notify",
  },
  tunnel: { toolHosts: "call", observe: "call", install: "call", control: "call", images: "call", preview: "call" },
  delegatedChat: { state: "call", setEnabled: "call", onChanged: "subscribe", onManualClosed: "subscribe", enabled: "call", open: "call" },
  github: {
    failedChecks: "call",
    checkExcerpt: "call",
    reviewComments: "call",
    summary: "call",
    reviewPrompt: "call",
    project: "call",
    repository: "call",
    openExternal: "notify",
  },
  providerCredentials: {
    legacyStatus: "call",
    migrateLegacy: "call",
    prepareLegacyDisconnect: "call",
    cleanupLegacy: "call",
    openExternal: "call",
  },
  notion: { openExternal: "notify" },
  dots: {
    getEnabled: "call",
    setEnabled: "call",
    openWindow: "call",
    takeDraft: "call",
    hasWindow: "call",
    dock: "notify",
    onDock: "subscribe",
    reportSeen: "notify",
    onSeen: "subscribe",
    isSendAllowed: "call",
    allowSend: "notify",
  },
  zoom: { get: "call", step: "notify", onChanged: "subscribe", onCommand: "subscribe" },
  searchModel: { get: "call", download: "notify", stop: "notify", discard: "call", remove: "call", onChanged: "subscribe" },
  isAppFocused: "call",
  settings: {
    get: "call",
    set: "call",
    editors: "call",
    onChanged: "subscribe",
    onOpen: "subscribe",
    reportWorking: "notify",
    reportTheme: "notify",
    reportReservations: "notify",
    reportUnsaved: "notify",
    reportAttention: "notify",
  },
  skills: { list: "call", link: "call", check: "call", linkAll: "call", checkAll: "call", read: "call", find: "call", preview: "call", apply: "call", rollback: "call" },
  vaultRestore: { open: "call", projectChanged: "notify" },
  openEvidencePreview: "call",
} as const satisfies BridgeKinds<AkraBridge>;
