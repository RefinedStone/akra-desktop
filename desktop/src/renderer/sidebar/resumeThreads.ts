import { useMemo } from "react";
import { useFleetItems } from "../kernel/fleetFeed";
import { CLAUDE_HOST } from "../session/desktopSession";
import { remoteHostStore, useDesktopStore } from "../session/desktopStore";
import { useClaudeShown } from "./pcThreads";
import { attentionThreads, type AttentionThread, resumeOrder } from "./threadAttention";
import { useThreadMarks } from "./threadMarks";
import { folderParents, placeName } from "./threadStatus";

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

const NO_FOLDERS: readonly { cwd: string }[] = [];

/** 이 PC 의 두 앱이 일한 폴더 중에서 이름이 겹치는 것의 위 폴더이다. `placeName` 에 준다. `others` 는 목록에 없지만 함께 보이는 대화이다. */
export function useFolderParents(others = NO_FOLDERS): ReadonlyMap<string, string> {
  const codex = useDesktopStore((state) => state.folders), claude = remoteHostStore(CLAUDE_HOST)((state) => state.folders);
  const shown = useClaudeShown();
  return useMemo(() => folderParents([...codex, ...(shown ? claude : []), ...others].map(({ cwd }) => cwd)), [codex, claude, shown, others]);
}

export const claudePlace = (cwd: string, parents: ReadonlyMap<string, string>): string => `${placeName(cwd, parents)} · Claude`;

/** 이 PC 에서 이어서 할 대화이다. Claude Code 의 대화를 켰으면 함께 놓는다. */
export function useResumeThreads(): ResumeThread[] {
  const folders = useDesktopStore((state) => state.folders);
  const marks = useThreadMarks();
  const items = useFleetItems();
  const claude = useClaudeRows();
  const parents = useFolderParents();
  return useMemo(() => {
    const codex = attentionThreads(folders, marks, items).map((row) => ({ ...row, place: placeName(row.thread.cwd, parents) }));
    return resumeOrder([...codex, ...claude.map((row) => ({ ...row, place: claudePlace(row.thread.cwd, parents) }))].sort((left, right) => right.thread.updatedAt - left.thread.updatedAt));
  }, [folders, marks, items, claude, parents]);
}
