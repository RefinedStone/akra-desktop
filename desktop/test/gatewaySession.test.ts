// main 의 GatewayConnection 과 renderer 세션을 가짜 Gateway 에 실제로 연결해서 시험한다. 턴은 쓰지 않는다.
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type Socket } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

import { DEFAULT_SETTINGS } from "../src/shared/settings";
import { afterEach, describe, expect, it } from "vitest";

import type { AkraBridge, ConnectionState } from "../src/shared/bridge";
import type { ConfirmIssueAutomationModeRequest } from "../src/shared/issueConfirmation";
import { GatewayConnection } from "../src/main/gatewayConnection";
import { answerKey, elicitationFields, elicitationResponse, keptAnswers, permissionsResponse, toPendingApproval, userInputResponse } from "../src/renderer/conversation/approvals";
import { EMPTY_KERNEL_VIEW } from "../src/renderer/kernel/kernelConnection";
import { DesktopSession, groupThreadsByCwd, isAgentThreadSource, type SessionBridge } from "../src/renderer/session/desktopSession";
import { type DesktopState, mergeWorkspaceFolders, remoteHostKey, moveWorkspaceThread, removeWorkspaceThread, renameWorkspaceThread, type SessionStore } from "../src/renderer/session/desktopStore";
import type { Thread } from "../src/shared/protocol/generated/v2/Thread";
import {
  APPROVAL_TURN_RECORDING,
  BASIC_RECORDING,
  type FakeGateway,
  startFakeGateway,
  uniqueTestEndpoint,
} from "./fake-gateway/fakeGateway";

const cleanups: Array<() => Promise<void> | void> = [];

afterEach(async () => {
  while (cleanups.length > 0) {
    await cleanups.pop()?.();
  }
});

async function waitFor(condition: () => boolean, timeoutMs = 5_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (!condition()) {
    if (Date.now() > deadline) {
      throw new Error("condition was not met in time");
    }
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
}

async function gateway(endpoint = uniqueTestEndpoint()): Promise<FakeGateway> {
  const fake = await startFakeGateway(endpoint, BASIC_RECORDING);
  cleanups.push(() => fake.close());
  return fake;
}

/** main 의 접속과 renderer 의 메시지 버스를 프로세스 안에서 잇는다 (preload 대신). */
function connectBridge(endpoint: string, startDaemon?: () => void, host?: string) {
  const messageListeners = new Set<(text: string) => void>();
  const stateListeners = new Set<(state: ConnectionState) => void>();
  const states: ConnectionState[] = [];
  const connection = new GatewayConnection({
    endpoint,
    onMessage: (text) => messageListeners.forEach((listener) => listener(text)),
    onState: (state) => {
      states.push(state);
      stateListeners.forEach((listener) => listener(state));
    },
    ...(startDaemon ? { startDaemon } : {}),
    ...(host ? { host } : {}),
    reconnectInitialMs: 50,
    reconnectMaxMs: 200,
  });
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
    send: (text) => void connection.send(text),
    onMessage: (listener) => {
      messageListeners.add(listener);
      return () => messageListeners.delete(listener);
    },
    onConnectionState: (listener) => {
      stateListeners.add(listener);
      return () => stateListeners.delete(listener);
    },
    ready: () => undefined,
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
        prepare: async () => { throw new Error("not used"); },
        bind: async () => undefined,
        claimUi: async () => null,
        commitUiClaim: async () => false,
        releaseUiClaim: async () => undefined,
        release: async () => undefined,
        setActiveThread: async () => undefined,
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
  cleanups.push(() => connection.close());
  return { connection, bridge, states };
}

/** 세션이 쓰는 저장소 인터페이스를 평범한 객체로 구현한다 (zustand 없이). */
function sessionStore() {
  const snapshot: Partial<DesktopState> = {
    activeThreadIds: [],
    openThreadId: null,
    transcript: null,
    pendingApprovals: [],
    folders: [],
  };
  const store: SessionStore & { snapshot: Partial<DesktopState> } = {
    snapshot,
    setConnection: (connection) => Object.assign(snapshot, { connection }),
    clearBlock: () => undefined,
    setSession: (session) => Object.assign(snapshot, session, { sessionError: null }),
    setSessionError: (sessionError) => Object.assign(snapshot, { sessionError }),
    setActiveThreads: (threadIds) => {
      snapshot.activeThreadIds = threadIds;
    },
    setThreadFailed: () => undefined,
    updateQuestions: () => undefined,
    syncUnread: () => undefined,
    shareUnread: () => undefined,
    setElsewhere: () => undefined,
    setThreadActive: (threadId, active) => {
      const others = (snapshot.activeThreadIds ?? []).filter((id) => id !== threadId);
      snapshot.activeThreadIds = active ? [...others, threadId] : others;
    },
    setOpenThread: (openThreadId) => Object.assign(snapshot, { openThreadId, transcript: null, transcriptError: null, writerElsewhere: false }),
    setWriterElsewhere: (writerElsewhere) => Object.assign(snapshot, { writerElsewhere }),
    setLockedElsewhere: (lockedElsewhere) => Object.assign(snapshot, { lockedElsewhere }),
    setLeftover: (leftover) => Object.assign(snapshot, { leftover }),
    setTranscript: (transcript, transcriptError = null) => Object.assign(snapshot, { transcript, transcriptError }),
    updateTranscript: (update) => {
      if (snapshot.transcript) {
        snapshot.transcript = update(snapshot.transcript);
      }
    },
    addApproval: (approval) => {
      snapshot.pendingApprovals = [...(snapshot.pendingApprovals ?? []), approval];
    },
    removeApproval: (requestId) => {
      snapshot.pendingApprovals = (snapshot.pendingApprovals ?? []).filter(
        (approval) => String(approval.requestId) !== String(requestId),
      );
    },
    addSteer: () => undefined,
    clearApprovals: () => {
      snapshot.pendingApprovals = [];
    },
    addThreadToFolder: (cwd, thread) => {
      snapshot.folders = [{ cwd, threads: [thread] }, ...(snapshot.folders ?? []).filter((folder) => folder.cwd !== cwd)];
    },
    mergeFolders: (folders) => {
      snapshot.folders = mergeWorkspaceFolders(snapshot.folders ?? [], folders);
    },
    moveThread: (threadId, section) => {
      snapshot.folders = moveWorkspaceThread(snapshot.folders ?? [], threadId, section);
    },
    renameThread: (threadId, title) => {
      snapshot.folders = renameWorkspaceThread(snapshot.folders ?? [], threadId, title);
    },
    removeThread: (threadId) => {
      snapshot.folders = removeWorkspaceThread(snapshot.folders ?? [], threadId);
    },
    getOpenThreadId: () => snapshot.openThreadId ?? null,
    getWorkspaceThread: (threadId) => (snapshot.folders ?? []).flatMap(folder => folder.threads).find(thread => thread.id === threadId),
    getActiveThreadIds: () => snapshot.activeThreadIds ?? [],
    getElsewhereThreadIds: () => [],
    getTranscript: () => snapshot.transcript ?? null,
    getLeftover: () => snapshot.leftover ?? null,
    setKernel: (kernel) => Object.assign(snapshot, { kernel }),
    setDots: (dots) => Object.assign(snapshot, { dots }),
    setChats: (chats, chatsProblem) => Object.assign(snapshot, { chats, chatsProblem }),
    setChatConversation: (chatConversation) => Object.assign(snapshot, { chatConversation }),
    applyDotLive: (live) => Object.assign(snapshot, { lastDotLive: live }),
    getKernel: () => snapshot.kernel ?? EMPTY_KERNEL_VIEW,
  };
  return store;
}

describe("desktop session over the fake gateway", () => {
  it("initializes and shows gateway info and workspace folders", async () => {
    const fake = await gateway();
    const { connection, bridge } = connectBridge(fake.endpoint);
    const store = sessionStore();
    const session = new DesktopSession(bridge, store, "test");
    session.start();
    cleanups.push(() => session.stop());
    connection.start();

    await waitFor(() => (store.snapshot.folders?.length ?? 0) > 0);
    expect(store.snapshot.gateway?.codexVersion).toBe("codex-cli 0.171.0");
    expect(store.snapshot.versionCheck?.matches).toBe(true);
    expect(store.snapshot.folders?.map((folder) => folder.cwd)).toEqual(["/work/example-app", "/work/other-lib"]);
    expect(fake.receivedMethods.slice(0, 2)).toEqual(["initialize", "initialized"]);
  });

  it("reconnects and initializes again after the gateway restarts", async () => {
    const endpoint = uniqueTestEndpoint();
    const first = await startFakeGateway(endpoint, BASIC_RECORDING);
    const { connection, bridge, states } = connectBridge(endpoint);
    const store = sessionStore();
    const session = new DesktopSession(bridge, store, "test");
    session.start();
    cleanups.push(() => session.stop());
    connection.start();
    await waitFor(() => first.receivedMethods.includes("thread/list"));

    await first.close();
    await waitFor(() => states.at(-1)?.phase === "disconnected");
    const second = await gateway(endpoint);
    await waitFor(() => second.receivedMethods.includes("thread/list"));
    expect(second.receivedMethods[0]).toBe("initialize");
  });

  it("never starts a local daemon for a missing named host, even with a launcher", async () => {
    let daemonStarts = 0;
    const { connection, states } = connectBridge(uniqueTestEndpoint(), () => { daemonStarts += 1; }, "cloud");
    connection.start();
    await waitFor(() => states.some(state => state.phase === "disconnected"));
    expect(daemonStarts).toBe(0);
  });

  it("does not infer local Web Host ownership from the control route name", async () => {
    let daemonStarts = 0;
    const startDaemon = () => { daemonStarts += 1; };
    const { connection, states } = connectBridge(uniqueTestEndpoint(), startDaemon, "akra-control");
    connection.start();
    await waitFor(() => states.some(state => state.phase === "disconnected"));
    expect(daemonStarts).toBe(0);
    connection.close();
  });

  it("starts the daemon when nothing is listening and then connects", async () => {
    const endpoint = uniqueTestEndpoint();
    let daemonStarts = 0;
    const { connection, states } = connectBridge(endpoint, () => {
      daemonStarts += 1;
      void gateway(endpoint);
    });
    connection.start();
    await waitFor(() => states.at(-1)?.phase === "connected");
    expect(daemonStarts).toBe(1);
  });
});

describe("Gateway handshake cancellation", () => {
  it("never starts a daemon when closed before the WebSocket handshake completes", async () => {
    const endpoint = uniqueTestEndpoint();
    const server = createServer(); // Accept transport but never answer the WebSocket upgrade.
    await new Promise<void>((resolve, reject) => {
      server.once("error", reject);
      server.listen(endpoint, resolve);
    });
    cleanups.push(() => new Promise<void>((resolve) => server.close(() => resolve())));

    let daemonStarts = 0;
    const connection = new GatewayConnection({
      endpoint,
      onMessage: () => undefined,
      onState: () => undefined,
      startDaemon: () => { daemonStarts += 1; },
      reconnectInitialMs: 20,
    });
    cleanups.push(() => connection.close());

    const accepted = new Promise<Socket>((resolve) => server.once("connection", resolve));
    connection.start();
    const socket = await accepted;
    const disconnected = new Promise<void>((resolve) => socket.once("close", resolve));
    connection.close();
    // Make the peer release its unfinished handshake so both close handlers run.
    socket.destroy();
    await disconnected;
    await new Promise<void>((resolve) => setImmediate(resolve));
    expect(daemonStarts).toBe(0);
  });
});

describe("agent threads and cloud threads (D-19)", () => {
  it("marks only the threads that a cloud agent made", () => {
    expect(isAgentThreadSource("aeon_child")).toBe(true);
    expect(isAgentThreadSource("aeon")).toBe(true);
    expect(isAgentThreadSource("user")).toBe(false);
    expect(isAgentThreadSource(null)).toBe(false);

    const thread = (id: string, threadSource: string | null) => ({ id, cwd: "/work", name: id, preview: "", updatedAt: 1, status: { type: "idle" }, gitInfo: null, threadSource });
    const folders = groupThreadsByCwd([thread("agent", "aeon_child"), thread("mine", "user"), thread("old", null)] as never);
    const byId = Object.fromEntries(folders.flatMap((folder) => folder.threads).map((item) => [item.id, item.agentThread === true]));
    expect(byId).toEqual({ agent: true, mine: false, old: false });
  });
});

describe("a remote host over the fake gateway (plan 25)", () => {
  it("selects the host with the request path and reads its threads without writing", async () => {
    const fake = await startFakeGateway(uniqueTestEndpoint(), BASIC_RECORDING, { hosts: ["cloud"] });
    cleanups.push(() => fake.close());
    const { connection, bridge } = connectBridge(fake.endpoint, undefined, "cloud");
    const store = sessionStore();
    const session = new DesktopSession(bridge, store, "test", undefined, true);
    session.start();
    cleanups.push(() => session.stop());
    connection.start();

    await waitFor(() => (store.snapshot.folders?.length ?? 0) > 0);
    expect(fake.receivedMethods).toEqual([]);
    expect(remoteHostKey({ gateway: store.snapshot.gateway ?? null })).toBe("cloud");
    // 전체 검사로 목록을 한 번 더 읽지 않는다.
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(fake.remoteReceivedMethods.filter((method) => method === "thread/list")).toHaveLength(1);

    await expect(session.sendMessage("hello")).rejects.toThrow("읽기 전용");
    await expect(session.startThread("/work/example-app")).rejects.toThrow("읽기 전용");
    await expect(session.interrupt()).rejects.toThrow("읽기 전용");
    expect(fake.remoteReceivedMethods.some((method) => method.startsWith("turn/") || method === "thread/start")).toBe(false);
  });

  it("reads the dot list of a remote host once and keeps it empty when the gateway has none", async () => {
    const dot = { id: "dot-1", displayName: "Mika", status: "active", kind: "orbit", paused: false, rootThreadId: "thread-1", messagingRoomId: "room-1" };
    const withDots = await startFakeGateway(uniqueTestEndpoint(), BASIC_RECORDING, { hosts: ["cloud"], dots: [dot], dotMessages: [] });
    cleanups.push(() => withDots.close());
    const first = connectBridge(withDots.endpoint, undefined, "cloud");
    const store = sessionStore();
    const session = new DesktopSession({ ...first.bridge, dotCatalog: true }, store, "test", undefined, true);
    session.start();
    cleanups.push(() => session.stop());
    first.connection.start();
    await waitFor(() => (store.snapshot.dots?.length ?? 0) === 1);
    expect(store.snapshot.dots).toEqual([dot]);
    // dot 의 방을 보기 시작하고, Gateway 가 미는 실시간 상태를 저장소에 넣는다.
    await waitFor(() => (store.snapshot as { lastDotLive?: unknown }).lastDotLive !== undefined);
    expect(withDots.remoteReceivedMethods.filter((method) => method === "akra/dots/watch")).toHaveLength(1);
    expect((store.snapshot as { lastDotLive?: unknown }).lastDotLive).toEqual({ roomId: "room-1", connected: true, working: false, activityLabel: null, usingComputer: false });
    expect(withDots.remoteReceivedMethods.filter((method) => method === "akra/dots/list")).toHaveLength(1);
    // local 접속은 dot 목록을 묻지 않는다.
    expect(withDots.receivedMethods).not.toContain("akra/dots/list");

    const withoutDots = await startFakeGateway(uniqueTestEndpoint(), BASIC_RECORDING, { hosts: ["cloud"] });
    cleanups.push(() => withoutDots.close());
    const second = connectBridge(withoutDots.endpoint, undefined, "cloud");
    const emptyStore = sessionStore();
    const emptySession = new DesktopSession({ ...second.bridge, dotCatalog: true }, emptyStore, "test", undefined, true);
    emptySession.start();
    cleanups.push(() => emptySession.stop());
    second.connection.start();
    await waitFor(() => emptyStore.snapshot.dots !== undefined);
    expect(emptyStore.snapshot.dots).toEqual([]);
    expect(emptyStore.snapshot.sessionError ?? null).toBeNull();
  });

  it("watches the room of an opened dot beyond the Gateway limit by releasing one other room", async () => {
    const dots = Array.from({ length: 10 }, (_, index) => ({ id: `dot-${index + 1}`, displayName: `Dot ${index + 1}`, status: "active", kind: "orbit", paused: false, rootThreadId: `thread-${index + 1}`, messagingRoomId: `room-${index + 1}` }));
    const calls: string[] = [];
    const fake = await startFakeGateway(uniqueTestEndpoint(), BASIC_RECORDING, { hosts: ["cloud"], dots, dotMessages: [],
      onRequest: (method, params) => { if (/^akra\/dots\/(un)?watch$/.test(method)) calls.push(`${method.slice("akra/dots/".length)} ${String((params as { roomId?: unknown }).roomId)}`); } });
    cleanups.push(() => fake.close());
    const { connection, bridge } = connectBridge(fake.endpoint, undefined, "cloud");
    const lives: { roomId: string; connected: boolean }[] = [];
    const store = { ...sessionStore(), applyDotLive: (live: { roomId: string; connected: boolean }) => void lives.push(live) };
    const session = new DesktopSession({ ...bridge, dotCatalog: true }, store, "test", undefined, true);
    session.start();
    cleanups.push(() => session.stop());
    connection.start();
    await waitFor(() => calls.length === 10);
    calls.length = 0;

    // 이미 보는 방은 다시 청하지 않는다.
    await session.watchOpenedDotRoom("room-1");
    expect(calls).toEqual([]);
    await session.watchOpenedDotRoom("room-9");
    expect(calls).toEqual(["watch room-9", "unwatch room-8", "watch room-9"]);
    expect(lives).toContainEqual(expect.objectContaining({ roomId: "room-8", connected: false }));
    await waitFor(() => lives.some((live) => live.roomId === "room-9" && live.connected));
    // 다음에 연 dot 은 앞에 연 dot 의 자리를 쓴다. 처음의 방들은 그대로 본다.
    calls.length = 0;
    await session.watchOpenedDotRoom("room-10");
    expect(calls).toEqual(["watch room-10", "unwatch room-9", "watch room-10"]);
  });

  it("opens a remote thread with thread/read and never resumes it", async () => {
    const fake = await startFakeGateway(uniqueTestEndpoint(), APPROVAL_TURN_RECORDING, { hosts: ["cloud"] });
    cleanups.push(() => fake.close());
    const { connection, bridge } = connectBridge(fake.endpoint, undefined, "cloud");
    const store = sessionStore();
    const session = new DesktopSession(bridge, store, "test", undefined, true);
    session.start();
    cleanups.push(() => session.stop());
    connection.start();
    await waitFor(() => store.snapshot.gateway !== undefined || store.snapshot.sessionError !== undefined);

    await session.openThread("01a1abfb-8f0a-7581-a8e4-c2953347f470");
    expect(store.snapshot.transcript?.threadId).toBe("01a1abfb-8f0a-7581-a8e4-c2953347f470");
    await session.openThread("another-thread");
    expect(store.snapshot.transcriptError).toBeNull();
    expect(fake.remoteReceivedMethods).toContain("thread/read");
    expect(fake.remoteReceivedMethods.some((method) => method === "thread/resume" || method === "thread/unsubscribe")).toBe(false);
  });

  it("allows sending after the user permits it, resuming the thread and sending a turn", async () => {
    const fake = await startFakeGateway(uniqueTestEndpoint(), APPROVAL_TURN_RECORDING, { hosts: ["cloud"] });
    cleanups.push(() => fake.close());
    const { connection, bridge } = connectBridge(fake.endpoint, undefined, "cloud");
    const store = sessionStore();
    const session = new DesktopSession(bridge, store, "test", undefined, true);
    session.start();
    cleanups.push(() => session.stop());
    connection.start();
    await waitFor(() => store.snapshot.gateway !== undefined || store.snapshot.sessionError !== undefined);

    await session.openThread("01a1abfb-8f0a-7581-a8e4-c2953347f470");
    expect(fake.remoteReceivedMethods).toContain("thread/read");
    expect(session.canSend()).toBe(false);

    // 사용자가 허락하면 thread/resume 으로 다시 구독하고, 턴을 보낼 수 있다.
    await session.allowSending();
    expect(session.canSend()).toBe(true);
    expect(fake.remoteReceivedMethods).toContain("thread/resume");

    // 가짜 Gateway 는 turn 응답을 녹화하지 않아 거절할 수 있다. 쓰기 method 가 Gateway 로 갔는지만 본다.
    await session.sendMessage("hello").catch(() => undefined);
    expect(fake.remoteReceivedMethods.some((method) => method === "turn/start" || method === "turn/steer")).toBe(true);
    // 허락해도 새 스레드는 만들지 않는다 (plan 25 §2).
    expect(fake.remoteReceivedMethods).not.toContain("thread/start");
  });

  it("does not reconnect to a host that the gateway does not know", async () => {
    const fake = await gateway();
    const { connection, states } = connectBridge(fake.endpoint, undefined, "missing");
    connection.start();

    await waitFor(() => states.at(-1)?.phase === "disconnected");
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(states.filter((state) => state.phase === "connecting")).toHaveLength(1);
    expect(states.at(-1)?.retryInMs).toBeUndefined();
    expect(states.at(-1)?.detail).toContain("missing");
  });
});

describe("opening a thread over the fake gateway", () => {
  it("resumes the thread and streams the recorded turn into the transcript", async () => {
    const fake = await startFakeGateway(uniqueTestEndpoint(), APPROVAL_TURN_RECORDING);
    cleanups.push(() => fake.close());
    const { connection, bridge } = connectBridge(fake.endpoint);
    const store = sessionStore();
    const session = new DesktopSession(bridge, store, "test", (callback) => setTimeout(callback, 0));
    session.start();
    cleanups.push(() => session.stop());
    connection.start();
    await waitFor(() => store.snapshot.gateway !== undefined || store.snapshot.sessionError !== undefined);

    // The recording has no thread/list, so the folder list stays empty; open the recorded thread directly.
    await session.openThread("01a1abfb-8f0a-7581-a8e4-c2953347f470");
    expect(fake.receivedMethods).toContain("thread/resume");
    // The replayed approval request waits for the user; answering it lets the recording continue.
    await waitFor(() => (store.snapshot.pendingApprovals?.length ?? 0) === 1);
    const approval = store.snapshot.pendingApprovals![0]!;
    expect(approval).toMatchObject({ kind: "command", threadId: "01a1abfb-8f0a-7581-a8e4-c2953347f470" });
    session.answerApproval(approval.requestId, "accept");
    expect(store.snapshot.pendingApprovals).toHaveLength(0);
    await waitFor(() => store.snapshot.transcript?.turns.at(-1)?.status === "completed");
    const items = store.snapshot.transcript?.turns.at(-1)?.items ?? [];
    expect(items.some((item) => item.type === "commandExecution")).toBe(true);
    expect(items.some((item) => item.type === "agentMessage" && item.text.length > 0)).toBe(true);
  });
});

/** Controllable JSON-RPC transport for out-of-order resume responses (without model calls). */
function controlledResumeBridge() {
  type Request = { id: number; method: string; params?: { threadId?: string } };
  const requests: Request[] = [];
  const messageListeners = new Set<(text: string) => void>();
  const stateListeners = new Set<(state: ConnectionState) => void>();
  const emit = (message: object) => {
    for (const listener of messageListeners) listener(JSON.stringify({ jsonrpc: "2.0", ...message }));
  };
  const respond = (id: number, result: unknown) => emit({ id, result });
  const fail = (id: number, message: string) => emit({ id, error: { code: -32000, message } });
  const bridge: SessionBridge = {
    send: (text) => {
      const message = JSON.parse(text) as Partial<Request>;
      if (typeof message.id !== "number" || !message.method) return;
      const request = message as Request;
      requests.push(request);
      if (request.method === "thread/resume" || request.method === "thread/turns/list") return;
      const result = request.method === "thread/list" ? { data: [], nextCursor: null }
        : request.method === "akra/gateway/info"
          ? { gatewayVersion: "test", codexVersion: null, startedAt: "", upstreamRestarts: 0 }
          : {};
      queueMicrotask(() => respond(request.id, result));
    },
    onMessage: (listener) => {
      messageListeners.add(listener);
      return () => messageListeners.delete(listener);
    },
    onConnectionState: (listener) => {
      stateListeners.add(listener);
      return () => stateListeners.delete(listener);
    },
    ready: () => queueMicrotask(() => {
      for (const listener of stateListeners) listener({ phase: "connected", endpoint: "controlled" });
    }),
  };
  const pending = (method: string) => requests.filter((request) => request.method === method);
  return { bridge, pending, respond, fail, emit };
}

function controlledThread(id: string, title: string, turnId?: string): Thread {
  return {
    id, name: title, preview: "", cwd: "/work", status: { type: "idle" },
    turns: turnId ? [{ id: turnId, status: "completed", items: [] }] : [],
  } as unknown as Thread;
}

describe("out-of-order resume navigation", () => {
  async function setup() {
    const controlled = controlledResumeBridge();
    const store = sessionStore();
    const session = new DesktopSession(controlled.bridge, store, "test");
    session.start();
    cleanups.push(() => session.stop());
    await waitFor(() => store.snapshot.gateway !== undefined);
    return { ...controlled, store, session };
  }

  it("keeps the second A transcript when the first A response returns after A → B → A", async () => {
    const { session, store, pending, respond } = await setup();
    const firstA = session.openThread("A");
    await waitFor(() => pending("thread/resume").length === 1);
    const openB = session.openThread("B");
    await waitFor(() => pending("thread/resume").length === 2);
    const latestA = session.openThread("A");
    await waitFor(() => pending("thread/resume").length === 3);
    const [oldA, b, newA] = pending("thread/resume");
    respond(newA!.id, { thread: controlledThread("A", "latest", "latest-turn") });
    await latestA;
    expect(store.snapshot.transcript?.title).toBe("latest");
    respond(oldA!.id, { thread: controlledThread("A", "stale", "old-turn") });
    await firstA;
    respond(b!.id, { thread: controlledThread("B", "wrong", "b-turn") });
    await openB;
    expect(store.snapshot.transcript?.title).toBe("latest");
    expect(store.snapshot.transcript?.turns.map((turn) => turn.id)).toEqual(["latest-turn"]);
  });

  it("reconciles a missed name notification and protects a newer rename during resume", async () => {
    const { session, store, pending, respond, emit } = await setup();
    store.addThreadToFolder("/work", { id: "A", title: "임시 제목", updatedAt: 1, branch: null, failed: false });
    const titleInList = () => store.snapshot.folders?.flatMap(folder => folder.threads).find(thread => thread.id === "A")?.title;
    const first = session.openThread("A");
    await waitFor(() => pending("thread/resume").length === 1);
    respond(pending("thread/resume")[0]!.id, { thread: controlledThread("A", "외부 이름", "first-turn") });
    await first;
    expect(titleInList()).toBe("외부 이름");
    expect(store.snapshot.transcript?.title).toBe("외부 이름");

    const second = session.openThread("A");
    await waitFor(() => pending("thread/resume").length === 2);
    respond(pending("thread/resume")[1]!.id, { thread: controlledThread("A", "낡은 이름") });
    await waitFor(() => pending("thread/turns/list").length === 1);
    emit({ method: "thread/name/updated", params: { threadId: "A", threadName: "최신 이름" } });
    respond(pending("thread/turns/list")[0]!.id, { data: [], nextCursor: null });
    await second;
    expect(titleInList()).toBe("최신 이름");
    expect(store.snapshot.transcript?.title).toBe("최신 이름");
  });

  it("rejects an old A page and an old error after a new A resume", async () => {
    const { session, store, pending, respond, fail } = await setup();
    const firstA = session.openThread("A");
    await waitFor(() => pending("thread/resume").length === 1);
    respond(pending("thread/resume")[0]!.id, { thread: controlledThread("A", "old") });
    await waitFor(() => pending("thread/turns/list").length === 1);
    const openB = session.openThread("B");
    await waitFor(() => pending("thread/resume").length === 2);
    const latestA = session.openThread("A");
    await waitFor(() => pending("thread/resume").length === 3);
    respond(pending("thread/resume")[2]!.id, { thread: controlledThread("A", "latest", "latest-turn") });
    await latestA;
    respond(pending("thread/turns/list")[0]!.id, {
      data: [{ id: "stale-page", status: "completed", items: [] }], nextCursor: null,
    });
    await firstA;
    fail(pending("thread/resume")[1]!.id, "stale B failure");
    await openB;
    expect(store.snapshot.transcript?.title).toBe("latest");
    expect(store.snapshot.transcript?.turns.map((turn) => turn.id)).toEqual(["latest-turn"]);
    expect(store.snapshot.transcriptError).toBeNull();
  });
  async function openPaged(fixture: Awaited<ReturnType<typeof setup>>, id: string, title: string) {
    const { session, pending, respond } = fixture;
    const open = session.openThread(id);
    respond(pending("thread/resume").at(-1)!.id, { thread: controlledThread(id, title) });
    await waitFor(() => pending("thread/turns/list").at(-1)?.params?.threadId === id);
    respond(pending("thread/turns/list").at(-1)!.id, {
      data: [{ id: title + "-turn", status: "inProgress", items: [] }], nextCursor: "same-cursor",
    });
    await open;
  }

  it("merges older turns into the latest transcript while streaming changes it", async () => {
    const fixture = await setup();
    await openPaged(fixture, "A", "latest");
    const { session, store, pending, respond, emit } = fixture;
    const older = session.loadOlderTurns();
    const page = pending("thread/turns/list").at(-1)!;
    const plan = [{ step: "new streamed plan", status: "inProgress" }];
    emit({ method: "turn/plan/updated", params: { threadId: "A", turnId: "latest-turn", explanation: null, plan } });
    await waitFor(() => store.snapshot.transcript?.turns.at(-1)?.plan?.[0]?.step === "new streamed plan");
    respond(page.id, { data: [{ id: "older-turn", status: "completed", items: [] }], nextCursor: "next-cursor" });
    await older;
    expect(store.snapshot.transcript?.turns.map((turn) => turn.id)).toEqual(["older-turn", "latest-turn"]);
    expect(store.snapshot.transcript?.turns.at(-1)?.plan).toEqual(plan);
    expect(store.snapshot.transcript?.olderTurnsCursor).toBe("next-cursor");
  });

  it("rejects old A pagination after A → B → A even when the cursor repeats", async () => {
    const fixture = await setup();
    await openPaged(fixture, "A", "first");
    const older = fixture.session.loadOlderTurns();
    const oldPage = fixture.pending("thread/turns/list").at(-1)!;
    await openPaged(fixture, "B", "B");
    await openPaged(fixture, "A", "new-A");
    fixture.respond(oldPage.id, { data: [{ id: "stale-older", status: "completed", items: [] }], nextCursor: null });
    await older;
    expect(fixture.store.snapshot.transcript?.turns.map((turn) => turn.id)).toEqual(["new-A-turn"]);
    expect(fixture.store.snapshot.transcript?.olderTurnsCursor).toBe("same-cursor");
  });

  it("applies the first response only when two older-page requests use the same cursor", async () => {
    const fixture = await setup();
    await openPaged(fixture, "A", "A");
    const first = fixture.session.loadOlderTurns();
    const second = fixture.session.loadOlderTurns();
    const [firstPage, secondPage] = fixture.pending("thread/turns/list").slice(-2);
    fixture.respond(secondPage!.id, { data: [{ id: "first-result", status: "completed", items: [] }], nextCursor: "next" });
    await second;
    fixture.respond(firstPage!.id, { data: [{ id: "duplicate-result", status: "completed", items: [] }], nextCursor: null });
    await first;
    expect(fixture.store.snapshot.transcript?.turns.map((turn) => turn.id)).toEqual(["first-result", "A-turn"]);
    expect(fixture.store.snapshot.transcript?.olderTurnsCursor).toBe("next");
  });

});

describe("groupThreadsByCwd", () => {
  it("groups by cwd, newest first, with readable titles", () => {
    const thread = (id: string, cwd: string, updatedAt: number, name: string | null, preview: string) =>
      ({ id, cwd, updatedAt, name, preview }) as unknown as Thread;
    const folders = groupThreadsByCwd([
      thread("a", "/x", 1, null, ""),
      thread("b", "/y", 3, "Named", "ignored"),
      thread("c", "/x", 2, null, " preview "),
    ]);
    expect(folders.map((folder) => folder.cwd)).toEqual(["/y", "/x"]);
    expect(folders[1]?.threads.map((item) => item.title)).toEqual(["preview", "(제목 없음)"]);
  });
});

describe("issue interests over the shared Gateway session", () => {
  it("keeps one renderer attach across confirmed issue actions, events and reconnection", async () => {
    let mode: "off" | "observe" = "off";
    let revision = 3;
    const commands: Array<Record<string, unknown>> = [];
    const confirmations: ConfirmIssueAutomationModeRequest[] = [];
    const state = () => ({
      type: "issue_automation", status: "ready", mode, epoch: 1, revision,
      binding: null, binding_id: null, collecting: false, consecutive_failures: 0,
      last_attempt_at_ms: 100, last_success_at_ms: 90, last_failure: null, next_poll_after_ms: null,
    });
    const page = () => ({
      type: "issues", status: "ready", revision, items: [], next_after: null,
      groups: [{ id: "collection", label: "수집한 이슈", item_indices: [] }],
    });
    const fake = await startFakeGateway(uniqueTestEndpoint(), BASIC_RECORDING, {
      kernel: {
        kernel: "shared-repository",
        queries: {},
        onRequest(method, params) {
          const query = params.query as { type?: string } | undefined;
          if (method === "akra/kernel/query" && query?.type === "issue_automation") return { result: state() };
          if (method === "akra/kernel/query" && query?.type === "issues") return { result: page() };
          if (method === "akra/kernel/command") {
            commands.push(params);
            return { result: { processed: true } };
          }
          return undefined;
        },
      },
    });
    cleanups.push(() => fake.close());
    const { connection, bridge } = connectBridge(fake.endpoint);
    // native 확인과 main 전용 전송은 별도 회귀가 검사한다. 여기서는 승인 결과와 서버의 저장 상태를 잇는다.
    bridge.confirmIssueAutomationMode = async (request) => {
      confirmations.push(structuredClone(request));
      mode = request.mode;
      revision += 1;
      return { cancelled: false, response: { processed: true } };
    };
    const store = sessionStore();
    const session = new DesktopSession(bridge, store, "test");
    session.start();
    cleanups.push(() => session.stop());
    await session.showKernel("/work/example-app", ["issues"]);
    connection.start();
    await waitFor(() => store.getKernel().issues.page?.status === "ready");
    expect(fake.receivedMethods.filter((method) => method === "akra/kernel/attach")).toHaveLength(1);
    expect(commands).toHaveLength(0);
    expect(confirmations).toHaveLength(0);
    expect(store.getKernel().issues.automation).toMatchObject({ mode: "off", revision: 3 });

    await session.setIssueAutomationMode("observe");
    expect(confirmations).toEqual([{ workspace: "/work/example-app", mode: "observe", key: expect.stringMatching(/^[0-9a-f-]{36}$/) }]);
    expect(commands).toHaveLength(0);
    expect(store.getKernel().issues.automation).toMatchObject({ mode: "observe", revision: 4 });
    await session.syncIssues();
    expect(commands).toHaveLength(1);
    expect(commands[0]).toEqual({ command: { type: "sync_issues" } });

    revision = 5;
    fake.sendKernelEvent({ ...state(), type: "issues" });
    await waitFor(() => {
      const current = store.getKernel().issues.page;
      return current?.status === "ready" && current.revision === 5 && !store.getKernel().issues.loading;
    });
    fake.disconnectClients();
    await waitFor(() => fake.receivedMethods.filter((method) => method === "akra/kernel/attach").length === 2);
    await waitFor(() => store.getKernel().issues.page?.status === "ready");
    expect(store.getKernel().issues.pageNumber).toBe(1);
    expect(commands).toHaveLength(1);
    expect(confirmations).toHaveLength(1);
    expect(store.getKernel().issues.automation).toMatchObject({ mode: "observe", revision: 5 });
    expect(fake.receivedMethods).not.toContain("turn/start");
    expect(fake.receivedMethods).not.toContain("turn/steer");

    await session.showKernel(null);
    expect(fake.receivedMethods.filter((method) => method === "akra/kernel/detach")).toHaveLength(1);
    expect(store.getKernel()).toEqual(EMPTY_KERNEL_VIEW);
  });
});

/** 녹화의 명령 승인 요청(id 0)을 다른 서버 요청으로 바꾼 녹화이다. 내용은 합성 값이다. */
function recordingWithServerRequest(method: string, params: Record<string, unknown>): string {
  const lines = readFileSync(APPROVAL_TURN_RECORDING, "utf8").split(/\r?\n/).filter(Boolean).map((line) => {
    const entry = JSON.parse(line) as { direction: string; text: string };
    const message = JSON.parse(entry.text) as { method?: string; id?: unknown; params?: Record<string, unknown> };
    if (entry.direction === "gateway" && message.method === "item/commandExecution/requestApproval") {
      const original = message.params ?? {};
      entry.text = JSON.stringify({ method, id: message.id, params: { threadId: original.threadId, turnId: original.turnId, itemId: original.itemId, ...params } });
    }
    return JSON.stringify(entry);
  });
  const path = join(mkdtempSync(join(tmpdir(), "akra-server-request-")), "recording.jsonl");
  writeFileSync(path, lines.join("\n"));
  cleanups.push(() => rmSync(dirname(path), { recursive: true, force: true }));
  return path;
}

async function openRecordedThread(recording: string) {
  const fake = await startFakeGateway(uniqueTestEndpoint(), recording);
  cleanups.push(() => fake.close());
  const { connection, bridge } = connectBridge(fake.endpoint);
  const store = sessionStore();
  const session = new DesktopSession(bridge, store, "test", (callback) => setTimeout(callback, 0));
  session.start();
  cleanups.push(() => session.stop());
  connection.start();
  await waitFor(() => store.snapshot.gateway !== undefined || store.snapshot.sessionError !== undefined);
  await session.openThread("01a1abfb-8f0a-7581-a8e4-c2953347f470");
  await waitFor(() => (store.snapshot.pendingApprovals?.length ?? 0) === 1);
  return { fake, store, session, approval: store.snapshot.pendingApprovals![0]! };
}

describe("server requests other than command and file approvals (#2836)", () => {
  it("answers a permissions request with the requested profile for the session", async () => {
    const recording = recordingWithServerRequest("item/permissions/requestApproval", {
      environmentId: "local", startedAtMs: 0, cwd: "/work/example-app", reason: "needs network",
      permissions: { network: { enabled: true }, fileSystem: null },
    });
    const { fake, store, session, approval } = await openRecordedThread(recording);
    expect(approval).toMatchObject({ kind: "permissions", reason: "needs network", permissions: { network: { enabled: true } } });
    session.answerApproval(approval.requestId, "acceptForSession");
    expect(store.snapshot.pendingApprovals).toHaveLength(0);
    await waitFor(() => fake.answeredRequests.length === 1);
    expect(fake.answeredRequests[0]!.result).toEqual({ permissions: { network: { enabled: true } }, scope: "session" });
  });

  it("answers a tool question with the chosen option", async () => {
    const recording = recordingWithServerRequest("item/tool/requestUserInput", {
      isBlocking: true, autoResolutionMs: null,
      questions: [{ id: "q1", header: "Branch", question: "Which branch?", isOther: true, isSecret: false, options: [{ label: "main", description: "" }] }],
    });
    const { fake, session, approval } = await openRecordedThread(recording);
    expect(approval.kind).toBe("userInput");
    expect(approval.questions?.map((question) => question.id)).toEqual(["q1"]);
    session.answerServerRequest(approval.requestId, userInputResponse({ q1: "main" }));
    await waitFor(() => fake.answeredRequests.length === 1);
    expect(fake.answeredRequests[0]!.result).toEqual({ answers: { q1: { answers: ["main"] } } });
  });

  it("accepts an MCP form elicitation with typed content", async () => {
    const recording = recordingWithServerRequest("mcpServer/elicitation/request", {
      serverName: "notion", mode: "form", _meta: null, message: "Pick a page",
      requestedSchema: { type: "object", properties: { count: { type: "integer", title: "Count" }, page: { type: "string", enum: ["a", "b"] } }, required: ["page"] },
    });
    const { fake, session, approval } = await openRecordedThread(recording);
    expect(approval.elicitation?.fields?.map((field) => [field.name, field.input, field.required])).toEqual([
      ["count", "integer", false],
      ["page", "select", true],
    ]);
    session.answerServerRequest(approval.requestId, elicitationResponse("accept", { page: "a", count: 2 }));
    await waitFor(() => fake.answeredRequests.length === 1);
    expect(fake.answeredRequests[0]!.result).toEqual({ action: "accept", content: { page: "a", count: 2 }, _meta: null });
  });

  it("removes a card that another connection answered and tells the user about refused requests", async () => {
    const { bridge, emit } = controlledResumeBridge();
    const store = sessionStore();
    const notices: string[] = [];
    store.notice = (text) => notices.push(text);
    const session = new DesktopSession(bridge, store, "test", (callback) => setTimeout(callback, 0));
    session.start();
    cleanups.push(() => session.stop());
    bridge.ready();
    emit({ id: 7, method: "mcpServer/elicitation/request", params: { threadId: "t", turnId: null, serverName: "s", mode: "url", _meta: null, message: "Sign in", url: "https://example.invalid/sign-in", elicitationId: "e" } });
    await waitFor(() => (store.snapshot.pendingApprovals?.length ?? 0) === 1);
    expect(store.snapshot.pendingApprovals![0]!.elicitation).toMatchObject({ url: "https://example.invalid/sign-in", fields: null });
    // 턴이 없는 요청은 app-server 를 다시 켠 뒤의 다른 요청과 번호와 내용이 같을 수 있다. 쓰던 답을 남기지 않는다.
    const key = answerKey(store.snapshot.pendingApprovals![0]!);
    keptAnswers.set(key, { page: "a" }).set("another host", {});
    emit({ method: "serverRequest/resolved", params: { threadId: "t", requestId: 7 } });
    await waitFor(() => (store.snapshot.pendingApprovals?.length ?? 0) === 0);
    expect([...keptAnswers.keys()]).toEqual(["another host"]);
    emit({ id: 9, method: "mcpServer/elicitation/request", params: { threadId: "t", turnId: null, serverName: "s", mode: "url", _meta: null, message: "Sign in", url: "https://example.invalid/again", elicitationId: "f" } });
    await waitFor(() => (store.snapshot.pendingApprovals?.length ?? 0) === 1);
    keptAnswers.set(answerKey(store.snapshot.pendingApprovals![0]!), { page: "b" });
    session.stop();
    expect([...keptAnswers.keys()]).toEqual(["another host"]);
    keptAnswers.clear();
    session.start();
    bridge.ready();

    emit({ id: 8, method: "item/tool/call", params: { threadId: "t" } });
    await waitFor(() => notices.length === 1);
    expect(notices[0]).toContain("item/tool/call");
    expect(store.snapshot.pendingApprovals).toHaveLength(0);
  });
});

describe("server request parsing", () => {
  it("refuses a form that has a field it cannot draw", () => {
    expect(elicitationFields({ type: "object", properties: { nested: { type: "object" } } })).toBeNull();
    expect(elicitationFields({ type: "object", properties: { tags: { type: "array", items: { enum: ["x", "y"] } } } })).toEqual([
      expect.objectContaining({ name: "tags", input: "multiSelect", options: [{ value: "x", label: "x" }, { value: "y", label: "y" }] }),
    ]);
  });

  it("grants nothing when a permissions request is declined", () => {
    expect(permissionsResponse({ network: { enabled: true }, fileSystem: null }, "decline")).toEqual({ permissions: {}, scope: "turn" });
    expect(permissionsResponse({ network: null, fileSystem: { read: ["/a"], write: null } }, "accept")).toEqual({
      permissions: { fileSystem: { read: ["/a"], write: null } }, scope: "turn",
    });
  });

  it("does not show a request with malformed parameters", () => {
    expect(toPendingApproval("item/tool/requestUserInput", { threadId: "t", questions: [{ header: "no id" }] }, 1)).toBeNull();
    expect(toPendingApproval("mcpServer/elicitation/request", { threadId: "t", message: "m" }, 1)).toBeNull();
    expect(toPendingApproval("item/tool/call", { threadId: "t" }, 1)).toBeNull();
  });

  it("keeps the network host and the write root that the answer allows", () => {
    const base = { threadId: "t", turnId: "u", itemId: "i" };
    expect(toPendingApproval("item/commandExecution/requestApproval",
      { ...base, kind: "command", networkApprovalContext: { host: "example.com", protocol: "https" } }, 1))
      .toMatchObject({ network: { host: "example.com", protocol: "https" } });
    expect(toPendingApproval("item/fileChange/requestApproval", { ...base, grantRoot: "/repo/other" }, 2))
      .toMatchObject({ grantRoot: "/repo/other" });
    const plain = toPendingApproval("item/fileChange/requestApproval", { ...base, grantRoot: null, networkApprovalContext: null }, 3);
    expect(plain).not.toHaveProperty("grantRoot");
    expect(plain).not.toHaveProperty("network");
  });
});

describe("MCP hub write approvals (#2830)", () => {
  it("shows a Gateway write request, answers it once and drops it when another window answers", async () => {
    const { useMcpWriteApprovals } = await import("../src/renderer/session/mcpWriteApprovals");
    const { bridge, pending, emit } = controlledResumeBridge();
    const store = sessionStore();
    const session = new DesktopSession(bridge, store, "test", (callback) => setTimeout(callback, 0));
    session.start();
    cleanups.push(() => session.stop());
    bridge.ready();
    await waitFor(() => store.snapshot.connection?.phase === "connected");
    await new Promise((resolve) => setTimeout(resolve, 0));
    // Only a window that shows approval cards declares itself; the Gateway does not count the `akra mcp` caller.
    expect(pending("akra/mcp/writeApproval/subscribe")).toHaveLength(1);

    emit({ method: "akra/mcp/writeApproval/requested", params: { id: "w1", server: "notion", tool: "update", arguments: { page: "p1" } } });
    emit({ method: "akra/mcp/writeApproval/requested", params: { id: "w2", server: "notion", tool: "update", arguments: {} } });
    expect(useMcpWriteApprovals.getState().requests.map((request) => request.id)).toEqual(["w1", "w2"]);

    await session.answerMcpWrite("w1", true);
    expect(pending("akra/mcp/writeApproval/answer").map((request) => request.params)).toEqual([{ id: "w1", approve: true }]);
    expect(useMcpWriteApprovals.getState().requests.map((request) => request.id)).toEqual(["w2"]);

    emit({ method: "akra/mcp/writeApproval/resolved", params: { id: "w2" } });
    expect(useMcpWriteApprovals.getState().requests).toEqual([]);
  });
});

describe("account usage limits (#2821)", () => {
  const snapshot = {
    limitId: "codex", limitName: null, normalModelSlug: null, credits: null, individualLimit: null,
    spendControlReached: null, planType: null, rateLimitReachedType: null,
    primary: { usedPercent: 42.4, windowDurationMins: 300, resetsAt: 1_900_000_000 },
    secondary: null,
  };

  type LimitsReply = { result?: unknown; error?: { code: number; message: string } };
  async function connectWithLimits(reply: LimitsReply | (() => LimitsReply), consume?: (key: string) => LimitsReply) {
    const { useAccountLimits } = await import("../src/renderer/session/accountLimits");
    useAccountLimits.setState({ status: "unknown", snapshot: null, allowed: null, accountId: null, resets: 0 });
    const fake = await startFakeGateway(uniqueTestEndpoint(), BASIC_RECORDING, {
      appServer: (method, params) => (method === "account/rateLimits/read" ? (typeof reply === "function" ? reply() : reply)
        : method === "account/rateLimitResetCredit/consume" ? consume?.((params as { idempotencyKey: string }).idempotencyKey) : undefined),
    });
    cleanups.push(() => fake.close());
    const { connection, bridge } = connectBridge(fake.endpoint);
    const store = sessionStore();
    const session = new DesktopSession(bridge, store, "test", (callback) => setTimeout(callback, 0));
    session.start();
    cleanups.push(() => session.stop());
    connection.start();
    await waitFor(() => useAccountLimits.getState().status !== "unknown");
    return { fake, session, useAccountLimits };
  }

  it("shows the server's windows and follows updates", async () => {
    const { fake, useAccountLimits } = await connectWithLimits({ result: { rateLimits: snapshot } });
    expect(useAccountLimits.getState()).toMatchObject({ status: "ready", snapshot: { primary: { usedPercent: 42.4 }, secondary: null } });
    expect(fake.receivedMethods).toContain("account/rateLimits/read");
    const { applyAccountLimitsNotification } = await import("../src/renderer/session/accountLimits");
    applyAccountLimitsNotification("account/rateLimits/updated", { rateLimits: { ...snapshot, primary: { ...snapshot.primary, usedPercent: 91 } } });
    expect(useAccountLimits.getState().snapshot?.primary?.usedPercent).toBe(91);
  });

  /** 첫 읽기에만 1~2초 뒤에 다시 읽을 한도를 답한다. 연결이 느려도 되게 답할 때의 시각을 쓴다. 더 짧으면 첫 값을 보기 전에 다시 읽는다. */
  const fullOnce = (then: LimitsReply) => {
    let asked = false;
    return (): LimitsReply => {
      if (asked) return then;
      asked = true;
      return { result: { rateLimits: { ...snapshot, primary: { usedPercent: 100, windowDurationMins: 300, resetsAt: Math.ceil(Date.now() / 1_000) - 1 } } } };
    };
  };

  it("reads the limits again when a used-up window resets", async () => {
    const { fake, useAccountLimits } = await connectWithLimits(fullOnce({ result: { rateLimits: snapshot } }));
    expect(useAccountLimits.getState().snapshot?.primary?.usedPercent).toBe(100);
    await waitFor(() => useAccountLimits.getState().snapshot?.primary?.usedPercent === 42.4);
    expect(fake.receivedMethods.filter((method) => method === "account/rateLimits/read")).toHaveLength(2);
  });

  it("keeps the last limits when the read after a reset fails", async () => {
    const { fake, useAccountLimits } = await connectWithLimits(fullOnce({ error: { code: -32000, message: "temporary" } }));
    await waitFor(() => fake.receivedMethods.filter((method) => method === "account/rateLimits/read").length === 2);
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(useAccountLimits.getState()).toMatchObject({ status: "ready", snapshot: { primary: { usedPercent: 100 } } });
  });

  it("uses the same key until it knows how a reset ended", async () => {
    const limits = (usedPercent: number, ordinaryUsageAllowed: boolean | null): LimitsReply =>
      ({ result: { rateLimits: { ...snapshot, primary: { ...snapshot.primary, usedPercent } }, ordinaryUsageAllowed, accountId: "a", rateLimitResetCredits: { availableCount: 2 } } });
    const full = limits(100, false), lost: LimitsReply = { error: { code: -32603, message: "timed out" } };
    const keys: string[] = [];
    let now = full, after = full;
    const { session } = await connectWithLimits(() => now, (key) => { keys.push(key); now = after; return lost; });
    // 답을 잃었고 다시 읽은 한도도 그대로이거나, 사용률만 낮고 쓸 수 있다는 말이 없으면 모르는 것이다.
    await expect(session.resetLimit("a")).rejects.toThrow("timed out");
    after = limits(0, null);
    await expect(session.resetLimit("a")).rejects.toThrow("timed out");
    expect(keys[1]).toBe(keys[0]);
    // 풀린 것을 알았으면 다음에 다 쓴 한도는 새 부탁이다.
    expect(await session.resetLimit("a")).toBe("nothingToReset");
    now = full;
    after = limits(0, true);
    expect(await session.resetLimit("b")).toBe("accountChanged");
    expect(await session.resetLimit("a")).toBe("reset");
    expect(keys).toHaveLength(3);
    expect(keys[2]).not.toBe(keys[0]);
    // 뒤에서 읽다가 풀린 것을 알아도 그렇다.
    now = after = full;
    await expect(session.resetLimit("a")).rejects.toThrow("timed out");
    now = limits(0, true);
    await (session as unknown as { readAccountLimits(): Promise<boolean> }).readAccountLimits();
    now = full;
    after = limits(0, true);
    expect(await session.resetLimit("a")).toBe("reset");
    expect(new Set(keys).size).toBe(4);
  });

  it("offers the resets of the account only for a used-up window", async () => {
    const { applyAccountLimitsRead, usableResets, useAccountLimits } = await import("../src/renderer/session/accountLimits");
    const offered = (usedPercent: number, rateLimitResetCredits: unknown) => {
      applyAccountLimitsRead({ rateLimits: { ...snapshot, primary: { ...snapshot.primary, usedPercent } }, rateLimitResetCredits });
      return usableResets(useAccountLimits.getState());
    };
    expect([offered(100, { availableCount: 2 }), offered(99, { availableCount: 2 }), offered(100, null), offered(100, { availableCount: "x" })]).toEqual([2, 0, 0, 0]);
  });

  it("says that a used-up limit is open only when the server allows the same account", async () => {
    const { applyAccountLimitsNotification, applyAccountLimitsRead, limitReopened, useAccountLimits } = await import("../src/renderer/session/accountLimits");
    const read = (usedPercent: number, allowed: boolean | null, accountId = "a") =>
      applyAccountLimitsRead({ rateLimits: { ...snapshot, primary: { ...snapshot.primary, usedPercent } }, ordinaryUsageAllowed: allowed, accountId });
    let reopened = 0;
    cleanups.push(useAccountLimits.subscribe((now, before) => { reopened += Number(limitReopened(now, before)); }));
    for (const [allowed, accountId, expected] of [[false, "a", 0], [null, "a", 0], [true, "b", 0], [true, "a", 1]] as const) {
      read(100, false);
      read(0, allowed, accountId);
      expect(reopened).toBe(expected);
    }
    read(100, true);
    applyAccountLimitsNotification("account/rateLimits/updated", { rateLimits: { ...snapshot, primary: { ...snapshot.primary, usedPercent: 0 } } });
    expect(reopened).toBe(1);
  });

  it("names the time when every used-up window is open again", async () => {
    const { limitReleaseLabel, limitResetPending, resetLabel, untilLimitReset } = await import("../src/renderer/session/accountLimits");
    const now = new Date("2026-12-27T10:00:00Z"), at = (minutes: number) => now.getTime() / 1_000 + minutes * 60;
    const window = (usedPercent: number, minutes: number | null) => ({ usedPercent, windowDurationMins: 300, resetsAt: minutes === null ? null : at(minutes) });
    const label = (primary: ReturnType<typeof window>, secondary: ReturnType<typeof window> | null = null) => limitReleaseLabel({ ...snapshot, primary, secondary }, now);
    expect(label(window(99, 60))).toBeNull();
    expect(label(window(100, 60), window(80, 600))).toBe(resetLabel(window(100, 60), now));
    expect(label(window(100, 60), window(100, 600))).toBe(resetLabel(window(100, 600), now));
    expect(label(window(100, -1))).toBeNull();
    expect(label(window(100, null))).toBeNull();
    const wait = (minutes: number) => untilLimitReset({ ...snapshot, primary: window(1, minutes), secondary: null }, now.getTime());
    // 타이머가 1 ms 먼저 울려도 초기화된 것으로 본다.
    const early = { ...snapshot, primary: window(100, 60), secondary: null }, rings = now.getTime() + untilLimitReset(early, now.getTime())! - 1;
    expect([limitResetPending(early, rings), untilLimitReset(early, rings)]).toEqual([true, 60_000]);
    // 막 지난 초기화는 곧 다시 읽고, 오래 지난 것은 두지 않는다.
    expect([wait(-1), wait(-11), wait(60), wait(60 * 24 * 40)]).toEqual([60_000, null, 3_602_000, 2 ** 31 - 1]);
  });

  it("reads the default bucket again on an update after a failed first read", async () => {
    const replies: LimitsReply[] = [{ error: { code: -32000, message: "temporary" } }, { result: { rateLimits: snapshot } }];
    const { fake, session, useAccountLimits } = await connectWithLimits(() => replies.shift() ?? { result: { rateLimits: snapshot } });
    expect(useAccountLimits.getState()).toMatchObject({ status: "unavailable", snapshot: null });
    const otherBucket = { ...snapshot, limitId: "codex_other", primary: { ...snapshot.primary, usedPercent: 99 } };
    (session as unknown as { handleNotification(method: string, params: unknown): void }).handleNotification("account/rateLimits/updated", { rateLimits: otherBucket });
    await waitFor(() => useAccountLimits.getState().status === "ready");
    expect(useAccountLimits.getState().snapshot).toMatchObject({ limitId: "codex", primary: { usedPercent: 42.4 } });
    expect(fake.receivedMethods.filter((method) => method === "account/rateLimits/read")).toHaveLength(2);
  });

  it("applies only updates for the displayed bucket and merges sparse values", async () => {
    const { applyAccountLimitsNotification, applyAccountLimitsRead, useAccountLimits } = await import("../src/renderer/session/accountLimits");
    useAccountLimits.setState({ status: "unknown", snapshot: null });
    applyAccountLimitsNotification("account/rateLimits/updated", { rateLimits: snapshot });
    expect(useAccountLimits.getState()).toMatchObject({ status: "unknown", snapshot: null });
    applyAccountLimitsRead({ rateLimits: { ...snapshot, planType: "plus" } });
    const otherBucket = { ...snapshot, limitId: "codex_other", normalModelSlug: "gpt-other", primary: { ...snapshot.primary, usedPercent: 99 } };
    expect(applyAccountLimitsNotification("account/rateLimits/updated", { rateLimits: otherBucket })).toBe(true);
    expect(useAccountLimits.getState().snapshot?.primary?.usedPercent).toBe(42.4);
    const secondary = { usedPercent: 10, windowDurationMins: 10_080, resetsAt: null };
    applyAccountLimitsNotification("account/rateLimits/updated", { rateLimits: { ...snapshot, primary: null, secondary } });
    expect(useAccountLimits.getState().snapshot).toMatchObject({ limitId: "codex", planType: "plus", primary: { usedPercent: 42.4 }, secondary });
  });

  it("hides the line on a server without the method and never invents zero", async () => {
    const { useAccountLimits } = await connectWithLimits({ error: { code: -32601, message: "unknown" } });
    expect(useAccountLimits.getState()).toMatchObject({ status: "unsupported", snapshot: null });
    const { limitWindows, resetLabel, windowLabel } = await import("../src/renderer/session/accountLimits");
    expect(limitWindows({ ...snapshot, primary: null })).toEqual([]);
    expect(resetLabel({ usedPercent: 0, windowDurationMins: 10_080, resetsAt: null })).toBeNull();
    expect(windowLabel({ usedPercent: 0, windowDurationMins: 10_080, resetsAt: null })).toBe("주간");
    expect(windowLabel({ usedPercent: 0, windowDurationMins: 300, resetsAt: null })).toBe("5시간");
  });
});
