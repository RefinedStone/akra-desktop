import { isTurnInProgress, runsElsewhere } from "../conversation/transcript";
import { type GitWorktree, threadIdsInWorktreeOf } from "../git/gitGraph";
import { terminalOfOpenThread } from "./claudeTerminals";
import { CLAUDE_HOST } from "./desktopSession";
import { type DesktopState, remoteHostStore, useDesktopStore } from "./desktopStore";

/** 열린 대화에서 턴이 돈다. 다른 Codex 앱이나 터미널의 Claude 가 돌리는 턴은 기록에 `inProgress` 로 오지 않는다. */
export const openThreadWorks = (state: DesktopState): boolean => isTurnInProgress(state.transcript)
  || (state.writerElsewhere && runsElsewhere(state.transcript?.turns.at(-1))) || (terminalOfOpenThread(state) ?? "open") !== "open";

type Worktrees = readonly Pick<GitWorktree, "path">[] | null;

/**
 * 이 폴더의 작업 트리에서 턴이 돈다. 턴이 도는 동안 에이전트가 파일을 쓴다. 그 사이에 reset 이나 체크아웃을 하면 에이전트의 일이 섞인다.
 * Gateway 는 Desktop 의 턴을 알지 못한다. 그래서 화면이 막는다 (plan 27 §9.3): 이 폴더에서 열린 스레드의 턴과, 같은
 * 작업 트리에 폴더가 있는 다른 스레드의 턴이다. Codex 와 Claude 를 모두 보고, Codex 앱이 돌리는 턴도 본다.
 */
function runsIn(store: DesktopState, cwd: string | null, worktrees: Worktrees): boolean {
  if (isTurnInProgress(store.transcript) && store.transcript?.cwd === cwd) return true;
  if (!cwd || !worktrees) return false;
  const neighbours = threadIdsInWorktreeOf(cwd, worktrees, store.folders);
  return [...store.activeThreadIds, ...store.elsewhereThreadIds].some((id) => neighbours.includes(id));
}

export function useTurnInWorktree(cwd: string | null, worktrees: Worktrees): boolean {
  const codexRunning = useDesktopStore((store) => runsIn(store, cwd, worktrees));
  const claudeRunning = remoteHostStore(CLAUDE_HOST)((store) => runsIn(store, cwd, worktrees));
  return codexRunning || claudeRunning;
}

/** 지금 도는가이다. 오래 걸리는 일을 기다린 뒤에 다시 본다. */
export function turnInWorktree(cwd: string, worktrees: Worktrees): boolean {
  return [useDesktopStore, remoteHostStore(CLAUDE_HOST)].some((store) => runsIn(store.getState(), cwd, worktrees));
}
