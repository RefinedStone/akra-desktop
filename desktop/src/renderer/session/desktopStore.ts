// 화면 상태이다. 대화 원본은 app-server 가 가지므로 여기에는 화면에 필요한 값만 둔다 (D-05).
import type { AkraExecution } from "./akraExecution";
import { createContext, useContext } from "react";
import { create } from "zustand";

import { type ConnectionState, isRemoteHostId } from "../../shared/bridge";
import type { PendingApproval } from "../conversation/approvals";
import { type Steer, waitingSteers } from "../conversation/steers";
import { notedQuestions, openQuestions } from "../conversation/asyncQuestions";
import type { Transcript } from "../conversation/transcript";
import { EMPTY_KERNEL_VIEW, type KernelView } from "../kernel/kernelConnection";
import type { TerminalState } from "./claudeTerminals";
import type { Leftover } from "./leftover";
import type { CodexVersionCheck } from "./codexVersion";

export interface GatewayInfo {
  conversationAuxiliary?: { title: boolean; nextPrompt: boolean; backend?: "codex" | "responsesApi"; checkTaskEvidence?: boolean };
  gatewayVersion: string;
  codexVersion: string | null;
  startedAt: string;
  upstreamRestarts: number;
  /** Gateway 가 중계하는 호스트 목록이다 (plan 25). 이전 Gateway 는 보내지 않는다. */
  hosts?: { id: string }[];
}

/** 클라우드 에이전트(dot) 하나이다. Gateway 의 `akra/dots/list` 가 준다 (D-19). */
export interface DotSummary {
  id: string;
  displayName: string;
  status: string;
  kind: string;
  paused: boolean;
  /** dot 의 현재 작업 thread 이다. 없으면 열 수 없다. */
  rootThreadId: string | null;
  /** dot 과 대화하는 메시지 방이다. 없으면 대화를 읽을 수 없다. */
  messagingRoomId: string | null;
}

/** 메시지 방의 실시간 상태이다. Gateway 의 `akra/dots/live` 알림이 준다. */
export interface DotLiveState {
  roomId: string;
  /** 실시간 통로가 붙어 있다. false 이면 나머지 값은 믿을 수 없다. */
  connected: boolean;
  /** dot 이 지금 답을 만들고 있다. */
  working: boolean;
  activityLabel: string | null;
  usingComputer: boolean;
}

export type DotLive = Omit<DotLiveState, "roomId">;

export interface DotLiveSlice {
  /** 방 id → 실시간 상태 */
  dotLive: Record<string, DotLive>;
  /** 방 id → dot 이 답을 끝낸 횟수. 늘면 알림을 보인다. 실제 답만 센다. */
  dotReplies: Record<string, number>;
  /** 방 id → 대화를 다시 읽어야 하는 횟수. 답이 끝났을 때와 실시간 통로가 다시 붙었을 때 는다. 알림과는 무관하다. */
  dotRefreshes: Record<string, number>;
  /** 사용자가 아직 보지 않은 답이 있는 방 id */
  dotUnreadRooms: string[];
}

/**
 * 실시간 상태 하나를 반영한다. "일하는 중"이던 방이 "끝남"이 되면 dot 이 답을 끝낸 것이다: 횟수를 늘리고 그 방을
 * 안 읽음으로 둔다.
 *
 * 통로가 끊겼다는 알림은 답이 아니다. 끊긴 동안에는 "일하는 중"이었다는 사실을 남겨 둔다: 다시 붙었을 때 끝나
 * 있으면 그 답을 놓치지 않는다. 다시 붙으면 일하던 방이 아니어도 대화를 한 번 다시 읽게 한다(`dotRefreshes`):
 * 끊긴 사이에 시작해서 끝난 답이 있을 수 있다. 그 답은 알림과 안 읽음으로 표시하지 못한다(있었는지 알 수 없다).
 * 그래서 다시 붙은 것만으로는 `dotReplies` 를 늘리지 않는다: 답이 없었는데 알림이 뜨지 않는다.
 */
export function reduceDotLive(previous: DotLiveSlice, next: DotLiveState): DotLiveSlice {
  const { roomId, ...state } = next;
  const before = previous.dotLive[roomId];
  const live = state.connected ? state : { ...state, working: before?.working === true };
  const finished = before?.working === true && live.connected && !live.working;
  const reconnected = before !== undefined && !before.connected && live.connected;
  return {
    dotLive: { ...previous.dotLive, [roomId]: live },
    dotReplies: finished ? { ...previous.dotReplies, [roomId]: (previous.dotReplies[roomId] ?? 0) + 1 } : previous.dotReplies,
    dotRefreshes: finished || reconnected ? { ...previous.dotRefreshes, [roomId]: (previous.dotRefreshes[roomId] ?? 0) + 1 } : previous.dotRefreshes,
    dotUnreadRooms: finished && !previous.dotUnreadRooms.includes(roomId) ? [...previous.dotUnreadRooms, roomId] : previous.dotUnreadRooms,
  };
}

/** 메시지 방의 메시지 하나이다. Gateway 의 `akra/dots/messages` 가 준다. */
export interface DotMessage {
  id: string;
  createdAt: string;
  /** 보낸 쪽의 이름이다. 모르면 빈 글자이다. */
  author: string;
  fromDot: boolean;
  text: string;
}

/** ChatGPT 개인 대화 하나이다 (plan 25). Gateway 의 `akra/chats/list` 가 준다. */
export interface ChatSummary {
  id: string;
  title: string;
}

/** 대화 한 건의 메시지 하나이다. Gateway 의 `akra/chats/read` 가 준다. 역할은 `user` 또는 `assistant` 이다. */
export interface ChatMessage {
  id: string;
  role: string;
  text: string;
}

/** 대화 한 건의 전체이다. 메시지는 오래된 것부터이다. `limited` 이면 제한 전에 마지막으로 읽은 내용이다. */
export interface ChatConversation {
  id: string;
  title: string;
  messages: ChatMessage[];
  limited?: boolean;
  retryAfterSeconds?: number | null;
}

/** `local` 이 아닌 호스트 id 를 쉼표로 이은 값이다. 문자열이므로 목록을 다시 읽어도 값이 같으면 화면이 다시 그리지 않는다. */
export function remoteHostKey(state: Pick<DesktopState, "gateway">): string {
  return (state.gateway?.hosts ?? [])
    .map((host) => host.id)
    .filter(isRemoteHostId)
    .join(",");
}

export interface WorkspaceThread {
  id: string;
  title: string;
  /** 마지막으로 일한 때이다 (Unix 초). 서버의 목록이 주고, 그 뒤에 이 창이 본 턴의 시작과 끝이 새로 쓴다. */
  updatedAt: number;
  /** 제목을 읽은 목록에서 서버가 준 `updatedAt` 이다. 위의 값과 다를 때 있다. */
  titleAt?: number;
  /** 스레드를 만들 때의 git 브랜치이다. 없으면 null 이다. */
  branch: string | null;
  /** 저장소의 원격 주소이다 (`gitInfo.originUrl`). 화면에 보이지 않는다: 주소에 비밀이 있을 수 있다. */
  origin?: string;
  /** app-server 가 이 스레드를 `systemError` 상태로 알렸다. */
  failed: boolean;
  /** 사용자가 자리를 비운 사이에 Claude Code 가 쓴 한 줄 요약이다. 가장 새로 읽은 목록의 것이고, 이 창에서 턴이 돌면 없앤다. */
  recap?: string | undefined;
  /** 대화가 있는 서버의 묶음이다. `PINNED_SECTION` 이면 고정이다. 묶음을 모르는 서버(옛 Codex, Claude host)의 대화에는 없다. */
  section?: string | null;
  /** 이 대화를 분기한 원본 대화의 id 이다 (서버의 `forkedFromId`). 분기한 대화가 아니면 없다. */
  forkedFromId?: string;
  /** 클라우드 에이전트(dot)가 만든 작업 스레드이다 (`threadSource` 가 `aeon` 으로 시작). 사용자가 만든 클라우드 스레드와 따로 보인다. */
  agentThread?: boolean;
  /** ChatGPT PoC thread 의 도구 실행 위치이다 (plan 38). 다른 host 의 thread 에는 없다. */
  execution?: AkraExecution;
}

/** 안정 API 에는 `project/list` 가 없어서 스레드의 cwd 로 작업 폴더를 묶는다 (D-16). */
export interface WorkspaceFolder {
  cwd: string;
  threads: WorkspaceThread[];
}

/** 폴더 안은 최근 스레드부터, 폴더는 가장 최근 스레드가 있는 폴더부터 놓는다. */
export function sortFolders(folders: WorkspaceFolder[]): WorkspaceFolder[] {
  for (const folder of folders) {
    folder.threads.sort((left, right) => right.updatedAt - left.updatedAt);
  }
  const latest = (folder: WorkspaceFolder) => folder.threads[0]?.updatedAt ?? 0;
  return folders.sort((left, right) => latest(right) - latest(left));
}

function usedAt(thread: WorkspaceThread, updatedAt: number): WorkspaceThread {
  return updatedAt > thread.updatedAt ? { ...thread, updatedAt, titleAt: thread.titleAt ?? thread.updatedAt } : thread;
}

/** 기존 제목·상태는 유지하고, 새 스레드와 더 새로운 시각과 그때의 요약과 서버에서 확인한 누락된 분기 계보만 더한다. */
export function mergeWorkspaceFolders(current: readonly WorkspaceFolder[], incoming: readonly WorkspaceFolder[]): WorkspaceFolder[] {
  const known = new Set(current.flatMap((folder) => folder.threads.map((thread) => thread.id)));
  const forkOrigins = new Map<string, string>();
  const newest = new Map<string, WorkspaceThread>();
  for (const folder of incoming) {
    for (const thread of folder.threads) {
      if (thread.updatedAt > (newest.get(thread.id)?.updatedAt ?? -1)) newest.set(thread.id, thread);
      if (thread.forkedFromId) forkOrigins.set(thread.id, thread.forkedFromId);
    }
  }
  const byCwd = new Map(current.map((folder) => [folder.cwd, {
    cwd: folder.cwd,
    threads: folder.threads.map((listed) => {
      const read = newest.get(listed.id);
      // 이 창에서 턴이 돈 뒤에 온 옛 목록은 지난 요약을 가지고 있다.
      const recap = read && (read.titleAt ?? read.updatedAt) >= listed.updatedAt ? read.recap : listed.recap;
      const used = usedAt(listed, read?.updatedAt ?? 0);
      const thread = used.recap === recap ? used : { ...used, recap };
      const origin = forkOrigins.get(thread.id);
      return !thread.forkedFromId && origin ? { ...thread, forkedFromId: origin } : thread;
    }),
  }]));
  for (const folder of incoming) {
    for (const thread of folder.threads) {
      if (known.has(thread.id)) continue;
      known.add(thread.id);
      const target = byCwd.get(folder.cwd) ?? { cwd: folder.cwd, threads: [] };
      target.threads.push(thread);
      byCwd.set(folder.cwd, target);
    }
  }
  return sortFolders([...byCwd.values()]);
}

/** `thread/name/updated` 의 새 제목을 그 스레드에 넣는다. */
export function renameWorkspaceThread(folders: readonly WorkspaceFolder[], threadId: string, title: string): WorkspaceFolder[] {
  return folders.map((folder) => ({ ...folder, threads: folder.threads.map((thread) => (thread.id === threadId ? { ...thread, title } : thread)) }));
}

/** Codex 가 처음부터 가지고 있는 고정 묶음이다. Codex 앱의 "고정"이 이것이다 (2026-12-28 실측, codex 0.180.0 의 `threadSection/list`). */
export const PINNED_SECTION = "01984de2-8f74-7c91-a3b2-5c5e937cf318";

export function moveWorkspaceThread(folders: readonly WorkspaceFolder[], threadId: string, section: string | null): WorkspaceFolder[] {
  return folders.map((folder) => ({ ...folder, threads: folder.threads.map((thread) => (thread.id === threadId ? { ...thread, section } : thread)) }));
}

/** 보관하거나 지운 스레드를 뺀다. 작업 폴더는 스레드로 만들므로 빈 폴더도 뺀다 (D-16). */
export function removeWorkspaceThread(folders: readonly WorkspaceFolder[], threadId: string): WorkspaceFolder[] {
  return folders
    .map((folder) => ({ ...folder, threads: folder.threads.filter((thread) => thread.id !== threadId) }))
    .filter((folder) => folder.threads.length > 0);
}

export interface DesktopState {
  /** 이 대화 저장소가 속한 호스트다. 로컬만 null이다. */
  readonly sourceHost: string | null;
  connection: ConnectionState | null;
  /** 연결을 막고 있는 것이다. 다시 붙어 보는 동안에도 남고, Codex 가 답하면 없어진다. */
  blockedBy: ConnectionState["cause"] | null;
  gateway: GatewayInfo | null;
  /** app-server 의 `CODEX_HOME` 이다. */
  codexHome: string | null;
  versionCheck: CodexVersionCheck | null;
  folders: WorkspaceFolder[];
  sessionError: string | null;
  /** 진행 중인 턴이 있는 스레드 id (사이드바 표시용) */
  activeThreadIds: string[];
  /** 다른 앱(Codex 앱, 터미널)이 턴을 돌리는 스레드이다. 알림이 오지 않아서 목록을 다시 읽을 때 안다. */
  elsewhereThreadIds: string[];
  /** `setActiveThreads` 로 진행 중 표시를 통째로 다시 채운 횟수이다. 그때 사라진 표시는 지금 끝난 턴이 아닐 수 있다. */
  activeRefills: number;
  /** 사용자가 표시했거나 보지 않는 동안 턴이 끝난 스레드다. 이 창에서 다시 열면 빠진다. */
  unreadThreadIds: string[];
  /** `unreadThreadIds` 가운데 사용자가 직접 붙이지 않은 것이다. 다른 앱에서 읽었다는 기록이 오면 이것만 지운다. */
  receiptUnreadIds: string[];
  /** 열린 대화가 마지막 답의 시작을 보여야 한다. 읽지 않은 스레드를 열 때 켜지고, 대화가 보인 뒤에 끈다. */
  showAnswer: boolean;
  /** 보이는 창이 없을 때 모델이 폼으로 물은 스레드 id 이다 (plan 36 §5.7). 이 창의 메모리에만 있다. 스레드를 열면 빠진다. */
  askThreadIds: string[];
  /** 모델이 일하면서 물었고 아직 답하지 않은 질문의 id 이다 (스레드 id 가 열쇠). 이 창의 메모리에만 있다. 스레드를 열어도 답할 때까지 남는다. */
  questionIds: Readonly<Record<string, readonly string[]>>;
  /** 터미널의 Claude Code 가 연 대화의 상태이다 (스레드 id 가 열쇠). Claude host 의 저장소에만 있다. null 이면 아직 읽지 못했다. */
  terminals: Readonly<Record<string, TerminalState>> | null;
  /** 열린 스레드의 대화가 화면에 있다. 새 스레드 화면이나 현황판을 보는 동안은 false 이다. */
  threadVisible: boolean;
  openThreadId: string | null;
  transcript: Transcript | null;
  transcriptError: string | null;
  /**
   * 다른 Codex 프로세스(예: Codex 앱)가 열린 스레드의 쓰기 잠금을 가지고 있다. 그래서 구독하지 않고 읽기만 했다.
   * 보내기를 막고, 새 내용은 다시 읽어야 보인다.
   */
  writerElsewhere: boolean;
  /** 글을 쓰려고 연결했는데 다른 Codex 프로세스가 잠그고 있었다. 도는 턴은 없다. 입력은 두고, 보낼 때 다시 연결한다. */
  lockedElsewhere: boolean;
  /** 열린 대화에 Codex 가 남겨 둔 일이다. 있으면 사람이 정하기 전에는 구독하지 않는다. */
  leftover: Leftover | null;
  /** 답을 기다리는 승인 요청이다. 모든 스레드의 것을 모으고, 화면은 스레드별로 골라 보여 준다. */
  pendingApprovals: PendingApproval[];
  /** 이 창이 진행 중인 턴에 보낸 추가 지시이다. 기록에 있는 것은 `waitingSteers` 가 뺀다. */
  steers: Steer[];
  setConnection(connection: ConnectionState): void;
  clearBlock(): void;
  setSession(session: Pick<DesktopState, "gateway" | "codexHome" | "versionCheck" | "folders">): void;
  setSessionError(message: string | null): void;
  setThreadActive(threadId: string, active: boolean): void;
  /** `thread/status/changed` 의 `systemError` 여부를 사이드바의 스레드에 반영한다. */
  setThreadFailed(threadId: string, failed: boolean): void;
  /** thread/list 의 상태로 진행 중 표시를 한 번에 채운다. */
  setActiveThreads(threadIds: string[]): void;
  markThreadUnread(threadId: string): void;
  /** Codex 가 저장한 읽음 기록을 표시에 옮긴다. 화면에 있는 대화는 표시하지 않는다. */
  syncUnread(unread: readonly string[], read: readonly string[]): void;
  /** 사람이 붙인 표시를 Codex 에 적었다. 그 사이에 지운 표시는 되살리지 않는다. */
  shareUnread(threadId: string): void;
  /** 다른 앱이 이 스레드의 턴을 돌리는지 적는다. */
  /** `endedAt` 은 마지막 턴이 끝난 때이다. 서버의 목록은 턴이 시작한 때만 주므로, 긴 턴은 방금 끝났어도 오래된 것으로 보인다. */
  setElsewhere(threadId: string, running: boolean, endedAt?: number | null): void;
  /** 이미 열려 있던 스레드로 돌아왔다. 읽지 않음을 지운다. */
  readThread(threadId: string): void;
  setOpenThread(threadId: string | null): void;
  markAsked(threadId: string): void;
  updateQuestions(threadId: string, update: (waiting: readonly string[]) => readonly string[]): void;
  setTranscript(transcript: Transcript | null, error?: string | null): void;
  updateTranscript(update: (transcript: Transcript) => Transcript): void;
  setWriterElsewhere(writerElsewhere: boolean): void;
  setLockedElsewhere(lockedElsewhere: boolean): void;
  setLeftover(leftover: Leftover | null): void;
  addApproval(approval: PendingApproval): void;
  removeApproval(requestId: PendingApproval["requestId"]): void;
  clearApprovals(): void;
  addSteer(steer: Steer): void;
  removeSteer(id: string): void;
  /** 이 창에서 만든 새 스레드를 사이드바의 작업 폴더 맨 앞에 넣는다. `source` 는 격리 공간을 만든 저장소의 폴더이다: 새 스레드의 답에는 원격 주소가 없어서 그 폴더의 것을 쓴다. */
  addThreadToFolder(cwd: string, thread: WorkspaceThread, source?: string): void;
  /** 늦게 끝난 전체 목록에서 처음 보는 스레드만 사이드바에 더한다. */
  mergeFolders(folders: WorkspaceFolder[]): void;
  moveThread(threadId: string, section: string | null): void;
  /** 다른 곳에서 바뀐 스레드 제목을 사이드바에 반영한다. */
  renameThread(threadId: string, title: string): void;
  /** 다른 곳에서 보관하거나 지운 스레드를 사이드바에서 뺀다. */
  removeThread(threadId: string): void;
  /** 같은 Gateway/attach가 소유하는 개요와 이슈 페이지다. 이 창의 메모리에만 둔다. */
  kernel: KernelView;
  setKernel(kernel: KernelView): void;
  /** 원격 호스트의 dot 목록이다. `local` 과 dots 가 없는 호스트에서는 비어 있다. */
  dots: DotSummary[];
  setDots(dots: DotSummary[]): void;
  dotLive: DotLiveSlice["dotLive"];
  dotReplies: DotLiveSlice["dotReplies"];
  dotRefreshes: DotLiveSlice["dotRefreshes"];
  dotUnreadRooms: DotLiveSlice["dotUnreadRooms"];
  applyDotLive(state: DotLiveState): void;
  /** 사용자가 그 방의 대화를 봤다. */
  markDotRoomRead(roomId: string): void;
  /** 원격 호스트의 ChatGPT 개인 대화 목록이다 (plan 25). chats 가 꺼졌거나 없는 호스트에서는 비어 있다. */
  chats: ChatSummary[];
  /** 이 호스트의 Gateway 가 ChatGPT 대화를 준다. 목록이 비어 있어도 구역과 다시 읽기 단추를 보인다. */
  chatsAvailable: boolean;
  /** 목록이나 대화를 읽지 못했거나 낡은 이유이다 (조회 제한 등). */
  chatsProblem: string | null;
  /** Gateway 가 마지막으로 확인한, 이 목록에 속하는 대화이다. */
  chatConversation: ChatConversation | null;
  /** 목록을 읽었다. `null` 은 이 Gateway 에 chats 가 없다는 뜻이다. */
  setChats(chats: ChatSummary[] | null, problem: string | null): void;
  setChatConversation(conversation: ChatConversation): void;
}

/** 열린 스레드의 작업 폴더이다. 사이드바 목록에서 찾으므로 기록을 다시 읽는 동안에도 바뀌지 않는다. */
export function openThreadCwd(state: Pick<DesktopState, "folders" | "openThreadId" | "transcript">): string | null {
  if (!state.openThreadId) return null;
  const folder = state.folders.find((candidate) => candidate.threads.some((thread) => thread.id === state.openThreadId));
  return folder?.cwd ?? (state.transcript?.threadId === state.openThreadId ? state.transcript.cwd : null);
}

/** 연 스레드의 이름이다. 대화를 읽는 동안이나 열지 못했을 때는 목록의 이름을 쓴다. */
export function openThreadTitle(state: Pick<DesktopState, "folders" | "openThreadId" | "transcript">): string | null {
  return state.transcript?.title
    ?? state.folders.flatMap(({ threads }) => threads).find(({ id }) => id === state.openThreadId)?.title ?? null;
}

const createDesktopStore = (sourceHost: string | null) => create<DesktopState>((set, get) => ({
  sourceHost,
  connection: null,
  blockedBy: null,
  gateway: null,
  codexHome: null,
  versionCheck: null,
  folders: [],
  sessionError: null,
  activeThreadIds: [],
  elsewhereThreadIds: [],
  activeRefills: 0,
  unreadThreadIds: [],
  receiptUnreadIds: [],
  showAnswer: false,
  askThreadIds: [],
  questionIds: {},
  terminals: null,
  threadVisible: true,
  openThreadId: null,
  transcript: null,
  transcriptError: null,
  writerElsewhere: false,
  lockedElsewhere: false,
  leftover: null,
  pendingApprovals: [],
  steers: [],
  setConnection: (connection) => set((state) => ({ connection,
    blockedBy: connection.phase === "disconnected" ? connection.cause ?? null : state.blockedBy })),
  setSession: (session) => set({ ...session, sessionError: null }),
  clearBlock: () => set({ blockedBy: null }),
  setSessionError: (sessionError) => set({ sessionError }),
  setThreadActive: (threadId, active) =>
    set((state) => {
      const others = state.activeThreadIds.filter((id) => id !== threadId);
      const watching = state.threadVisible && state.openThreadId === threadId;
      // 턴이 시작하거나 끝난 스레드는 방금 일한 스레드이다.
      const changed = active !== state.activeThreadIds.includes(threadId);
      const now = Math.floor(Date.now() / 1000);
      const folders = changed ? sortFolders(state.folders.map((folder) => ({ ...folder,
        threads: folder.threads.map((thread) => (thread.id === threadId ? { ...usedAt(thread, now), recap: undefined } : thread)) }))) : state.folders;
      const finishedUnseen = !active && others.length < state.activeThreadIds.length && !watching;
      // Opening the thread, not a repeated status notification, acknowledges unread turns.
      const unreadThreadIds = finishedUnseen && !state.unreadThreadIds.includes(threadId)
        ? [...state.unreadThreadIds, threadId]
        : state.unreadThreadIds;
      const receiptUnreadIds = unreadThreadIds === state.unreadThreadIds ? state.receiptUnreadIds : [...state.receiptUnreadIds.filter((id) => id !== threadId), threadId];
      return { activeThreadIds: active ? [...others, threadId] : others, unreadThreadIds, receiptUnreadIds, folders };
    }),
  setActiveThreads: (activeThreadIds) => set((state) => ({ activeThreadIds, activeRefills: state.activeRefills + 1 })),
  markThreadUnread: (threadId) => set(state => ({ receiptUnreadIds: state.receiptUnreadIds.filter((id) => id !== threadId),
    unreadThreadIds: state.unreadThreadIds.includes(threadId) ? state.unreadThreadIds : [...state.unreadThreadIds, threadId] })),
  syncUnread: (unread, read) => set((state) => {
    const added = unread.filter((id) => !state.unreadThreadIds.includes(id) && !(state.threadVisible && state.openThreadId === id));
    const cleared = state.receiptUnreadIds.filter((id) => read.includes(id));
    // 사람이 붙인 표시가 Codex 에도 있다. 이제 Codex 의 표시이므로, 그쪽에서 읽으면 여기서도 지운다.
    const shared = unread.filter((id) => state.unreadThreadIds.includes(id) && !state.receiptUnreadIds.includes(id));
    if (added.length + cleared.length + shared.length === 0) return {};
    return { unreadThreadIds: [...state.unreadThreadIds.filter((id) => !cleared.includes(id)), ...added],
      receiptUnreadIds: [...state.receiptUnreadIds.filter((id) => !cleared.includes(id)), ...added, ...shared] };
  }),
  shareUnread: (threadId) => set((state) => state.unreadThreadIds.includes(threadId) && !state.receiptUnreadIds.includes(threadId)
    ? { receiptUnreadIds: [...state.receiptUnreadIds, threadId] } : {}),
  setElsewhere: (threadId, running, endedAt) => set((state) => {
    const later = (thread: WorkspaceThread) => thread.id === threadId && !!endedAt && endedAt > thread.updatedAt;
    const folders = state.folders.some(({ threads }) => threads.some(later))
      ? { folders: sortFolders(state.folders.map((folder) => ({ ...folder, threads: folder.threads.map((thread) => later(thread) ? usedAt(thread, endedAt!) : thread) }))) } : {};
    if (state.elsewhereThreadIds.includes(threadId) === running) return folders;
    return { ...folders, elsewhereThreadIds: running ? [...state.elsewhereThreadIds, threadId] : state.elsewhereThreadIds.filter((id) => id !== threadId) };
  }),
  readThread: (threadId) => set(state => state.unreadThreadIds.includes(threadId)
    ? { unreadThreadIds: state.unreadThreadIds.filter((id) => id !== threadId), showAnswer: true } : {}),
  setThreadFailed: (threadId, failed) =>
    set((state) => {
      const changed = state.folders.some((folder) => folder.threads.some((thread) => thread.id === threadId && thread.failed !== failed));
      if (!changed) return {};
      return { folders: state.folders.map((folder) => ({ ...folder, threads: folder.threads.map((thread) => (thread.id === threadId ? { ...thread, failed } : thread)) })) };
    }),
  setOpenThread: (openThreadId) =>
    set((state) => ({ openThreadId, transcript: null, transcriptError: null, writerElsewhere: false, lockedElsewhere: false, leftover: null, unreadThreadIds: state.unreadThreadIds.filter((id) => id !== openThreadId),
      showAnswer: openThreadId !== null && state.unreadThreadIds.includes(openThreadId),
      askThreadIds: state.askThreadIds.filter((id) => id !== openThreadId) })),
  markAsked: (threadId) =>
    set((state) => (state.askThreadIds.includes(threadId) || (state.threadVisible && state.openThreadId === threadId)
      ? {} : { askThreadIds: [...state.askThreadIds, threadId] })),
  updateQuestions: (threadId, update) => set((state) => {
    const waiting = state.questionIds[threadId] ?? [], next = update(waiting);
    return next === waiting || next.length + waiting.length === 0 ? {} : { questionIds: { ...state.questionIds, [threadId]: next } };
  }),
  setTranscript: (transcript, transcriptError = null) => {
    set({ transcript, transcriptError });
    // 접속이 끊긴 동안 다른 앱에서 답했을 수 있다.
    if (!transcript) return;
    const open = openQuestions(transcript.turns.at(-1)?.items ?? [], []).map(({ id }) => id);
    get().updateQuestions(transcript.threadId, (waiting) => waiting.filter((id) => open.includes(id)));
  },
  updateTranscript: (update) =>
    set((state) => (state.transcript ? { transcript: update(state.transcript) } : {})),
  setWriterElsewhere: (writerElsewhere) => set({ writerElsewhere }),
  setLockedElsewhere: (lockedElsewhere) => set({ lockedElsewhere }),
  setLeftover: (leftover) => set({ leftover }),
  addApproval: (approval) =>
    set((state) => ({
      pendingApprovals: [
        ...state.pendingApprovals.filter((pending) => String(pending.requestId) !== String(approval.requestId)),
        approval,
      ],
    })),
  removeApproval: (requestId) =>
    set((state) => ({
      pendingApprovals: state.pendingApprovals.filter((pending) => String(pending.requestId) !== String(requestId)),
    })),
  clearApprovals: () => set({ pendingApprovals: [] }),
  addSteer: (steer) => {
    set((state) => {
      const waiting = waitingSteers(state.steers, state.transcript);
      return { steers: [...state.steers.filter((each) => each.threadId !== state.transcript?.threadId || waiting.includes(each)), steer] };
    });
    // 모델은 다음 단계에서야 답을 읽는다. 사람은 이미 답했다.
    get().updateQuestions(steer.threadId, (waiting) => notedQuestions(waiting, "item/completed", { item: steer.item }));
  },
  removeSteer: (id) => set((state) => ({ steers: state.steers.filter(({ item }) => item.id !== id) })),
  addThreadToFolder: (cwd, added, source) =>
    set((state) => {
      const origin = added.origin ?? state.folders.find((folder) => folder.cwd === source)?.threads.find((item) => item.origin)?.origin;
      const thread = origin ? { ...added, origin } : added;
      const existing = state.folders.find((folder) => folder.cwd === cwd);
      const others = state.folders.filter((folder) => folder.cwd !== cwd);
      const threads = [thread, ...(existing?.threads.filter((item) => item.id !== thread.id) ?? [])];
      return { folders: [{ cwd, threads }, ...others] };
    }),
  mergeFolders: (folders) => set((state) => ({ folders: mergeWorkspaceFolders(state.folders, folders) })),
  moveThread: (threadId, section) => set((state) => ({ folders: moveWorkspaceThread(state.folders, threadId, section) })),
  renameThread: (threadId, title) => set((state) => ({ folders: renameWorkspaceThread(state.folders, threadId, title) })),
  removeThread: (threadId) => set((state) => ({ folders: removeWorkspaceThread(state.folders, threadId) })),
  kernel: EMPTY_KERNEL_VIEW,
  setKernel: (kernel) => set({ kernel }),
  dots: [],
  setDots: (dots) => set({ dots }),
  dotLive: {},
  dotReplies: {},
  dotRefreshes: {},
  dotUnreadRooms: [],
  applyDotLive: (next) => set((state) => reduceDotLive(state, next)),
  markDotRoomRead: (roomId) => set((state) => (state.dotUnreadRooms.includes(roomId) ? { dotUnreadRooms: state.dotUnreadRooms.filter((id) => id !== roomId) } : {})),
  chats: [],
  chatsAvailable: false,
  chatsProblem: null,
  chatConversation: null,
  setChats: (chats, chatsProblem) => set(({ chatConversation }) => ({
    chats: chats ?? [],
    chatsAvailable: chats !== null,
    chatsProblem,
    chatConversation: chats?.some(({ id }) => id === chatConversation?.id) ? chatConversation : null,
  })),
  setChatConversation: (chatConversation) => set({ chatConversation }),
}));

/** `local` 호스트의 상태이다. */
export const useDesktopStore = createDesktopStore(null);
export type DesktopStore = typeof useDesktopStore;

const remoteHostStores = new Map<string, DesktopStore>();

/**
 * 원격 호스트(plan 25)의 상태이다. 호스트마다 저장소가 따로이다. 그래서 스레드는 `(호스트, 스레드 id)` 로 구분되고,
 * 원격 대화는 `local` 의 패널(변경, 커널, 문서, 터미널)에 닿지 않는다. 메모리에만 있다 (D-05).
 * Claude Code 는 다르다: 파일이 이 PC 에 있다 (`localConversation.ts`).
 */
export function remoteHostStore(host: string): DesktopStore {
  const store = remoteHostStores.get(host) ?? createDesktopStore(host);
  remoteHostStores.set(host, store);
  return store;
}

/** 대화 화면이 읽는 저장소이다. 원격 대화를 그릴 때만 그 호스트의 저장소로 바꾼다. */
export const ConversationStoreContext = createContext<DesktopStore>(useDesktopStore);

export function useConversationStore<T>(selector: (state: DesktopState) => T): T {
  return useContext(ConversationStoreContext)(selector);
}

export type SessionStore = Pick<
  DesktopState,
  | "setConnection"
  | "clearBlock"
  | "setSession"
  | "setSessionError"
  | "setThreadActive"
  | "syncUnread"
  | "shareUnread"
  | "setElsewhere"
  | "setActiveThreads"
  | "setThreadFailed"
  | "updateQuestions"
  | "setOpenThread"
  | "setTranscript"
  | "updateTranscript"
  | "setWriterElsewhere"
  | "setLockedElsewhere"
  | "setLeftover"
  | "addApproval"
  | "removeApproval"
  | "clearApprovals"
  | "addSteer"
  | "addThreadToFolder"
  | "mergeFolders"
  | "moveThread"
  | "renameThread"
  | "removeThread"
  | "setKernel"
  | "setDots"
  | "applyDotLive"
  | "setChats"
  | "setChatConversation"
> & {
  getOpenThreadId(): string | null;
  getWorkspaceThread(threadId: string): WorkspaceThread | undefined;
  getActiveThreadIds(): readonly string[];
  getElsewhereThreadIds(): readonly string[];
  getTranscript(): Transcript | null;
  getLeftover(): Leftover | null;
  getKernel(): KernelView;
  /** 사용자에게 짧게 알린다. 시험용 저장소는 생략할 수 있다. */
  notice?(text: string): void;
};

/** zustand 저장소를 세션이 쓰는 좁은 인터페이스로 감싼다. */
export function desktopSessionStore(store: DesktopStore = useDesktopStore): SessionStore {
  const state = store.getState();
  return {
    setConnection: state.setConnection,
    clearBlock: state.clearBlock,
    setSession: state.setSession,
    setSessionError: state.setSessionError,
    setThreadActive: state.setThreadActive,
    syncUnread: state.syncUnread,
    shareUnread: state.shareUnread,
    setElsewhere: state.setElsewhere,
    setActiveThreads: state.setActiveThreads,
    setThreadFailed: state.setThreadFailed,
    updateQuestions: state.updateQuestions,
    setOpenThread: state.setOpenThread,
    setTranscript: state.setTranscript,
    updateTranscript: state.updateTranscript,
    setWriterElsewhere: state.setWriterElsewhere,
    setLockedElsewhere: state.setLockedElsewhere,
    setLeftover: state.setLeftover,
    addApproval: state.addApproval,
    removeApproval: state.removeApproval,
    clearApprovals: state.clearApprovals,
    addSteer: state.addSteer,
    addThreadToFolder: state.addThreadToFolder,
    mergeFolders: state.mergeFolders,
    moveThread: state.moveThread,
    renameThread: state.renameThread,
    removeThread: state.removeThread,
    setKernel: state.setKernel,
    setDots: state.setDots,
    applyDotLive: state.applyDotLive,
    setChats: state.setChats,
    setChatConversation: state.setChatConversation,
    getKernel: () => store.getState().kernel,
    getOpenThreadId: () => store.getState().openThreadId,
    getWorkspaceThread: (threadId) => store.getState().folders.flatMap(folder => folder.threads).find(thread => thread.id === threadId),
    getActiveThreadIds: () => store.getState().activeThreadIds,
    getElsewhereThreadIds: () => store.getState().elsewhereThreadIds,
    getTranscript: () => store.getState().transcript,
    getLeftover: () => store.getState().leftover,
  };
}
