import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { terminalStates, watchClaudeTerminals } from "./claudeTerminals";
import { useDesktopStore } from "./desktopStore";

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

it("reads the states that Claude Code writes", () => {
  const entries = [["busy", null], ["shell", null], ["idle", null], ["waiting", "permission prompt"], ["waiting", "input needed"], ["waiting", "dialog open"], ["later", null],
    ["waiting", "sandbox request"], ["waiting", "worker request"], ["waiting", "goal proposal"], ["waiting", "later"]];
  expect(Object.values(terminalStates({ akraTerminals: entries.map(([status, waitingFor], index) => ({ threadId: `t${index}`, status, waitingFor })) })))
    .toEqual(["running", "running", "open", "approval", "question", "open", "open", "approval", "approval", "question", "open"]);
  expect(terminalStates({ data: ["t1"] })).toEqual({});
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
  const stop = watchClaudeTerminals(useDesktopStore, () => ({ readLoaded: async () => { if (answer === null) throw new Error("gone"); return answer; }, readNewTurns, reloadThreads }));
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
  // 한 번 읽지 못한 사이에 끝난 턴이다.
  await say(["known", "busy", 6]);
  const reloads = reloadThreads.mock.calls.length;
  await fail();
  expect(useDesktopStore.getState().terminals).toEqual({});
  expect(await say(["known", "idle", 7])).toEqual([{ known: "open" }, reloads + 1]);
  stop();
  expect(useDesktopStore.getState().terminals).toEqual({});
  expect((await say(["known", "busy", 8]))[0]).toEqual({});
});

it("drops an answer that comes after the stop", async () => {
  useDesktopStore.setState({ terminals: {} });
  let answer!: (value: unknown) => void;
  const stop = watchClaudeTerminals(useDesktopStore, () => ({ readLoaded: () => new Promise((resolve) => { answer = resolve; }), readNewTurns: async () => undefined, reloadThreads: async () => undefined }));
  stop();
  answer({ akraTerminals: [{ threadId: "late", status: "busy" }] });
  await vi.advanceTimersByTimeAsync(10_000);
  expect(useDesktopStore.getState().terminals).toEqual({});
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
    readNewTurns: async () => { statesAtRead.push(useDesktopStore.getState().terminals.open); } }));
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
