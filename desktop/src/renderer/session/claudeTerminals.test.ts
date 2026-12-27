import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { takesWords, terminalStates, terminalWaits, watchClaudeTerminals } from "./claudeTerminals";
import { useDesktopStore } from "./desktopStore";

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

it("reads the states that Claude Code writes", () => {
  const entries = [["busy", null], ["shell", null], ["idle", null], ["waiting", "permission prompt"], ["waiting", "input needed"], ["waiting", "dialog open"], ["later", null],
    ["waiting", "sandbox request"], ["waiting", "worker request"], ["waiting", "goal proposal"], ["waiting", "later"]];
  expect(Object.values(terminalStates({ akraTerminals: entries.map(([status, waitingFor], index) => ({ threadId: `t${index}`, status, waitingFor })) })))
    .toEqual(["running", "running", "open", "approval", "question", "open", "open", "approval", "approval", "question", "open"]);
  expect(terminalStates({ data: ["t1"] })).toEqual({});
  // 막 시작한 Claude Code 는 폴더를 믿는지 묻는 동안 상태를 적지 않는다. 그때 넣은 글은 사라진다.
  const takes = [undefined, "waiting", "idle", "busy", "shell"].map((status) => takesWords({ akraTerminals: [{ threadId: "t", status }] }, "t"));
  expect([...takes, takesWords({ akraTerminals: [] }, "t")]).toEqual([false, false, true, true, true, false]);
});

it("reads the list again when a new conversation starts and when a turn ends, and stops cleanly", async () => {
  useDesktopStore.setState({ terminals: {}, folders: [{ cwd: "/w", threads: [{ id: "known", title: "k", updatedAt: 1, branch: null, failed: false }] }] });
  let answer: unknown = [];
  const reloadThreads = vi.fn(async () => undefined);
  const readNewTurns = vi.fn(async () => undefined);
  const say = async (...entries: [string, string, number | null][]) => {
    answer = { akraTerminals: entries.map(([threadId, status, recordedAtMs]) => ({ threadId, status, waitingFor: null, recordedAtMs })) };
    await vi.advanceTimersByTimeAsync(5_000);
    return [useDesktopStore.getState().terminals, reloadThreads.mock.calls.length];
  };
  const fail = async () => { answer = null; await vi.advanceTimersByTimeAsync(5_000); };
  const stop = watchClaudeTerminals(useDesktopStore, () => ({ readLoaded: async () => { if (answer === null) throw new Error("gone"); return answer; }, readNewTurns, reloadThreads }), () => undefined);
  expect(await say(["known", "busy", 1])).toEqual([{ known: "running" }, 0]);
  expect(await say(["known", "busy", 2])).toEqual([{ known: "running" }, 0]);
  expect(await say(["known", "idle", 3])).toEqual([{ known: "open" }, 1]);
  expect(await say(["known", "idle", 3])).toEqual([{ known: "open" }, 1]);
  // 5초 안에 시작하고 끝난 턴이다.
  expect(await say(["known", "idle", 4])).toEqual([{ known: "open" }, 2]);
  // 첫 글을 보내기 전의 세션은 대화가 아니다. 첫 턴이 5초 안에 끝나도 목록에 온다.
  expect(await say(["known", "idle", 4], ["new", "idle", null])).toEqual([{ known: "open", new: "open" }, 2]);
  expect(await say(["known", "idle", 4], ["new", "idle", 5])).toEqual([{ known: "open", new: "open" }, 3]);
  // 목록에 끝내 나오지 않는 대화를 5초마다 찾지 않는다.
  expect(await say(["known", "idle", 4], ["new", "idle", 5])).toEqual([{ known: "open", new: "open" }, 3]);
  // 세션 파일을 쓰는 동안 한 번 빠져도 일하고 있다. 두 번 이어서 빠지면 닫은 것이다.
  await say(["known", "busy", 6]);
  expect((await say())[0]).toEqual({ known: "running" });
  expect((await say())[0]).toEqual({});
  // 한 번 읽지 못한 사이에 끝난 턴이다.
  await say(["known", "busy", 6]);
  const reloads = reloadThreads.mock.calls.length;
  await fail();
  expect(useDesktopStore.getState().terminals).toMatchObject({ known: "running" });
  await fail();
  expect(useDesktopStore.getState().terminals).toBeNull();
  expect(await say(["known", "idle", 7])).toEqual([{ known: "open" }, reloads + 1]);
  stop();
  expect(useDesktopStore.getState().terminals).toBeNull();
  expect((await say(["known", "busy", 8]))[0]).toBeNull();
});

it("waits for the person when only a background command is left for a quarter of an hour", async () => {
  const minute = 60_000, start = Date.now();
  useDesktopStore.setState({ terminals: {}, folders: [], unreadThreadIds: [], receiptUnreadIds: [] });
  let terminals: object[] = [];
  const tell = vi.fn(), reloadThreads = vi.fn(async () => undefined);
  const stop = watchClaudeTerminals(useDesktopStore, () => ({ readLoaded: async () => ({ akraTerminals: terminals }), readNewTurns: async () => undefined, reloadThreads }), tell);
  /** 앞의 것은 3분, 뒤의 것은 5초 걸린 턴이다. */
  const both = (status: string, at: number) => { terminals = [["long", 3 * minute], ["short", 5_000]].map(([threadId, took]) => ({ threadId, status, statusAtMs: at, promptedAtMs: at - Number(took) })); };
  both("busy", start);
  await vi.advanceTimersByTimeAsync(2 * minute);
  const answered = start + 2 * minute;
  both("shell", answered);
  await vi.advanceTimersByTimeAsync(14 * minute);
  // 대개 명령이 끝나면 이어서 일한다. 목록의 요약은 답이 온 때에 다시 읽는다.
  expect([useDesktopStore.getState().terminals, tell.mock.calls, reloadThreads.mock.calls.length]).toEqual([{ long: "running", short: "running" }, [], 1]);
  await vi.advanceTimersByTimeAsync(3 * minute);
  expect(useDesktopStore.getState().terminals).toEqual({ long: "shell", short: "shell" });
  expect([tell.mock.calls, useDesktopStore.getState().unreadThreadIds]).toEqual([[["long", "finished"]], ["long"]]);
  // 명령만 끝났다. 같은 답을 두 번 알리지 않는다.
  both("idle", Date.now());
  await vi.advanceTimersByTimeAsync(3 * minute);
  expect(tell).toHaveBeenCalledTimes(1);
  stop();
  useDesktopStore.setState({ unreadThreadIds: [], receiptUnreadIds: [] });
});

it("tells an answer with a running command after a restart, but not one that the person saw here", async () => {
  const minute = 60_000, stored = new Map<string, string>([["akra.desktop.terminals-seen", "{}"]]);
  vi.stubGlobal("localStorage", { getItem: (key: string) => stored.get(key) ?? null, setItem: (key: string, value: string) => void stored.set(key, value) });
  useDesktopStore.setState({ terminals: {}, folders: [], unreadThreadIds: [], receiptUnreadIds: [], openThreadId: null });
  const answered = Date.now() + 2 * minute;
  const at = (threadId: string, status: string) => ({ threadId, status, statusAtMs: status === "busy" ? answered - 2 * minute : answered, promptedAtMs: answered - 2 * minute, recordedAtMs: status === "busy" ? answered - minute : answered });
  let status = "busy";
  const tell = vi.fn();
  const start = () => watchClaudeTerminals(useDesktopStore, () => ({ readLoaded: async () => ({ akraTerminals: ["left", "seen"].map((id) => at(id, status)) }), readNewTurns: async () => undefined, reloadThreads: async () => undefined }), tell);
  const unread = () => useDesktopStore.getState().unreadThreadIds;
  let stop = start();
  await vi.advanceTimersByTimeAsync(2 * minute);
  status = "shell";
  // 답이 온 뒤에 하나만 열어 보고 앱을 끈다.
  useDesktopStore.setState({ openThreadId: "seen" });
  await vi.advanceTimersByTimeAsync(minute);
  useDesktopStore.setState({ openThreadId: null });
  await vi.advanceTimersByTimeAsync(minute);
  stop();
  const closed = new Map(stored);
  // 15분이 되기 전에 다시 켰다.
  stop = start();
  await vi.advanceTimersByTimeAsync(20 * minute);
  expect([tell.mock.calls, unread()]).toEqual([[["left", "finished"]], ["left"]]);
  stop();
  // 15분이 지난 뒤에 켰다. 그 답을 읽은 뒤에는 다시 켜도 말하지 않는다.
  tell.mockClear();
  closed.forEach((value, key) => stored.set(key, value));
  for (const expected of [["left"], []]) {
    useDesktopStore.setState({ terminals: {}, unreadThreadIds: [], receiptUnreadIds: [] });
    stop = start();
    await vi.advanceTimersByTimeAsync(3 * minute);
    expect([tell.mock.calls, unread()]).toEqual([[], expected]);
    stop();
  }
  vi.unstubAllGlobals();
});

it("drops an answer that comes after the stop", async () => {
  useDesktopStore.setState({ terminals: {} });
  let answer!: (value: unknown) => void;
  const stop = watchClaudeTerminals(useDesktopStore, () => ({ readLoaded: () => new Promise((resolve) => { answer = resolve; }), readNewTurns: async () => undefined, reloadThreads: async () => undefined }), () => undefined);
  stop();
  answer({ akraTerminals: [{ threadId: "late", status: "busy" }] });
  await vi.advanceTimersByTimeAsync(10_000);
  expect(useDesktopStore.getState().terminals).toBeNull();
});

it("reads the words of the open conversation when its record changes", async () => {
  useDesktopStore.setState({ terminals: {}, folders: [], openThreadId: "open" });
  let answer: unknown = { akraTerminals: [{ threadId: "open", status: "idle", recordedAtMs: 1 }] };
  const statesAtRead: unknown[] = [];
  const say = async (...entries: [string, string, number][]) => {
    answer = { akraTerminals: entries.map(([threadId, status, recordedAtMs]) => ({ threadId, status, recordedAtMs })) };
    await vi.advanceTimersByTimeAsync(5_000);
    return statesAtRead.length;
  };
  const stop = watchClaudeTerminals(useDesktopStore, () => ({ readLoaded: async () => answer, reloadThreads: async () => undefined,
    readNewTurns: async () => { statesAtRead.push(useDesktopStore.getState().terminals?.open); } }), () => undefined);
  // 대화를 방금 읽었으므로 처음에는 다시 읽지 않는다.
  expect(await say(["open", "idle", 1], ["other", "idle", 1])).toBe(0);
  expect(await say(["open", "idle", 1], ["other", "busy", 2])).toBe(0);
  expect(await say(["open", "busy", 2])).toBe(1);
  expect(await say(["open", "busy", 2])).toBe(1);
  expect(await say(["open", "busy", 3])).toBe(2);
  // 터미널을 끝내기 바로 앞에 쓴 글도 온다.
  expect(await say()).toBe(3);
  // 글이 상태보다 먼저 온다. 아니면 앞의 턴이 잠깐 일하는 것으로 보인다.
  expect(statesAtRead).toEqual(["open", "running", "running"]);
  stop();
  useDesktopStore.setState({ openThreadId: null });
});

it("marks at the start what happened while the app was closed", async () => {
  const closedAt = 1_000_000, long = 90_000;
  const stored = new Map<string, string>();
  vi.stubGlobal("localStorage", { getItem: (key: string) => stored.get(key) ?? null, setItem: (key: string, value: string) => void stored.set(key, value) });
  type Entry = { threadId: string; status: string; promptedAtMs: number; statusAtMs: number; recordedAtMs: number };
  const entry = (threadId: string, status: string, promptedAtMs: number, statusAtMs: number, recordedAtMs = statusAtMs): Entry => ({ threadId, status, promptedAtMs, statusAtMs, recordedAtMs });
  /** 켜고, 답을 차례로 읽고, 끈다. */
  const run = async (unread: string[], ...answers: Entry[][]) => {
    useDesktopStore.setState({ terminals: {}, folders: [], unreadThreadIds: ["mine", ...unread], receiptUnreadIds: unread });
    const tell = vi.fn();
    let read = 0;
    const stop = watchClaudeTerminals(useDesktopStore, () => ({ readLoaded: async () => ({ akraTerminals: answers[Math.min(read++, answers.length - 1)] }), readNewTurns: async () => undefined,
      reloadThreads: async () => undefined }), tell);
    await vi.advanceTimersByTimeAsync(5_000 * answers.length - 1_000);
    stop();
    expect(tell).not.toHaveBeenCalled();
    return useDesktopStore.getState().unreadThreadIds;
  };
  const names = ["ended", "short", "old", "menu", "answered", "again", "busy"];
  const earlier = names.map((id) => id === "ended" ? entry(id, "busy", closedAt - 1_000, closedAt - 1_000) : entry(id, "idle", closedAt - 2 * long, closedAt - 1_000));
  // 처음 켰을 때에는 그 전의 답을 말하지 않는다.
  expect(await run([], earlier)).toEqual(["mine"]);
  const later = [
    entry("ended", "idle", closedAt - 1_000, closedAt + long), entry("short", "idle", closedAt + 1_000, closedAt + 5_000), earlier[2]!,
    // 닫은 메뉴는 턴이 아니다. 답한 대화와, 답한 뒤에 다시 긴 답이 온 대화이다.
    entry("menu", "idle", closedAt - 2 * long, closedAt + long, closedAt - 1_000), entry("answered", "idle", closedAt + 1_000, closedAt + 5_000),
    entry("again", "idle", closedAt + 1_000, closedAt + 1_000 + long), entry("busy", "busy", closedAt + 1_000, closedAt + 1_000),
    entry("new", "idle", closedAt + 1_000, closedAt + 1_000 + long)];
  const before = new Map(stored);
  expect(await run(["answered", "again", "busy", "old"], later)).toEqual(["mine", "again", "old", "ended", "new"]);
  // 본 것은 다시 켜도 같은 답이다. 그 사이에 읽었으면 표시가 돌아오지 않는다.
  expect(await run([], later)).toEqual(["mine"]);
  // Claude 가 세션 파일을 쓰는 동안 처음 읽었다. 빠진 터미널은 다음에 볼 때 견준다.
  stored.clear();
  before.forEach((value, key) => stored.set(key, value));
  expect(await run(["answered"], [], later.slice(0, 2), later)).toEqual(["mine", "ended", "again", "new"]);
  // 켜져 있는 동안 끝난 답을 읽고 곧바로 껐다.
  stored.clear();
  const live = [entry("live", "busy", closedAt, closedAt)], done = [entry("live", "idle", closedAt, closedAt + long)];
  expect(await run([], live, done)).toEqual(["mine"]);
  expect(await run([], done)).toEqual(["mine"]);
  // 기록은 상태보다 늦게 쓰일 수 있다. 그 뒤에 메뉴만 닫았거나 요약만 왔으면 새 답이 아니다.
  const read = (statusAtMs: number, recordedAtMs: number) => [entry("live", "idle", closedAt, closedAt + long + statusAtMs, closedAt + long + recordedAtMs)];
  expect(await run([], read(0, 100))).toEqual(["mine"]);
  expect(await run([], read(5_000, 100))).toEqual(["mine"]);
  expect(await run([], read(5_000, 9_000))).toEqual(["mine"]);
  // 사람의 글 없이 백그라운드 작업이 시작한 턴의 답이다. 짧아도 사람이 떠난 뒤에 왔다.
  expect(await run([], read(99_000, 99_000))).toEqual(["mine", "live"]);
  vi.unstubAllGlobals();
});

it("tells the app about a long turn that ended and has no answer", async () => {
  useDesktopStore.setState({ terminals: {}, folders: [], unreadThreadIds: [], receiptUnreadIds: [] });
  let status = "busy", promptedAtMs = 1, open = true;
  const tell = vi.fn();
  const stop = watchClaudeTerminals(useDesktopStore, () => ({ readLoaded: async () => ({ akraTerminals: open ? [{ threadId: "t", status, promptedAtMs }] : [] }), readNewTurns: async () => undefined, reloadThreads: async () => undefined }), tell);
  await vi.advanceTimersByTimeAsync(90_000);
  status = "idle";
  await vi.advanceTimersByTimeAsync(55_000);
  expect(tell).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(60_000);
  expect(tell.mock.calls).toEqual([["t", "finished"]]);
  const unread = () => useDesktopStore.getState().unreadThreadIds;
  expect(unread()).toEqual(["t"]);
  // 백그라운드 작업이 시작한 턴은 사람이 읽었다는 뜻이 아니다.
  status = "busy";
  await vi.advanceTimersByTimeAsync(10_000);
  expect(unread()).toEqual(["t"]);
  promptedAtMs = 2;
  await vi.advanceTimersByTimeAsync(10_000);
  expect(unread()).toEqual([]);
  // 터미널을 닫아도 읽은 것이다. 파일을 쓰는 동안 한 번 빠진 것은 닫은 것이 아니다.
  useDesktopStore.getState().syncUnread(["t"], []);
  open = false;
  await vi.advanceTimersByTimeAsync(5_000);
  open = true;
  await vi.advanceTimersByTimeAsync(10_000);
  expect(unread()).toEqual(["t"]);
  open = false;
  await vi.advanceTimersByTimeAsync(10_000);
  expect(unread()).toEqual([]);
  // 사람이 붙인 표시는 긴 턴이 끝나도 사람의 것이다.
  open = true;
  await vi.advanceTimersByTimeAsync(70_000);
  useDesktopStore.getState().markThreadUnread("t");
  status = "idle";
  await vi.advanceTimersByTimeAsync(70_000);
  expect(tell).toHaveBeenCalledTimes(2);
  promptedAtMs = 3;
  await vi.advanceTimersByTimeAsync(10_000);
  expect(unread()).toEqual(["t"]);
  useDesktopStore.setState({ unreadThreadIds: [], receiptUnreadIds: [] });
  stop();
});

it("tells once when a terminal waits for a minute", () => {
  const waits = terminalWaits();
  const written = { running: ["busy"], open: ["idle"], approval: ["waiting", "permission prompt"], question: ["waiting", "input needed"] };
  const at = (seconds: number, state?: keyof typeof written, statusAtMs?: number) =>
    waits(state ? [{ threadId: "t", status: written[state][0], waitingFor: written[state][1], statusAtMs }] : [], seconds * 1000).map(([, wait]) => wait);
  // 처음부터 쉬는 세션은 무엇을 했는지 모른다.
  expect([at(0, "open"), at(120, "open")]).toEqual([[], []]);
  // 사람이 곧 답하면 알리지 않는다.
  expect([at(130, "running"), at(200, "approval"), at(255, "running")]).toEqual([[], [], []]);
  expect([at(300, "question"), at(359, "question"), at(360, "question"), at(500, "question")]).toEqual([[], [], ["question"], []]);
  // 물음이 있던 턴도 한 턴이다. 끝난 뒤 1분이다.
  expect([at(510, "running"), at(520, "open"), at(579, "open"), at(580, "open"), at(900, "open")]).toEqual([[], [], [], ["finished"], []]);
  // 짧은 턴 뒤에는 사람이 아직 그 터미널에 있다.
  expect([at(910, "running"), at(960, "open"), at(1100, "open")]).toEqual([[], [], []]);
  // 긴 턴이 끝난 뒤, 두 번 읽는 사이에 짧은 턴이 끝났다. 사람이 이미 답했다.
  expect([at(1110, "running", 1), at(1200, "open", 2), at(1255, "open", 3), at(1260, "open", 3), at(1400, "open", 3)]).toEqual([[], [], [], [], []]);
  // 답한 뒤 곧 온 다음 물음은 새로 기다린다.
  expect([at(1410, "question", 4), at(1470, "question", 4), at(1475, "question", 5), at(1535, "question", 5)]).toEqual([[], ["question"], [], ["question"]]);
  // 터미널을 끝내면 기다리는 것도 끝난다.
  expect([at(1610, "running"), at(1800, "open"), at(1810), at(1820, "open"), at(2000, "open")]).toEqual([[], [], [], [], []]);
});
