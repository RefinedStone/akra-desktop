import { useMemo } from "react";
import { useFleetItems } from "../kernel/fleetFeed";
import { CLAUDE_HOST } from "../session/desktopSession";
import { remoteHostStore, useDesktopStore } from "../session/desktopStore";
import { useClaudeShown } from "./pcThreads";
import { attentionThreads, type AttentionThread, resumeOrder } from "./threadAttention";
import { useThreadMarks } from "./threadMarks";
import { folderName } from "./threadStatus";

/** `place` 는 폴더의 이름이다. 같은 폴더에서 두 앱이 일할 수 있으므로 Claude Code 의 대화에는 그 이름을 붙인다. */
export type ResumeThread = AttentionThread & { place: string };

const NO_ROWS: readonly AttentionThread[] = [];

/** 켠 Claude Code 의 대화이다. 켜지 않았으면 비어 있다. */
export function useClaudeRows(): readonly AttentionThread[] {
  const claude = remoteHostStore(CLAUDE_HOST);
  const folders = claude((state) => state.folders);
  const marks = useThreadMarks(claude);
  const shown = useClaudeShown();
  return useMemo(() => shown ? attentionThreads(folders, marks, []) : NO_ROWS, [shown, folders, marks]);
}

export const claudePlace = (cwd: string): string => `${folderName(cwd)} · Claude`;

/** 이 PC 에서 이어서 할 대화이다. Claude Code 의 대화를 켰으면 함께 놓는다. */
export function useResumeThreads(): ResumeThread[] {
  const folders = useDesktopStore((state) => state.folders);
  const marks = useThreadMarks();
  const items = useFleetItems();
  const claude = useClaudeRows();
  return useMemo(() => {
    const codex = attentionThreads(folders, marks, items).map((row) => ({ ...row, place: folderName(row.thread.cwd) }));
    return resumeOrder([...codex, ...claude.map((row) => ({ ...row, place: claudePlace(row.thread.cwd) }))].sort((left, right) => right.thread.updatedAt - left.thread.updatedAt));
  }, [folders, marks, items, claude]);
}
