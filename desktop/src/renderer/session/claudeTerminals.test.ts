import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { terminalStates, watchClaudeTerminals } from "./claudeTerminals";
import { useDesktopStore } from "./desktopStore";

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

it("reads the states that Claude Code writes", () => {
  const entries = [["busy", null], ["shell", null], ["idle", null], ["waiting", "permission prompt"], ["waiting", "input needed"], ["waiting", "dialog open"], ["later", null]];
  expect(Object.values(terminalStates({ akraTerminals: entries.map(([status, waitingFor], index) => ({ threadId: `t${index}`, status, waitingFor })) })))
    .toEqual(["running", "running", "open", "approval", "question", "open", "open"]);
  expect(terminalStates({ data: ["t1"] })).toEqual({});
});

it("reads the list again when a new conversation starts and when a turn ends, and stops cleanly", async () => {
  useDesktopStore.setState({ terminals: {}, folders: [{ cwd: "/w", threads: [{ id: "known", title: "k", updatedAt: 1, branch: null, failed: false }] }] });
  let answer: unknown = [];
  const reloadThreads = vi.fn(async () => undefined);
  const say = async (...entries: [string, string][]) => {
    answer = { akraTerminals: entries.map(([threadId, status]) => ({ threadId, status, waitingFor: null })) };
    await vi.advanceTimersByTimeAsync(5_000);
    return [useDesktopStore.getState().terminals, reloadThreads.mock.calls.length];
  };
  const stop = watchClaudeTerminals(useDesktopStore, () => ({ readLoaded: async () => { if (answer === null) throw new Error("gone"); return answer; }, reloadThreads }));
  expect(await say(["known", "busy"])).toEqual([{ known: "running" }, 0]);
  expect(await say(["known", "idle"])).toEqual([{ known: "open" }, 1]);
  // 첫 글을 보내기 전의 세션은 대화가 아니다.
  expect(await say(["known", "idle"], ["new", "idle"])).toEqual([{ known: "open", new: "open" }, 1]);
  // 목록에 끝내 나오지 않는 대화를 5초마다 찾지 않는다.
  expect(await say(["new", "busy"])).toEqual([{ new: "running" }, 2]);
  expect(await say(["new", "busy"])).toEqual([{ new: "running" }, 2]);
  expect(await say()).toEqual([{}, 3]);
  await say(["known", "busy"]);
  answer = null;
  await vi.advanceTimersByTimeAsync(5_000);
  expect(useDesktopStore.getState().terminals).toEqual({});
  expect((await say(["known", "busy"]))[0]).toEqual({ known: "running" });
  stop();
  expect(useDesktopStore.getState().terminals).toEqual({});
  expect((await say(["known", "busy"]))[0]).toEqual({});
});
