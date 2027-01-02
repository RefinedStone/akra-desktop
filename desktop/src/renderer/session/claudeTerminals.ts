// 터미널의 Claude Code 가 연 대화의 상태이다. Claude host 는 알림을 보내지 않으므로 주기로 읽는다.
import type { DesktopSession } from "./desktopSession";
import type { DesktopState, DesktopStore } from "./desktopStore";

/** `open` 은 열려 있지만 하는 일이 없는 것이고, `shell` 은 답을 마친 지 오래고 백그라운드 명령만 도는 것이다. 다른 값은 스레드의 표시와 같은 이름이다. */
export type TerminalState = "approval" | "question" | "running" | "shell" | "open";

/** 턴이 돈다. 사람의 답을 기다리는 턴도 그렇다. */
export const turnRuns = (state: TerminalState | undefined): state is Exclude<TerminalState, "shell" | "open"> => state !== undefined && state !== "open" && state !== "shell";

/** 열린 대화의 상태이다. 터미널에 열려 있지 않으면 없다. */
export const terminalOfOpenThread = (state: Pick<DesktopState, "openThreadId" | "terminals">): TerminalState | undefined => state.openThreadId ? state.terminals?.[state.openThreadId] : undefined;

const READ_MS = 5_000;

/** 알림이 없는 기록을 되풀이해서 읽는다. 끄는 함수를 돌려준다. */
export function keepReading(read: () => Promise<unknown>): () => void {
  let stopped = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const loop = () => {
    const from = performance.now();
    void read().catch(() => undefined).finally(() => {
      // 기록이 200 MB 인 대화도 있다. host 는 읽는 동안 다른 요청에 답하지 못하므로 읽은 시간의 10배를 쉰다.
      if (!stopped) timer = setTimeout(loop, Math.max(READ_MS, 10 * (performance.now() - from)));
    });
  };
  loop();
  return () => { stopped = true; clearTimeout(timer); };
}

/**
 * 답을 마치고 백그라운드 명령만 남은 Claude 는 대개 그 명령이 끝나면 이어서 일한다. 그래서 이만큼은 일하는 것으로 본다. 더 오래 도는 것은 개발 서버처럼
 * 끝나지 않는 명령이거나 사람을 기다리는 것이다 (기록에서 잰 값: 15분을 넘긴 때에는 사람이 먼저 온 일이 더 많다).
 */
const SHELL_MS = 15 * 60_000;

/** Claude Code 2.1.358 이 적는 값이다. `shell` 은 백그라운드 명령만 도는 때이다. 사용자가 연 메뉴(`dialog open`)는 사용자를 기다리는 일이 아니다. */
function terminalState({ status, waitingFor, statusAtMs }: Omit<Terminal, "threadId">): TerminalState {
  if (status === "busy") return "running";
  if (status === "shell") return Date.now() - Number(statusAtMs) >= SHELL_MS ? "shell" : "running";
  if (status !== "waiting") return "open";
  if (waitingFor === "permission prompt" || waitingFor === "sandbox request" || waitingFor === "worker request") return "approval";
  return waitingFor === "input needed" || waitingFor === "goal proposal" ? "question" : "open";
}

type Terminal = { threadId: string; status?: unknown; waitingFor?: unknown; /** 상태가 마지막으로 바뀐 때이다. */ statusAtMs?: unknown; recordedAtMs?: unknown;
  /** 사람이 마지막으로 글을 보낸 때이다. 백그라운드 작업이 시작한 턴은 바꾸지 않는다 (Claude Code 2.1.358 실측). */ promptedAtMs?: unknown };

function terminalsIn(response: unknown): Terminal[] {
  const listed = (response as { akraTerminals?: unknown } | null)?.akraTerminals;
  return Array.isArray(listed) ? listed.filter((entry): entry is Terminal => typeof entry?.threadId === "string") : [];
}

export function terminalStates(response: unknown): Record<string, TerminalState> {
  return Object.fromEntries(terminalsIn(response).map((entry) => [entry.threadId, terminalState(entry)]));
}

/** 입력칸이 글을 받는다. 물음이나 메뉴가 떠 있으면 글이 그 답이 되고, 막 시작한 터미널(상태가 없다)은 폴더를 믿는지 묻고 있을 수 있다. */
export function takesWords(response: unknown, threadId: string): boolean {
  const status = terminalsIn(response).find((entry) => entry.threadId === threadId)?.status;
  return status === "idle" || status === "busy" || status === "shell";
}

/** 이만큼 답이 없으면 한 번 알린다. 터미널을 보고 있는 사람은 대개 그 전에 답한다. */
const WAIT_MS = 60_000;
/** 이보다 짧은 턴의 끝은 알리지 않는다. 사람이 아직 그 터미널에 있다. */
const LONG_TURN_MS = 60_000;

export type TerminalWait = "approval" | "question" | "finished";

/** 터미널이 사람을 기다린 지 오래된 때를 찾는다. 같은 기다림은 한 번만 준다. 처음 본 때부터 잰다. */
export function terminalWaits(answerSeen: (terminal: Terminal) => boolean = () => false): (terminals: readonly Terminal[], at: number) => [threadId: string, wait: TerminalWait][] {
  const seen = new Map<string, { state: TerminalState; statusAtMs: unknown; since: number; turnStart: number | null; told: boolean }>();
  return (terminals, at) => {
    for (const id of seen.keys()) if (!terminals.some(({ threadId }) => threadId === id)) seen.delete(id);
    return terminals.flatMap((terminal) => {
      const { threadId: id, statusAtMs, promptedAtMs } = terminal;
      const state = terminalState(terminal);
      const last = seen.get(id);
      // 쉬는 채로 때만 바뀌었으면 두 번 읽는 사이에 짧은 턴이 있었다. 앞의 긴 턴에는 이미 답했다.
      const turnStart = turnRuns(last?.state) ? last!.turnStart : turnRuns(state) ? at : null;
      const current = last?.state === state && last.statusAtMs === statusAtMs ? last : { state, statusAtMs, since: at, turnStart, told: false };
      seen.set(id, current);
      if (current.told || state === "running" || at - current.since < WAIT_MS) return [];
      // 명령만 남은 때의 길이는 턴의 길이가 아니다. 그때에는 상태가 바뀐 때에 턴이 끝났다.
      const worked = state === "shell" ? Number(statusAtMs) - Number(promptedAtMs) : current.since - (current.turnStart ?? 0);
      if (!turnRuns(state) && (current.turnStart === null || worked < LONG_TURN_MS)) return [];
      if (state === "shell" && answerSeen(terminal)) return [];
      current.told = true;
      return [[id, turnRuns(state) ? state : "finished"] satisfies [string, TerminalWait]];
    });
  };
}

const SEEN_KEY = "akra.desktop.terminals-seen";
const SEEN_LIMIT = 200;
/** 대화마다 마지막으로 본 때이다. */
type Seen = Record<string, readonly [promptedAtMs: number, statusAtMs: number, recordedAtMs: number]>;

function lastSeen(): Seen | null {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(SEEN_KEY) ?? "null");
    return saved && typeof saved === "object" ? Object.fromEntries(Object.entries(saved).filter(([, times]) => Array.isArray(times))) : null;
  } catch { return null; }
}

/**
 * Akra 가 꺼져 있던 동안의 일이다. 사람이 마지막 글을 보내고 1분 넘게 지나서 끝난 답은 기다린다(`left`): 백그라운드 작업이 시작한 짧은 턴의
 * 답도 그렇다. 사람은 그 답이 올 줄 몰랐다. 사람이 글을 보냈으면 앞의 답을 이미 보았다(`present`).
 * 메뉴를 닫으면 상태의 때만 바뀌고, 요약은 턴이 끝난 뒤에 기록만 바꾼다. 둘 다 바뀌어야 턴이 있었던 것이고, 이른 것을 턴의 끝으로 본다.
 * shortcut: 그 사이에 요약도 오고 메뉴도 여닫았으면 읽은 답이 한 번 더 표시된다. 거슬리면 host 가 파일의 때 대신 마지막 답의 때를 주게 한다.
 * shortcut: 끝난 것을 본 뒤 1분이 되기 전에 Akra 를 끄면 그 답은 표시하지 않는다. 자주 놓치면 표시를 마친 때만 적는다.
 */
function whileAway(terminal: Terminal, [prompted, changed, recorded]: Seen[string]): "left" | "present" | null {
  const { status, statusAtMs, recordedAtMs, promptedAtMs } = terminal;
  const worked = Number(statusAtMs) > changed && Number(recordedAtMs) > recorded;
  if ((status === "idle" || terminalState(terminal) === "shell") && worked && Math.min(Number(statusAtMs), Number(recordedAtMs)) - Number(promptedAtMs) >= LONG_TURN_MS) return "left";
  return Number(promptedAtMs) > prompted ? "present" : null;
}

/** 끄는 함수를 돌려준다. */
export function watchClaudeTerminals(store: DesktopStore, session: () => Pick<DesktopSession, "readLoaded" | "readNewTurns" | "reloadThreads"> | undefined,
  tell: (threadId: string, wait: TerminalWait) => void): () => void {
  let stopped = false;
  const asked = new Set<string>();
  /** 백그라운드 명령만 남은 동안 사람이 여기서 본 답이다. 15분이 지나도 다시 알리지 않는다. */
  const looked = new Set<string>(), answerOf = ({ threadId, statusAtMs }: Terminal) => `${threadId} ${statusAtMs}`;
  const waits = terminalWaits((terminal) => looked.has(answerOf(terminal)));
  let failures = 0;
  /** 앞서 읽은 답이다. 5초 안에 끝난 턴은 상태가 같고, 기록이 바뀐 때(`recordedAtMs`)만 다르다. */
  let before: Record<string, string> | null = null;
  /** 터미널마다 사람이 마지막으로 글을 보낸 때와, 바로 앞의 답에서 빠진 터미널이다. */
  let prompts = new Map<string, number>(), missed = new Set<string>();
  /** 처음 켠 PC 에는 앞서 본 것이 없다(`null`). 그 전의 답은 말하지 않는다. 한 번 빠진 터미널도 있으므로 터미널마다 처음 볼 때 견준다. */
  const lastTime = lastSeen(), met = new Set<string>();
  let seen = lastTime ?? {}, written = JSON.stringify(lastTime);
  const read = async () => {
    const response = await session()?.readLoaded();
    if (stopped) return;
    const terminals = terminalsIn(response);
    failures = 0;
    const asking = new Map(terminals.map((entry) => [entry.threadId, Number(entry.promptedAtMs ?? 0)]));
    // Claude 가 세션 파일을 쓰는 동안 읽으면 한 번 빠질 수 있다. 두 번 이어서 빠져야 닫은 것이다. 그때까지는 앞의 상태이다.
    const missedNow = new Set([...prompts.keys()].filter((id) => !asking.has(id) && !missed.has(id)));
    const held = Object.entries(store.getState().terminals ?? {}).filter(([id]) => missedNow.has(id));
    const now = { ...terminalStates(response), ...Object.fromEntries(held) };
    const said = Object.fromEntries(terminals.map((entry) => [entry.threadId, JSON.stringify(entry)]));
    const known = before ?? said;
    // 글을 먼저 읽는다: 상태가 먼저 바뀌면 앞의 턴이 잠깐 일하는 것으로 보인다.
    const open = store.getState().openThreadId;
    if (open && said[open] !== known[open]) await session()?.readNewTurns();
    if (stopped) return;
    if (JSON.stringify(now) !== JSON.stringify(store.getState().terminals)) store.setState({ terminals: now });
    // 글을 보냈거나 터미널을 닫은 사람은 그 답을 이미 보았다.
    const present = [...prompts].filter(([id, at]) => asking.has(id) ? asking.get(id)! > at : missed.has(id)).map(([id]) => id);
    missed = missedNow;
    prompts = new Map([...prompts].filter(([id]) => missed.has(id)).concat([...asking]));
    const { openThreadId, threadVisible } = store.getState();
    for (const entry of terminals) {
      if (entry.status !== "shell") continue;
      const known = !met.has(entry.threadId) && lastTime?.[entry.threadId]?.[1] === entry.statusAtMs;
      if (known || (threadVisible && openThreadId === entry.threadId)) looked.add(answerOf(entry));
    }
    const waiting = waits(terminals, performance.now());
    const away = (kind: "left" | "present") => !lastTime ? [] : terminals.filter((entry) => !met.has(entry.threadId)
      && whileAway(entry, lastTime[entry.threadId] ?? [0, 0, 0]) === kind).map(({ threadId }) => threadId);
    // 알림을 놓쳐도 목록에서 찾는다. 사람이 이미 붙인 표시는 사람의 것으로 둔다.
    const { unreadThreadIds } = store.getState();
    const left = waiting.filter(([, wait]) => wait === "finished").map(([id]) => id).concat(away("left")).filter((id) => !unreadThreadIds.includes(id));
    present.push(...away("present"));
    if (left.length + present.length > 0) store.getState().syncUnread(left, present);
    terminals.forEach(({ threadId }) => met.add(threadId));
    const times: Seen = Object.fromEntries(terminals.map((entry) => {
      const { threadId, status, promptedAtMs, statusAtMs, recordedAtMs } = entry;
      // 답을 마쳤지만 아직 말하지 않았다. 지금 끄면 다음에 켤 때 말한다.
      const untold = status === "shell" && now[threadId] === "running" && !looked.has(answerOf(entry));
      const [, changed, recorded] = untold ? seen[threadId] ?? [0, 0, 0] : [0, Number(statusAtMs ?? 0), Number(recordedAtMs ?? 0)];
      return [threadId, [Number(promptedAtMs ?? 0), changed, recorded]];
    }));
    seen = Object.fromEntries([...Object.entries(seen).filter(([id]) => !times[id]), ...Object.entries(times)].slice(-SEEN_LIMIT));
    if (JSON.stringify(seen) !== written) {
      written = JSON.stringify(seen);
      try { localStorage.setItem(SEEN_KEY, written); } catch { /* 다음에 켤 때 그동안의 일을 모른다. */ }
    }
    for (const [id, wait] of waiting) tell(id, wait);
    const working = new Set(terminals.filter(({ threadId, status }) => status !== "shell" && turnRuns(now[threadId])).map(({ threadId }) => threadId));
    const ended = Object.keys(known).some((id) => said[id] !== known[id] && !working.has(id));
    const listed = new Set(store.getState().folders.flatMap((folder) => folder.threads.map((thread) => thread.id)));
    const started = terminals.filter((entry) => typeof entry.recordedAtMs === "number").map((entry) => entry.threadId).filter((id) => !listed.has(id) && !asked.has(id));
    started.forEach((id) => asked.add(id));
    // 방금 시작한 대화는 목록에 없다. 턴이 끝나면 시각과 요약이 바뀐다.
    if (started.length > 0 || ended) await session()?.reloadThreads();
    before = said;
  };
  // 한 번 읽지 못한 것으로 일하던 터미널을 모른다고 하지 않는다. 그 폴더의 Git 을 바꾸지 못하게 막고 있을 수 있다.
  const stop = keepReading(() => read().catch(() => { if (!stopped && ++failures > 1) store.setState({ terminals: null }); }));
  return () => {
    stopped = true;
    stop();
    store.setState({ terminals: null });
  };
}
