import { useEffect, useRef, useState } from "react";

import { turnsWithOtherWriter, turnsWithTerminal } from "../conversation/transcript";
import { type GitWorktree, threadIdsInWorktreeOf } from "../git/gitGraph";
import { terminalOfOpenThread, turnRuns } from "./claudeTerminals";
import { CLAUDE_HOST } from "./desktopSession";
import { type DesktopState, type DesktopStore, remoteHostStore, useDesktopStore } from "./desktopStore";
import { learnRealFolders, realFolder, type RealFolders, useRealFolders } from "./realFolders";

/** 열린 대화에서 턴이 돈다. 다른 Codex 앱이나 터미널의 Claude 가 돌리는 턴은 기록에 `inProgress` 로 오지 않으므로, 화면이 그리는 것과 같이 본다. */
export const openThreadWorks = (state: DesktopState): boolean =>
  turnsWithOtherWriter(turnsWithTerminal(state.transcript?.turns ?? [], terminalOfOpenThread(state)), state.writerElsewhere).at(-1)?.status === "inProgress";

type OtherTurns = Pick<DesktopState, "elsewhereThreadIds" | "terminals">;

/** Codex 앱이나 터미널의 Claude 가 돌리던 턴이 끝난 대화를, 상태가 바뀔 때마다 앞의 상태와 견주어 찾는다. */
export function watchEndsElsewhere(known: OtherTurns): (now: OtherTurns) => string[] {
  const working = ({ elsewhereThreadIds, terminals }: OtherTurns) => [...elsewhereThreadIds, ...Object.keys(terminals ?? {}).filter((id) => turnRuns(terminals?.[id]))];
  return ({ elsewhereThreadIds, terminals }) => {
    // 터미널의 상태를 읽지 못한 것(null)은 끝난 것이 아니다. 다시 읽으면 마지막으로 안 상태와 견준다.
    const before = known, now = { elsewhereThreadIds, terminals: terminals ?? known.terminals };
    if (before.elsewhereThreadIds === now.elsewhereThreadIds && before.terminals === now.terminals) return [];
    known = now;
    return working(before).filter((id) => !working(now).includes(id));
  };
}

/** 대화를 연 뒤에 턴이 끝난 횟수이다. 다른 앱의 짧은 턴은 두 번 읽는 사이에 끝나서 도는 것을 보지 못한다. 그래서 마지막 턴이 바뀐 것도 센다. */
export function useTurnEnds(useStore: DesktopStore): number {
  const thread = useStore((state) => state.openThreadId);
  const settled = useStore((state) => openThreadWorks(state) ? "" : state.transcript?.turns.at(-1)?.id);
  const last = useRef({ thread, settled });
  const [ends, setEnds] = useState(0);
  useEffect(() => {
    const before = last.current;
    last.current = { thread, settled };
    if (settled && before.thread === thread && before.settled !== undefined && before.settled !== settled) setEnds((count) => count + 1);
  }, [thread, settled]);
  return ends;
}

type Worktrees = readonly Pick<GitWorktree, "path">[] | null;

/**
 * 이 폴더의 작업 트리에서 턴이 돈다. 턴이 도는 동안 에이전트가 파일을 쓴다. 그 사이에 reset 이나 체크아웃을 하면 에이전트의 일이 섞인다.
 * Gateway 는 Desktop 의 턴을 알지 못한다. 그래서 화면이 막는다 (plan 27 §9.3): 이 폴더에서 열린 스레드의 턴과, 같은
 * 작업 트리에 폴더가 있는 다른 스레드의 턴이다. Codex 와 Claude 를 모두 보고, Codex 앱과 터미널의 Claude 가 돌리는 턴도 본다.
 */
function runsIn(store: DesktopState, cwd: string | null, worktrees: Worktrees, known: RealFolders): boolean {
  if (openThreadWorks(store) && store.transcript?.cwd === cwd) return true;
  if (!cwd || !worktrees) return false;
  const runs = (id: string) => store.activeThreadIds.includes(id) || store.elsewhereThreadIds.includes(id) || turnRuns(store.terminals?.[id]);
  const running = store.folders.filter((folder) => folder.threads.some(({ id }) => runs(id)));
  if (running.length === 0) return false;
  // 실제 경로를 아직 모르는 폴더의 턴은 이 작업 트리의 턴일 수 있다. 알 때까지 막는다.
  if ([cwd, ...worktrees.map(({ path }) => path), ...running.map((folder) => folder.cwd)].some((folder) => known[folder] === undefined)) return true;
  const real = (folder: string) => realFolder(known, folder);
  return threadIdsInWorktreeOf(real(cwd), worktrees.map(({ path }) => ({ path: real(path) })), running.map((folder) => ({ ...folder, cwd: real(folder.cwd) }))).some(runs);
}

const foldersToKnow = (cwd: string | null, worktrees: Worktrees, ...lists: readonly DesktopState["folders"][]): string[] =>
  !cwd || !worktrees ? [] : [cwd, ...worktrees.map(({ path }) => path), ...lists.flat().map((folder) => folder.cwd)];

export function useTurnInWorktree(cwd: string | null, worktrees: Worktrees): boolean {
  const known = useRealFolders();
  const useClaudeStore = remoteHostStore(CLAUDE_HOST);
  const folders = useDesktopStore((store) => store.folders), claudeFolders = useClaudeStore((store) => store.folders);
  useEffect(() => { void learnRealFolders(foldersToKnow(cwd, worktrees, folders, claudeFolders)); }, [cwd, worktrees, folders, claudeFolders]);
  const codexRunning = useDesktopStore((store) => runsIn(store, cwd, worktrees, known));
  const claudeRunning = useClaudeStore((store) => runsIn(store, cwd, worktrees, known));
  return codexRunning || claudeRunning;
}

/** 지금 도는가이다. 오래 걸리는 일을 기다린 뒤에 다시 본다. */
export async function turnInWorktree(cwd: string, worktrees: Worktrees): Promise<boolean> {
  const stores = [useDesktopStore, remoteHostStore(CLAUDE_HOST)];
  await learnRealFolders(foldersToKnow(cwd, worktrees, ...stores.map((store) => store.getState().folders)));
  return stores.some((store) => runsIn(store.getState(), cwd, worktrees, useRealFolders.getState()));
}
