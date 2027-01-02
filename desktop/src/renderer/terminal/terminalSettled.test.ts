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

it("tells when the output of a command becomes quiet", () => {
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
  // 이어지는 출력도 알린다.
  watch.output();
  vi.advanceTimersByTime(1_000);
  expect(heard).toEqual([true, false]);
});

it("still tells the end of a command when the person already types the next one", () => {
  const watch = watchCommands();
  watch.input("git push\r");
  watch.input("g");
  watch.output();
  vi.advanceTimersByTime(1_000);
  expect(heard).toEqual([true]);
  watch.input("i");
  vi.advanceTimersByTime(5_000);
  // push 가 이제 끝났다.
  watch.output();
  vi.advanceTimersByTime(1_000);
  expect(heard).toEqual([true, false]);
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
