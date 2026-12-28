import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { watchCommands, whenTerminalSettles } from "./terminalSettled";

const heard: boolean[] = [];
beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("window", new EventTarget());
  heard.length = 0;
  whenTerminalSettles((first) => heard.push(first));
});
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

it("tells when the output of a command becomes quiet, and not while the person types", () => {
  const watch = watchCommands();
  watch.output();
  vi.advanceTimersByTime(2_000);
  expect(heard).toEqual([]);
  watch.input("git push\r");
  watch.output();
  vi.advanceTimersByTime(500);
  watch.output();
  vi.advanceTimersByTime(999);
  expect(heard).toEqual([]);
  vi.advanceTimersByTime(1);
  // 이어지는 출력도 알린다. xterm 의 대답은 입력이 아니다.
  watch.input("\x1b[?1;2c");
  watch.output();
  vi.advanceTimersByTime(1_000);
  expect(heard).toEqual([true, false]);
  watch.input("l");
  watch.output();
  vi.advanceTimersByTime(2_000);
  expect(heard).toHaveLength(2);
});

it("still tells the end of a command when the person already types the next one", () => {
  const watch = watchCommands();
  watch.input("git commit\r");
  watch.output();
  vi.advanceTimersByTime(500);
  watch.input("g");
  watch.output();
  vi.advanceTimersByTime(500);
  expect(heard).toEqual([true]);
  vi.advanceTimersByTime(5_000);
  expect(heard).toEqual([true]);
});

it("stops with the terminal and after ten minutes", () => {
  const watch = watchCommands();
  watch.input("\r");
  watch.output();
  watch.stop();
  vi.advanceTimersByTime(11 * 60_000);
  watch.output();
  vi.advanceTimersByTime(2_000);
  expect(heard).toEqual([]);
});
