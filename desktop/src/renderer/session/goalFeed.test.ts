import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { DesktopSession } from "./desktopSession";
import type { Goal } from "./goalControl";
import { changeGoal, observeGoals, useGoalFeed } from "./goalFeed";

// The real store reads the screen theme. The feed uses only its messages.
vi.mock("./uiStore", () => ({ toast: vi.fn() }));

let stop: (() => void) | undefined;
beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { stop?.(); stop = undefined; vi.useRealTimers(); });

function held() {
  let release!: (goals: Goal[]) => void;
  const goals = new Promise<Goal[]>(resolve => { release = resolve; });
  return { goals, release };
}

/** 목표 목록을 주는 Gateway 접속이다. `announces` 가 false 이면 이전 Gateway 이다. */
async function observe(announces: boolean, shown = true) {
  const listeners = new Set<() => void>();
  const goalControl = vi.fn(async (_: { action: string }): Promise<Goal[]> => []);
  const session = {
    goalControl,
    announcesGoalChanges: async () => announces,
    onGoalsChanged: (listener: () => void) => (listeners.add(listener), () => listeners.delete(listener)),
  } as unknown as DesktopSession;
  stop = observeGoals(session, () => shown);
  await vi.advanceTimersByTimeAsync(0);
  expect(goalControl).toHaveBeenCalledTimes(1);
  return { session, goalControl, changed: () => listeners.forEach(listener => listener()), listeners };
}

test("a change announced by the Gateway is read at once, and quiet goals are read rarely", async () => {
  const { goalControl, changed } = await observe(true);
  await vi.advanceTimersByTimeAsync(10_000);
  const quiet = goalControl.mock.calls.length;
  expect(quiet).toBeLessThanOrEqual(2);
  changed();
  expect(goalControl).toHaveBeenCalledTimes(quiet + 1);
  // A lost notification is found by the safety period.
  await vi.advanceTimersByTimeAsync(15_000);
  expect(goalControl).toHaveBeenCalledTimes(quiet + 2);
});

test("an older Gateway without announcements keeps the period of the screen", async () => {
  const shown = await observe(false);
  await vi.advanceTimersByTimeAsync(12_000);
  expect(shown.goalControl).toHaveBeenCalledTimes(4);
  stop?.();
  const hidden = await observe(false, false);
  await vi.advanceTimersByTimeAsync(14_000);
  expect(hidden.goalControl).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(1_000);
  expect(hidden.goalControl).toHaveBeenCalledTimes(2);
});

test("changes during a read cause one more read, not one for each", async () => {
  const { goalControl, changed } = await observe(true);
  const read = held();
  goalControl.mockReturnValueOnce(read.goals);
  changed();
  changed();
  changed();
  expect(goalControl).toHaveBeenCalledTimes(2);
  read.release([]);
  await vi.advanceTimersByTimeAsync(0);
  expect(goalControl).toHaveBeenCalledTimes(3);
});

test("a change during an own command is read after its answer", async () => {
  const { session, goalControl, changed } = await observe(true);
  const answer = held();
  goalControl.mockReturnValueOnce(answer.goals);
  const command = changeGoal(session, { action: "pause", id: "goal", revision: 1 });
  changed();
  await vi.advanceTimersByTimeAsync(0);
  expect(goalControl).toHaveBeenCalledTimes(2);
  answer.release([]);
  await command;
  expect(goalControl).toHaveBeenCalledTimes(3);
  expect(goalControl).toHaveBeenLastCalledWith({ action: "list" });
});

test("a failed read is tried again soon, also when the Gateway announces changes", async () => {
  const { goalControl, changed } = await observe(true);
  goalControl.mockRejectedValueOnce(new Error("모의 연결 끊김"));
  changed();
  await vi.advanceTimersByTimeAsync(0);
  expect(useGoalFeed.getState().offline).toBe("모의 연결 끊김");
  await vi.advanceTimersByTimeAsync(4_000);
  expect(useGoalFeed.getState().offline).toBe("");
});

test("a closed feed no longer listens or reads", async () => {
  const { goalControl, changed, listeners } = await observe(true);
  stop?.();
  changed();
  await vi.advanceTimersByTimeAsync(60_000);
  expect(listeners.size).toBe(0);
  expect(goalControl).toHaveBeenCalledTimes(1);
});
