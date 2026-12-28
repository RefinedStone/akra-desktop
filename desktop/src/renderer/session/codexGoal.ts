// 열린 대화의 Codex 목표이다. 켜진 동안에는 턴이 끝날 때마다 Codex 가 스스로 다음 턴을 시작한다. ChatGPT 대화의 목표(`goal/*`)와 다르다.
import { create } from "zustand";

import type { ThreadGoal } from "../../shared/protocol/generated/v2/ThreadGoal";
import type { ThreadGoalUpdatedNotification } from "../../shared/protocol/generated/v2/ThreadGoalUpdatedNotification";

export const useCodexGoal = create<{ threadId: string | null; goal: ThreadGoal | null }>(() => ({ threadId: null, goal: null }));

export function showCodexGoal(threadId: string, goal: ThreadGoal | null): void {
  useCodexGoal.setState({ threadId, goal });
}

/** 목표가 바뀐 알림이면 열린 대화의 것을 바꾸고 true 를 준다. */
export function applyCodexGoal(openThreadId: string | null, method: string, params: unknown): boolean {
  if (method !== "thread/goal/updated" && method !== "thread/goal/cleared") return false;
  const { threadId, goal } = params as Partial<ThreadGoalUpdatedNotification>;
  if (threadId && threadId === openThreadId) showCodexGoal(threadId, goal ?? null);
  return true;
}
