// 사이드바와 현황판이 스레드 옆에 그리는 상태이다. 저장소의 값에서 계산한다.
import type { DesktopState, WorkspaceFolder, WorkspaceThread } from "../session/desktopStore";

export type ThreadMark = "approval" | "question" | "running" | "failed" | "unread" | "idle";

export type ThreadMarkSource = Pick<DesktopState, "activeThreadIds" | "unreadThreadIds" | "pendingApprovals"> & { askThreadIds?: readonly string[] };

/** 사용자가 먼저 봐야 하는 것이 앞이다: 승인 대기, 모델의 물음, 진행 중, 실패, 읽지 않음. */
export function threadMark(thread: WorkspaceThread, source: ThreadMarkSource): ThreadMark {
  if (source.pendingApprovals.some((approval) => approval.threadId === thread.id)) return "approval";
  if (source.askThreadIds?.includes(thread.id)) return "question";
  if (source.activeThreadIds.includes(thread.id)) return "running";
  if (thread.failed) return "failed";
  if (source.unreadThreadIds.includes(thread.id)) return "unread";
  return "idle";
}

/** 보관은 표시 상태가 아니라 진행 중인 턴으로 막는다. 승인을 기다리는 턴도 진행 중이다. */
export function archiveBlocked(threadId: string, source: Pick<ThreadMarkSource, "activeThreadIds">): boolean {
  return source.activeThreadIds.includes(threadId);
}

/** 턴 실패는 커널 주의 항목이 알린다 (#2818). 화면은 승인 대기와 모델의 물음만 따로 센다. */
export function needsAttention(mark: ThreadMark): boolean {
  return mark === "approval" || mark === "question";
}

export function folderName(cwd: string): string {
  return cwd.split(/[\\/]/).filter(Boolean).at(-1) ?? cwd;
}

export interface ListedThread extends WorkspaceThread {
  cwd: string;
}

/** 모든 폴더의 스레드를 최근 순서로 놓는다. */
export function allThreads(folders: readonly WorkspaceFolder[]): ListedThread[] {
  return folders.flatMap((folder) => folder.threads.map((thread) => ({ ...thread, cwd: folder.cwd }))).sort((left, right) => right.updatedAt - left.updatedAt);
}

const MINUTE = 60;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** `updatedAt`(Unix 초)에서 지금까지 지난 시간을 짧게 쓴다. */
export function relativeAge(updatedAtSeconds: number, nowMs: number): string {
  const seconds = Math.max(0, Math.floor(nowMs / 1000) - updatedAtSeconds);
  if (seconds < MINUTE) return "방금";
  if (seconds < HOUR) return `${Math.floor(seconds / MINUTE)}분`;
  if (seconds < DAY) return `${Math.floor(seconds / HOUR)}시간`;
  return `${Math.floor(seconds / DAY)}일`;
}
