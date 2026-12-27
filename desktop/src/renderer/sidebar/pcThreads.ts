// 이 PC 에서 하는 대화이다: Codex 의 것과, 사용자가 켰으면 Claude Code 의 것이다. 할 일을 셀 때는 둘을 한 목록으로 본다.
import { useMemo } from "react";
import { CLAUDE_HOST } from "../session/desktopSession";
import { type DesktopState, remoteHostKey, remoteHostStore, useDesktopStore, type WorkspaceFolder } from "../session/desktopStore";
import { shownRemoteHosts, useUiStore } from "../session/uiStore";
import { useThreadMarks } from "./threadMarks";
import type { ThreadMarkSource } from "./threadStatus";

interface Threads { folders: readonly WorkspaceFolder[]; marks: ThreadMarkSource }
/** `claudeUnknown` 이면 켠 Claude Code 의 대화를 아직 읽지 못했다. 할 일이 없다고 말하지 않는다. */
export type PcThreads = Threads & { claudeUnknown: boolean };

const claudeShownIn = ({ remoteAgents, remoteWriteHosts }: { remoteAgents: boolean; remoteWriteHosts: readonly string[] }, hosts: string) =>
  shownRemoteHosts(remoteAgents, remoteWriteHosts, hosts).includes(CLAUDE_HOST);

export function useClaudeShown(): boolean {
  const hosts = useDesktopStore(remoteHostKey);
  return useUiStore((state) => claudeShownIn(state, hosts));
}

/** 어느 앱에서 열지 id 로 안다. */
export const isClaudeThread = (threadId: string): boolean =>
  remoteHostStore(CLAUDE_HOST).getState().folders.some((folder) => folder.threads.some((thread) => thread.id === threadId));

/** 대화의 id 는 두 앱에서 겹치지 않는다. */
function joinThreads(codex: Threads, claude: Threads): PcThreads {
  const both = <Key extends "activeThreadIds" | "unreadThreadIds" | "pendingApprovals" | "askThreadIds">(key: Key) =>
    [...codex.marks[key] ?? [], ...claude.marks[key] ?? []] as unknown as DesktopState[Key];
  return {
    folders: [...codex.folders, ...claude.folders],
    marks: {
      activeThreadIds: both("activeThreadIds"), unreadThreadIds: both("unreadThreadIds"), pendingApprovals: both("pendingApprovals"), askThreadIds: both("askThreadIds"),
      questionIds: { ...codex.marks.questionIds, ...claude.marks.questionIds }, terminals: claude.marks.terminals, elsewhereThreadIds: codex.marks.elsewhereThreadIds,
    },
    // host 는 한 접속의 요청에 차례로 답한다. 터미널의 상태가 왔으면 그 앞에 물은 목록도 왔다.
    claudeUnknown: !claude.marks.terminals,
  };
}

export function usePcThreads(): PcThreads {
  const claude = remoteHostStore(CLAUDE_HOST);
  const shown = useClaudeShown();
  const folders = useDesktopStore((state) => state.folders);
  const claudeFolders = claude((state) => state.folders);
  const marks = useThreadMarks();
  const claudeMarks = useThreadMarks(claude);
  return useMemo(() => shown ? joinThreads({ folders, marks }, { folders: claudeFolders, marks: claudeMarks }) : { folders, marks, claudeUnknown: false }, [shown, folders, marks, claudeFolders, claudeMarks]);
}

/** 화면 밖에서 (단축키) 지금의 값을 읽는다. */
export function currentPcThreads(): PcThreads {
  const codex = useDesktopStore.getState();
  const claude = remoteHostStore(CLAUDE_HOST).getState();
  const own = { folders: codex.folders, marks: codex };
  return claudeShownIn(useUiStore.getState(), remoteHostKey(codex)) ? joinThreads(own, { folders: claude.folders, marks: claude }) : { ...own, claudeUnknown: false };
}
