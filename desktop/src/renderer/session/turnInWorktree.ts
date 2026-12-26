import { isTurnInProgress } from "../conversation/transcript";
import { type GitWorktree, threadIdsInWorktreeOf } from "../git/gitGraph";
import { CLAUDE_HOST } from "./desktopSession";
import { type DesktopState, remoteHostStore, useDesktopStore } from "./desktopStore";

/**
 * 이 폴더의 작업 트리에서 턴이 돈다. 턴이 도는 동안 에이전트가 파일을 쓴다. 그 사이에 reset 이나 체크아웃을 하면 에이전트의 일이 섞인다.
 * Gateway 는 Desktop 의 턴을 알지 못한다. 그래서 화면이 막는다 (plan 27 §9.3): 이 폴더에서 열린 스레드의 턴과, 같은
 * 작업 트리에 폴더가 있는 다른 스레드의 턴이다. Codex 와 Claude 를 모두 본다.
 */
export function useTurnInWorktree(cwd: string | null, worktrees: readonly Pick<GitWorktree, "path">[] | null): boolean {
  const runsHere = (store: DesktopState) => {
    if (isTurnInProgress(store.transcript) && store.transcript?.cwd === cwd) return true;
    if (!cwd || !worktrees) return false;
    const neighbours = threadIdsInWorktreeOf(cwd, worktrees, store.folders);
    return store.activeThreadIds.some((id) => neighbours.includes(id));
  };
  const codexRunning = useDesktopStore(runsHere);
  const claudeRunning = remoteHostStore(CLAUDE_HOST)(runsHere);
  return codexRunning || claudeRunning;
}
