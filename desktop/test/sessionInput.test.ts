// 입력과 승인 응답이 어떤 요청을 보내는지 시험한다. 서버 역할은 손으로 쓴 응답으로 대신한다 (턴 없음).
import { describe, expect, it, vi } from "vitest";
import { DEFAULT_SETTINGS } from "../src/shared/settings";

import type { AkraBridge, ConnectionState } from "../src/shared/bridge";
import { BROWSER_TOOL_NAMES } from "../src/shared/browserAgent";
import { UI_TOOL_NAMES } from "../src/shared/agentUi";
import { EMPTY_KERNEL_VIEW } from "../src/renderer/kernel/kernelConnection";
import { DesktopSession, FORK_RESPONSE_TIMEOUT_MS, forkBlockReason } from "../src/renderer/session/desktopSession";
import { ForkOutcomeJournal } from "../src/renderer/session/forkOutcomeJournal";
import type { IsolatedWorkspaceStarter } from "../src/renderer/session/isolatedWorkspace";
import { type DesktopState, mergeWorkspaceFolders, moveWorkspaceThread, removeWorkspaceThread, renameWorkspaceThread, type SessionStore } from "../src/renderer/session/desktopStore";
import type { Transcript } from "../src/renderer/conversation/transcript";
import { JsonRpcError } from "../src/renderer/rpc/jsonRpcClient";
import { setRunningCommands, useRunningCommands } from "../src/renderer/session/runningCommand";

interface Sent {
  id?: number | string;
  method?: string;
  params?: Record<string, unknown>;
  result?: unknown;
}

function harness(readOnly = false, scheduler: (callback: () => void) => void = (callback) => callback(), journal?: ForkOutcomeJournal) {
  const sent: Sent[] = [];
  const requestListeners = new Set<(message: Sent) => void>();
  let readyCalls = 0;
  const messageListeners = new Set<(text: string) => void>();
  const stateListeners = new Set<(state: ConnectionState) => void>();
  const bridge: AkraBridge = {
    diagnostics: { preview: async () => { throw new Error("not used"); }, save: async () => ({ status: "cancelled" }), discard: async () => undefined },
    confirmTaskCriterionWaiver: async () => ({ cancelled: true }),
    revealStoragePath: async () => undefined,
    restartGateway: async () => "restarted",
    newWindow: () => undefined,
    tunnel: {
      toolHosts: async () => ({ status: "missing", version: null, defaultToolHost: null, hosts: [] }),
      observe: async () => { throw new Error("not used"); }, images: async () => ({ jobs: [], skipped: 0 }),
      install: async () => { throw new Error("not used"); },
      control: async () => { throw new Error("not used"); },
      preview: async () => { throw new Error("not used"); },
    },
    delegatedChat: { onManualClosed: () => () => {}, enabled: async () => false, open: async () => false,
      state: async () => ({ enabled: false, active: false, reason: "disabled", revision: 0 }),
      setEnabled: async () => ({ enabled: false, active: false, reason: "disabled", revision: 0 }), onChanged: () => () => {},
    },
    send: (text) => {
      const message = JSON.parse(text) as Sent;
      sent.push(message);
      requestListeners.forEach((listener) => listener(message));
    },
    onMessage: (listener) => (messageListeners.add(listener), () => messageListeners.delete(listener)),
    onConnectionState: (listener) => (stateListeners.add(listener), () => stateListeners.delete(listener)),
    ready: () => {
      readyCalls += 1;
    },
    chooseFolder: async () => null,
    folderExists: async () => false,
    freeSpace: async () => null,
    realFolders: async (folders) => [...folders],
    filePath: async () => "",
    openFolder: async () => false,
    codexAppKnows: async () => false,
    openCodexThread: async () => false,
    gitStatus: async () => ({ ok: false, message: "not used" }),
    gitRoots: async () => [],
    gitFileDiff: async () => ({ kind: "binary" }),
    gitChangedText: async () => ({ patch: "", created: [], truncated: false }),
    gitCommitPictures: async () => ({ before: { missing: "absent" }, after: { missing: "absent" } }),
    gitPictures: async () => ({ before: { missing: "absent" }, after: { missing: "absent" } }),
    gitDiffContext: async () => ({ status: "unavailable", reason: "snapshot_expired" }),
    gitFileAction: async () => ({ ok: true as const }),
    gitOpenFile: async () => undefined,
    openAnswerFile: async () => undefined,
    readAnswerImage: async () => "",
    readAnswerDocument: async () => "",
    answerMediaUrl: async () => "",
    findAnswerFiles: async () => [],
    openIssueAutomationPolicyFile: async () => undefined,
    confirmIssueDecision: async () => ({ cancelled: true }),
    confirmIssueAutomationMode: async () => ({ cancelled: true }),
    confirmIssueAutonomy: async () => ({ cancelled: true }),
    confirmIssueBindingResume: async () => ({ cancelled: true }),
    confirmIssueCommentRequest: async () => ({ cancelled: true }),
    gitBranchSummary: async () => ({ ok: false as const, message: "" }),
    gitCommitDiff: async () => ({ text: "", truncated: false }),
    gitOperator: async () => { throw new Error("operator Git not expected in session test"); },
    gitStageAll: async () => ({ ok: true as const, skipped: [] }),
    gitCommit: async () => ({ ok: true as const, shortSha: "abc1234" }),
    gitPush: async () => ({ ok: true as const, url: null }),
    gitFetch: async () => ({ ok: true as const }),
    gitFetchedAt: async () => null,
    gitFastForward: async () => ({ ok: true as const }),
    gitNewBranch: async () => ({ ok: true as const, restored: false }),
    gitReturnToBase: async () => ({ ok: true as const, updated: true }),
    gitMergedBranches: async () => ({ ok: true as const, branches: [], base: null, different: 0 }),
    gitDeleteBranches: async () => ({ ok: true as const, deleted: 0, kept: 0 }),
    gitCreatePullRequest: async () => ({ ok: true as const, url: null }),
    gitHunks: async () => ({ hunks: [], message: null }),
    gitHunkAction: async () => ({ ok: true as const }),
    terminal: {
      open: async () => ({ ok: false, message: "not used" }),
      write: () => undefined,
      resize: () => undefined,
      close: () => undefined,
      onData: () => () => undefined,
      onExit: () => () => undefined,
    },
    reportDesktopAgentScope: () => {},
    onDesktopAgentAction: () => () => {},
    answerDesktopAgentAction: () => {},
    agentUi: { claimReply: async () => "test-claim", finishReply: async () => undefined, onCall: () => () => undefined, answer: () => undefined, state: async (threadId) => ({ threadId, registered: false, enabled: false }),
      setEnabled: async (threadId) => ({ threadId, registered: false, enabled: false }), onState: () => () => undefined, onAsked: () => () => undefined, turn: () => undefined },
    browser: {
      agent: {
        prepare: vi.fn(async (bundles: readonly ("browser" | "ui")[] = ["browser"]) => ({ registrationId: "registration-1", bundles, sessionFile: "/private/browser.json", command: "/app/electron", args: ["/app/browser-mcp.js"] })),
        bind: vi.fn(async () => undefined),
        claimUi: vi.fn(async () => ({ claimId: "ui-claim-1", registrationId: "registration-1", bundles: ["ui"] as const, sessionFile: "/private/browser.json", command: "/app/electron", args: ["/app/browser-mcp.js"] })),
        commitUiClaim: vi.fn(async () => true),
        releaseUiClaim: vi.fn(async () => undefined),
        release: vi.fn(async () => undefined),
        setActiveThread: vi.fn(async () => undefined),
        pause: async () => undefined,
        resume: async () => undefined,
        status: async () => ({ phase: "idle", threadId: null, lastAction: null, reason: null, attached: false }),
        onState: () => () => undefined,
      },
      show: async () => {
        throw new Error("not used");
      },
      setBounds: () => undefined,
      hide: () => undefined,
      navigate: async () => false,
      command: () => undefined,
      onState: () => () => undefined,
      loadSettings: async () => ({ profiles: [], presets: [] }),
      saveSettings: async (settings) => settings,
      removeProfile: async () => undefined,
    },
    github: {
      summary: async () => ({ login: "", myPullRequests: [], reviewRequests: [] }),
      reviewPrompt: async () => ({ text: "", folder: null }),
      failedChecks: async () => ({ items: [], truncated: false }),
      checkExcerpt: async () => { throw new Error("No check in fixture"); },
      reviewComments: async () => ({ items: [], truncated: false }),
      project: async () => ({ title: "", url: "", items: [], closedCount: 0, truncated: false }),
      repository: async () => null,
      openExternal: () => undefined,
    },
    providerCredentials: {
      legacyStatus: async () => ({ kind: "absent" }),
      migrateLegacy: async () => ({ kind: "held", reason: "unsupported" }),
      prepareLegacyDisconnect: async () => ({ kind: "prepared" }),
      cleanupLegacy: async () => ({ kind: "held", reason: "unsupported" }),
      openExternal: async () => undefined,
    },
    notion: { openExternal: () => undefined },
    dots: { getEnabled: () => Promise.resolve(false), setEnabled: () => Promise.resolve(false), openWindow: () => Promise.resolve(true), takeDraft: () => Promise.resolve(null), reportSeen: () => undefined, onSeen: () => () => undefined, hasWindow: () => Promise.resolve(false), dock: () => undefined, onDock: () => () => undefined, isSendAllowed: () => Promise.resolve(false), allowSend: () => undefined },
    remote: { open: () => undefined, close: () => undefined, send: () => undefined, onMessage: () => () => undefined, onConnectionState: () => () => undefined },
    searchModel: { get: () => Promise.resolve({ state: "absent", received: 0, total: 0, needed: 0, failure: null }), download: () => undefined, stop: () => undefined, discard: () => Promise.resolve(), remove: () => Promise.resolve(), onChanged: () => () => undefined },
    zoom: { get: () => Promise.resolve({}), step: () => undefined, onChanged: () => () => undefined, onCommand: () => () => undefined },
    isAppFocused: () => Promise.resolve(false),
    settings: { get: () => Promise.resolve(DEFAULT_SETTINGS), set: () => Promise.resolve(DEFAULT_SETTINGS), editors: () => Promise.resolve([]), onChanged: () => () => undefined, onOpen: () => () => undefined, reportWorking: () => undefined, reportTheme: () => undefined, reportReservations: () => undefined, reportUnsaved: () => undefined, reportAttention: () => undefined },
    skills: {
      list: () => Promise.resolve([]),
      link: () => Promise.resolve({ ok: true }),
      check: () => Promise.resolve({ ok: true }),
      linkAll: () => Promise.resolve([]),
      checkAll: () => Promise.resolve([]),
      read: () => Promise.resolve({ ok: false, message: "" }),
      find: () => Promise.resolve({ ok: false, message: "" }),
      preview: () => Promise.resolve({ ok: false, message: "" }),
      apply: () => Promise.resolve({ ok: true }),
      rollback: () => Promise.resolve({ ok: true }),
    },
    vaultRestore: { open: () => Promise.resolve(), projectChanged: () => undefined },
  };
  const state: Partial<DesktopState> = { pendingApprovals: [], openThreadId: null, transcript: null, folders: [] };
  const store: SessionStore = {
    setConnection: () => undefined,
    clearBlock: () => undefined,
    setSession: (session) => Object.assign(state, session),
    setSessionError: () => undefined,
    setThreadActive: (threadId, active) => {
      const others = (state.activeThreadIds ?? []).filter((id) => id !== threadId);
      state.activeThreadIds = active ? [...others, threadId] : others;
    },
    setThreadFailed: () => undefined,
    updateQuestions: () => undefined,
    shareUnread: () => undefined,
    syncUnread: (unread, read) => {
      state.unreadThreadIds = [...new Set([...(state.unreadThreadIds ?? []).filter((id) => !read.includes(id)), ...unread])];
    },
    setElsewhere: (threadId, running) => {
      state.elsewhereThreadIds = [...(state.elsewhereThreadIds ?? []).filter((id) => id !== threadId), ...(running ? [threadId] : [])];
    },
    setActiveThreads: (threadIds) => Object.assign(state, { activeThreadIds: threadIds }),
    setOpenThread: (openThreadId) => Object.assign(state, { openThreadId, transcript: null, writerElsewhere: false }),
    setTranscript: (transcript, transcriptError = null) => Object.assign(state, { transcript, transcriptError }),
    setWriterElsewhere: (writerElsewhere) => Object.assign(state, { writerElsewhere }),
    setLockedElsewhere: (lockedElsewhere) => Object.assign(state, { lockedElsewhere }),
    setLeftover: (leftover) => Object.assign(state, { leftover }),
    updateTranscript: (update) => {
      if (state.transcript) state.transcript = update(state.transcript);
    },
    addApproval: (approval) => {
      state.pendingApprovals = [...(state.pendingApprovals ?? []), approval];
    },
    removeApproval: (requestId) => {
      state.pendingApprovals = (state.pendingApprovals ?? []).filter((item) => String(item.requestId) !== String(requestId));
    },
    addSteer: () => undefined,
    clearApprovals: () => {
      state.pendingApprovals = [];
    },
    addThreadToFolder: (cwd, thread) => {
      state.folders = [{ cwd, threads: [thread] }];
    },
    mergeFolders: (folders) => {
      state.folders = mergeWorkspaceFolders(state.folders ?? [], folders);
    },
    moveThread: (threadId, section) => {
      state.folders = moveWorkspaceThread(state.folders ?? [], threadId, section);
    },
    renameThread: (threadId, title) => {
      state.folders = renameWorkspaceThread(state.folders ?? [], threadId, title);
    },
    removeThread: (threadId) => {
      state.folders = removeWorkspaceThread(state.folders ?? [], threadId);
    },
    getOpenThreadId: () => state.openThreadId ?? null,
    getWorkspaceThread: (threadId) => (state.folders ?? []).flatMap(folder => folder.threads).find(thread => thread.id === threadId),
    getActiveThreadIds: () => state.activeThreadIds ?? [],
    getElsewhereThreadIds: () => state.elsewhereThreadIds ?? [],
    getTranscript: () => state.transcript ?? null,
    getLeftover: () => state.leftover ?? null,
    setKernel: (kernel) => Object.assign(state, { kernel }),
    setDots: (dots) => Object.assign(state, { dots }),
    setChats: (chats, chatsProblem) => Object.assign(state, { chats, chatsProblem }),
    setChatConversation: (chatConversation) => Object.assign(state, { chatConversation }),
    applyDotLive: (live) => Object.assign(state, { lastDotLive: live }),
    getKernel: () => state.kernel ?? EMPTY_KERNEL_VIEW,
  };
  const session = new DesktopSession(bridge, store, "test", scheduler, readOnly, journal);
  session.start();
  const receive = (message: object) => messageListeners.forEach((listener) => listener(JSON.stringify(message)));
  /** 마지막으로 보낸 요청에 결과로 답한다. */
  const reply = (result: unknown) => receive({ jsonrpc: "2.0", id: sent.at(-1)?.id, result });
  const openWith = (transcript: Transcript) => {
    state.openThreadId = transcript.threadId;
    state.transcript = transcript;
  };
  const emitState = (phase: ConnectionState["phase"]) =>
    stateListeners.forEach((listener) => listener({ phase, endpoint: "test" }));
  /** 아직 답하지 않은 요청 중 method 가 맞는 마지막 요청에 답한다. */
  const replyTo = (method: string, result: unknown) => {
    const request = [...sent].reverse().find((message) => message.method === method && message.id !== undefined);
    receive({ jsonrpc: "2.0", id: request?.id, result });
  };
  const nextRequest = (method: string) => new Promise<Sent>((resolve) => {
    const listener = (message: Sent) => {
      if (message.method !== method) return;
      requestListeners.delete(listener);
      resolve(message);
    };
    requestListeners.add(listener);
  });
  return { session, sent, state, receive, reply, replyTo, openWith, emitState, nextRequest, agent: bridge.browser.agent, readyCalls: () => readyCalls };
}

const transcript = (status: "inProgress" | "completed"): Transcript => ({
  threadId: "t1",
  title: "t",
  cwd: "/work/example-app",
  status: null,
  turns: [{ id: "turn-1", status, errorMessage: null, items: [], diff: null, plan: null, startedAt: null, durationMs: null }],
  olderTurnsCursor: null,
  tokenUsage: null,
});

describe("model settings on session input", () => {
  const catalog = (efforts = ["low", "high"]) => ({ data: [{ model: "model-a", displayName: "Model A", hidden: false,
    supportedReasoningEfforts: efforts.map((reasoningEffort) => ({ reasoningEffort, description: reasoningEffort })),
    defaultReasoningEffort: "low" }], nextCursor: null });
  const ready = async (h: ReturnType<typeof harness>) => {
    h.emitState("connected"); h.replyTo("initialize", {}); await Promise.resolve();
    const loading = h.session.nextTurnSettings.refresh();
    h.replyTo("model/list", catalog()); await loading;
    h.receive({ method: "thread/settings/updated", params: { threadId: "t1", threadSettings: { model: "model-a", effort: "low" } } });
  };

  it("adds model settings only to a new turn and consumes them after acknowledgment", async () => {
    const h = harness(); await ready(h); h.openWith(transcript("completed"));
    h.session.nextTurnSettings.setModel("t1", "model-a"); h.session.nextTurnSettings.setEffort("t1", "high");
    const sending = h.session.sendMessage("new task");
    expect(h.sent.at(-1)).toMatchObject({ method: "turn/start", params: { threadId: "t1", model: "model-a", effort: "high" } });
    expect(Object.keys(h.sent.at(-1)!.params!).sort()).toEqual(["effort", "input", "model", "threadId"]);
    h.replyTo("turn/start", { turn: { id: "new-turn" } }); await sending;
    expect(h.session.nextTurnSettings.snapshot("t1").draft).toEqual({ model: null, effort: null });
    // Codex 는 창의 접속에 설정 알림을 보내지 않는다. 받아들여진 값이 지금 값이다.
    expect(h.session.nextTurnSettings.snapshot("t1").current).toEqual({ model: "model-a", effort: "high" });
    h.session.stop();
  });

  it("keeps the pending settings through steer and applies them to the next reserved turn", async () => {
    const h = harness(); await ready(h); h.openWith(transcript("inProgress"));
    h.session.nextTurnSettings.setModel("t1", "model-a"); h.session.nextTurnSettings.setEffort("t1", "high");
    const steer = h.session.sendMessage("additional instruction");
    expect(h.sent.at(-1)).toMatchObject({ method: "turn/steer", params: { expectedTurnId: "turn-1" } });
    expect(h.sent.at(-1)?.params).not.toHaveProperty("model");
    expect(h.sent.at(-1)?.params).not.toHaveProperty("effort");
    h.replyTo("turn/steer", { turnId: "turn-1" }); await steer;
    expect(h.session.nextTurnSettings.snapshot("t1").draft.effort).toBe("high");
    h.session.queueMessage("next task");
    h.receive({ method: "turn/completed", params: { threadId: "t1", turn: { id: "turn-1", status: "completed", items: [], error: null } } });
    expect(h.sent.at(-1)).toMatchObject({ method: "turn/start", params: { model: "model-a", effort: "high" } });
    h.replyTo("turn/start", { turn: { id: "queued-turn" } });
    await Promise.resolve(); await Promise.resolve(); await Promise.resolve();
    h.session.stop();
  });

  it("preserves model settings through compaction and consumes them only on the released reserved turn", async () => {
    const h = harness(); await ready(h); h.openWith(transcript("completed"));
    h.session.nextTurnSettings.setModel("t1", "model-a"); h.session.nextTurnSettings.setEffort("t1", "high");
    const draft = { model: "model-a", effort: "high" };
    h.session.compaction.start("t1");
    expect(h.sent.at(-1)).toMatchObject({ method: "thread/compact/start", params: { threadId: "t1" } });
    expect(Object.keys(h.sent.at(-1)!.params!)).toEqual(["threadId"]);
    h.replyTo("thread/compact/start", {});
    h.session.nextTurnQueue.enqueue("t1", "after compact", null);
    expect(() => h.session.resumeQueuedMessages()).toThrow();
    h.receive({ method: "turn/started", params: { threadId: "t1", turn: { id: "compact-turn", status: "inProgress", items: [], error: null } } });
    expect(h.sent.some(message => message.method === "turn/start" || message.method === "turn/steer")).toBe(false);
    expect(h.session.nextTurnSettings.snapshot("t1").draft).toEqual(draft);

    const item = { type: "contextCompaction", id: "compact-item" };
    h.receive({ method: "item/completed", params: { threadId: "t1", turnId: "compact-turn", item } });
    h.receive({ method: "turn/completed", params: { threadId: "t1", turn: { id: "compact-turn", status: "completed", items: [item], error: null } } });
    expect(h.session.compaction.snapshot("t1").phase).toBe("completed");
    expect(h.session.nextTurnSettings.snapshot("t1").draft).toEqual(draft);
    expect(h.sent.some(message => message.method === "turn/start")).toBe(false);
    h.session.resumeQueuedMessages();
    expect(h.sent.filter(message => message.method === "turn/start")).toHaveLength(1);
    expect(h.sent.at(-1)).toMatchObject({ method: "turn/start", params: { threadId: "t1", model: "model-a", effort: "high" } });
    h.replyTo("turn/start", { turn: { id: "after-compact-turn" } });
    await flush();
    expect(h.session.nextTurnSettings.snapshot("t1").draft).toEqual({ model: null, effort: null });
    h.session.stop();
  });

  it("holds a reservation before sending when the supported effort disappears", async () => {
    const h = harness(); await ready(h); h.openWith(transcript("inProgress"));
    h.session.nextTurnSettings.setModel("t1", "model-a"); h.session.nextTurnSettings.setEffort("t1", "high");
    h.session.queueMessage("wait for valid settings");
    const loading = h.session.nextTurnSettings.refresh(); h.replyTo("model/list", catalog(["low"])); await loading;
    h.receive({ method: "turn/completed", params: { threadId: "t1", turn: { id: "turn-1", status: "completed", items: [], error: null } } });
    expect(h.sent.some((message) => message.method === "turn/start")).toBe(false);
    expect(h.session.nextTurnQueue.snapshot("t1")).toMatchObject({ items: [{ state: "queued" }], paused: expect.stringContaining("지원 목록") });
    h.session.nextTurnSettings.reset("t1"); h.session.resumeQueuedMessages();
    expect(h.sent.at(-1)).toMatchObject({ method: "turn/start" });
    expect(h.sent.at(-1)?.params).not.toHaveProperty("effort");
    h.replyTo("turn/start", { turn: { id: "after-review" } });
    await Promise.resolve(); await Promise.resolve(); await Promise.resolve();
    h.session.stop();
  });
});

describe("queued session input", () => {
  it("sends the settings of the moment of sending when they change while plan mode is set", async () => {
    const h = harness(); h.emitState("connected"); h.replyTo("initialize", {}); await Promise.resolve();
    h.openWith(transcript("completed"));
    let applied = () => undefined as void;
    h.session.history = () => ({ ready: async () => true, search: async () => [], request: () => new Promise<never>((done) => { applied = () => done({} as never); }) });
    const settings = h.session.nextTurnSettings;
    settings.observeSnapshot("t1", "model-a", "low", undefined, { approvalPolicy: "never", sandbox: { type: "dangerFullAccess" } });
    settings.setPolicy("t1", "mode", "plan");
    settings.setPolicy("t1", "sandbox", "readOnly");
    const sending = h.session.sendMessage("plan it");
    await vi.waitFor(() => { applied(); settings.setPolicy("t1", "sandbox", "workspaceWrite"); expect(h.sent.at(-1)!.method).toBe("turn/start"); });
    expect(h.sent.at(-1)!.params).toMatchObject({ sandboxPolicy: { type: "readOnly" } });
    h.replyTo("turn/start", { turn: { id: "planned" } }); await sending;
    // 기다리는 동안 고른 것은 다음 턴의 것이다.
    expect(settings.snapshot("t1").policyDraft.sandbox).toBe("workspaceWrite");
    expect(settings.snapshot("t1").currentPolicy).toMatchObject({ mode: "plan", sandbox: { type: "readOnly" } });
    h.session.stop();
  });

  it("keeps a reservation when plan mode cannot change", async () => {
    const h = harness(); h.emitState("connected"); h.replyTo("initialize", {}); await Promise.resolve();
    h.openWith(transcript("completed"));
    const asked: unknown[] = [];
    let failure: Error = new JsonRpcError(-32603, "no such method");
    h.session.history = () => ({ ready: async () => true, search: async () => [], request: async (_method, params) => { asked.push(params); throw failure; } });
    h.session.nextTurnSettings.observeSnapshot("t1", "model-a", "low", undefined, { collaborationMode: { mode: "default" } });
    h.session.nextTurnSettings.setPolicy("t1", "mode", "plan");
    h.session.queueMessage("plan the next task");
    await vi.waitFor(() => expect(h.session.nextTurnQueue.snapshot("t1").paused).toContain("no such method"));
    expect(h.session.nextTurnQueue.snapshot("t1").items).toMatchObject([{ state: "queued" }]);
    expect(h.session.nextTurnSettings.snapshot("t1").currentPolicy.mode).toBe("default");
    // 답이 오지 않으면 서버가 늦게 바꿀 수 있다. 전의 방식을 골라도 다시 보낸다.
    failure = new Error("timeout");
    h.session.resumeQueuedMessages();
    await vi.waitFor(() => expect(h.session.nextTurnQueue.snapshot("t1").paused).toContain("timeout"));
    expect(h.session.nextTurnSettings.snapshot("t1").currentPolicy.mode).toBeNull();
    h.session.nextTurnSettings.setPolicy("t1", "mode", "default");
    h.session.resumeQueuedMessages();
    await vi.waitFor(() => expect(asked).toHaveLength(3));
    expect(asked.at(-1)).toMatchObject({ collaborationMode: { mode: "default" } });
    expect(h.sent.some((message) => message.method === "turn/start")).toBe(false);
    h.session.stop();
  });

  it("resumes a paused reservation between the terminal notification and its transcript frame", async () => {
    const frames: Array<() => void> = [];
    const h = harness(false, (callback) => frames.push(callback));
    h.emitState("connected");
    h.openWith(transcript("inProgress"));
    h.session.queueMessage("after completed turn");
    h.session.nextTurnQueue.pause("t1", "paused for review");
    const completed = { method: "turn/completed", params: { threadId: "t1", turn: { id: "turn-1", status: "completed", items: [], error: null } } };
    h.receive(completed);
    expect(h.state.transcript?.turns.at(-1)?.status).toBe("inProgress");
    const starts = () => h.sent.filter((message) => message.method === "turn/start");
    expect(starts()).toHaveLength(0);
    h.session.resumeQueuedMessages();
    expect(starts()).toHaveLength(1);
    expect(starts()[0]?.params).toMatchObject({ threadId: "t1", input: [{ type: "text", text: "after completed turn" }] });
    h.replyTo("turn/start", { turn: { id: "next-turn" } });
    await Promise.resolve(); await Promise.resolve(); await Promise.resolve();
    for (const frame of frames.splice(0)) frame();
    h.receive(completed);
    expect(starts()).toHaveLength(1);
    expect(h.session.nextTurnQueue.snapshot("t1").waitingTurnId).toBe("next-turn");
    h.session.stop();
  });

  it("keeps an acknowledged manual turn ahead of paused reservations before the start notification", async () => {
    const { session, sent, receive, replyTo, openWith, emitState } = harness();
    emitState("connected");
    openWith(transcript("inProgress"));
    session.queueMessage("reserved");
    session.nextTurnQueue.pause("t1", "paused for review");
    receive({ method: "turn/completed", params: { threadId: "t1", turn: { id: "turn-1", status: "completed", items: [], error: null } } });
    const manual = session.sendMessage("manual first");
    replyTo("turn/start", { turn: { id: "acknowledged" } });
    await manual;
    const steer = session.sendMessage("more detail");
    expect(sent.at(-1)).toMatchObject({ method: "turn/steer", params: { expectedTurnId: "acknowledged" } });
    replyTo("turn/steer", { turnId: "acknowledged" });
    await steer;
    session.resumeQueuedMessages();
    expect(sent.filter((message) => message.method === "turn/start")).toHaveLength(1);
    expect(session.nextTurnQueue.snapshot("t1").waitingTurnId).toBe("acknowledged");
    session.stop();
  });

  it("keeps an acknowledged turn ahead of a new reservation before the start notification", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
    const manual = h.session.sendMessage("manual first");
    h.replyTo("turn/start", { turn: { id: "acknowledged" } }); await manual;
    h.session.queueMessage("reserved");
    expect(h.sent.filter((message) => message.method === "turn/start")).toHaveLength(1);
    expect(h.session.nextTurnQueue.snapshot("t1").waitingTurnId).toBe("acknowledged");
    h.receive({ method: "turn/completed", params: { threadId: "t1", turn: { id: "acknowledged", status: "completed", items: [], error: null } } });
    expect(h.sent.filter((message) => message.method === "turn/start")).toHaveLength(2);
    h.session.stop();
  });

  it("sends a reservation after a reconnect when the previous turn ended offline", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("inProgress"));
    const steer = h.session.sendMessage("more detail");
    h.replyTo("turn/steer", { turnId: "turn-1" }); await steer;
    h.session.nextTurnQueue.started("t1", "turn-1");
    h.emitState("disconnected"); h.emitState("connected");
    const reopening = h.session.reopenThread();
    // 다시 읽기 전의 화면은 끝난 턴을 진행 중으로 보인다. 그 턴을 기다리는 예약은 받지 않는다.
    expect(() => h.session.queueMessage("too early")).toThrow("다시 읽는 중");
    h.replyTo("thread/resume", { thread: { id: "t1", name: "t", preview: "", cwd: "/work/example-app", status: { type: "idle" },
      turns: [{ id: "turn-1", status: "completed", items: [], error: null }] } });
    await reopening;
    h.session.queueMessage("next work");
    expect(h.sent.at(-1)).toMatchObject({ method: "turn/start", params: { threadId: "t1", input: [{ text: "next work" }] } });
    h.session.stop();
  });

  it("reserves the current thread and starts once only after its terminal notification", async () => {
    const { session, sent, receive, replyTo, openWith, emitState } = harness();
    emitState("connected");
    openWith(transcript("inProgress"));
    session.queueMessage("next task");
    expect(sent.filter((message) => message.method?.startsWith("turn/"))).toHaveLength(0);
    receive({ method: "turn/completed", params: { threadId: "t1", turn: { id: "turn-1", status: "completed", items: [], error: null } } });
    const starts = () => sent.filter((message) => message.method === "turn/start");
    expect(starts()).toHaveLength(1);
    expect(starts()[0]?.params).toMatchObject({ threadId: "t1", input: [{ type: "text", text: "next task" }] });
    receive({ method: "turn/completed", params: { threadId: "t1", turn: { id: "turn-1", status: "completed", items: [], error: null } } });
    replyTo("turn/start", { turn: { id: "queued-turn" } });
    await Promise.resolve(); await Promise.resolve(); await Promise.resolve();
    expect(starts()).toHaveLength(1);
    expect(sent.some((message) => message.method === "turn/steer")).toBe(false);
    session.stop();
  });

  describe("a reservation of a conversation that the person left", () => {
    const attachment = { scope: "s", prepare: () => new Promise<never>(() => {}) };
    function left(reserve: (session: ReturnType<typeof harness>["session"]) => void) {
      const h = harness();
      h.emitState("connected");
      h.openWith(transcript("inProgress"));
      const stopped: [string, string][] = [];
      h.session.onQueueStopped = (threadId, reason) => stopped.push([threadId, reason]);
      reserve(h.session);
      void h.session.openThread("t2");
      const starts = () => h.sent.filter((message) => message.method === "turn/start").map(({ params }) => params as { threadId: string; input: { text: string }[] });
      const finish = async (id: string, status = "completed") => {
        h.receive({ method: "turn/completed", params: { threadId: "t1", turn: { id, status, items: [], error: null } } });
        await flush();
      };
      return { ...h, stopped, starts, finish };
    }

    it("goes one by one after each turn, and the open conversation stays", async () => {
      const { session, state, stopped, starts, finish, replyTo, sent } = left((session) => { session.queueMessage("first"); session.queueMessage("second"); });
      expect(starts()).toHaveLength(0);
      await finish("turn-1");
      expect(starts().map(({ threadId, input }) => [threadId, input[0]?.text])).toEqual([["t1", "first"]]);
      replyTo("turn/start", { turn: { id: "turn-2" } });
      await flush();
      expect(starts()).toHaveLength(1);
      await finish("turn-2");
      expect(starts().map(({ input }) => input[0]?.text)).toEqual(["first", "second"]);
      expect(state.openThreadId).toBe("t2");
      expect(stopped).toEqual([]);
      expect(sent.some((message) => message.method === "thread/unsubscribe")).toBe(false);
      session.stop();
    });

    it("waits while the person opens it again, and goes when it is read", async () => {
      const { session, starts, finish, replyTo } = left((session) => session.queueMessage("after the reading"));
      const back = session.openThread("t1");
      await finish("turn-1");
      expect(starts()).toHaveLength(0);
      replyTo("thread/resume", { thread: { id: "t1", name: "t", preview: "", cwd: "/work/example-app", status: { type: "idle" },
        turns: [{ id: "turn-1", status: "completed", items: [], error: null }] } });
      await back;
      expect(starts()).toHaveLength(1);
      session.stop();
    });

    it("goes when the person leaves again before it is read", async () => {
      const { session, starts, finish, sent } = left((session) => session.queueMessage("still goes"));
      void session.openThread("t1");
      await finish("turn-1");
      void session.openThread("t2");
      expect(starts().map(({ threadId }) => threadId)).toEqual(["t1"]);
      expect(sent.filter((message) => message.method === "thread/unsubscribe" && (message.params as { threadId: string }).threadId === "t1")).toEqual([]);
      session.stop();
    });

    it("stops and tells why when the turn fails", async () => {
      const { session, stopped, starts, finish } = left((session) => session.queueMessage("not after a failure"));
      await finish("turn-1", "failed");
      expect(starts()).toHaveLength(0);
      expect(stopped).toEqual([["t1", expect.stringContaining("턴이 중단되거나 실패해")]]);
      session.stop();
    });

    it("waits for the person when it has attachments, and after a lost connection", async () => {
      const files = left((session) => session.queueMessage("look at the file", attachment));
      await files.finish("turn-1");
      expect(files.starts()).toHaveLength(0);
      expect(files.session.nextTurnQueue.snapshot("t1").paused).toContain("첨부");
      expect(files.stopped).toEqual([["t1", expect.stringContaining("첨부")]]);
      files.session.stop();
      const cut = left((session) => session.queueMessage("not after a cut"));
      for (let times = 0; times < 2; times += 1) { cut.emitState("disconnected"); cut.emitState("connected"); }
      await cut.finish("turn-1");
      expect(cut.starts()).toHaveLength(0);
      expect(cut.session.nextTurnQueue.snapshot("t1").paused).toContain("연결이 끊겨");
      expect(cut.stopped).toEqual([["t1", expect.stringContaining("연결이 끊겨")]]);
      cut.session.stop();
    });

    it("tells that it waits when the turn belonged to a goal", async () => {
      const { session, stopped, starts, receive } = left((session) => session.queueMessage("after the goal"));
      receive({ method: "turn/completed", params: { threadId: "t1", akraGoalManaged: true, turn: { id: "turn-1", status: "completed", items: [], error: null } } });
      await flush();
      expect(starts()).toHaveLength(0);
      expect(stopped).toEqual([["t1", expect.stringContaining("목표 작업이 끝난 뒤")]]);
      session.stop();
    });

    it("stays reserved when the isolated workspace was not checked before the person left again", async () => {
      const { session, stopped, starts, finish } = left((session) => {
        const { isolatedWorkspace } = session as unknown as { isolatedWorkspace: IsolatedWorkspaceStarter };
        isolatedWorkspace.bind({ id: "t1", cwd: "/work/example-app" }, { requestId: "r", repositoryDir: "/work", workspaceDir: "/work/example-app", branch: "b", baseCommit: "c", state: "prepared", reason: null });
        session.queueMessage("only in the checked folder");
      });
      void session.openThread("t1");
      await finish("turn-1");
      void session.openThread("t2");
      await flush();
      expect(starts()).toHaveLength(0);
      expect(session.nextTurnQueue.snapshot("t1").items).toMatchObject([{ state: "queued" }]);
      expect(stopped).toEqual([["t1", expect.stringContaining("격리")]]);
      session.stop();
    });
  });

  it("pauses reservations before interrupt and does not dispatch on the cancelled turn", async () => {
    const { session, sent, receive, replyTo, openWith, emitState } = harness();
    emitState("connected");
    openWith(transcript("inProgress"));
    session.queueMessage("not after cancel");
    const stopping = session.interrupt();
    replyTo("turn/interrupt", {});
    await flush();
    replyTo("thread/goal/get", { goal: null });
    await stopping;
    receive({ method: "turn/completed", params: { threadId: "t1", turn: { id: "turn-1", status: "completed", items: [], error: null } } });
    expect(sent.filter((message) => message.method === "turn/start")).toHaveLength(0);
    expect(session.nextTurnQueue.snapshot("t1").paused).not.toBeNull();
    session.stop();
  });
});

describe("sending input", () => {
  it("starts a new turn when nothing is running", async () => {
    const { session, sent, reply, openWith } = harness();
    openWith(transcript("completed"));
    const pending = session.sendMessage("  hello  ");
    reply({ turn: { id: "turn-2" } });
    await pending;
    expect(sent.at(-1)).toMatchObject({
      method: "turn/start",
      params: { threadId: "t1", input: [{ type: "text", text: "hello", text_elements: [] }] },
    });
  });

  it("steers the running turn with its id", async () => {
    const { session, sent, reply, openWith } = harness();
    openWith(transcript("inProgress"));
    const pending = session.sendMessage("also do this");
    reply({ turnId: "turn-1" });
    await pending;
    expect(sent.at(-1)).toMatchObject({ method: "turn/steer", params: { threadId: "t1", expectedTurnId: "turn-1" } });
  });

  it("ignores empty input and interrupts only a running turn", async () => {
    const { session, sent, reply, openWith } = harness();
    openWith(transcript("completed"));
    await session.sendMessage("   ");
    await session.interrupt();
    expect(sent).toHaveLength(0);

    openWith(transcript("inProgress"));
    const pending = session.interrupt();
    expect(sent.at(-1)).toMatchObject({ method: "turn/interrupt", params: { threadId: "t1", turnId: "turn-1" } });
    reply({});
    await flush();
    expect(sent.at(-1)).toMatchObject({ method: "thread/goal/get", params: { threadId: "t1" } });
    reply({ goal: null });
    await pending;
  });

  it("does not restore a deleted goal when it cannot tell whether a newer one exists", async () => {
    const { session, sent, receive, openWith } = harness();
    openWith(transcript("completed"));
    const restoring = session.restoreCodexGoal({ threadId: "t1", objective: "old", tokenBudget: null } as Parameters<typeof session.restoreCodexGoal>[0]);
    receive({ jsonrpc: "2.0", id: sent.at(-1)?.id, error: { code: -32603, message: "database is locked" } });
    await expect(restoring).rejects.toThrow("database is locked");
    expect(sent.some(({ method }) => method === "thread/goal/set")).toBe(false);
  });

  it("pauses the goal of the stopped conversation even when another one is open by then", async () => {
    const { session, sent, reply, openWith } = harness();
    openWith(transcript("inProgress"));
    const pending = session.interrupt();
    openWith({ ...transcript("completed"), threadId: "t2" });
    reply({});
    await flush();
    reply({ goal: { threadId: "t1", status: "active" } });
    await flush();
    expect(sent.at(-1)).toMatchObject({ method: "thread/goal/set", params: { threadId: "t1", status: "paused", origin: "user" } });
    reply({ goal: { threadId: "t1", status: "paused" } });
    await pending;
  });

  it("retries isolated creation after the person cancels before thread/start", async () => {
    const h = harness();
    const cwd = "/work/example-app";
    const head = "a".repeat(40);
    const getting = h.nextRequest("akra/conversationWorkspace/get");
    let wanted = true;
    const first = h.session.startIsolatedThread(cwd, undefined, () => wanted);
    h.replyTo("akra/git/graph", { repository: true, stale: false, head, refs: [], rows: [] });
    const query = await getting;
    const workspace = { requestId: query.params!.requestId, repositoryDir: cwd, workspaceDir: cwd + "-worktree",
      branch: "akra-work", baseCommit: head, state: "prepared", reason: null };
    wanted = false;
    h.replyTo("akra/conversationWorkspace/get", workspace);
    await expect(first).rejects.toThrow("대화 위치가 바뀌었습니다");
    expect(h.sent.filter(message => message.method === "thread/start")).toHaveLength(0);

    const starting = h.nextRequest("thread/start");
    const retry = h.session.startIsolatedThread(cwd);
    expect(h.sent.at(-1)).toMatchObject({ method: "akra/conversationWorkspace/get", params: query.params });
    h.replyTo("akra/conversationWorkspace/get", workspace);
    await starting;
    h.replyTo("thread/start", { thread: { id: "isolated-thread", cwd: workspace.workspaceDir, gitInfo: { branch: workspace.branch },
      name: null, preview: "", status: { type: "idle" }, turns: [], updatedAt: 1 } });
    await expect(retry).resolves.toBe("isolated-thread");
    expect(h.state.openThreadId).toBe("isolated-thread");
    expect(h.sent.filter(message => message.method === "akra/git/graph")).toHaveLength(1);
    expect(h.sent.filter(message => message.method === "akra/conversationWorkspace/prepare")).toHaveLength(0);
    expect(h.sent.filter(message => message.method === "thread/start")).toHaveLength(1);
    h.session.stop();
  });

  it("makes the isolated thread when the person looks at another one, and does not refuse the next start after a late cancel", async () => {
    const h = harness();
    const cwd = "/work/example-app";
    const head = "a".repeat(40);
    let wanted = true;
    const start = async (id: string, act: () => unknown) => {
      const getting = h.nextRequest("akra/conversationWorkspace/get"), starting = h.nextRequest("thread/start");
      const made = h.session.startIsolatedThread(cwd, head, () => wanted, () => false);
      const { requestId } = (await getting).params as { requestId: string };
      const workspace = { requestId, repositoryDir: cwd, workspaceDir: `${cwd}-${id}`, branch: `akra-${id}`, baseCommit: head, state: "prepared", reason: null };
      h.replyTo("akra/conversationWorkspace/get", workspace);
      await starting;
      await act();
      h.replyTo("thread/start", { thread: { id, cwd: workspace.workspaceDir, gitInfo: { branch: workspace.branch }, name: null, preview: "", status: { type: "idle" }, turns: [], updatedAt: 1 } });
      return made;
    };
    await expect(start("one", () => void h.session.openThread("other-thread"))).resolves.toBe("one");
    expect(h.state.openThreadId).toBe("other-thread");
    await expect(start("two", () => { wanted = false; })).resolves.toBe("two");
    wanted = true;
    await expect(start("three", () => undefined)).resolves.toBe("three");
    h.session.stop();
  });

  it("starts a thread in a folder and opens it", async () => {
    const { session, sent, state, reply } = harness();
    const pending = session.startThread("/work/example-app");
    expect(sent.at(-1)).toMatchObject({ method: "thread/start", params: { cwd: "/work/example-app" } });
    reply({ thread: { id: "new-thread", cwd: "/work/example-app", name: null, preview: "", status: { type: "idle" }, turns: [], updatedAt: 1 } });
    await pending;
    expect(state.openThreadId).toBe("new-thread");
    expect(state.folders?.[0]?.threads[0]?.id).toBe("new-thread");
  });

  it("lists a thread but keeps the open one when the user moved before the reply, and still sends the first message once", async () => {
    const h = harness(); h.emitState("connected");
    let here = true;
    const pending = h.session.startThread("/work/example-app", undefined, undefined, () => here);
    here = false;
    h.openWith(transcript("completed"));
    const shown = h.state.transcript;
    h.replyTo("thread/start", { thread: { id: "new-thread", cwd: "/work/example-app", name: null, preview: "", status: { type: "idle" }, turns: [], updatedAt: 1 } });
    await expect(pending).resolves.toBe("new-thread");
    expect(h.state.openThreadId).toBe("t1");
    expect(h.state.transcript).toBe(shown);
    expect(h.state.folders?.[0]?.threads[0]?.id).toBe("new-thread");
    const sending = h.session.sendFirstMessage("new-thread", " first ");
    h.replyTo("turn/start", { turn: { id: "first-turn" } }); await sending;
    expect(h.sent.filter((message) => message.method === "turn/start").map((message) => message.params)).toMatchObject([
      { threadId: "new-thread", input: [{ text: "first" }] },
    ]);
    expect(h.sent.some((message) => message.method === "thread/unsubscribe")).toBe(false);
    h.session.stop();
  });
});

describe("goal changes of the Gateway", () => {
  it("knows an older Gateway by its capabilities reply or refusal", async () => {
    const { session, sent, reply, receive } = harness();
    const ask = async (answer: () => void) => {
      const announces = session.announcesGoalChanges();
      expect(sent.at(-1)).toMatchObject({ method: "goal/capabilities" });
      answer();
      return announces;
    };
    expect(await ask(() => reply({ version: 1, backendId: "chatgpt-poc", announcesChanges: true }))).toBe(true);
    expect(await ask(() => reply({ version: 1, backendId: "chatgpt-poc" }))).toBe(false);
    expect(await ask(() => receive({ jsonrpc: "2.0", id: sent.at(-1)?.id, error: { code: -32601, message: "unknown" } }))).toBe(false);
    session.stop();
  });

  it("creates a verified goal only on a Gateway that knows the choice", async () => {
    const { session, sent, reply, openWith } = harness();
    openWith(transcript("completed"));
    vi.spyOn(session as unknown as { requireGoalAccess(): void }, "requireGoalAccess").mockReturnValue();
    const plan = { action: "plan", threadId: "thread", goal: "note", requestId: "one", auto: true, verified: true } as const;
    const refused = session.goalControl(plan);
    reply({ version: 1, backendId: "chatgpt-poc", announcesChanges: true });
    await expect(refused).rejects.toThrow("목표를 만들지 않았습니다");
    expect(sent.some(message => message.method === "goal/plan")).toBe(false);
    const accepted = session.goalControl(plan);
    reply({ version: 1, backendId: "chatgpt-poc", verifiedGoals: true });
    await vi.waitFor(() => expect(sent.at(-1)).toMatchObject({ method: "goal/plan", params: plan }));
    reply({ goals: [] });
    expect(await accepted).toEqual([]);
    session.stop();
  });

  // An older Desktop has no listener. The notification must not change its conversation.
  it("ignores the notification without a listener", () => {
    const { session, state, receive, openWith } = harness();
    openWith(transcript("inProgress"));
    const before = structuredClone(state);
    const changed = vi.fn();
    receive({ jsonrpc: "2.0", method: "goal/changed", params: {} });
    expect(state).toEqual(before);
    session.onGoalsChanged(changed);
    receive({ jsonrpc: "2.0", method: "goal/changed", params: {} });
    expect(changed).toHaveBeenCalledTimes(1);
    session.stop();
  });
});

describe("browser conversations", () => {
  const thread = { id: "browser-thread", cwd: "/work/example-app", name: null, preview: "", status: { type: "idle" }, turns: [], updatedAt: 1 };
  const browserStatus = {
    name: "akra_desktop",
    runtimeStatus: "connected",
    toolsError: null,
    tools: Object.fromEntries(BROWSER_TOOL_NAMES.map((name) => [name, { name }])),
  };

  it("rejects remote hosts before preparing or starting a browser thread", async () => {
    const { session, sent, agent } = harness(true);
    await expect(session.startBrowserThread("/work/example-app", agent)).rejects.toThrow();
    expect(agent.prepare).not.toHaveBeenCalled();
    expect(sent).toEqual([]);
    session.stop();
  });

  it("does not start a thread if preparation fails", async () => {
    const { session, sent, agent } = harness();
    vi.mocked(agent.prepare).mockRejectedValueOnce(new Error("prepare failed"));
    await expect(session.startBrowserThread("/work/example-app", agent)).rejects.toThrow("prepare failed");
    expect(agent.release).not.toHaveBeenCalled();
    expect(sent).toEqual([]);
    session.stop();
  });

  it("prepares, starts, selects, binds and verifies tools before displaying the thread", async () => {
    const { session, sent, state, reply, nextRequest, agent } = harness();
    const started = nextRequest("thread/start");
    const pending = session.startBrowserThread("/work/example-app", agent);
    expect(await started).toMatchObject({
      params: { cwd: "/work/example-app", config: {
        "mcp_servers.akra_desktop.command": "/app/electron",
        "mcp_servers.akra_desktop.args": ["/app/browser-mcp.js"],
        "mcp_servers.akra_desktop.env.ELECTRON_RUN_AS_NODE": "1",
        "mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE": "/private/browser.json",
      } },
    });
    expect(agent.prepare).toHaveBeenCalledWith(["browser"]);
    expect(state.openThreadId).toBeNull();
    const listed = nextRequest("mcpServerStatus/list");
    reply({ thread });
    expect((await listed).params).toEqual({ threadId: thread.id, detail: "toolsAndAuthOnly" });
    expect(agent.setActiveThread).toHaveBeenCalledWith(thread.id);
    expect(agent.bind).toHaveBeenCalledWith("registration-1", thread.id);
    expect(vi.mocked(agent.setActiveThread).mock.invocationCallOrder[0]).toBeLessThan(vi.mocked(agent.bind).mock.invocationCallOrder[0]!);
    expect(state.openThreadId).toBeNull();
    reply({ data: [browserStatus], nextCursor: null });
    expect(await pending).toBe(thread.id);
    expect(state.openThreadId).toBe(thread.id);
    expect(state.transcript?.threadId).toBe(thread.id);
    expect(agent.release).not.toHaveBeenCalled();
    expect(sent.map((message) => message.method)).toEqual(["thread/start", "mcpServerStatus/list"]);
    session.stop();
  });

  it.each(["thread/start", "selection", "bind", "mcpServerStatus/list", "missing tools", "disconnected runtime"] as const)("releases the registration after %s fails", async (failure) => {
    const { session, state, reply, receive, nextRequest, agent, openWith } = harness();
    openWith(transcript("completed"));
    if (failure === "bind") vi.mocked(agent.bind).mockRejectedValueOnce(new Error("bind failed"));
    if (failure === "selection") vi.mocked(agent.setActiveThread).mockRejectedValueOnce(new Error("selection failed"));
    const started = nextRequest("thread/start");
    const pending = session.startBrowserThread("/work/example-app", agent);
    const rejected = expect(pending).rejects.toThrow();
    const request = await started;
    if (failure === "thread/start") {
      receive({ jsonrpc: "2.0", id: request.id, error: { code: -32000, message: "start failed" } });
    } else {
      const listed = failure !== "bind" && failure !== "selection" ? nextRequest("mcpServerStatus/list") : null;
      reply({ thread });
      if (listed) {
        const statusRequest = await listed;
        if (failure === "mcpServerStatus/list") {
          receive({ jsonrpc: "2.0", id: statusRequest.id, error: { code: -32000, message: "status failed" } });
        } else {
          reply({ data: [{ ...browserStatus, ...(failure === "missing tools" ? { tools: {} } : { runtimeStatus: "failed" }) }], nextCursor: null });
        }
      }
    }
    await rejected;
    expect(agent.release).toHaveBeenCalledExactlyOnceWith("registration-1");
    expect(state.openThreadId).toBe("t1");
    expect(agent.setActiveThread).toHaveBeenLastCalledWith("t1");
    session.stop();
  });

  it("reads thread-scoped status pages until it finds the browser server", async () => {
    const { session, reply, nextRequest, agent } = harness();
    const started = nextRequest("thread/start");
    const pending = session.startBrowserThread("/work/example-app", agent);
    await started;
    const listed = nextRequest("mcpServerStatus/list");
    reply({ thread });
    await listed;
    const secondPage = nextRequest("mcpServerStatus/list");
    reply({ data: [], nextCursor: "next-page" });
    expect((await secondPage).params).toEqual({ threadId: thread.id, detail: "toolsAndAuthOnly", cursor: "next-page" });
    reply({ data: [browserStatus], nextCursor: null });
    await pending;
    session.stop();
  });
});

describe("AI screen control registration (plan 36 §5.9)", () => {
  const thread = { id: "ui-thread", cwd: "/work/example-app", name: null, preview: "", status: { type: "idle" }, turns: [], updatedAt: 1 };

  it("registers the UI bundle on a new thread only when the setting is on", async () => {
    const { session, reply, nextRequest, agent } = harness();
    session.agentUi = { enabled: () => true };
    const started = nextRequest("thread/start");
    const pending = session.startThread("/work/example-app");
    expect((await started).params).toEqual({ cwd: "/work/example-app", config: {
      "mcp_servers.akra_desktop.command": "/app/electron",
      "mcp_servers.akra_desktop.args": ["/app/browser-mcp.js"],
      "mcp_servers.akra_desktop.env.ELECTRON_RUN_AS_NODE": "1",
      "mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE": "/private/browser.json",
    } });
    expect(agent.prepare).toHaveBeenCalledWith(["ui"]);
    reply({ thread });
    expect(await pending).toBe(thread.id);
    expect(agent.bind).toHaveBeenCalledWith("registration-1", thread.id);

    const off = harness();
    off.session.agentUi = { enabled: () => false };
    const plain = off.nextRequest("thread/start");
    const offPending = off.session.startThread("/work/example-app");
    expect((await plain).params).toEqual({ cwd: "/work/example-app" });
    off.reply({ thread });
    await offPending;
    expect(off.agent.prepare).not.toHaveBeenCalled();
    session.stop();
    off.session.stop();
  });

  it("starts the thread without tools when preparation or binding fails", async () => {
    const { session, reply, nextRequest, agent } = harness();
    session.agentUi = { enabled: () => true };
    vi.mocked(agent.prepare).mockRejectedValueOnce(new Error("broker down"));
    const plain = nextRequest("thread/start");
    const first = session.startThread("/work/example-app");
    expect((await plain).params).toEqual({ cwd: "/work/example-app" });
    reply({ thread });
    await first;
    vi.mocked(agent.bind).mockRejectedValueOnce(new Error("bind failed"));
    const registeredStart = nextRequest("thread/start");
    const second = session.startThread("/work/example-app");
    await registeredStart;
    reply({ thread: { ...thread, id: "ui-thread-2" } });
    expect(await second).toBe("ui-thread-2");
    expect(agent.release).toHaveBeenCalledWith("registration-1");
    session.stop();
  });

  it("gives a browser conversation both bundles from one registration", async () => {
    const { session, reply, nextRequest, agent } = harness();
    session.agentUi = { enabled: () => true };
    const started = nextRequest("thread/start");
    const pending = session.startBrowserThread("/work/example-app", agent);
    await started;
    expect(agent.prepare).toHaveBeenCalledWith(["browser", "ui"]);
    const listed = nextRequest("mcpServerStatus/list");
    reply({ thread });
    await listed;
    const tools = [...BROWSER_TOOL_NAMES, ...UI_TOOL_NAMES];
    reply({ data: [{ name: "akra_desktop", runtimeStatus: "connected", toolsError: null, tools: Object.fromEntries(tools.map((name) => [name, { name }])) }], nextCursor: null });
    expect(await pending).toBe(thread.id);
    expect(agent.bind).toHaveBeenCalledWith("registration-1", thread.id);
    session.stop();
  });
});

describe("MCP write approval answers", () => {
  it("keeps the request until the Gateway accepts the answer", async () => {
    const { useMcpWriteApprovals } = await import("../src/renderer/session/mcpWriteApprovals");
    const { session, sent, receive } = harness();
    const waiting = () => useMcpWriteApprovals.getState().requests.map((item) => item.id);
    receive({ jsonrpc: "2.0", method: "akra/mcp/writeApproval/requested", params: { id: "w1", server: "notion", tool: "update", arguments: {} } });
    const failed = session.answerMcpWrite("w1", true);
    expect(waiting()).toEqual(["w1"]);
    receive({ jsonrpc: "2.0", id: sent.at(-1)?.id, error: { code: -32000, message: "answer failed" } });
    await expect(failed).rejects.toThrow("answer failed");
    expect(waiting()).toEqual(["w1"]);
    const answered = session.answerMcpWrite("w1", false);
    receive({ jsonrpc: "2.0", id: sent.at(-1)?.id, result: { accepted: true } });
    await answered;
    expect(waiting()).toEqual([]);
    session.stop();
  });
});

describe("approvals", () => {
  const request = { jsonrpc: "2.0", id: 7, method: "item/commandExecution/requestApproval", params: { threadId: "t1", turnId: "turn-1", itemId: "i1", command: "npm test", kind: "command" } };

  it("answers with the chosen decision", async () => {
    const { session, sent, state, receive } = harness();
    receive(request);
    expect(state.pendingApprovals).toHaveLength(1);
    session.answerApproval(7, "decline");
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(sent.at(-1)).toMatchObject({ id: 7, result: { decision: "decline" } });
    expect(state.pendingApprovals).toHaveLength(0);
  });

  it("drops the prompt without answering when another window resolved it", async () => {
    const { session, sent, state, receive } = harness();
    receive(request);
    receive({ jsonrpc: "2.0", method: "serverRequest/resolved", params: { threadId: "t1", requestId: 7 } });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(state.pendingApprovals).toHaveLength(0);
    expect(sent).toHaveLength(0);
    // A late click after the resolution sends nothing either.
    session.answerApproval(7, "accept");
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(sent).toHaveLength(0);
  });

  it("answers a dashboard click only for the displayed request when the ID is reused", async () => {
    const { session, sent, state, receive, emitState } = harness();
    emitState("connected");
    receive(request);
    const previous = state.pendingApprovals?.[0];
    receive({ jsonrpc: "2.0", method: "serverRequest/resolved", params: { threadId: "t1", requestId: 7 } });
    receive({ ...request, params: { ...request.params, itemId: "i2" } });
    const current = state.pendingApprovals?.[0];
    if (!previous || !current) throw new Error("Expected both approval requests");
    expect(session.answerDashboardApproval(previous, "accept")).toBe(false);
    expect(session.answerDashboardApproval(current, "decline")).toBe(true);
    await new Promise(resolve => setTimeout(resolve, 0));
    expect(sent.filter(message => message.id === 7)).toEqual([{ jsonrpc: "2.0", id: 7, result: { decision: "decline" } }]);
    session.stop();
  });

  it("rejects server requests it does not handle", async () => {
    const { sent, receive } = harness();
    receive({ jsonrpc: "2.0", id: 9, method: "item/tool/requestUserInput", params: { threadId: "t1" } });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(sent.at(-1)).toMatchObject({ id: 9, error: { code: -32601 } });
  });
});

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("optional AI title candidates (#2913)", () => {
  async function fresh(titleEnabled: boolean) {
    const h = harness();
    h.emitState("connected");
    h.replyTo("initialize", {});
    await flush();
    h.replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: null, startedAt: "", upstreamRestarts: 0,
      conversationAuxiliary: { title: titleEnabled, nextPrompt: false } });
    await flush();
    h.replyTo("thread/list", { data: [], nextCursor: null, backwardsCursor: null });
    await flush();
    const starting = h.session.startThread("/work/example-app");
    h.replyTo("thread/start", { thread: { id: "new-title", cwd: "/work/example-app", name: null, preview: "", status: { type: "idle" }, turns: [], updatedAt: 1 } });
    await starting;
    return h;
  }
  it("does not send external title requests for a reservation", async () => {
    const h = await fresh(true);
    h.session.queueMessage("예약 작업");
    await flush();
    h.replyTo("turn/start", { turn: { id: "queued-title-turn" } });
    await flush();
    expect(h.sent.filter(x => x.method === "akra/auxiliary/generate")).toHaveLength(0);
    h.session.stop();
  });
  it("reads usage only with local capability and discards the result after disconnect", async () => {
    const h = await fresh(true);
    const reading = h.session.readAuxiliaryUsage();
    expect(h.sent.at(-1)).toMatchObject({method:"akra/auxiliary/usage",params:{}});
    h.emitState("disconnected");
    expect(await reading).toBeNull();
    h.session.stop();
    const off = await fresh(false);
    expect(await off.session.readAuxiliaryUsage()).toBeNull();
    expect(off.sent.filter(x => x.method === "akra/auxiliary/usage")).toHaveLength(0);
    off.session.stop();
  });
  it("requests only after accepted first input, displays candidate without setting name", async () => {
    const h = await fresh(true);
    const sending = h.session.sendMessage("Kafka consumer 오류 분석");
    expect(h.sent.filter(x => x.method === "akra/auxiliary/generate")).toHaveLength(0);
    h.replyTo("turn/start", { turn: { id: "accepted-turn" } });
    await sending;
    expect(h.session.titleCandidate("new-title")).toBe("Kafka consumer 오류 분석");
    expect(h.sent.filter(x => x.method === "akra/auxiliary/generate")).toEqual([expect.objectContaining({
      params: { kind: "title", threadId: "new-title", turnId: "accepted-turn", user: "Kafka consumer 오류 분석", assistant: null }
    })]);
    h.replyTo("akra/auxiliary/generate", { status: "completed", candidate: "Kafka 오류 분석" });
    await flush();
    expect(h.session.titleCandidate("new-title")).toBe("Kafka 오류 분석");
    expect(h.state.transcript?.title).toBe("Kafka 오류 분석");
    expect(h.sent.filter(x => x.method === "thread/name/set")).toHaveLength(0);
    h.session.stop();
  });
  it("reconciles a title that arrives while the same thread is resuming history", async () => {
    const h = await fresh(true);
    const sending = h.session.sendMessage("Kafka consumer 오류 분석");
    h.replyTo("turn/start", { turn: { id: "accepted-turn" } });
    await sending;
    const opened = h.session.openThread("new-title");
    await flush();
    h.replyTo("thread/resume", {thread: {id:"new-title", name:null, preview:"Kafka consumer 오류 분석", cwd:"/work/example-app", status:{type:"idle"}, turns:[], updatedAt:2}});
    await flush();
    expect(h.sent.at(-1)?.method).toBe("thread/turns/list");
    h.replyTo("akra/auxiliary/generate", {status:"completed",candidate:"Kafka 오류 분석"});
    await flush();
    h.replyTo("thread/turns/list", {data:[],nextCursor:null,backwardsCursor:null});
    await opened;
    expect(h.session.titleCandidate("new-title")).toBe("Kafka 오류 분석");
    expect(h.state.transcript?.title).toBe("Kafka 오류 분석");
    h.session.stop();
  });
  it("discards a late model response after an external name and never sends when disabled", async () => {
    const h = await fresh(true);
    const sending = h.session.sendMessage("Kafka 작업");
    h.replyTo("turn/start", { turn: { id: "accepted-turn" } });
    await sending;
    h.receive({ jsonrpc: "2.0", method: "thread/name/updated", params: { threadId: "new-title", threadName: "직접 지정" } });
    h.replyTo("akra/auxiliary/generate", { status: "completed", candidate: "늦은 제목" });
    await flush();
    expect(h.state.transcript?.title).toBe("직접 지정");
    expect(h.session.titleCandidate("new-title")).toBeUndefined();
    h.session.stop();
    const off = await fresh(false);
    const other = off.session.sendMessage("Kafka 작업");
    off.replyTo("turn/start", { turn: { id: "other-turn" } });
    await other;
    expect(off.sent.filter(x => x.method === "akra/auxiliary/generate")).toHaveLength(0);
    off.session.stop();
  });
});

describe("optional next prompt on a live turn (#2914)", () => {
  async function setup(enabled = true) {
    const h = harness();
    h.emitState("connected");
    h.replyTo("initialize", {});
    await flush();
    h.replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: null, startedAt: "", upstreamRestarts: 0,
      conversationAuxiliary: { title: false, nextPrompt: enabled } });
    await flush();
    h.replyTo("thread/list", { data: [], nextCursor: null, backwardsCursor: null });
    await flush();
    const creating = h.session.startThread("/work/example-app");
    h.replyTo("thread/start", { thread: { id: "prediction-thread", cwd: "/work/example-app", name: null, preview: "", status: { type: "idle" }, turns: [], updatedAt: 1 } });
    await creating;
    const unsubscribe = h.session.nextPrompt.subscribe(() => {});
    return {...h, unsubscribe};
  }
  const text = "오류 분석";
  const turn = (status: "completed" | "failed" = "completed") => ({ id: "live-turn", status, error: null,
    items: [{type:"userMessage", id:"user", clientId:null, content:[{type:"text",text,text_elements:[]}]},
      {type:"agentMessage",id:"comment",phase:"commentary",text:"private notes",memoryCitation:null,delivery:null,questions:null},
      {type:"agentMessage",id:"final",phase:"final_answer",text:"수정 완료",memoryCitation:null,delivery:null,questions:null}] });
  const terminal = (h: Awaited<ReturnType<typeof setup>>, status: "completed" | "failed" = "completed") =>
    h.receive({ jsonrpc:"2.0", method:"turn/completed", params:{ threadId:"prediction-thread", turn:turn(status) } });
  async function send(h: Awaited<ReturnType<typeof setup>>) {
    const sending = h.session.sendMessage(text);
    h.replyTo("turn/start", {turn:{id:"live-turn",status:"inProgress",items:[]}});
    await sending;
  }
  it("stays when a reservation of another conversation goes meanwhile", async () => {
    const h = await setup();
    h.session.nextTurnQueue.enqueue("background", "later", "running-turn");
    await send(h);
    h.receive({ jsonrpc:"2.0", method:"turn/completed", params:{ threadId:"background", turn:{ id:"running-turn", status:"completed", items:[], error:null } } });
    expect(h.sent.at(-1)).toMatchObject({ method:"turn/start", params:{ threadId:"background" } });
    terminal(h);
    expect(h.session.nextPrompt.snapshot()).toMatchObject({ phase:"offered", source:{ threadId:"prediction-thread" } });
    h.unsubscribe(); h.session.stop();
  });

  it("offers only the accepted live completed turn once and sends minimal context, not a new turn", async () => {
    const h = await setup();
    await send(h);
    terminal(h);
    const offered = h.session.nextPrompt.snapshot()!;
    expect(offered).toMatchObject({phase:"offered", source:{threadId:"prediction-thread", turnId:"live-turn", user:text, assistant:"수정 완료"}});
    h.session.nextPrompt.start(offered, () => h.session.canPredict("prediction-thread","live-turn"));
    expect(h.sent.filter(x => x.method === "akra/auxiliary/generate")).toEqual([expect.objectContaining({params:{
      kind:"nextPrompt",threadId:"prediction-thread",turnId:"live-turn",user:text,assistant:"수정 완료"
    }})]);
    h.replyTo("akra/auxiliary/generate", {status:"completed",candidate:"테스트 추가"});
    await flush();
    const insert = vi.fn();
    expect(h.session.nextPrompt.accept(h.session.nextPrompt.snapshot()!, insert, () => true)).toBe(true);
    expect(insert).toHaveBeenCalledWith("테스트 추가");
    terminal(h);
    expect(h.session.nextPrompt.snapshot()).toBeNull();
    expect(h.sent.filter(x => x.method === "turn/start")).toHaveLength(1);
    h.unsubscribe(); h.session.stop();
  });
  it("invalidates a pending or ready suggestion when a same-turn final item changes, not on identical duplicate completion", async () => {
    for (const phase of ["pending", "ready"] as const) {
      const h = await setup();
      await send(h);
      terminal(h);
      const offered = h.session.nextPrompt.snapshot()!;
      h.session.nextPrompt.start(offered, () => h.session.canPredict("prediction-thread","live-turn",offered.source));
      terminal(h);
      expect(h.session.nextPrompt.snapshot()?.phase).toBe("pending");
      if (phase === "ready") {
        h.replyTo("akra/auxiliary/generate", {status:"completed",candidate:"테스트 추가"});
        await flush();
        expect(h.session.nextPrompt.snapshot()?.phase).toBe("ready");
      }
      h.receive({jsonrpc:"2.0", method:"item/completed", params:{
        threadId:"prediction-thread",turnId:"live-turn",item:{...turn().items[2]!, text:"수정 결과 변경"}
      }});
      expect(h.session.nextPrompt.snapshot()).toBeNull();
      if (phase === "pending") {
        h.replyTo("akra/auxiliary/generate", {status:"completed",candidate:"낡은 후보"});
        await flush();
      }
      expect(h.session.nextPrompt.snapshot()).toBeNull();
      expect(h.sent.filter(x => x.method === "akra/auxiliary/generate")).toHaveLength(1);
      h.unsubscribe(); h.session.stop();
    }
  });
  it("invalidates pending and ready candidates on Gateway prior-context loss, without invalidating another thread or rename", async () => {
    for (const phase of ["pending", "ready"] as const) {
      const h = await setup();
      await send(h);
      terminal(h);
      const offered = h.session.nextPrompt.snapshot()!;
      h.session.nextPrompt.start(offered, () => h.session.canPredict("prediction-thread","live-turn",offered.source));
      if (phase === "ready") {
        h.replyTo("akra/auxiliary/generate", {status:"completed",candidate:"테스트 추가"});
        await flush();
      }
      h.receive({jsonrpc:"2.0", method:"akra/auxiliary/sourceInvalidated",params:{threadId:"other-thread"}});
      h.receive({jsonrpc:"2.0", method:"thread/name/updated",params:{threadId:"prediction-thread",threadName:"renamed"}});
      expect(h.session.nextPrompt.snapshot()?.phase).toBe(phase);
      const previous = h.session.nextPrompt.snapshot()!;
      h.receive({jsonrpc:"2.0", method:"akra/auxiliary/sourceInvalidated",params:phase==="ready" ? {all:true} : {threadId:"prediction-thread"}});
      expect(h.session.nextPrompt.snapshot()).toBeNull();
      expect(h.session.nextPrompt.accept(previous, vi.fn(), () => true)).toBe(false);
      if (phase === "pending") {
        h.replyTo("akra/auxiliary/generate", {status:"completed",candidate:"낡은 후보"});
        await flush();
        expect(h.session.nextPrompt.snapshot()).toBeNull();
      }
      h.unsubscribe(); h.session.stop();
    }
  });
  it("does not offer replay, failed turn, unsupported or pre-ack terminal", async () => {
    for (const scenario of ["replay","failure","disabled","preAck"] as const) {
      const h = await setup(scenario !== "disabled");
      if (scenario === "replay") terminal(h);
      else if (scenario === "preAck") {
        const sending = h.session.sendMessage(text);
        terminal(h);
        h.replyTo("turn/start", {turn:{id:"live-turn"}});
        await sending;
      } else { await send(h); terminal(h, scenario === "failure" ? "failed" : "completed"); }
      expect(h.session.nextPrompt.snapshot()).toBeNull();
      expect(h.sent.filter(x => x.method === "akra/auxiliary/generate")).toHaveLength(0);
      h.unsubscribe(); h.session.stop();
    }
  });
});

describe("review follow-ups", () => {
  it("asks main to connect only after its listeners are registered", async () => {
    const { readyCalls } = harness();
    await flush();
    expect(readyCalls()).toBe(1);
  });

  it("reads every thread-list page and marks threads that are already active", async () => {
    const { sent, state, replyTo, emitState } = harness();
    emitState("connected");
    await flush();
    replyTo("initialize", {});
    await flush();
    replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: "codex-cli 0.159.0", startedAt: "", upstreamRestarts: 0 });
    await flush();
    const thread = (id: string, cwd: string, active: boolean) => ({
      id,
      cwd,
      name: id,
      preview: "",
      updatedAt: 1,
      status: active ? { type: "active", activeFlags: [] } : { type: "idle" },
    });
    replyTo("thread/list", { data: [thread("a", "/one", false)], nextCursor: "page-2", backwardsCursor: null });
    await flush();
    const second = [...sent].reverse().find((message) => message.method === "thread/list");
    expect(second?.params).toMatchObject({ cursor: "page-2", useStateDbOnly: true });
    replyTo("thread/list", { data: [thread("b", "/two", true)], nextCursor: null, backwardsCursor: null });
    await flush();
    expect(state.folders?.map((folder) => folder.cwd).sort()).toEqual(["/one", "/two"]);
    expect(state.activeThreadIds).toEqual(["b"]);
  });

  it("shows the state-DB list first, then adds threads only the rollout scan finds", async () => {
    const { sent, state, replyTo, emitState } = harness();
    emitState("connected");
    await flush();
    replyTo("initialize", {});
    await flush();
    replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: "codex-cli 0.159.0", startedAt: "", upstreamRestarts: 0 });
    await flush();
    const thread = (id: string, cwd: string, updatedAt: number) => ({
      id,
      cwd,
      name: id,
      preview: "",
      updatedAt,
      status: { type: "idle" },
    });
    const lists = () => sent.filter((message) => message.method === "thread/list");
    expect(lists()[0]?.params).toMatchObject({ useStateDbOnly: true });
    replyTo("thread/list", { data: [thread("a", "/one", 2)], nextCursor: null, backwardsCursor: null });
    await flush();
    expect(state.folders?.flatMap((folder) => folder.threads.map((item) => item.id))).toEqual(["a"]);

    // The scan repeats a thread across pages; it must appear once.
    expect(lists()[1]?.params).toMatchObject({ useStateDbOnly: false });
    replyTo("thread/list", { data: [thread("a", "/one", 2), thread("old", "/one", 1)], nextCursor: "p2", backwardsCursor: null });
    await flush();
    replyTo("thread/list", { data: [thread("old", "/one", 1), thread("c", "/three", 3)], nextCursor: null, backwardsCursor: null });
    await flush();
    expect(state.folders?.map((folder) => [folder.cwd, folder.threads.map((item) => item.id)])).toEqual([
      ["/three", ["c"]],
      ["/one", ["a", "old"]],
    ]);
  });

  it("keeps the pins of the server and drops a list that is older than a pin made here", async () => {
    const { session, sent, state, replyTo, emitState, receive } = harness();
    const pinnedSection = { id: "01984de2-8f74-7c91-a3b2-5c5e937cf318", name: "Pinned", appearance: null };
    const thread = (id: string, section: object | null, updatedAt = 1) => ({ id, cwd: "/one", name: id, preview: "", updatedAt, section, status: { type: "idle" } });
    const page = (...data: object[]) => ({ data, nextCursor: null, backwardsCursor: null });
    const pins = () => state.folders?.flatMap((folder) => folder.threads.filter((item) => item.section === pinnedSection.id).map((item) => item.id)).sort();
    emitState("connected");
    await flush();
    replyTo("initialize", {});
    await flush();
    replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: "codex-cli 0.159.0", startedAt: "", upstreamRestarts: 0 });
    await flush();
    const first = page(thread("a", pinnedSection), thread("b", null), thread("custom", { ...pinnedSection, id: "other" }));
    // 처음 목록을 읽는 동안 다른 앱이 고정을 바꿨다.
    receive({ jsonrpc: "2.0", method: "thread/section/changed", params: { threadId: "b", sectionId: pinnedSection.id } });
    await flush();
    replyTo("thread/list", first);
    await flush();
    expect(pins()).toEqual(["a", "b"]);
    receive({ jsonrpc: "2.0", method: "thread/section/changed", params: { threadId: "b", sectionId: null } });
    await flush();
    replyTo("thread/list", first);
    await flush();
    expect(pins()).toEqual(["a"]);

    // 새 대화는 묶음 없이 시작한다. 그 기록이 나중의 고정을 풀지 않아야 한다.
    receive({ jsonrpc: "2.0", method: "thread/started", params: { thread: thread("made", null, 2) } });
    await flush();
    void session.addRecentThreads();
    void session.pinThread("made", true);
    expect(sent.at(-1)).toMatchObject({ method: "thread/section/move", params: { threadId: "made", sectionId: pinnedSection.id } });
    replyTo("thread/section/move", {});
    await flush();
    replyTo("thread/list", page(thread("made", null, 2), thread("a", null), thread("b", null, 3)));
    await flush();
    expect(pins()).toEqual(["a", "made"]);

    void session.addRecentThreads();
    replyTo("thread/list", page(thread("made", pinnedSection, 2), thread("a", null), thread("b", null, 4)));
    await flush();
    expect(pins()).toEqual(["made"]);

    receive({ jsonrpc: "2.0", method: "thread/section/changed", params: { threadId: "b", sectionId: pinnedSection.id } });
    await flush();
    expect(pins()).toEqual(["b", "made"]);
  });

  it("adds the conversations that another program made after the list was read", async () => {
    const { session, sent, state, replyTo, emitState } = harness();
    emitState("connected");
    await flush();
    replyTo("initialize", {});
    await flush();
    replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: "codex-cli 0.159.0", startedAt: "", upstreamRestarts: 0 });
    await flush();
    const thread = (id: string, updatedAt: number) => ({ id, cwd: "/one", name: id, preview: "", updatedAt, status: { type: "idle" } });
    const page = (...data: object[]) => ({ data, nextCursor: null, backwardsCursor: null });
    const recent = () => sent.filter((message) => message.method === "thread/list" && (message.params as { sortKey?: string }).sortKey === "updated_at");
    const shown = () => state.folders?.flatMap((folder) => folder.threads.map((item) => item.id));
    void session.addRecentThreads();
    expect(recent()).toHaveLength(0); // 처음 목록을 읽는 동안에는 두 번 읽지 않는다.
    replyTo("thread/list", page(thread("a", 3), thread("b", 2)));
    await flush();
    replyTo("thread/list", page(thread("a", 3), thread("b", 2)));
    await flush();

    void session.addRecentThreads();
    void session.addRecentThreads();
    expect(recent().map(({ params }) => params)).toEqual([{ limit: 100, sortKey: "updated_at", useStateDbOnly: true }]);
    replyTo("thread/list", page(thread("new", 5), thread("b", 4), thread("a", 3)));
    await flush();
    expect(shown()).toEqual(["new", "b", "a"]);

    const before = state.folders;
    void session.addRecentThreads();
    replyTo("thread/list", page(thread("new", 5), thread("b", 4), thread("a", 3)));
    await flush();
    expect(state.folders).toBe(before); // 바뀐 것이 없으면 다시 그리지 않는다.

    // 다른 앱이 열기만 하면 updatedAt 이 지금이 된다. 마지막 턴은 그대로이므로 자리와 시각이 그대로이다.
    void session.addRecentThreads();
    replyTo("thread/list", page({ ...thread("a", 9), recencyAt: 3 }, thread("new", 5), thread("b", 4)));
    await flush();
    expect(state.folders).toBe(before);
    void session.addRecentThreads();
    replyTo("thread/list", page({ ...thread("opened", 9), recencyAt: 1 }, thread("new", 5), thread("b", 4), thread("a", 3)));
    await flush();
    expect(shown()).toEqual(["new", "b", "a", "opened"]);
    expect(state.folders?.[0]?.threads.at(-1)).toMatchObject({ updatedAt: 1, titleAt: 9 });
    void session.archiveThread("opened");
    replyTo("thread/archive", {});
    await flush();

    // 여기서 보관한 대화는 늦게 온 목록에 있어도 다시 보이지 않는다. 그 뒤의 목록에 있으면 다른 앱이 보관을 푼 것이다.
    void session.addRecentThreads();
    void session.archiveThread("b");
    replyTo("thread/archive", {});
    await flush();
    replyTo("thread/list", page(thread("new", 5), thread("b", 4), thread("a", 3)));
    await flush();
    expect(shown()).toEqual(["new", "a"]);
    void session.addRecentThreads();
    replyTo("thread/list", page(thread("b", 6), thread("new", 5), thread("a", 3)));
    await flush();
    expect(shown()).toEqual(["b", "new", "a"]);

    vi.useFakeTimers();
    try {
      const asked = recent().length;
      void session.addRecentThreads();
      await vi.advanceTimersByTimeAsync(9_000);
      void session.addRecentThreads();
      expect(recent()).toHaveLength(asked + 1);
      await vi.advanceTimersByTimeAsync(1_000);
      void session.addRecentThreads();
      expect(recent()).toHaveLength(asked + 2); // 답이 오지 않은 읽기가 다음 읽기를 막지 않는다.
    } finally {
      vi.useRealTimers();
    }
  });

  it("remembers a result as read only when it is still the newest one", async () => {
    const { session, sent, state, receive, replyTo, emitState } = harness();
    const saved = new Map<string, string>();
    vi.stubGlobal("localStorage", { getItem: (key: string) => saved.get(key) ?? null, setItem: (key: string, value: string) => void saved.set(key, value) });
    try {
      emitState("connected");
      await flush();
      await session.markSeen("a", { id: "t1", status: "completed" });
      expect(sent.some((message) => message.method === "thread/read")).toBe(false); // 기록을 주지 않는 Codex 에는 묻지 않는다.
      replyTo("initialize", {});
      await flush();
      replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: "codex-cli 0.180.0", startedAt: "", upstreamRestarts: 0 });
      await flush();
      const unread = (revision: string) => ({ firstUnread: { type: "turn", turnId: "t1" }, revision });
      replyTo("thread/list", { data: [], readStates: { a: unread("r1") }, nextCursor: null, backwardsCursor: null });
      await flush();
      expect(state.unreadThreadIds).toEqual(["a"]);
      const see = async (revision: string, newest: object) => {
        const seen = session.markSeen("a", { id: "t1", status: "completed" });
        replyTo("thread/read", { thread: { id: "a" }, readState: unread(revision) });
        await flush();
        replyTo("thread/turns/list", { data: [newest], nextCursor: null, backwardsCursor: null });
        await seen;
        return saved.get("akra.desktop.readRevisions");
      };
      // 화면은 t1 까지 보였는데 다른 앱이 t2 를 끝냈다.
      expect(await see("r2", { id: "t2", status: "completed" })).toBeUndefined();
      expect(await see("r2", { id: "t1", status: "interrupted" })).toBeUndefined();
      const told: unknown[] = [];
      session.history = () => ({ ready: async () => true, request: async (method, params) => { told.push(method, params); return {} as never; } });
      expect(await see("r1", { id: "t2", status: "completed" })).toBeUndefined();
      expect(told).toEqual([]);
      expect(await see("r1", { id: "t1", status: "completed" })).toBe('{"a":"r1"}');
      // Codex 앱에도 읽은 것이다. 그 사이에 바뀐 기록이면 서버가 거절하도록 본 revision 을 함께 보낸다.
      expect(told).toEqual(["thread/readState/update", { threadId: "a", operation: { type: "read" }, expectedRevision: "r1" }]);
      session.history = null;

      // 목록을 읽는 동안 턴이 끝났다. 그 답의 읽음은 끝나기 전의 것일 수 있으므로 다음 답부터 믿는다.
      state.unreadThreadIds = ["b"];
      const read = { data: [], readStates: { b: { firstUnread: null, revision: "r3" } }, nextCursor: null, backwardsCursor: null };
      const listed = session.addRecentThreads();
      receive({ jsonrpc: "2.0", method: "thread/status/changed", params: { threadId: "b", status: { type: "idle" } } });
      replyTo("thread/list", read);
      await listed;
      expect(state.unreadThreadIds).toEqual(["b"]);
      const again = session.addRecentThreads();
      replyTo("thread/list", read);
      await again;
      expect(state.unreadThreadIds).toEqual([]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("marks a thread that another app runs, and asks only about threads that changed just now", async () => {
    const { session, sent, state, receive, replyTo, emitState } = harness();
    emitState("connected");
    await flush();
    replyTo("initialize", {});
    await flush();
    replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: "codex-cli 0.180.0", startedAt: "", upstreamRestarts: 0 });
    await flush();
    const now = Date.now() / 1000;
    const thread = (id: string, updatedAt: number, type = "notLoaded") => ({ id, name: id, preview: "", cwd: "/w", createdAt: 1, updatedAt, status: { type }, turns: [] });
    const page = (data: object[]) => ({ data, nextCursor: null, backwardsCursor: null });
    replyTo("thread/list", page([thread("busy", now - 5), thread("own", now - 5, "idle"), thread("crashed", now - 3600)]));
    await flush();
    const asked = () => sent.filter((message) => message.method === "thread/turns/list").map((message) => (message.params as { threadId: string }).threadId);
    expect(asked()).toEqual(["busy"]);
    const turn = (status: string, durationMs: number | null) => ({ id: "t", items: [], itemsView: "notLoaded", status, error: null, startedAt: 1, completedAt: null, durationMs });
    replyTo("thread/turns/list", page([turn("interrupted", null)]));
    await flush();
    expect(state.elsewhereThreadIds).toEqual(["busy"]);

    // 사람이 멈춘 턴에는 걸린 시간이 있다.
    const again = session.addRecentThreads();
    replyTo("thread/list", page([thread("busy", now)]));
    await flush();
    replyTo("thread/turns/list", page([turn("interrupted", 900)]));
    await again;
    expect(state.elsewhereThreadIds).toEqual([]);

    // 읽지 못하면 전에 알던 것이 남는다.
    state.elsewhereThreadIds = ["busy"];
    const failed = session.addRecentThreads();
    replyTo("thread/list", page([thread("busy", now)]));
    await flush();
    const ask = [...sent].reverse().find((message) => message.method === "thread/turns/list");
    receive({ jsonrpc: "2.0", id: ask?.id, error: { code: -32603, message: "busy" } });
    await failed;
    expect(state.elsewhereThreadIds).toEqual(["busy"]);
    await expect(session.archiveThread("busy")).rejects.toThrow("진행 중인 턴이 있어");
    expect(sent.some((message) => message.method === "thread/archive")).toBe(false);

    // 일하지 않아도 다른 앱이 열고 있으면 서버가 거절한다. 할 일을 말하고 목록에 남긴다.
    state.elsewhereThreadIds = [];
    for (const [method, send] of [["thread/archive", () => session.archiveThread("busy")], ["thread/unarchive", () => session.unarchiveThread("busy")]] as const) {
      const refused = send();
      const id = sent.find((message) => message.method === method)?.id;
      receive({ jsonrpc: "2.0", id, error: { code: -32600, message: "thread busy already has an active writer" } });
      await expect(refused).rejects.toThrow("다른 Codex 앱이 이 대화를 열고 있습니다.");
    }
    expect(state.folders?.flatMap(({ threads }) => threads).some(({ id }) => id === "busy")).toBe(true);
    state.elsewhereThreadIds = ["busy"];

    const first = session.addRecentThreads();
    replyTo("thread/list", page([thread("busy", now), thread("slow", now)]));
    await flush();
    const asks = sent.filter((message) => message.method === "thread/turns/list").slice(-2);
    const answer = (id: unknown, status: string, durationMs: number | null) => receive({ jsonrpc: "2.0", id, result: page([turn(status, durationMs)]) });
    answer(asks[0]?.id, "completed", 900);
    await flush();
    expect(state.elsewhereThreadIds).toEqual([]); // 다른 스레드의 답을 기다리지 않는다.
    answer(asks[1]?.id, "interrupted", null);
    await first;
    expect(state.elsewhereThreadIds).toEqual(["slow"]);

    // 다른 앱이 보관해서 목록에서 빠졌다. 따로 읽어서 끝난 것을 안다.
    for (const [code, left] of [[-32603, ["slow"]], [-32600, []]] as const) {
      const gone = session.addRecentThreads();
      replyTo("thread/list", page([]));
      await flush();
      const read = [...sent].reverse().find((message) => message.method === "thread/read");
      expect(read?.params).toMatchObject({ threadId: "slow" });
      receive({ jsonrpc: "2.0", id: read?.id, error: { code, message: "no answer" } });
      await gone;
      expect(state.elsewhereThreadIds).toEqual(left);
    }
  });

  it("keeps notifications for the newly opened thread when an older resume finishes first", async () => {
    const { session, sent, state, receive, emitState } = harness();
    emitState("connected");
    void session.openThread("A");
    void session.openThread("B");
    await flush();
    const resumes = sent.filter((message) => message.method === "thread/resume");
    const thread = (id: string) => ({ thread: { id, name: id, preview: "", cwd: "/w", status: { type: "idle" }, turns: [{ id: "t", status: "inProgress", error: null, items: [{ type: "agentMessage", id: "m", text: "", phase: null, memoryCitation: null, delivery: null, questions: null }] }] } });
    // The stale resume for A completes first.
    receive({ jsonrpc: "2.0", id: resumes[0]?.id, result: thread("A") });
    await flush();
    // A delta for B arrives before B's resume response; it must not be lost.
    receive({ jsonrpc: "2.0", method: "item/agentMessage/delta", params: { threadId: "B", turnId: "t", itemId: "m", delta: "hi" } });
    receive({ jsonrpc: "2.0", id: resumes[1]?.id, result: thread("B") });
    await flush();
    const item = state.transcript?.turns[0]?.items[0];
    expect(state.transcript?.threadId).toBe("B");
    expect(item?.type === "agentMessage" && item.text).toBe("hi");
  });

  it("labels write-to-stdin approvals separately from new commands", () => {
    const { state, receive } = harness();
    receive({ jsonrpc: "2.0", id: 3, method: "item/commandExecution/requestApproval", params: { threadId: "t1", turnId: "x", itemId: "i", kind: "writeStdin" } });
    expect(state.pendingApprovals?.[0]?.kind).toBe("writeStdin");
  });
});

describe("paged thread loading", () => {
  const turn = (id: string) => ({ id, items: [], itemsView: "full", status: "completed", error: null, startedAt: null, completedAt: null, durationMs: null });

  it("resumes without turns, reads the newest page, then prepends older pages", async () => {
    const { session, sent, state, replyTo, emitState } = harness();
    emitState("connected");
    const opened = session.openThread("big");
    await flush();
    const resume = sent.find((message) => message.method === "thread/resume");
    expect(resume?.params).toMatchObject({ threadId: "big", excludeTurns: true });
    replyTo("thread/resume", { thread: { id: "big", name: "big", preview: "", cwd: "/w", status: { type: "idle" }, turns: [] } });
    await flush();
    const first = [...sent].reverse().find((message) => message.method === "thread/turns/list");
    expect(first?.params).toMatchObject({ threadId: "big", sortDirection: "desc", itemsView: "full" });
    expect(first?.params).not.toHaveProperty("cursor");
    replyTo("thread/turns/list", { data: [turn("t3"), turn("t2")], nextCursor: "older", backwardsCursor: null });
    await opened;
    expect(state.transcript?.turns.map((item) => item.id)).toEqual(["t2", "t3"]);
    expect(state.transcript?.olderTurnsCursor).toBe("older");

    const older = session.loadOlderTurns();
    await flush();
    expect([...sent].reverse().find((message) => message.method === "thread/turns/list")?.params).toMatchObject({ cursor: "older" });
    replyTo("thread/turns/list", { data: [turn("t1")], nextCursor: null, backwardsCursor: null });
    await older;
    expect(state.transcript?.turns.map((item) => item.id)).toEqual(["t1", "t2", "t3"]);
    expect(state.transcript?.olderTurnsCursor).toBeNull();
  });

  it("does not apply stream frames from before a reconnect on top of the reloaded transcript", async () => {
    const frames: Array<() => void> = [];
    const h = harness(false, (callback) => frames.push(callback));
    const resumed = (text: string) => ({ thread: { id: "t1", name: "t", preview: "", cwd: "/w", status: { type: "active" },
      turns: [{ ...turn("turn-1"), status: "inProgress", items: [{ type: "agentMessage", id: "message-1", text }] }] } });
    h.emitState("connected");
    const opened = h.session.openThread("t1");
    await flush();
    h.replyTo("thread/resume", resumed("Hello ")); await opened;
    h.receive({ method: "item/agentMessage/delta", params: { threadId: "t1", turnId: "turn-1", itemId: "message-1", delta: "world" } });
    h.emitState("disconnected"); h.emitState("connected");
    const reopened = h.session.reopenThread();
    await flush();
    h.replyTo("thread/resume", resumed("Hello world")); await reopened;
    for (const frame of frames.splice(0)) frame();
    expect(h.state.transcript?.turns[0]?.items).toMatchObject([{ id: "message-1", text: "Hello world" }]);
    h.session.stop();
  });

  it("treats a turn-list error for a brand-new thread as an empty history", async () => {
    const { session, state, receive, sent, replyTo, emitState } = harness();
    emitState("connected");
    const opened = session.openThread("fresh");
    await flush();
    replyTo("thread/resume", { thread: { id: "fresh", name: null, preview: "", cwd: "/w", status: { type: "idle" }, turns: [] } });
    await flush();
    const list = [...sent].reverse().find((message) => message.method === "thread/turns/list");
    receive({ jsonrpc: "2.0", id: list?.id, error: { code: -32600, message: "no rollout found" } });
    await opened;
    expect(state.transcript?.turns).toEqual([]);
    expect(state.transcriptError ?? null).toBeNull();
  });
});

describe("subscription of the thread that the window leaves", () => {
  const unsubscribed = (h: ReturnType<typeof harness>) => h.sent.filter((message) => message.method === "thread/unsubscribe").map((message) => message.params?.threadId);

  it("keeps it while a started turn is not acknowledged or not shown yet", async () => {
    for (const acknowledged of [false, true]) {
      const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
      const sending = h.session.sendMessage("first");
      if (acknowledged) { h.replyTo("turn/start", { turn: { id: "new-turn" } }); await sending; }
      void h.session.openThread("b");
      await flush();
      expect(h.sent.at(-1)).toMatchObject({ method: "thread/resume", params: { threadId: "b" } });
      expect(unsubscribed(h)).toEqual([]);
      if (!acknowledged) { h.replyTo("turn/start", { turn: { id: "new-turn" } }); await sending; await flush(); }
      expect(unsubscribed(h)).toEqual([]);
      h.session.stop();
    }
  });

  it("ends it when a new thread or a new browser conversation opens", async () => {
    const thread = { id: "new-thread", cwd: "/work/example-app", name: null, preview: "", status: { type: "idle" }, turns: [], updatedAt: 1 };
    const plain = harness(); plain.emitState("connected"); plain.openWith(transcript("completed"));
    const starting = plain.session.startThread("/work/example-app");
    expect(unsubscribed(plain)).toEqual([]);
    plain.replyTo("thread/start", { thread }); await starting; await flush();
    expect(unsubscribed(plain)).toEqual(["t1"]);
    plain.session.stop();

    const browser = harness(); browser.emitState("connected"); browser.openWith(transcript("completed"));
    const startingBrowser = browser.session.startBrowserThread("/work/example-app", browser.agent);
    await flush();
    browser.replyTo("thread/start", { thread }); await flush();
    browser.replyTo("mcpServerStatus/list", { data: [{ name: "akra_desktop", runtimeStatus: "connected", toolsError: null,
      tools: Object.fromEntries(BROWSER_TOOL_NAMES.map((name) => [name, { name }])) }], nextCursor: null });
    await startingBrowser; await flush();
    expect(unsubscribed(browser)).toEqual(["t1"]);
    browser.session.stop();
  });

  const command = { itemId: "server", processId: "7", command: "npm run dev", cwd: "/work/example-app" };
  const goal = { threadId: "t1", objective: "finish", status: "active" };
  /** 도는 명령과 Codex 의 남은 일을 답하는 실험 접속이다. */
  const withHistory = (h: ReturnType<typeof harness>, answers: { commands: object[] | Error; goal: object | Error | null; ready?: boolean }) => {
    h.session.history = () => ({ ready: async () => answers.ready ?? true, request: async (method: string) => {
      const answer = method === "thread/backgroundTerminals/list" ? answers.commands : method === "thread/goal/get" ? answers.goal : [];
      if (answer instanceof Error) throw answer;
      return (method === "thread/goal/get" ? { goal: answer } : { data: answer }) as never;
    } });
    return answers;
  };
  const leave = async (h: ReturnType<typeof harness>, to = "b") => { void h.session.openThread(to); await flush(); await flush(); };
  const ended = async (h: ReturnType<typeof harness>, method: string, params: object) => { h.receive({ method, params: { threadId: "t1", ...params } }); await flush(); await flush(); };

  it("ends it when the turn that ran while the person left has ended", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("inProgress"));
    h.receive({ method: "thread/status/changed", params: { threadId: "t1", status: { type: "active", activeFlags: [] } } });
    await leave(h);
    await ended(h, "turn/completed", { turn: { id: "turn-1", status: "completed", items: [], error: null } });
    expect(unsubscribed(h)).toEqual([]);
    await ended(h, "thread/status/changed", { status: { type: "idle" } });
    expect(unsubscribed(h)).toEqual(["t1"]);
    h.session.stop();
  });

  it("keeps it while a command of the agent runs, because Codex ends the command of a conversation that nobody has", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
    const answers = withHistory(h, { commands: [command], goal: null });
    const known = () => useRunningCommands.getState().byThread.t1?.length ?? 0;
    setRunningCommands("t1", [command, command]);
    vi.useFakeTimers();
    try {
      void h.session.openThread("b");
      await vi.advanceTimersByTimeAsync(61_000);
      expect(unsubscribed(h)).toEqual([]);
      expect(known()).toBe(1);
      // 확인하지 못한 것은 없는 것이 아니다.
      const unsure = [{ commands: new Error("no answer") }, { commands: new JsonRpcError(-32603, "internal") }, { commands: [], goal: new Error("no answer") }, { goal: null, ready: false }];
      for (const each of unsure) {
        Object.assign(answers, each);
        await vi.advanceTimersByTimeAsync(60_000);
        expect(unsubscribed(h)).toEqual([]);
      }
      expect(known()).toBe(0); // 셋째에서 없다고 확인했다.
      answers.ready = true;
      // 다른 대화의 소식이 다시 볼 때를 미루지 않는다.
      h.receive({ method: "thread/status/changed", params: { threadId: "t1", status: { type: "active", activeFlags: [] } } });
      await vi.advanceTimersByTimeAsync(30_000);
      h.receive({ method: "thread/status/changed", params: { threadId: "t1", status: { type: "idle" } } });
      await vi.advanceTimersByTimeAsync(0);
      expect(unsubscribed(h)).toEqual(["t1"]);
      h.session.stop();
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("forgets the commands of a conversation whose subscription ended", () => {
    const after = (end: (h: ReturnType<typeof harness>) => void) => {
      const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
      setRunningCommands("t1", [command]);
      end(h);
      h.session.stop();
      return Object.keys(useRunningCommands.getState().byThread);
    };
    expect(after((h) => h.receive({ method: "thread/archived", params: { threadId: "t1" } }))).toEqual([]);
    expect(after((h) => { h.emitState("disconnected"); void h.session.openThread("b"); })).toEqual([]);
    expect(after((h) => void h.session.openThread("b"))).toEqual(["t1"]);
    setRunningCommands("t1", []);
  });

  it("looks again after a minute although another left conversation keeps the window busy", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
    const answers = withHistory(h, { commands: [command], goal: null });
    vi.useFakeTimers();
    try {
      void h.session.openThread("b"); await vi.advanceTimersByTimeAsync(0);
      void h.session.openThread("c"); await vi.advanceTimersByTimeAsync(0);
      await vi.advanceTimersByTimeAsync(40_000);
      h.receive({ method: "thread/status/changed", params: { threadId: "b", status: { type: "idle" } } });
      await vi.advanceTimersByTimeAsync(0);
      answers.commands = [];
      await vi.advanceTimersByTimeAsync(20_000);
      expect(unsubscribed(h)).toContain("t1");
      h.session.stop();
    } finally {
      vi.useRealTimers();
    }
  });

  it("ends it when the answer to the start comes after the end of the turn", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
    const sending = h.session.sendMessage("short");
    await leave(h);
    await ended(h, "turn/completed", { turn: { id: "new-turn", status: "completed", items: [], error: null } });
    await ended(h, "thread/status/changed", { status: { type: "idle" } });
    expect(unsubscribed(h)).toEqual([]);
    h.replyTo("turn/start", { turn: { id: "new-turn" } }); await sending; await flush();
    expect(unsubscribed(h)).toEqual(["t1"]);
    h.session.stop();
  });

  it("keeps it while a Codex goal goes on, and ends it when this Codex does not know such requests", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
    const answers = withHistory(h, { commands: [], goal });
    await leave(h);
    expect(unsubscribed(h)).toEqual([]);
    answers.commands = new JsonRpcError(-32601, "unknown"); answers.goal = null;
    await ended(h, "thread/status/changed", { status: { type: "idle" } });
    expect(unsubscribed(h)).toEqual(["t1"]);
    h.session.stop();
  });

  it("does not end it for a conversation that the person opened again, and ends it after they leave once more", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
    const answers = withHistory(h, { commands: [command], goal: null });
    await leave(h);
    answers.commands = [];
    await leave(h, "t1");
    await ended(h, "thread/status/changed", { status: { type: "idle" } });
    expect(unsubscribed(h)).not.toContain("t1");
    await leave(h);
    expect(unsubscribed(h)).toContain("t1");
    h.session.stop();
  });

  it("leaves the subscription of a ChatGPT conversation whose turn ran, because it holds the right to approve", async () => {
    const h = harness(true); h.session.allowLimitedWrites(); h.emitState("connected"); h.openWith(transcript("inProgress"));
    await leave(h);
    await ended(h, "turn/completed", { turn: { id: "turn-1", status: "completed", items: [], error: null } });
    expect(unsubscribed(h)).toEqual([]);
    h.openWith(transcript("completed"));
    await leave(h);
    expect(unsubscribed(h)).toEqual(["t1"]);
    h.session.stop();
  });
});

describe("turn list errors on an existing thread", () => {
  it("shows the error instead of an empty history", async () => {
    const { session, state, receive, sent, replyTo, emitState } = harness();
    emitState("connected");
    const opened = session.openThread("old");
    await flush();
    replyTo("thread/resume", { thread: { id: "old", name: "old", preview: "", cwd: "/w", status: { type: "idle" }, turns: [] } });
    await flush();
    const list = [...sent].reverse().find((message) => message.method === "thread/turns/list");
    receive({ jsonrpc: "2.0", id: list?.id, error: { code: -32603, message: "internal error" } });
    await opened;
    expect(state.transcript ?? null).toBeNull();
  });
});

describe("a thread whose writer lock another Codex process holds", () => {
  const turn = (id: string) => ({ id, items: [], itemsView: "full", status: "completed", error: null, startedAt: null, completedAt: null, durationMs: null });
  const thread = (id: string) => ({ id, name: id, preview: "", cwd: "/w", status: { type: "idle" }, turns: [] });
  const lastId = (sent: Sent[], method: string) => [...sent].reverse().find((message) => message.method === method)?.id;

  it("reads it without subscribing, refuses to send, and subscribes again on reconnect", async () => {
    const { session, sent, state, receive, replyTo, emitState } = harness();
    emitState("connected");
    const opened = session.openThread("locked");
    await flush();
    receive({ jsonrpc: "2.0", id: lastId(sent, "thread/resume"), error: { code: -32603, message: "thread locked already has an active writer" } });
    await flush();
    expect(sent.find((message) => message.method === "thread/read")?.params).toMatchObject({ threadId: "locked", includeTurns: false });
    replyTo("thread/read", { thread: thread("locked") });
    await flush();
    replyTo("thread/turns/list", { data: [turn("t1")], nextCursor: null, backwardsCursor: null });
    await opened;
    expect(state.transcript?.turns.map((item) => item.id)).toEqual(["t1"]);
    expect(state.transcriptError ?? null).toBeNull();
    expect(state.writerElsewhere).toBe(true);

    await expect(session.sendMessage("hello")).rejects.toThrow("다른 Codex 앱");
    expect(sent.some((message) => message.method === "turn/start")).toBe(false);

    const reopened = session.reopenThread();
    await flush();
    replyTo("thread/resume", { thread: thread("locked") });
    await flush();
    replyTo("thread/turns/list", { data: [turn("t2"), turn("t1")], nextCursor: null, backwardsCursor: null });
    await reopened;
    expect(state.writerElsewhere).toBe(false);
    expect(state.transcript?.turns.map((item) => item.id)).toEqual(["t1", "t2"]);
    const sending = session.sendMessage("hello");
    await flush();
    expect(sent.at(-1)).toMatchObject({ method: "turn/start", params: { threadId: "locked" } });
    replyTo("turn/start", {});
    await sending;
  });

  it("shows other resume errors instead of reading", async () => {
    const { session, sent, state, receive, emitState } = harness();
    emitState("connected");
    const opened = session.openThread("broken");
    await flush();
    receive({ jsonrpc: "2.0", id: lastId(sent, "thread/resume"), error: { code: -32603, message: "internal error" } });
    await opened;
    expect(sent.some((message) => message.method === "thread/read")).toBe(false);
    expect(state.transcriptError).toBe("internal error");
  });

  it("does not unsubscribe from a read-only thread when another thread opens", async () => {
    const { session, sent, receive, replyTo, emitState } = harness();
    emitState("connected");
    const opened = session.openThread("locked");
    await flush();
    receive({ jsonrpc: "2.0", id: lastId(sent, "thread/resume"), error: { code: -32603, message: "thread locked already has an active writer" } });
    await flush();
    replyTo("thread/read", { thread: thread("locked") });
    await flush();
    replyTo("thread/turns/list", { data: [], nextCursor: null, backwardsCursor: null });
    await opened;
    void session.openThread("other");
    await flush();
    expect(sent.some((message) => message.method === "thread/unsubscribe")).toBe(false);
  });

  it("follows a locked thread without touching another one, and keeps its text when a read fails", async () => {
    const { session, sent, state, receive, replyTo, emitState } = harness();
    emitState("connected");
    const page = (...ids: string[]) => ({ data: ids.map((id) => turn(id)), nextCursor: null, backwardsCursor: null });
    const shown = () => state.transcript?.turns.map((item) => item.id);
    const asked = (method: string) => sent.filter((message) => message.method === method).length;
    const refuse = (method: string, message: string) => receive({ jsonrpc: "2.0", id: lastId(sent, method), error: { code: -32603, message } });
    const openLocked = async () => {
      const opened = session.openThread("locked");
      await flush();
      refuse("thread/resume", "thread locked already has an active writer");
      await flush();
      replyTo("thread/read", { thread: { ...thread("locked"), updatedAt: 1 } });
      await flush();
      replyTo("thread/turns/list", page("t1"));
      await opened;
    };
    await openLocked();

    // 그 대화를 묻는 동안 다른 대화를 열었다. 늦은 답은 새 대화의 기록을 읽게 하지 않는다.
    const late = session.followOtherWriter();
    await flush();
    const lateId = lastId(sent, "thread/read");
    const other = session.openThread("other");
    await flush();
    replyTo("thread/resume", { thread: thread("other") });
    await flush();
    replyTo("thread/turns/list", page("o1"));
    await other;
    const lists = asked("thread/turns/list");
    receive({ jsonrpc: "2.0", id: lateId, result: { thread: { ...thread("locked"), updatedAt: 9 } } });
    await late;
    expect(asked("thread/turns/list")).toBe(lists);
    expect(shown()).toEqual(["o1"]);

    // 턴이 여러 개 지나갔고 최근 쪽을 한 번 읽지 못했다. 글은 남고, 다음에 다시 읽는다.
    await openLocked();
    const follow = async (updatedAt: number) => {
      const read = session.followOtherWriter();
      await flush();
      replyTo("thread/read", { thread: { ...thread("locked"), updatedAt } });
      await flush();
      return read;
    };
    const failed = follow(9);
    await flush();
    await flush();
    replyTo("thread/turns/list", page("t5", "t4"));
    await flush();
    refuse("thread/turns/list", "history is busy");
    await expect(failed).rejects.toThrow("history is busy");
    expect(shown()).toEqual(["t1"]);
    const again = follow(9);
    await flush();
    await flush();
    replyTo("thread/turns/list", page("t5", "t4"));
    await flush();
    replyTo("thread/turns/list", page("t5", "t4", "t3", "t2", "t1"));
    await again;
    expect(shown()).toEqual(["t1", "t2", "t3", "t4", "t5"]);
    const done = asked("thread/turns/list");
    await follow(9);
    expect(asked("thread/turns/list")).toBe(done); // 바뀐 것이 없다.

    // 목록이 먼저 물은 답이 늦게 왔다. 그 뒤에 화면이 읽은 것을 덮지 않는다.
    const listing = session.addRecentThreads();
    replyTo("thread/list", { data: [{ ...thread("locked"), updatedAt: Date.now() / 1000, status: { type: "notLoaded" } }], nextCursor: null, backwardsCursor: null });
    await flush();
    const early = lastId(sent, "thread/turns/list");
    const live = follow(10);
    await flush();
    await flush();
    replyTo("thread/turns/list", { data: [{ ...turn("t6"), status: "interrupted" }, turn("t5")], nextCursor: null, backwardsCursor: null });
    await live;
    expect(state.elsewhereThreadIds).toEqual(["locked"]);
    receive({ jsonrpc: "2.0", id: early, result: page("t5") });
    await listing;
    expect(state.elsewhereThreadIds).toEqual(["locked"]);
    expect(asked("thread/resume")).toBe(3);
  });
});

describe("a thread that no one has open", () => {
  const thread = (updatedAt: number, type = "notLoaded") => ({ id: "old", name: "old", preview: "", cwd: "/w", createdAt: 1, updatedAt, model: "m1", reasoningEffort: "low", status: { type }, turns: [] });
  const page = (data: object[]) => ({ data, nextCursor: null, backwardsCursor: null });
  const turn = (id: string, status = "completed", durationMs: number | null = 1) => ({ id, items: [], itemsView: "full", status, error: null, startedAt: 1, completedAt: 2, durationMs });
  async function viewed(updatedAt = 5, turns = [turn("t1")]) {
    const h = harness();
    const asked = (method: string) => h.sent.filter((message) => message.method === method).length;
    const refuse = (method: string, message: string) => h.receive({ jsonrpc: "2.0", id: [...h.sent].reverse().find((entry) => entry.method === method)?.id, error: { code: -32600, message } });
    h.emitState("connected");
    await flush();
    h.replyTo("initialize", {});
    await flush();
    h.replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: "codex-cli 0.180.0", startedAt: "", upstreamRestarts: 0 });
    await flush();
    h.replyTo("thread/list", page([thread(5)]));
    await flush();
    const opened = h.session.openThread("old");
    h.replyTo("thread/read", { thread: thread(updatedAt) });
    await flush();
    h.replyTo("thread/turns/list", page(turns));
    await opened;
    return { ...h, asked, refuse };
  }

  it("is read without the writer lock, and is subscribed once when the person writes", async () => {
    const { session, sent, state, replyTo, asked } = await viewed();
    expect(state.transcript?.turns.map(({ id }) => id)).toEqual(["t1"]);
    expect(state.writerElsewhere).toBe(false);
    expect(asked("thread/resume")).toBe(0);

    // 첫 글자와 보내기가 함께 물어도 한 번만 구독한다. 턴은 구독한 뒤에 보낸다.
    const typed = session.hold();
    const sending = session.sendMessage("계속해 줘");
    await flush();
    expect(asked("thread/resume")).toBe(1);
    expect(asked("turn/start")).toBe(0);
    replyTo("thread/resume", { thread: thread(5, "idle"), model: "m1", reasoningEffort: "low" });
    await flush();
    replyTo("thread/turns/list", page([turn("t2"), turn("t1")])); // 보는 동안 다른 앱이 한 턴을 더 했다.
    await typed;
    await flush();
    expect(state.transcript?.turns.map(({ id }) => id)).toEqual(["t1", "t2"]);
    expect(sent.find((message) => message.method === "turn/start")?.params).toMatchObject({ threadId: "old" });
    replyTo("turn/start", { turn: { id: "t3", items: [], status: "inProgress" } });
    await sending;
    await session.hold();
    expect(asked("thread/resume")).toBe(1);
  });

  it("does not send when another app took the lock, keeps the text on the screen, and can try again", async () => {
    const { session, state, replyTo, refuse, asked } = await viewed();
    const sending = session.sendMessage("계속해 줘");
    await flush();
    refuse("thread/resume", "thread old already has an active writer");
    await flush();
    replyTo("thread/read", { thread: thread(5) });
    await expect(sending).rejects.toThrow("다른 Codex 앱");
    expect(asked("turn/start")).toBe(0);
    // 도는 턴이 없으므로 입력창은 남는다. 보내기는 다시 연결한다.
    expect(state).toMatchObject({ writerElsewhere: false, lockedElsewhere: true });
    expect(state.transcript?.turns.map(({ id }) => id)).toEqual(["t1"]);
    const again = session.hold();
    await flush();
    replyTo("thread/resume", { thread: thread(5, "idle") });
    await flush();
    replyTo("thread/turns/list", page([turn("t1")]));
    await again;
    expect(state).toMatchObject({ writerElsewhere: false, lockedElsewhere: false });
  });

  it("gives the lock back when the person only typed and left before the subscription", async () => {
    const { session, sent, receive, asked } = await viewed();
    const typing = session.hold();
    typing.catch(() => undefined);
    await flush();
    void session.openThread("other");
    expect(asked("thread/unsubscribe")).toBe(0);
    receive({ jsonrpc: "2.0", id: sent.find((message) => message.method === "thread/resume")?.id, result: { thread: thread(5, "idle") } });
    await expect(typing).rejects.toThrow("대화를 옮겨서");
    expect(sent.find((message) => message.method === "thread/unsubscribe")?.params).toEqual({ threadId: "old" });
  });

  describe("when the person sends and leaves before the subscription", () => {
    async function left(beforeSend?: (id: number) => void) {
      const h = await viewed();
      const sending = h.session.sendMessage("계속해 줘", [], beforeSend);
      sending.catch(() => undefined);
      await flush();
      void h.session.openThread("other");
      const resumes = () => h.sent.filter((message) => message.method === "thread/resume" && (message.params as { threadId: string }).threadId === "old");
      const answer = async (result: object) => { h.receive({ jsonrpc: "2.0", id: resumes().at(-1)?.id, ...result }); await flush(); };
      return { ...h, sending, resumes, answer };
    }

    it("sends the text there and leaves the open conversation alone", async () => {
      const { sending, sent, state, answer, replyTo, asked, resumes, receive } = await left();
      await answer({ result: { thread: thread(5, "idle") } });
      expect(resumes()).toHaveLength(1); // 나중에 다시 구독하면 Gateway 가 이 창의 대화를 떠난 대화로 안다.
      expect(sent.find((message) => message.method === "turn/start")?.params).toMatchObject({ threadId: "old", input: [{ type: "text", text: "계속해 줘" }] });
      replyTo("turn/start", { turn: { id: "t2", items: [], status: "inProgress" } });
      await expect(sending).resolves.toBe("t2");
      expect(state.openThreadId).toBe("other");
      expect(asked("turn/start")).toBe(1);
      expect(asked("thread/unsubscribe")).toBe(0); // 도는 턴의 구독은 떠난 대화처럼 남긴다.
      receive({ method: "turn/completed", params: { threadId: "old", turn: { id: "t2", items: [], status: "completed", error: null } } });
      await flush();
      expect(sent.find((message) => message.method === "thread/unsubscribe")?.params).toEqual({ threadId: "old" });
    });

    it("sends one time after a return to the conversation", async () => {
      const { session, sending, state, answer, replyTo, asked } = await left();
      const back = session.openThread("old");
      await answer({ result: { thread: thread(5, "idle") } });
      replyTo("thread/read", { thread: thread(5) });
      await flush();
      replyTo("thread/turns/list", page([turn("t1")]));
      await back;
      await flush();
      await answer({ result: { thread: thread(5, "idle") } });
      replyTo("thread/turns/list", page([turn("t1")]));
      await flush();
      replyTo("turn/start", { turn: { id: "t2", items: [], status: "inProgress" } });
      await expect(sending).resolves.toBe("t2");
      expect(state.openThreadId).toBe("old");
      expect(asked("turn/start")).toBe(1);
    });

    /** 처음 읽기가 끝나기 전에 보내고 떠난다. 그래서 떠난 뒤에 구독을 요청한다. */
    async function leftEarly(otherStatus: "idle" | "notLoaded") {
      const h = await viewed();
      const last = (method: string, threadId: string) => h.sent.filter((message) => message.method === method && (message.params as { threadId?: string }).threadId === threadId).at(-1)!;
      const answer = async (method: string, threadId: string, result: object) => { h.receive({ jsonrpc: "2.0", id: last(method, threadId).id, result }); await flush(); };
      void h.session.reopenThread();
      const sending = h.session.sendMessage("계속해 줘");
      sending.catch(() => undefined);
      h.receive({ jsonrpc: "2.0", method: "thread/status/changed", params: { threadId: "other", status: { type: otherStatus } } });
      void h.session.openThread("other");
      await answer("thread/read", "old", { thread: thread(5) });
      const resumed = () => h.sent.filter((message) => message.method === "thread/resume").map(({ params }) => (params as { threadId: string }).threadId);
      return { ...h, sending, answer, resumed };
    }

    it("also sends when the person left before the first read ended", async () => {
      const { sending, answer, resumed, asked } = await leftEarly("notLoaded");
      await answer("thread/read", "other", { thread: { ...thread(5), id: "other" } });
      expect(resumed()).toEqual([]); // 지금 화면의 대화를 먼저 연다.
      await answer("thread/turns/list", "other", page([turn("t9")]));
      expect(resumed()).toEqual(["old"]);
      await answer("thread/resume", "old", { thread: thread(5, "idle") });
      await answer("turn/start", "old", { turn: { id: "t2", items: [], status: "inProgress" } });
      await expect(sending).resolves.toBe("t2");
      expect(asked("turn/start")).toBe(1);
    });

    it("does not subscribe there after the conversation on the screen, which the Gateway then forgets", async () => {
      const { sending, answer, resumed, asked } = await leftEarly("idle");
      await answer("thread/resume", "other", { thread: { ...thread(5, "idle"), id: "other" } });
      await answer("thread/turns/list", "other", page([turn("t9")]));
      await expect(sending).rejects.toThrow("대화를 옮겨서");
      expect(resumed()).toEqual(["other"]);
      expect(asked("turn/start")).toBe(0);
    });

    it("keeps a reservation that waited for the subscription", async () => {
      const h = await viewed();
      h.session.nextTurnQueue.enqueue("old", "아직 보내지 않은 예약", null);
      await flush();
      expect(h.asked("thread/resume")).toBe(1);
      void h.session.openThread("other");
      h.receive({ jsonrpc: "2.0", id: h.sent.find((message) => message.method === "thread/resume")?.id, result: { thread: thread(5, "idle") } });
      await flush();
      expect(h.asked("turn/start")).toBe(0);
      expect(h.session.nextTurnQueue.snapshot("old")).toMatchObject({ items: [{ state: "queued" }], paused: expect.stringContaining("대화를 옮겨서") });
    });

    it("does not take a lost connection for a move", async () => {
      const h = await viewed();
      const sending = h.session.sendMessage("계속해 줘");
      sending.catch(() => undefined);
      await flush();
      expect(h.asked("thread/resume")).toBe(1);
      h.emitState("disconnected");
      await expect(sending).rejects.toThrow();
      expect(h.asked("turn/start")).toBe(0);
      expect(h.state.openThreadId).toBe("old");
    });

    it("does not send when another app has the lock", async () => {
      const { sending, answer, replyTo, asked } = await left();
      await answer({ error: { code: -32600, message: "thread old already has an active writer" } });
      replyTo("thread/read", { thread: thread(5) });
      await expect(sending).rejects.toThrow("다른 Codex 앱");
      expect(asked("turn/start")).toBe(0);
    });

    it("gives the lock back when the server refuses the turn", async () => {
      const { sending, sent, answer, refuse } = await left();
      await answer({ result: { thread: thread(5, "idle") } });
      refuse("turn/start", "no model");
      await expect(sending).rejects.toThrow("no model");
      expect(sent.find((message) => message.method === "thread/unsubscribe")?.params).toEqual({ threadId: "old" });
    });

    it("does not send attached files, which belong to the screen of that conversation", async () => {
      const { sending, sent, answer, asked } = await left(() => undefined);
      await answer({ result: { thread: thread(5, "idle") } });
      await expect(sending).rejects.toThrow("대화를 옮겨서");
      expect(asked("turn/start")).toBe(0);
      expect(sent.find((message) => message.method === "thread/unsubscribe")?.params).toEqual({ threadId: "old" });
    });
  });

  it("keeps a turn that ended while the history was read, and sends only after that", async () => {
    const { session, state, receive, replyTo, asked } = await viewed();
    const holding = session.hold();
    await flush();
    replyTo("thread/resume", { thread: thread(5, "idle") });
    await flush();
    const sending = session.sendMessage("다음");
    receive({ jsonrpc: "2.0", method: "turn/completed", params: { threadId: "old", turn: turn("t2") } });
    await flush();
    expect(asked("turn/start") + asked("turn/steer")).toBe(0);
    replyTo("thread/turns/list", page([turn("t2", "inProgress", null), turn("t1")])); // 끝나기 전에 읽은 기록이 늦게 왔다.
    await holding;
    await flush();
    expect(state.transcript?.turns.map(({ id, status }) => [id, status])).toEqual([["t1", "completed"], ["t2", "completed"]]);
    expect(asked("turn/start")).toBe(1);
    replyTo("turn/start", { turn: { id: "t3", items: [], status: "inProgress" } });
    await sending;
  });

  it("connects only after the first read, which then cannot bring the lock card back", async () => {
    const { session, state, receive, replyTo, asked } = await viewed();
    const now = Math.floor(Date.now() / 1000);
    const opening = session.reopenThread();
    await flush();
    replyTo("thread/read", { thread: thread(now) });
    await flush();
    receive({ jsonrpc: "2.0", method: "thread/status/changed", params: { threadId: "old", status: { type: "active", activeFlags: [] } } });
    await flush();
    expect(asked("thread/resume")).toBe(0);
    replyTo("thread/turns/list", page([turn("t2", "inProgress", null), turn("t1")]));
    await opening;
    await flush();
    replyTo("thread/resume", { thread: thread(now, "active") });
    await flush();
    replyTo("thread/turns/list", page([turn("t2", "inProgress", null), turn("t1")]));
    await flush();
    expect(state.writerElsewhere).toBe(false);
  });

  it("drops a follow read that began before the subscription", async () => {
    const { session, state, sent, receive, replyTo } = await viewed();
    const following = session.followOtherWriter();
    following.catch(() => undefined);
    await flush();
    replyTo("thread/read", { thread: thread(9) });
    await flush();
    const old = sent.filter((message) => message.method === "thread/turns/list").at(-1);
    const holding = session.hold();
    await flush();
    replyTo("thread/resume", { thread: thread(9, "idle") });
    await flush();
    expect(sent.filter((message) => message.method === "thread/turns/list").at(-1)?.id).not.toBe(old?.id);
    replyTo("thread/turns/list", page([turn("t2"), turn("t1")]));
    await holding;
    receive({ jsonrpc: "2.0", id: old?.id, result: page([turn("t2", "inProgress", null), turn("t1")]) }); // 연결 전에 시작한 읽기의 답이 늦게 왔다.
    await expect(following).rejects.toThrow("연결했습니다.");
    expect(state.transcript?.turns.map(({ id, status }) => [id, status])).toEqual([["t1", "completed"], ["t2", "completed"]]);
  });

  it("does not read for a follow that learns the time only after the subscription", async () => {
    const { session, sent, receive, replyTo, asked } = await viewed();
    const following = session.followOtherWriter();
    await flush();
    const old = sent.filter((message) => message.method === "thread/read").at(-1);
    const holding = session.hold();
    await flush();
    replyTo("thread/resume", { thread: thread(9, "idle") });
    await flush();
    replyTo("thread/turns/list", page([turn("t2"), turn("t1")]));
    await holding;
    const reads = asked("thread/turns/list");
    receive({ jsonrpc: "2.0", id: old?.id, result: { thread: thread(9) } });
    await following;
    expect(asked("thread/turns/list")).toBe(reads);
  });

  it("gives the lock back when the person left while the history was read", async () => {
    const { session, sent, replyTo } = await viewed();
    const holding = session.hold();
    holding.catch(() => undefined);
    await flush();
    replyTo("thread/resume", { thread: thread(5, "idle") });
    await flush();
    void session.openThread("other");
    expect(sent.some((message) => message.method === "thread/unsubscribe")).toBe(false);
    replyTo("thread/turns/list", page([turn("t1")]));
    await expect(holding).rejects.toThrow("대화를 옮겨서");
    expect(sent.find((message) => message.method === "thread/unsubscribe")?.params).toEqual({ threadId: "old" });
  });

  it("does not wait for a compaction that it could not ask for", async () => {
    const { session, replyTo, refuse, asked } = await viewed();
    const asking = session.compaction.prepare();
    await flush();
    refuse("thread/resume", "thread old already has an active writer");
    await flush();
    replyTo("thread/read", { thread: thread(5) });
    await expect(asking).rejects.toThrow("다른 Codex 앱");
    expect(asked("thread/compact/start")).toBe(0);
    expect(session.compaction.isBlocking("old")).toBe(false);
  });

  it("shows the lock card at once while another app runs a turn, and frees the input when it ends", async () => {
    const now = Math.floor(Date.now() / 1000);
    const { session, state, replyTo, asked } = await viewed(now, [turn("t1", "interrupted", null)]);
    expect(state.writerElsewhere).toBe(true);
    const follow = session.followOtherWriter();
    await flush();
    replyTo("thread/read", { thread: thread(now + 5) });
    await flush();
    replyTo("thread/turns/list", page([turn("t1")]));
    await follow;
    expect(state.writerElsewhere).toBe(false);
    expect(asked("thread/resume")).toBe(0);
  });

  it("is subscribed when another client of this server starts a turn in it", async () => {
    const { receive, asked } = await viewed();
    receive({ jsonrpc: "2.0", method: "thread/status/changed", params: { threadId: "old", status: { type: "active", activeFlags: [] } } });
    await flush();
    expect(asked("thread/resume")).toBe(1);
  });
});

describe("status changes while listing threads", () => {
  it("prefer the newer status notification over the listed status", async () => {
    const { state, receive, replyTo, emitState } = harness();
    emitState("connected");
    await flush();
    replyTo("initialize", {});
    await flush();
    replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: null, startedAt: "", upstreamRestarts: 0 });
    await flush();
    // While the list request is pending, thread "a" finishes and thread "b" starts.
    receive({ jsonrpc: "2.0", method: "thread/status/changed", params: { threadId: "a", status: { type: "idle" } } });
    receive({ jsonrpc: "2.0", method: "thread/status/changed", params: { threadId: "b", status: { type: "active", activeFlags: [] } } });
    const listed = (id: string, active: boolean) => ({ id, cwd: "/w", name: id, preview: "", updatedAt: 1, status: active ? { type: "active", activeFlags: [] } : { type: "idle" } });
    replyTo("thread/list", { data: [listed("a", true), listed("b", false)], nextCursor: null, backwardsCursor: null });
    await flush();
    expect(state.activeThreadIds).toEqual(["b"]);
  });
});

describe("thread lifecycle notifications from other windows", () => {
  it("adds started threads, renames, removes archived or deleted threads, and restores unarchived ones without a new list", async () => {
    const { session, state, receive, replyTo, emitState, sent } = harness();
    emitState("connected");
    await flush();
    replyTo("initialize", {});
    await flush();
    replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: null, startedAt: "", upstreamRestarts: 0 });
    await flush();
    const thread = (id: string, cwd: string, updatedAt: number, extra: object = {}) => ({
      id, cwd, name: null, preview: id, updatedAt, ephemeral: false, parentThreadId: null, status: { type: "idle" }, ...extra,
    });
    replyTo("thread/list", { data: [thread("a", "/w", 2), thread("b", "/w", 1)], nextCursor: null, backwardsCursor: null });
    await flush();
    const listed = () => state.folders?.map((folder) => [folder.cwd, folder.threads.map((item) => `${item.id}:${item.title}`)]);
    const notify = (method: string, params: object) => receive({ jsonrpc: "2.0", method, params });

    notify("thread/started", { thread: thread("c", "/new", 3) });
    notify("thread/started", { thread: thread("sub", "/new", 4, { parentThreadId: "c" }) });
    notify("thread/started", { thread: thread("tmp", "/new", 4, { ephemeral: true }) });
    notify("thread/name/updated", { threadId: "a", threadName: "Renamed" });
    expect(listed()).toEqual([["/new", ["c:c"]], ["/w", ["a:Renamed", "b:b"]]]);

    // 보관한 대화의 예약은 되돌리면 이어 간다. 지운 대화의 예약은 없앤다.
    for (const id of ["b", "c"]) session.nextTurnQueue.enqueue(id, "later", "active");
    notify("thread/archived", { threadId: "b" });
    notify("thread/deleted", { threadId: "c" });
    expect(listed()).toEqual([["/w", ["a:Renamed"]]]);
    expect(["b", "c"].map((id) => session.nextTurnQueue.snapshot(id).items.length)).toEqual([1, 0]);

    notify("thread/unarchived", { threadId: "b" });
    await expect(session.deleteThread("b")).rejects.toThrow("되돌린 대화");
    await flush();
    expect(sent.at(-1)).toMatchObject({ method: "thread/read", params: { threadId: "b", includeTurns: false } });
    replyTo("thread/read", { thread: thread("b", "/w", 1) });
    await flush();
    expect(listed()).toEqual([["/w", ["a:Renamed", "b:b"]]]);
  });
});

describe("thread lifecycle notifications while listing threads", () => {
  it("keeps a thread deleted or renamed during the list request out of, or renamed in, both list results", async () => {
    const { state, receive, replyTo, emitState } = harness();
    emitState("connected");
    await flush();
    replyTo("initialize", {});
    await flush();
    replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: null, startedAt: "", upstreamRestarts: 0 });
    await flush();
    // While the state-DB list request is pending, "gone" is deleted and "kept" is renamed.
    receive({ jsonrpc: "2.0", method: "thread/deleted", params: { threadId: "gone" } });
    receive({ jsonrpc: "2.0", method: "thread/name/updated", params: { threadId: "kept", threadName: "Renamed" } });
    const thread = (id: string) => ({ id, cwd: "/w", name: id, preview: "", updatedAt: 1, status: { type: "idle" } });
    const listed = () => state.folders?.flatMap((folder) => folder.threads.map((item) => `${item.id}:${item.title}`));
    replyTo("thread/list", { data: [thread("gone"), thread("kept")], nextCursor: null, backwardsCursor: null });
    await flush();
    expect(listed()).toEqual(["kept:Renamed"]);
    // The rollout scan still finds the deleted thread; it must not come back.
    replyTo("thread/list", { data: [thread("gone"), thread("kept")], nextCursor: null, backwardsCursor: null });
    await flush();
    expect(listed()).toEqual(["kept:Renamed"]);
  });
});

describe("threads added while listing threads", () => {
  it("keeps a thread started or unarchived during the first list on a host without a rollout scan", async () => {
    const { state, receive, replyTo, emitState } = harness(true);
    emitState("connected");
    await flush();
    replyTo("initialize", {});
    await flush();
    replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: null, startedAt: "", upstreamRestarts: 0 });
    await flush();
    const thread = (id: string, updatedAt: number) => ({ id, cwd: "/w", name: id, preview: "", updatedAt, ephemeral: false, parentThreadId: null, status: { type: "idle" } });
    // While the list request is pending, "new" starts and "back" is unarchived.
    receive({ jsonrpc: "2.0", method: "thread/started", params: { thread: thread("new", 3) } });
    receive({ jsonrpc: "2.0", method: "thread/unarchived", params: { threadId: "back" } });
    await flush();
    replyTo("thread/read", { thread: thread("back", 2) });
    await flush();
    replyTo("thread/list", { data: [thread("old", 1)], nextCursor: null, backwardsCursor: null });
    await flush();
    expect(state.folders?.flatMap((folder) => folder.threads.map((item) => item.id))).toEqual(["new", "back", "old"]);
  });
});

describe("forking a conversation (#2625)", () => {
  const turn = (id: string, status = "completed") => ({ id, items: [], itemsView: "full", status, error: null, startedAt: null, completedAt: null, durationMs: null });
  const thread = (id: string, extra: object = {}) => ({ id, name: id, preview: "", cwd: "/w", updatedAt: 1, ephemeral: false, parentThreadId: null, forkedFromId: null, threadSource: null, status: { type: "idle" }, turns: [], ...extra });
  const lastId = (sent: Sent[], method: string) => [...sent].reverse().find((message) => message.method === method)?.id;
  const sentFor = (sent: Sent[], threadId: string) => sent.filter((message) => message.params?.threadId === threadId).map((message) => message.method);

  /** 다른 Codex 앱이 쓰기 잠금을 가진 "locked" 를 읽기 전용으로 연다. */
  async function openLocked(journal?: ForkOutcomeJournal) {
    const h = harness(false, undefined, journal);
    h.emitState("connected");
    const opened = h.session.openThread("locked");
    await flush();
    h.receive({ jsonrpc: "2.0", id: lastId(h.sent, "thread/resume"), error: { code: -32603, message: "thread locked already has an active writer" } });
    await flush();
    h.replyTo("thread/read", { thread: thread("locked") });
    await flush();
    h.replyTo("thread/turns/list", { data: [turn("t1")], nextCursor: null, backwardsCursor: null });
    await opened;
    h.sent.length = 0;
    return h;
  }

  /** 원본 읽기와 경계 읽기에 답한다. 그다음 요청은 thread/fork 이다. */
  async function answerBoundary(h: Awaited<ReturnType<typeof openLocked>>, turns: object[], settle: () => Promise<unknown> = flush) {
    await settle();
    h.replyTo("thread/read", { thread: thread("locked") });
    await settle();
    h.replyTo("thread/turns/list", { data: turns, nextCursor: null, backwardsCursor: null });
    await settle();
  }

  it.each(["resume", "writer-elsewhere", "read-only"])("recovers a listed fork's origin when opening through %s after a fresh session", async (mode) => {
    const h = harness(mode === "read-only");
    const listed = { id: "child", title: "Newer title", updatedAt: 2, branch: null, failed: true };
    h.state.folders = [{ cwd: "/w", threads: [listed] }];
    h.emitState("connected");
    const opening = h.session.openThread("child");
    await flush();
    if (mode === "writer-elsewhere") {
      h.receive({ jsonrpc: "2.0", id: lastId(h.sent, "thread/resume"), error: { code: -32603, message: "thread child already has an active writer" } });
      await flush();
    }
    h.replyTo(mode === "resume" ? "thread/resume" : "thread/read", {
      thread: thread("child", { forkedFromId: "source", turns: [turn("inherited")] }),
    });
    await opening;
    expect(h.state.folders?.[0]?.threads).toEqual([{ ...listed, forkedFromId: "source" }]);
    // A later list response has no lineage; it must not clear the recovered origin or overwrite newer UI state.
    h.state.folders = mergeWorkspaceFolders(h.state.folders ?? [], [{ cwd: "/w", threads: [{ ...listed, title: "Stale title", failed: false }] }]);
    expect(h.state.folders?.[0]?.threads).toEqual([{ ...listed, forkedFromId: "source" }]);
    expect(listed).not.toHaveProperty("forkedFromId");
    expect(h.sent.some((request) => request.method === "thread/fork" || request.method?.startsWith("turn/"))).toBe(false);
    h.session.stop();
  });

  it.each([
    ["resume", "thread/archived"],
    ["resume", "thread/deleted"],
    ["writer-elsewhere", "thread/archived"],
    ["writer-elsewhere", "thread/deleted"],
    ["read-only", "thread/archived"],
    ["read-only", "thread/deleted"],
  ])("keeps a fork removed when opening through %s receives %s before its response", async (mode, method) => {
    const h = harness(mode === "read-only");
    const listed = { id: "child", title: "Child", updatedAt: 2, branch: null, failed: false };
    const other = { ...listed, id: "other", title: "Other" };
    h.state.folders = [{ cwd: "/w", threads: [listed, other] }];
    h.emitState("connected");
    const opening = h.session.openThread("child");
    await flush();
    if (mode === "writer-elsewhere") {
      h.receive({ jsonrpc: "2.0", id: lastId(h.sent, "thread/resume"), error: { code: -32603, message: "thread child already has an active writer" } });
      await flush();
    }
    h.receive({ jsonrpc: "2.0", method, params: { threadId: "child" } });
    expect(h.state.folders?.[0]?.threads).toEqual([other]);
    // Removing the sidebar entry does not navigate away or invalidate the pending open.
    expect(h.state.openThreadId).toBe("child");
    h.replyTo(mode === "resume" ? "thread/resume" : "thread/read", {
      thread: thread("child", { forkedFromId: "source", turns: [turn("inherited")] }),
    });
    await opening;
    expect(h.state.folders?.[0]?.threads).toEqual([other]);
    expect(h.sent.some((request) => request.method === "thread/fork" || request.method?.startsWith("turn/"))).toBe(false);
    h.session.stop();
  });

  it("does not recover lineage from a thread-open response after navigating away", async () => {
    const h = harness();
    h.state.folders = [{ cwd: "/w", threads: [{ id: "child", title: "Child", updatedAt: 1, branch: null, failed: false }] }];
    h.emitState("connected");
    const stale = h.session.openThread("child");
    const staleRequest = lastId(h.sent, "thread/resume");
    const current = h.session.openThread("other");
    h.receive({ jsonrpc: "2.0", id: staleRequest, result: { thread: thread("child", { forkedFromId: "source", turns: [turn("old")] }) } });
    await stale;
    h.replyTo("thread/resume", { thread: thread("other", { turns: [turn("current")] }) });
    await current;
    expect(h.state.openThreadId).toBe("other");
    expect(h.state.folders?.[0]?.threads[0]).not.toHaveProperty("forkedFromId");
    h.session.stop();
  });

  it("forks a locked thread through its newest finished turn and opens the fork without touching the source", async () => {
    const h = await openLocked();
    const claim = vi.fn(() => true);
    const forking = h.session.forkThread("locked", claim);
    await answerBoundary(h, [turn("t3", "inProgress"), turn("t2")]);
    expect(h.sent.find((message) => message.method === "thread/turns/list")?.params).toMatchObject({ threadId: "locked", limit: 2, sortDirection: "desc" });
    // The other app's running turn t3 is excluded: the boundary is pinned to t2.
    expect(h.sent.at(-1)).toMatchObject({ method: "thread/fork", params: { threadId: "locked", lastTurnId: "t2", excludeTurns: true, ephemeral: false } });
    h.replyTo("thread/fork", { thread: thread("child", { forkedFromId: "locked" }) });
    await flush();
    h.replyTo("thread/turns/list", { data: [turn("t2"), turn("t1")], nextCursor: null, backwardsCursor: null });
    await expect(forking).resolves.toEqual({ kind: "opened", threadId: "child" });

    expect(claim).toHaveBeenCalledWith("child");
    expect(h.state.openThreadId).toBe("child");
    expect(h.state.writerElsewhere).toBe(false);
    expect(h.state.transcript?.turns.map((item) => item.id)).toEqual(["t1", "t2"]);
    expect(h.state.folders?.flatMap((folder) => folder.threads).find((item) => item.id === "child")?.forkedFromId).toBe("locked");
    // The source gets only reads; the fork is already subscribed, so it gets no resume.
    expect(sentFor(h.sent, "locked")).toEqual(["thread/read", "thread/turns/list", "thread/fork"]);
    expect(sentFor(h.sent, "child")).toEqual(["thread/turns/list", "thread/goal/get"]);

    // A duplicate thread/started notification does not add the fork twice.
    h.receive({ jsonrpc: "2.0", method: "thread/started", params: { thread: thread("child", { forkedFromId: "locked" }) } });
    expect(h.state.folders?.flatMap((folder) => folder.threads).filter((item) => item.id === "child")).toHaveLength(1);
    const sending = h.session.sendMessage("hello");
    await flush();
    expect(h.sent.at(-1)).toMatchObject({ method: "turn/start", params: { threadId: "child" } });
    h.replyTo("turn/start", {});
    await sending;
  });

  it.each([{ forkedFromId: "other" }, { forkedFromId: null }, { cwd: "/different" }])(
    "keeps uncertain outcomes when fork metadata disagrees with the confirmed source: %j",
    async (extra) => {
      const h = await openLocked();
      const claim = vi.fn(() => true);
      const forking = h.session.forkThread("locked", claim);
      await answerBoundary(h, [turn("t1")]);
      h.replyTo("thread/fork", { thread: thread("child", { forkedFromId: "locked", ...extra }) });
      await expect(forking).resolves.toMatchObject({ kind: "unknown" });
      expect(h.session.forkOutcomeUnknown("locked")).toBe(true);
      expect(claim).not.toHaveBeenCalled();
      expect(h.state.openThreadId).toBe("locked");
      expect(h.state.folders?.flatMap(folder => folder.threads).some(item => item.id === "child")).not.toBe(true);
      h.session.stop();
    },
  );

  it("does not send a preflight result across a connection change during admission", async () => {
    let release!: () => void;
    const gate = new Promise<void>(resolve => { release = resolve; });
    const journal = new ForkOutcomeJournal(undefined, async (_name, enter) => { await gate; return enter(); });
    const h = await openLocked(journal);
    const forking = h.session.forkThread("locked", () => false);
    await answerBoundary(h, [turn("t1")]);
    h.emitState("disconnected");
    h.emitState("connected");
    release();
    await expect(forking).resolves.toMatchObject({ kind: "refused" });
    expect(h.sent.some(message => message.method === "thread/fork")).toBe(false);
    expect(h.session.forkOutcomeUnknown("locked")).toBe(false);
    h.session.stop();
  });

  it("does not resurrect an archived fork when its creation response arrives late", async () => {
    const h = await openLocked();
    const claim = vi.fn(() => true);
    const forking = h.session.forkThread("locked", claim);
    await answerBoundary(h, [turn("t1")]);
    h.receive({ jsonrpc: "2.0", method: "thread/started", params: { thread: thread("child", { forkedFromId: "locked" }) } });
    h.receive({ jsonrpc: "2.0", method: "thread/archived", params: { threadId: "child" } });
    h.replyTo("thread/fork", { thread: thread("child", { forkedFromId: "locked" }) });
    await expect(forking).resolves.toEqual({ kind: "created", threadId: "child" });
    expect(claim).not.toHaveBeenCalled();
    expect(h.state.folders?.flatMap(folder => folder.threads).some(item => item.id === "child")).not.toBe(true);
    expect(h.session.forkOutcomeUnknown("locked")).toBe(false);
    h.session.stop();
  });

  it("sends one fork for repeated clicks on the same source", async () => {
    const h = await openLocked();
    const first = h.session.forkThread("locked", () => true);
    const second = h.session.forkThread("locked", () => true);
    expect(second).toBe(first);
    await answerBoundary(h, [turn("t1")]);
    h.replyTo("thread/fork", { thread: thread("child", { forkedFromId: "locked" }) });
    await flush();
    h.replyTo("thread/turns/list", { data: [], nextCursor: null, backwardsCursor: null });
    await first;
    expect(h.sent.filter((message) => message.method === "thread/fork")).toHaveLength(1);
    expect(h.sent.filter((message) => message.method === "thread/read")).toHaveLength(1);
  });

  it("forks at a chosen turn without reading the turns, and tells every caller of a joined fork which thread it made", async () => {
    const h = await openLocked();
    const order: string[] = [];
    const first = h.session.forkThread("locked", (id) => { order.push(`open ${id}`); return false; }, undefined, "t1");
    const second = h.session.forkThread("locked", () => true, undefined, "t1", (id) => order.push(`created ${id}`));
    const readsBefore = h.sent.filter((message) => message.method === "thread/turns/list").length;
    h.replyTo("thread/read", { thread: thread("locked") });
    await flush();
    expect(h.sent.filter((message) => message.method === "thread/turns/list")).toHaveLength(readsBefore);
    expect(h.sent.filter((message) => message.method === "thread/fork").map((message) => message.params)).toEqual([expect.objectContaining({ lastTurnId: "t1" })]);
    h.replyTo("thread/fork", { thread: thread("child", { forkedFromId: "locked" }) });
    await Promise.all([first, second]);
    expect(order).toEqual(["created child", "open child"]);
  });

  it("keeps the screen and only lists the fork when the user moved away, and ends the subscription the fork made", async () => {
    const h = await openLocked();
    const forking = h.session.forkThread("locked", () => false);
    await answerBoundary(h, [turn("t1")]);
    const transcriptBefore = h.state.transcript;
    h.replyTo("thread/fork", { thread: thread("child", { forkedFromId: "locked" }) });
    await expect(forking).resolves.toEqual({ kind: "created", threadId: "child" });
    expect(h.state.openThreadId).toBe("locked");
    expect(h.state.transcript).toBe(transcriptBefore);
    expect(h.state.writerElsewhere).toBe(true);
    expect(h.state.folders?.flatMap((folder) => folder.threads).map((item) => item.id)).toContain("child");
    expect(sentFor(h.sent, "child")).toEqual(["thread/unsubscribe"]);
    expect(sentFor(h.sent, "locked")).not.toContain("thread/unsubscribe");
  });

  it("keeps the fork's subscription when the user already opened the fork", async () => {
    const h = await openLocked();
    const claim = vi.fn(() => true);
    const forking = h.session.forkThread("locked", claim);
    await answerBoundary(h, [turn("t1")]);
    const forkRequest = lastId(h.sent, "thread/fork");
    void h.session.openThread("child");
    await flush();
    h.receive({ jsonrpc: "2.0", id: forkRequest, result: { thread: thread("child", { forkedFromId: "locked" }) } });
    await expect(forking).resolves.toEqual({ kind: "created", threadId: "child" });
    expect(claim).not.toHaveBeenCalled();
    expect(sentFor(h.sent, "child")).not.toContain("thread/unsubscribe");
  });

  it("reports an unknown result after a dropped connection and never retries by itself", async () => {
    const h = await openLocked();
    const forking = h.session.forkThread("locked", () => true);
    await answerBoundary(h, [turn("t1")]);
    h.emitState("disconnected");
    const outcome = await forking;
    expect(outcome.kind).toBe("unknown");
    expect(h.session.forkOutcomeUnknown("locked")).toBe(true);
    expect(h.sent.filter((message) => message.method === "thread/fork")).toHaveLength(1);
    expect(h.state.openThreadId).toBe("locked");
  });

  it("reports an unknown result when the fork response does not come in time, and only lists a late success", async () => {
    const h = await openLocked();
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      const settle = () => vi.advanceTimersByTimeAsync(0);
      const claim = vi.fn(() => true);
      const created = vi.fn();
      const forking = h.session.forkThread("locked", claim, undefined, undefined, created);
      await answerBoundary(h, [turn("t1")], settle);
      const lostRequest = lastId(h.sent, "thread/fork");
      const transcriptBefore = h.state.transcript;
      await vi.advanceTimersByTimeAsync(FORK_RESPONSE_TIMEOUT_MS);
      const outcome = await forking;
      expect(outcome).toMatchObject({ kind: "unknown" });
      expect(outcome.kind === "unknown" && outcome.reason).toContain("사이드바");
      // The screen asks before a second fork of this source.
      expect(h.session.forkOutcomeUnknown("locked")).toBe(true);
      expect(h.sent.filter((message) => message.method === "thread/fork")).toHaveLength(1);

      // A late success after the timeout only adds the fork to the sidebar and ends its subscription.
      h.receive({ jsonrpc: "2.0", id: lostRequest, result: { thread: thread("child", { forkedFromId: "locked" }) } });
      await settle();
      expect(created.mock.calls).toEqual([["child"]]);
      expect(claim).not.toHaveBeenCalled();
      expect(h.state.openThreadId).toBe("locked");
      expect(h.state.transcript).toBe(transcriptBefore);
      expect(h.state.writerElsewhere).toBe(true);
      expect(h.state.folders?.flatMap((folder) => folder.threads).map((item) => item.id)).toContain("child");
      expect(sentFor(h.sent, "child")).toEqual(["thread/unsubscribe"]);
      expect(h.sent.filter((message) => message.method === "thread/fork")).toHaveLength(1);

      // The late definitive success resolves only that attempt.
      expect(h.session.forkOutcomeUnknown("locked")).toBe(false);
      const retry = h.session.forkThread("locked", () => false);
      expect(retry).not.toBe(forking);
      await answerBoundary(h, [turn("t1")], settle);
      expect(h.sent.filter((message) => message.method === "thread/fork")).toHaveLength(2);
      expect(h.session.forkOutcomeUnknown("locked")).toBe(true);
      h.replyTo("thread/fork", { thread: thread("child-2", { forkedFromId: "locked" }) });
      await expect(retry).resolves.toEqual({ kind: "created", threadId: "child-2" });
      expect(h.session.forkOutcomeUnknown("locked")).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps the original uncertain fork after a separately refused retry and renderer restart", async () => {
    const data = new Map<string, string>();
    const storage = {
      get length() { return data.size; },
      key: (index: number) => [...data.keys()][index] ?? null,
      getItem: (key: string) => data.get(key) ?? null,
      setItem: (key: string, value: string) => { data.set(key, value); },
      removeItem: (key: string) => { data.delete(key); },
    };
    const h = await openLocked(new ForkOutcomeJournal(() => storage));
    const first = h.session.forkThread("locked", () => false);
    await answerBoundary(h, [turn("t1")]);
    h.receive({ jsonrpc: "2.0", id: lastId(h.sent, "thread/fork"), error: { code: -32603, message: "internal error" } });
    await expect(first).resolves.toMatchObject({ kind: "unknown" });
    const approved = h.session.forkOutcomeSnapshot("locked")!;
    expect(approved).not.toBe("[]");
    const retry = h.session.forkThread("locked", () => false, approved);
    await answerBoundary(h, [turn("t1")]);
    h.receive({ jsonrpc: "2.0", id: lastId(h.sent, "thread/fork"), error: { code: -32600, message: "pre-execution refusal" } });
    await expect(retry).resolves.toMatchObject({ kind: "refused" });
    const restarted = await openLocked(new ForkOutcomeJournal(() => storage));
    expect(restarted.session.forkOutcomeSnapshot("locked")).toBe(approved);
    expect(restarted.session.forkOutcomeUnknown("locked")).toBe(true);
  });

  it("does not send when a different window adds an attempt during boundary reads", async () => {
    const journal = new ForkOutcomeJournal();
    const h = await openLocked(journal);
    const approved = h.session.forkOutcomeSnapshot("locked")!;
    const forking = h.session.forkThread("locked", () => false, approved);
    await flush();
    expect(h.sent.at(-1)?.method).toBe("thread/read");
    expect(await journal.begin("locked", approved)).not.toBeNull();
    await answerBoundary(h, [turn("t1")]);
    await expect(forking).resolves.toMatchObject({ kind: "refused" });
    expect(h.sent.some((message) => message.method === "thread/fork")).toBe(false);
    expect(h.session.forkOutcomeUnknown("locked")).toBe(true);
  });

  it("refuses without creating anything when the server rejects the fork or no turn has finished", async () => {
    const h = await openLocked();
    const rejected = h.session.forkThread("locked", () => true);
    await answerBoundary(h, [turn("t1")]);
    h.receive({ jsonrpc: "2.0", id: lastId(h.sent, "thread/fork"), error: { code: -32600, message: "turn t1 is in progress" } });
    expect(await rejected).toMatchObject({ kind: "refused" });
    expect(h.session.forkOutcomeUnknown("locked")).toBe(false);
    expect(h.state.openThreadId).toBe("locked");

    h.sent.length = 0;
    const empty = h.session.forkThread("locked", () => true);
    await answerBoundary(h, [turn("t9", "inProgress")]);
    expect(await empty).toEqual({ kind: "refused", reason: "끝난 턴이 없는 대화는 분기할 수 없습니다." });
    expect(h.sent.some((message) => message.method === "thread/fork")).toBe(false);
  });

  it("does not fork remote, temporary, sub-agent, dot, or browser conversations", async () => {
    const remote = harness(true);
    remote.emitState("connected");
    expect(await remote.session.forkThread("t1", () => true)).toMatchObject({ kind: "refused" });
    expect(remote.sent.some((message) => message.method === "thread/fork")).toBe(false);

    const blocked = { id: "t1", ephemeral: false, parentThreadId: null, threadSource: null };
    expect(forkBlockReason(blocked, null)).toBeNull();
    expect(forkBlockReason({ ...blocked, ephemeral: true }, null)).not.toBeNull();
    expect(forkBlockReason({ ...blocked, parentThreadId: "parent" }, null)).not.toBeNull();
    expect(forkBlockReason({ ...blocked, threadSource: "aeon_child" as never }, null)).not.toBeNull();
    const browserTurn = { ...transcript("completed"), turns: [{ ...transcript("completed").turns[0]!, items: [{ type: "mcpToolCall", id: "i", server: "akra_browser" } as never] }] };
    expect(forkBlockReason(blocked, browserTurn)).toContain("브라우저");
    const bundleTurn = (tool: string) => ({ ...browserTurn, turns: [{ ...browserTurn.turns[0]!, items: [{ type: "mcpToolCall", id: "i", server: "akra_desktop", tool } as never] }] });
    expect(forkBlockReason(blocked, bundleTurn("browser_snapshot"))).toContain("브라우저");
    expect(forkBlockReason(blocked, bundleTurn("ui_snapshot"))).toBeNull();
  });
});

describe("manual compaction and session input exclusion", () => {
  const compactItem = { type: "contextCompaction", id: "recovered-item" };
  const compactTurn = { id: "compact-turn", status: "completed", items: [compactItem], error: null };
  const resumed = (id = "t1", turns: object[] = [compactTurn]) => ({ thread: {
    id, name: "recovered", preview: "", cwd: "/work/example-app", status: { type: "idle" }, turns,
  } });
  it("blocks start, steer and queued dispatch until the matching compact turn succeeds", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
    h.session.compaction.start("t1");
    h.replyTo("thread/compact/start", {});
    await expect(h.session.sendMessage("blocked start")).rejects.toThrow("문맥 압축");
    expect(() => h.session.queueMessage("blocked reservation")).toThrow("문맥 압축");
    h.session.nextTurnQueue.enqueue("t1", "held reservation", null);
    expect(() => h.session.resumeQueuedMessages()).toThrow();
    const item = { type: "contextCompaction", id: "compact-item" };
    h.receive({ method: "turn/started", params: { threadId: "t1", turn: { id: "compact-turn", status: "inProgress", items: [], error: null } } });
    await expect(h.session.sendMessage("blocked steer")).rejects.toThrow("문맥 압축");
    expect(h.sent.some(message => message.method === "turn/start" || message.method === "turn/steer")).toBe(false);
    h.receive({ method: "item/completed", params: { threadId: "t1", turnId: "compact-turn", item } });
    h.receive({ method: "turn/completed", params: { threadId: "t1", turn: { id: "compact-turn", status: "completed", items: [item], error: null } } });
    expect(h.session.compaction.snapshot("t1").phase).toBe("completed");
    h.session.resumeQueuedMessages();
    expect(h.sent.filter(message => message.method === "turn/start")).toHaveLength(1);
    h.replyTo("turn/start", { turn: { id: "reserved-turn" } });
    await flush(); h.session.stop();
  });

  it("rejects compaction while a normal start response or its acknowledged turn is outstanding", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
    const sending = h.session.sendMessage("first");
    expect(() => h.session.compaction.start("t1")).toThrow("전송 중");
    h.replyTo("turn/start", { turn: { id: "new-turn" } }); await sending;
    // 아직 transcript 프레임에 시작 알림이 없더라도 A06의 waitingTurnId가 차단한다.
    expect(() => h.session.compaction.start("t1")).toThrow("전송 중");
    h.receive({ method: "turn/completed", params: { threadId: "t1", turn: { id: "new-turn", status: "completed", items: [], error: null } } });
    h.session.compaction.start("t1");
    expect(h.sent.filter(message => message.method === "thread/compact/start")).toHaveLength(1);
    h.session.stop();
  });

  it("keeps an uncertain compaction blocking after transport loss without another model request", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
    h.session.compaction.start("t1"); h.emitState("disconnected");
    await flush();
    expect(h.session.compaction.snapshot("t1").phase).toBe("unknown");
    expect(h.session.compaction.isBlocking("t1")).toBe(true);
    expect(h.sent.filter(message => message.method === "thread/compact/start")).toHaveLength(1);
    h.session.stop();
  });

  it("does not treat a previous connection's paused waiting ID as a current pending turn", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
    const sending = h.session.sendMessage("old connection");
    h.replyTo("turn/start", { turn: { id: "unobserved-finish" } }); await sending;
    h.emitState("disconnected"); h.emitState("connected");
    const reopening = h.session.reopenThread();
    h.replyTo("thread/resume", resumed("t1", [{ id: "unobserved-finish", status: "completed", items: [], error: null }]));
    await reopening;
    expect(h.session.nextTurnQueue.snapshot("t1").waitingTurnId).toBe("unobserved-finish");
    h.session.compaction.start("t1");
    expect(h.sent.filter(message => message.method === "thread/compact/start")).toHaveLength(1);
    h.session.stop();
  });

  it("reloads the actual transcript before a recovered compaction permits a new start", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
    h.session.compaction.start("t1");
    h.receive({ method: "turn/started", params: { threadId: "t1", turn: { ...compactTurn, status: "inProgress", items: [] } } });
    h.emitState("disconnected"); h.emitState("connected");
    const checking = h.session.compaction.refresh("t1");
    h.replyTo("thread/turns/list", { data: [compactTurn], nextCursor: null, backwardsCursor: null });
    await flush();
    h.replyTo("thread/items/list", { data: compactTurn.items.map((item) => ({ turnId: compactTurn.id, item })), nextCursor: null, backwardsCursor: null });
    await flush();
    expect(h.session.compaction.isBlocking("t1")).toBe(true);
    h.replyTo("thread/resume", resumed()); await checking;
    expect(h.state.transcript?.turns.at(-1)?.status).toBe("completed");
    expect(h.session.compaction.isBlocking("t1")).toBe(false);
    const sending = h.session.sendMessage("fresh start");
    expect(h.sent.at(-1)?.method).toBe("turn/start");
    h.replyTo("turn/start", { turn: { id: "fresh-turn" } }); await sending;
    expect(h.sent.filter(message => message.method === "thread/compact/start")).toHaveLength(1);
    h.session.stop();
  });

  it("hears the end of a compaction whose conversation was left before its turn started", async () => {
    const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
    h.session.compaction.start("t1");
    const moved = h.session.openThread("other"); await flush();
    h.replyTo("thread/resume", resumed("other")); await moved;
    expect(h.sent.some((message) => message.method === "thread/unsubscribe")).toBe(false);
    h.replyTo("thread/compact/start", {}); await flush();
    h.receive({ method: "turn/started", params: { threadId: "t1", turn: { ...compactTurn, status: "inProgress", items: [] } } });
    h.receive({ method: "item/completed", params: { threadId: "t1", turnId: compactTurn.id, item: compactItem } });
    h.receive({ method: "turn/completed", params: { threadId: "t1", turn: compactTurn } });
    expect(h.session.compaction.snapshot("t1").phase).toBe("completed");
    h.session.stop();
  });

  it("keeps unknown if reopening swallowed an error or the user selected another conversation", async () => {
    for (const moveAway of [false, true]) {
      const h = harness(); h.emitState("connected"); h.openWith(transcript("completed"));
      h.session.compaction.start("t1");
      const checking = h.session.compaction.refresh("t1");
      h.replyTo("thread/turns/list", { data: [compactTurn, { id: "turn-1", status: "completed", items: [] }], nextCursor: null, backwardsCursor: null });
      await flush();
      h.replyTo("thread/items/list", { data: compactTurn.items.map((item) => ({ turnId: compactTurn.id, item })), nextCursor: null, backwardsCursor: null });
      await flush();
      const reloadId = [...h.sent].reverse().find(message => message.method === "thread/resume")?.id;
      if (moveAway) {
        const moved = h.session.openThread("other"); await flush();
        h.receive({ id: reloadId, result: resumed() });
        h.replyTo("thread/resume", resumed("other")); await moved;
      } else h.receive({ id: reloadId, error: { code: -32603, message: "synthetic reload failure" } });
      await checking;
      expect(h.session.compaction.snapshot("t1").phase).toBe("unknown");
      expect(h.session.compaction.isBlocking("t1")).toBe(true);
      if (moveAway) expect(h.state.openThreadId).toBe("other");
      else expect(h.state.transcript).toBeNull();
      h.session.stop();
    }
  });
});

describe("limited writes on a remote host (plan 37 A2)", () => {
  const remoteThread = { id: "poc-1", cwd: "/", name: null, preview: "", status: { type: "idle" }, turns: [], updatedAt: 1 };
  const approval = { jsonrpc: "2.0", id: 31, method: "item/commandExecution/requestApproval", params: { threadId: "t1", turnId: "turn-1", itemId: "i1", command: "rm -rf /", kind: "command" } };

  it("keeps a remote session without the permission read-only", async () => {
    const { session, sent, openWith } = harness(true);
    openWith(transcript("completed"));
    await expect(session.startThread(null)).rejects.toThrow("읽기 전용");
    await expect(session.sendMessage("hello")).rejects.toThrow("읽기 전용");
    expect(sent.some((message) => message.method === "thread/start" || message.method === "turn/start")).toBe(false);
    session.stop();
  });

  it("starts a thread without a local folder and sends turn/start", async () => {
    const h = harness(true);
    h.session.allowLimitedWrites();
    const starting = h.session.startThread(null);
    await flush();
    const start = h.sent.find((message) => message.method === "thread/start");
    expect(start?.params).toEqual({});
    h.replyTo("thread/start", { thread: remoteThread });
    expect(await starting).toBe("poc-1");
    const sending = h.session.sendMessage("hello");
    expect(h.sent.at(-1)).toMatchObject({ method: "turn/start", params: { threadId: "poc-1" } });
    h.replyTo("turn/start", { turn: { id: "turn-9" } });
    expect(await sending).toBe("turn-9");
    h.session.stop();
  });

  it("interrupts a turn but never steers, renames, archives, or compacts", async () => {
    const h = harness(true);
    h.session.allowLimitedWrites();
    h.openWith(transcript("inProgress"));
    await expect(h.session.sendMessage("more")).rejects.toThrow("turn/steer");
    await expect(h.session.renameThread("t1", "new name")).rejects.toThrow("thread/name/set");
    await expect(h.session.archiveThread("t1")).rejects.toThrow("thread/archive");
    expect(h.sent.some((message) => ["turn/steer", "thread/name/set", "thread/archive"].includes(message.method ?? ""))).toBe(false);
    const interrupting = h.session.interrupt();
    expect(h.sent.at(-1)).toMatchObject({ method: "turn/interrupt", params: { threadId: "t1", turnId: "turn-1" } });
    h.replyTo("turn/interrupt", {});
    await interrupting;
    h.session.stop();
  });

  it("revokes new writes without losing a previously accepted in-flight request", async () => {
    const h = harness(true);
    h.session.allowLimitedWrites();
    h.openWith(transcript("completed"));
    const sending = h.session.sendMessage("hello");
    expect(h.sent.at(-1)).toMatchObject({ method: "turn/start", params: { threadId: "t1" } });
    h.session.updateLimitedWrites(false);
    await expect(h.session.sendMessage("second")).rejects.toThrow("읽기 전용");
    h.replyTo("turn/start", { turn: { id: "turn-9" } });
    expect(await sending).toBe("turn-9");
    expect(h.sent.filter(message => message.method === "turn/start")).toHaveLength(1);
    h.session.stop();
  });

  it("rejects approval requests instead of showing them", async () => {
    const h = harness(true);
    h.session.allowLimitedWrites();
    h.receive(approval);
    await flush();
    expect(h.state.pendingApprovals).toHaveLength(0);
    expect(h.sent.at(-1)).toMatchObject({ id: 31, error: { code: -32601 } });
    h.session.stop();
  });

  it("does nothing on a local session", async () => {
    const h = harness();
    h.session.allowLimitedWrites();
    h.receive(approval);
    expect(h.state.pendingApprovals).toHaveLength(1);
    h.session.stop();
  });

  // ChatGPT 도구 승인 카드 (plan 37 C3): PoC host 의 capability 와 제한된 쓰기가 함께일 때만 답한다.
  const card = { jsonrpc: "2.0", id: "chatgpt-approval-1", method: "mcpServer/elicitation/request", params: {
    threadId: "t1", turnId: "turn-1", serverName: "Akra Tunnel", environmentId: null, mode: "form", _meta: null,
    message: "ChatGPT 가 Akra Tunnel 의 Run command 를 부르려 합니다.", requestedSchema: { type: "object", properties: {} } } };
  const accept = { action: "accept", content: {}, _meta: null };

  it("answers a ChatGPT tool approval card once with the approval capability", async () => {
    const h = harness(true);
    h.session.allowLimitedWrites();
    h.session.allowChatgptApprovals();
    h.receive(card);
    await flush();
    expect(h.state.pendingApprovals).toHaveLength(1);
    h.session.answerServerRequest("chatgpt-approval-1", accept);
    h.session.answerServerRequest("chatgpt-approval-1", accept);
    await flush();
    expect(h.sent.filter((message) => message.id === "chatgpt-approval-1")).toEqual([expect.objectContaining({ result: accept })]);
    // Codex 의 명령 승인은 이 host 에서도 거절한다.
    h.receive(approval);
    await flush();
    expect(h.sent.at(-1)).toMatchObject({ id: 31, error: { code: -32601 } });
    h.session.stop();
  });

  it("answers command and file approvals of the Claude host, and nothing else (plan 17 R7)", async () => {
    const h = harness(true);
    h.session.allowLimitedWrites();
    h.session.allowClaudeApprovals();
    h.receive(approval);
    h.receive({ ...approval, id: "file-1", method: "item/fileChange/requestApproval" });
    await flush();
    expect(h.state.pendingApprovals?.map((pending) => pending.kind)).toEqual(["command", "fileChange"]);
    h.session.answerApproval(31, "decline");
    await flush();
    expect(h.sent.at(-1)).toMatchObject({ id: 31, result: { decision: "decline" } });
    h.receive(card);
    await flush();
    expect(h.sent.at(-1)).toMatchObject({ id: "chatgpt-approval-1", error: { code: -32601 } });
    h.session.updateLimitedWrites(false);
    expect(h.state.pendingApprovals).toHaveLength(0);
    h.session.stop();
  });

  it("answers a request of Claude from the fleet until the person turns writing off", async () => {
    const h = harness(true);
    h.session.allowLimitedWrites();
    h.session.allowClaudeApprovals();
    h.emitState("connected");
    h.receive(approval);
    h.receive({ ...approval, id: "file-1", method: "item/fileChange/requestApproval" });
    const [command, file] = h.state.pendingApprovals!;
    expect(h.session.answerDashboardApproval(command!, "accept")).toBe(true);
    await flush();
    expect(h.sent.filter((message) => message.id === 31)).toEqual([expect.objectContaining({ result: { decision: "accept" } })]);
    h.session.updateLimitedWrites(false);
    expect(h.session.answerDashboardApproval(file!, "accept")).toBe(false);
    h.session.stop();
  });

  it("offers only the suggestion that the Claude host sends for the latest completed turn (#3392)", async () => {
    const h = harness(true);
    h.session.allowLimitedWrites();
    h.emitState("connected");
    h.replyTo("initialize", {});
    await flush();
    h.replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: null, startedAt: "", upstreamRestarts: 0,
      conversationAuxiliary: { title: true, nextPrompt: true } });
    await flush();
    h.replyTo("thread/list", { data: [], nextCursor: null, backwardsCursor: null });
    await flush();
    const starting = h.session.startThread(null);
    await flush();
    h.replyTo("thread/start", { thread: remoteThread });
    await starting;
    const unsubscribe = h.session.nextPrompt.subscribe(() => {});
    const sending = h.session.sendMessage("hello");
    h.replyTo("turn/start", { turn: { id: "turn-9", status: "inProgress", items: [] } });
    await sending;
    const suggest = (turnId: string) => h.receive({ jsonrpc: "2.0", method: "akra/claude/promptSuggestion",
      params: { threadId: "poc-1", turnId, suggestion: "run the tests" } });
    suggest("turn-9");
    expect(h.session.nextPrompt.snapshot()).toBeNull();
    h.receive({ jsonrpc: "2.0", method: "turn/completed", params: { threadId: "poc-1", turn: { id: "turn-9", status: "completed", error: null, items: [
      { type: "userMessage", id: "u", content: [{ type: "text", text: "hello", text_elements: [] }] },
      { type: "agentMessage", id: "a", text: "Hello" }] } } });
    expect(h.session.nextPrompt.snapshot()).toBeNull();
    suggest("turn-8");
    expect(h.session.nextPrompt.snapshot()).toBeNull();
    suggest("turn-9");
    const offered = h.session.nextPrompt.snapshot()!;
    h.session.nextPrompt.start(offered, () => h.session.canPredict("poc-1", "turn-9", offered.source));
    await flush();
    expect(h.session.nextPrompt.snapshot()).toMatchObject({ phase: "ready", candidate: "run the tests" });
    expect(h.sent.some((message) => message.method?.startsWith("akra/auxiliary/"))).toBe(false);
    h.session.updateLimitedWrites(false);
    expect(h.session.nextPrompt.validate()).toBe(false);
    suggest("turn-9");
    expect(h.session.nextPrompt.snapshot()).toBeNull();
    unsubscribe();
    h.session.stop();
  });

  it("refuses the card without the capability or without writes, and drops it when writes are revoked", async () => {
    for (const setup of [(session: DesktopSession) => session.allowLimitedWrites(), (session: DesktopSession) => session.allowChatgptApprovals()]) {
      const h = harness(true);
      setup(h.session);
      h.receive(card);
      await flush();
      expect(h.state.pendingApprovals).toHaveLength(0);
      expect(h.sent.at(-1)).toMatchObject({ id: "chatgpt-approval-1", error: { code: -32601 } });
      h.session.stop();
    }
    const h = harness(true);
    h.session.allowLimitedWrites();
    h.session.allowChatgptApprovals();
    h.receive(card);
    await flush();
    h.session.updateLimitedWrites(false);
    expect(h.state.pendingApprovals).toHaveLength(0);
    h.session.answerServerRequest("chatgpt-approval-1", accept);
    await flush();
    expect(h.sent.some((message) => message.id === "chatgpt-approval-1")).toBe(false);
    h.session.stop();
  });
});

describe("resumed UI registration (#3166)", () => {
  const thread = (id: string) => ({ id, cwd: "/work/example-app", name: id, preview: "", status: { type: "idle" },
    turns: [{ id: "turn-1", status: "completed", error: null, items: [] }], updatedAt: 1 });
  const claim = (id: string) => ({ claimId: id, registrationId: "registration-1", bundles: ["ui"] as const,
    sessionFile: "/private/browser.json", command: "/app/electron", args: ["/app/browser-mcp.js"] });

  it("passes the claimed registration to thread/resume, retains it after success and releases it on stop", async () => {
    const h = harness();
    h.session.agentUi = { enabled: () => true };
    h.emitState("connected");
    const next = h.nextRequest("thread/resume");
    const opening = h.session.openThread("old");
    const request = await next;
    expect(h.agent.claimUi).toHaveBeenCalledWith("old");
    expect(request.params).toEqual({ threadId: "old", excludeTurns: true, config: {
      "mcp_servers.akra_desktop.command": "/app/electron",
      "mcp_servers.akra_desktop.args": ["/app/browser-mcp.js"],
      "mcp_servers.akra_desktop.env.ELECTRON_RUN_AS_NODE": "1",
      "mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE": "/private/browser.json",
    } });
    h.receive({ jsonrpc: "2.0", id: request.id, result: { thread: thread("old") } });
    await opening;
    expect(h.agent.commitUiClaim).toHaveBeenCalledWith("ui-claim-1");
    expect(h.agent.releaseUiClaim).not.toHaveBeenCalled();
    expect(h.sent.some(request => request.method === "thread/start" || request.method?.startsWith("turn/"))).toBe(false);
    h.session.stop();
    expect(h.agent.releaseUiClaim).toHaveBeenCalledWith("ui-claim-1");
  });

  it.each(["off", "remote", "remote-writable"] as const)("does not register UI tools when %s", async mode => {
    const h = harness(mode !== "off");
    h.session.agentUi = { enabled: () => mode !== "off" };
    if (mode === "remote-writable") h.session.allowLimitedWrites();
    h.emitState("connected");
    const method = mode === "remote" ? "thread/read" : "thread/resume";
    const next = h.nextRequest(method);
    const opening = h.session.openThread("old");
    const request = await next;
    expect(request.params).not.toHaveProperty("config");
    h.receive({ jsonrpc: "2.0", id: request.id, result: { thread: thread("old") } });
    await opening;
    expect(h.agent.claimUi).not.toHaveBeenCalled();
    h.session.stop();
  });

  it("still opens the conversation when the bridge cannot provide UI tools", async () => {
    const h = harness();
    h.session.agentUi = { enabled: () => true };
    vi.mocked(h.agent.claimUi).mockRejectedValueOnce(new Error("broker stopped"));
    h.emitState("connected");
    const next = h.nextRequest("thread/resume");
    const opening = h.session.openThread("old");
    const request = await next;
    expect(request.params).not.toHaveProperty("config");
    h.receive({ jsonrpc: "2.0", id: request.id, result: { thread: thread("old") } });
    await opening;
    expect(h.state.transcript?.threadId).toBe("old");
    expect(h.agent.commitUiClaim).not.toHaveBeenCalled();
    h.session.stop();
  });

  it("releases the provisional claim when another writer owns the thread", async () => {
    const h = harness();
    h.session.agentUi = { enabled: () => true };
    h.emitState("connected");
    const resume = h.nextRequest("thread/resume");
    const opening = h.session.openThread("old");
    const request = await resume;
    const read = h.nextRequest("thread/read");
    h.receive({ jsonrpc: "2.0", id: request.id, error: { code: -32603, message: "thread already has an active writer" } });
    const fallback = await read;
    h.receive({ jsonrpc: "2.0", id: fallback.id, result: { thread: thread("old") } });
    await opening;
    expect(h.state.writerElsewhere).toBe(true);
    expect(h.agent.commitUiClaim).not.toHaveBeenCalled();
    expect(h.agent.releaseUiClaim).toHaveBeenCalledExactlyOnceWith("ui-claim-1");
    h.session.stop();
  });

  it.each(["resume", "history"] as const)("releases its claim after a %s RPC failure", async phase => {
    const h = harness();
    h.session.agentUi = { enabled: () => true };
    h.emitState("connected");
    const next = h.nextRequest("thread/resume");
    const opening = h.session.openThread("old");
    let request = await next;
    if (phase === "history") {
      const history = h.nextRequest("thread/turns/list");
      h.receive({ jsonrpc: "2.0", id: request.id, result: { thread: { ...thread("old"), turns: [] } } });
      request = await history;
    }
    h.receive({ jsonrpc: "2.0", id: request.id, error: { code: -32603, message: "load failed" } });
    await opening;
    expect(h.state.transcriptError).toContain("load failed");
    expect(h.agent.releaseUiClaim).toHaveBeenCalledExactlyOnceWith("ui-claim-1");
    expect(h.agent.commitUiClaim).not.toHaveBeenCalled();
    h.session.stop();
  });

  it("releases stale A/B claims without touching the current A claim", async () => {
    const h = harness();
    h.session.agentUi = { enabled: () => true };
    vi.mocked(h.agent.claimUi).mockResolvedValueOnce(claim("old-A")).mockResolvedValueOnce(claim("B")).mockResolvedValueOnce(claim("current-A"));
    h.emitState("connected");
    const open = async (id: string) => {
      const next = h.nextRequest("thread/resume");
      const pending = h.session.openThread(id);
      return { pending, request: await next };
    };
    const first = await open("A");
    const second = await open("B");
    const current = await open("A");
    h.receive({ jsonrpc: "2.0", id: current.request.id, result: { thread: thread("A") } });
    await current.pending;
    h.receive({ jsonrpc: "2.0", id: first.request.id, result: { thread: thread("A") } });
    h.receive({ jsonrpc: "2.0", id: second.request.id, result: { thread: thread("B") } });
    await Promise.all([first.pending, second.pending]);
    expect(h.agent.commitUiClaim).toHaveBeenCalledExactlyOnceWith("current-A");
    expect(h.agent.releaseUiClaim).toHaveBeenCalledWith("old-A");
    expect(h.agent.releaseUiClaim).toHaveBeenCalledWith("B");
    expect(h.agent.releaseUiClaim).not.toHaveBeenCalledWith("current-A");
    expect(h.state.transcript?.threadId).toBe("A");
    h.session.stop();
  });

  it("does not resume a stale thread when its claim arrives after navigation", async () => {
    const h = harness();
    h.session.agentUi = { enabled: () => true };
    let finish!: (value: ReturnType<typeof claim>) => void;
    vi.mocked(h.agent.claimUi).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; })).mockResolvedValueOnce(claim("B"));
    h.emitState("connected");
    const stale = h.session.openThread("A");
    const next = h.nextRequest("thread/resume");
    const current = h.session.openThread("B");
    const request = await next;
    h.receive({ jsonrpc: "2.0", id: request.id, result: { thread: thread("B") } });
    await current;
    finish(claim("A"));
    await stale;
    expect(h.sent.filter(request => request.method === "thread/resume").map(request => request.params?.threadId)).toEqual(["B"]);
    expect(h.agent.releaseUiClaim).toHaveBeenCalledWith("A");
    h.session.stop();
  });

  it.each(["setting-off", "main-invalidated"] as const)("does not retain the claim after %s during resume", async change => {
    const h = harness();
    let enabled = true;
    h.session.agentUi = { enabled: () => enabled };
    h.emitState("connected");
    const next = h.nextRequest("thread/resume");
    const opening = h.session.openThread("old");
    const request = await next;
    if (change === "setting-off") enabled = false;
    else vi.mocked(h.agent.commitUiClaim).mockResolvedValueOnce(false);
    h.receive({ jsonrpc: "2.0", id: request.id, result: { thread: thread("old") } });
    await opening;
    expect(h.agent.releaseUiClaim).toHaveBeenCalledExactlyOnceWith("ui-claim-1");
    expect(h.state.transcript?.threadId).toBe("old");
    h.session.stop();
  });

  it("keeps the loaded conversation when settings turn off while claim confirmation is pending", async () => {
    const h = harness();
    let enabled = true;
    let finish!: (accepted: boolean) => void;
    h.session.agentUi = { enabled: () => enabled };
    vi.mocked(h.agent.commitUiClaim).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    h.emitState("connected");
    const next = h.nextRequest("thread/resume");
    const opening = h.session.openThread("old");
    const request = await next;
    h.receive({ jsonrpc: "2.0", id: request.id, result: { thread: thread("old") } });
    await vi.waitFor(() => expect(h.agent.commitUiClaim).toHaveBeenCalledOnce());
    enabled = false;
    finish(true);
    await opening;
    expect(h.state.transcript?.threadId).toBe("old");
    expect(h.agent.releaseUiClaim).toHaveBeenCalledExactlyOnceWith("ui-claim-1");
    h.session.stop();
  });

  it("does not resume the old selection after waiting to release a disabled claim", async () => {
    const h = harness();
    let enabled = true;
    let finishRelease!: () => void;
    h.session.agentUi = { enabled: () => enabled };
    vi.mocked(h.agent.releaseUiClaim).mockImplementationOnce(() => new Promise<void>(resolve => { finishRelease = resolve; }));
    h.emitState("connected");
    const stale = h.session.openThread("A");
    enabled = false;
    await vi.waitFor(() => expect(h.agent.releaseUiClaim).toHaveBeenCalledOnce());
    const next = h.nextRequest("thread/resume");
    const current = h.session.openThread("B");
    const request = await next;
    h.receive({ jsonrpc: "2.0", id: request.id, result: { thread: thread("B") } });
    await current;
    finishRelease();
    await stale;
    expect(h.sent.filter(request => request.method === "thread/resume").map(request => request.params?.threadId)).toEqual(["B"]);
    expect(h.state.transcript?.threadId).toBe("B");
    h.session.stop();
  });

  it.each(["local-archive", "thread/archived", "thread/deleted"] as const)("releases only the removed thread claim on %s", async method => {
    const h = harness();
    h.session.agentUi = { enabled: () => true };
    vi.mocked(h.agent.claimUi).mockResolvedValueOnce(claim("removed-claim")).mockResolvedValueOnce(claim("other-claim"));
    h.emitState("connected");
    for (const id of ["removed", "other"]) {
      const next = h.nextRequest("thread/resume");
      const opening = h.session.openThread(id);
      const request = await next;
      h.receive({ jsonrpc: "2.0", id: request.id, result: { thread: thread(id) } });
      await opening;
    }
    if (method === "local-archive") {
      const next = h.nextRequest("thread/archive");
      const archiving = h.session.archiveThread("removed");
      const request = await next;
      h.receive({ jsonrpc: "2.0", id: request.id, result: {} });
      await archiving;
    } else {
      h.receive({ jsonrpc: "2.0", method, params: { threadId: "removed" } });
    }
    // Duplicate or echoed archive/delete notifications must not release twice.
    h.receive({ jsonrpc: "2.0", method: "thread/archived", params: { threadId: "removed" } });
    await flush();
    expect(h.agent.releaseUiClaim).toHaveBeenCalledExactlyOnceWith("removed-claim");
    h.session.stop();
    expect(h.agent.releaseUiClaim).toHaveBeenCalledTimes(2);
    expect(h.agent.releaseUiClaim).toHaveBeenLastCalledWith("other-claim");
  });

  it("releases a late committed claim when the thread is removed during confirmation", async () => {
    const h = harness();
    let finish!: (accepted: boolean) => void;
    h.session.agentUi = { enabled: () => true };
    vi.mocked(h.agent.commitUiClaim).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    h.emitState("connected");
    const next = h.nextRequest("thread/resume");
    const opening = h.session.openThread("old");
    const request = await next;
    h.receive({ jsonrpc: "2.0", id: request.id, result: { thread: thread("old") } });
    await vi.waitFor(() => expect(h.agent.commitUiClaim).toHaveBeenCalledOnce());
    h.receive({ jsonrpc: "2.0", method: "thread/deleted", params: { threadId: "old" } });
    finish(true);
    await opening;
    expect(h.agent.releaseUiClaim).toHaveBeenCalledExactlyOnceWith("ui-claim-1");
    h.session.stop();
    expect(h.agent.releaseUiClaim).toHaveBeenCalledTimes(1);
  });

  it("replaces only its previous successful claim when reopening the same conversation", async () => {
    const h = harness();
    h.session.agentUi = { enabled: () => true };
    vi.mocked(h.agent.claimUi).mockResolvedValueOnce(claim("first")).mockResolvedValueOnce(claim("second"));
    h.emitState("connected");
    for (let index = 0; index < 2; index += 1) {
      const next = h.nextRequest("thread/resume");
      const opening = h.session.openThread("old");
      const request = await next;
      h.receive({ jsonrpc: "2.0", id: request.id, result: { thread: thread("old") } });
      await opening;
    }
    expect(h.agent.releaseUiClaim).toHaveBeenCalledExactlyOnceWith("first");
    h.session.stop();
    expect(h.agent.releaseUiClaim).toHaveBeenLastCalledWith("second");
  });
});

describe("explicit AI title regeneration (#3391)", () => {
  async function setup(capabilities = { title: true, nextPrompt: false }) {
    const h = harness();
    h.emitState("connected");
    h.replyTo("initialize", {});
    await flush();
    h.replyTo("akra/gateway/info", { gatewayVersion: "1", codexVersion: null, startedAt: "", upstreamRestarts: 0,
      conversationAuxiliary: capabilities });
    await flush();
    h.replyTo("thread/list", { data: [], nextCursor: null, backwardsCursor: null });
    await flush();
    const creating = h.session.startThread("/work/example-app");
    h.replyTo("thread/start", { thread: { id: "title-thread", cwd: "/work/example-app", name: null, preview: "", status: { type: "idle" }, turns: [], updatedAt: 1 } });
    await creating;
    return h;
  }
  const text = "Kafka 중복 처리 고쳐 줘";
  const completed = (h: Awaited<ReturnType<typeof setup>>) => h.receive({ jsonrpc: "2.0", method: "turn/completed", params: { threadId: "title-thread", turn: {
    id: "live-turn", status: "completed", error: null, items: [
      { type: "userMessage", id: "user", clientId: null, content: [{ type: "text", text, text_elements: [] }] },
      { type: "agentMessage", id: "final", phase: "final_answer", text: "멱등 키로 고쳤습니다.", memoryCitation: null, delivery: null, questions: null }] } } });
  const regenerations = (h: Awaited<ReturnType<typeof setup>>) =>
    h.sent.filter(x => x.method === "akra/auxiliary/generate" && (x.params as { assistant?: unknown }).assistant);

  it("asks once per completed turn with the turn's final answer and does not rename", async () => {
    const h = await setup();
    expect(h.session.canSuggestTitle("title-thread")).toBe(false);
    const sending = h.session.sendMessage(text);
    h.replyTo("turn/start", { turn: { id: "live-turn", status: "inProgress", items: [] } });
    await sending;
    expect(h.session.canSuggestTitle("title-thread")).toBe(false);
    completed(h);
    expect(h.session.canSuggestTitle("title-thread")).toBe(true);
    const suggesting = h.session.suggestTitle("title-thread");
    expect(regenerations(h)).toEqual([expect.objectContaining({ params: {
      kind: "title", threadId: "title-thread", turnId: "live-turn", user: text, assistant: "멱등 키로 고쳤습니다." } })]);
    expect(h.session.canSuggestTitle("title-thread")).toBe(false);
    h.replyTo("akra/auxiliary/generate", { status: "completed", candidate: "Kafka 중복 처리 수정" });
    await expect(suggesting).resolves.toBe("Kafka 중복 처리 수정");
    await expect(h.session.suggestTitle("title-thread")).resolves.toBeNull();
    expect(regenerations(h)).toHaveLength(1);
    expect(h.sent.filter(x => x.method === "thread/name/set")).toHaveLength(0);
    h.session.stop();
  });

  it("forgets the source when the Gateway invalidates it or another turn starts (#3402 review)", async () => {
    for (const end of ["invalidated", "newer-turn"] as const) {
      const h = await setup();
      const sending = h.session.sendMessage(text);
      h.replyTo("turn/start", { turn: { id: "live-turn", status: "inProgress", items: [] } });
      await sending;
      completed(h);
      expect(h.session.canSuggestTitle("title-thread")).toBe(true);
      if (end === "invalidated") h.receive({ jsonrpc: "2.0", method: "akra/auxiliary/sourceInvalidated", params: { threadId: "title-thread" } });
      else h.receive({ jsonrpc: "2.0", method: "turn/started", params: { threadId: "title-thread", turn: { id: "other-turn", status: "inProgress", items: [] } } });
      expect(h.session.canSuggestTitle("title-thread")).toBe(false);
      h.session.stop();
    }
  });

  it("keeps the try on busy, rejects an unsafe candidate, and is off without the title capability", async () => {
    const h = await setup();
    const sending = h.session.sendMessage(text);
    h.replyTo("turn/start", { turn: { id: "live-turn", status: "inProgress", items: [] } });
    await sending;
    completed(h);
    const suggesting = h.session.suggestTitle("title-thread");
    h.replyTo("akra/auxiliary/generate", { status: "busy", candidate: null });
    await expect(suggesting).resolves.toBeNull();
    expect(h.session.canSuggestTitle("title-thread")).toBe(true);
    const unsafe = h.session.suggestTitle("title-thread");
    h.replyTo("akra/auxiliary/generate", { status: "completed", candidate: "first\nsecond" });
    await expect(unsafe).resolves.toBeNull();
    expect(h.session.canSuggestTitle("title-thread")).toBe(false);
    h.session.stop();
    const off = await setup({ title: false, nextPrompt: true });
    const offSending = off.session.sendMessage(text);
    off.replyTo("turn/start", { turn: { id: "live-turn", status: "inProgress", items: [] } });
    await offSending;
    completed(off);
    expect(off.session.canSuggestTitle("title-thread")).toBe(false);
    off.session.stop();
  });
});

describe("Plan 40 goal control", () => {
  it("requires both the PoC capability and the current write grant", async () => {
    for (const mode of ["read-only", "other-host", "revoked"]) {
      const h = harness(true);
      if (mode !== "read-only") h.session.allowLimitedWrites();
      if (mode !== "other-host") h.session.allowChatgptApprovals();
      if (mode === "revoked") h.session.updateLimitedWrites(false);
      await expect(h.session.goalControl({ action: "list" })).rejects.toThrow("ChatGPT PoC");
      await expect(h.session.publishGoal({ id: "1", revision: 2, repository: "test/repo", confirmed: true })).rejects.toThrow("ChatGPT PoC");
      expect(h.sent.some(item => item.method?.startsWith("goal/"))).toBe(false);
      h.session.stop();
    }
  });

  it("pins the active thread for plan and handoff and sends a versioned action once", async () => {
    const h = harness(true);
    h.session.allowLimitedWrites();
    h.session.allowChatgptApprovals();
    h.openWith(transcript("completed"));
    await expect(h.session.goalControl({ action: "plan", threadId: "old", requestId: "key", goal: "test" })).rejects.toThrow("대화");
    await expect(h.session.goalControl({ action: "handoff", id: "g", revision: 1, threadId: "old", confirmed: true })).rejects.toThrow("대화");
    const plan = { action: "plan", threadId: "t1", requestId: "key", goal: "test" } as const;
    const admission = h.session.goalControl(plan);
    expect(h.sent.filter(item => item.method === "goal/plan")).toEqual([expect.objectContaining({ params: plan })]);
    h.replyTo("goal/plan", { goals: [] });
    expect(await admission).toEqual([]);
    const action = { action: "approve", id: "g", revision: 3 } as const;
    const pending = h.session.goalControl(action);
    expect(h.sent.filter(item => item.method === "goal/control")).toEqual([expect.objectContaining({ params: action })]);
    h.replyTo("goal/control", { goals: [] });
    expect(await pending).toEqual([]);
    h.session.stop();
  });
});

it("keeps keyless goal commands, explicit host revisions, transport errors and late replies distinct", async () => {
  const h = harness(true);
  h.session.allowLimitedWrites();
  h.session.allowChatgptApprovals();
  try {
    const list = h.session.goalControl({ action: "list" });
    const staleId = h.sent.at(-1)?.id;
    h.receive({ jsonrpc: "2.0", id: staleId, error: { code: -32043, message: "확인 필요", data: { goalId: "g" } } });
    await expect(list).rejects.toMatchObject({ code: -32043, message: "확인 필요", data: { goalId: "g" } });
    const capacity = { action: "capacity", id: "g", revision: 3, confirmed: true, token: "synthetic", hostRevision: 0, operation: "stop" } as const;
    const pending = h.session.goalControl(capacity);
    expect(h.sent.at(-1)?.params).toStrictEqual(capacity);
    h.receive({ jsonrpc: "2.0", id: staleId, result: { goals: [null] } });
    h.reply({ goals: [], projects: [], replayed: false });
    await expect(pending).resolves.toEqual([]);
    const broken = h.session.goalControl({ action: "list" });
    h.reply({ goals: [{ phase: "done" }] });
    await expect(broken).rejects.toThrow("목표 상태를 읽을 수 없습니다.");
    const restored = h.session.goalControl({ action: "list" });
    h.reply({ goals: [] });
    await expect(restored).resolves.toEqual([]);
    expect(h.sent.filter(item => item.method === "goal/control")).toHaveLength(4);
  } finally {
    h.session.stop();
  }
});
