import { useMemo } from "react";
import { useFleetItems } from "../kernel/fleetFeed";
import { CLAUDE_HOST } from "../session/desktopSession";
import { remoteHostKey, remoteHostStore, useDesktopStore } from "../session/desktopStore";
import { shownRemoteHosts, useUiStore } from "../session/uiStore";
import { attentionThreads, type AttentionThread, resumeOrder } from "./threadAttention";
import { useThreadMarks } from "./threadMarks";
import { folderName } from "./threadStatus";

/** `place` 는 폴더의 이름이다. 같은 폴더에서 두 앱이 일할 수 있으므로 Claude Code 의 대화에는 그 이름을 붙인다. */
export type ResumeThread = AttentionThread & { place: string };

/** 이 PC 에서 이어서 할 대화이다. Claude Code 의 대화를 켰으면 함께 놓는다. */
export function useResumeThreads(): ResumeThread[] {
  const claude = remoteHostStore(CLAUDE_HOST);
  const folders = useDesktopStore((state) => state.folders);
  const claudeFolders = claude((state) => state.folders);
  const marks = useThreadMarks();
  const claudeMarks = useThreadMarks(claude);
  const items = useFleetItems();
  const hosts = useDesktopStore(remoteHostKey);
  const claudeShown = useUiStore((state) => shownRemoteHosts(state.remoteAgents, state.remoteWriteHosts, hosts).includes(CLAUDE_HOST));
  return useMemo(() => {
    const codex = attentionThreads(folders, marks, items).map((row) => ({ ...row, place: folderName(row.thread.cwd) }));
    if (!claudeShown) return resumeOrder(codex);
    const others = attentionThreads(claudeFolders, claudeMarks, []).map((row) => ({ ...row, place: `${folderName(row.thread.cwd)} · Claude` }));
    return resumeOrder([...codex, ...others].sort((left, right) => right.thread.updatedAt - left.thread.updatedAt));
  }, [folders, marks, items, claudeShown, claudeFolders, claudeMarks]);
}
