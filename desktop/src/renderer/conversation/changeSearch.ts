// 변경 패널에서 바뀐 줄의 글자를 찾는다. 더한 줄과 지운 줄만 보고, 둘레의 줄은 보지 않는다.
import { useEffect, useMemo, useState } from "react";

import type { AkraBridge, GitChangedText } from "../../shared/bridge";
import type { GitDiffSide } from "../../shared/gitDiffContext";
import { parseGitDiff } from "./diff";
import { diffCoordinates } from "./diffCoordinates";

type Source = Parameters<AkraBridge["gitChangedText"]>[1];
export interface ChangedLine { readonly path: string; readonly side: GitDiffSide; readonly line: number; readonly text: string }

/** 한 글자는 거의 모든 줄에 있다. */
const MIN_QUERY = 2;

export function changedLines({ patch, created }: GitChangedText): ChangedLine[] {
  const tracked = parseGitDiff(patch).flatMap((file) => diffCoordinates(file).flatMap(({ hunk, oldLine, newLine, text }): ChangedLine[] => {
    if (hunk || (oldLine === null) === (newLine === null)) return [];
    return [{ path: file.movePath ?? file.path, side: newLine === null ? "old" : "new", line: newLine ?? oldLine!, text }];
  }));
  return [...tracked, ...created.flatMap(({ path, text }) => text.split(/\r?\n/).map((line, index): ChangedLine => ({ path, side: "new", line: index + 1, text: line })))];
}

/** 찾은 글자가 보이게 줄을 자른다. 압축한 파일은 한 줄이 수만 자이다. */
export function excerpt(text: string, query: string): { before: string; hit: string; after: string } {
  const at = text.toLocaleLowerCase().indexOf(query.toLocaleLowerCase()), start = Math.max(0, at - 40), end = at + query.length;
  return { before: start > 0 ? `…${text.slice(start, at)}` : text.slice(0, at).trimStart(), hit: text.slice(at, end), after: text.slice(end, end + 160) };
}

/** `query` 가 있는 바뀐 줄이다. 처음 찾을 때와 목록을 다시 읽은 뒤에만 git 을 부른다. */
export function useChangeSearch(git: Pick<AkraBridge, "gitChangedText">, cwd: string, source: Source, revision: number, query: string) {
  const term = query.trim().toLocaleLowerCase(), active = term.length >= MIN_QUERY;
  const [read, setRead] = useState<{ source: Source; lines: ChangedLine[]; truncated: boolean; error: string | null } | null>(null);
  useEffect(() => {
    if (!active) return;
    let live = true;
    git.gitChangedText(cwd, source).then(
      (changed) => { if (live) setRead({ source, lines: changedLines(changed), truncated: changed.truncated, error: null }); },
      (error: unknown) => { if (live) setRead({ source, lines: [], truncated: false, error: error instanceof Error ? error.message : String(error) }); },
    );
    return () => { live = false; };
  }, [git, cwd, source, revision, active]);
  // 다시 읽는 동안에는 앞에서 읽은 것에서 찾는다. 비교 기준을 바꾸면 버린다.
  const shown = active && read?.source === source ? read : null;
  const lines = useMemo(() => shown?.lines.filter(({ text }) => text.toLocaleLowerCase().includes(term)) ?? [], [shown, term]);
  return { lines, truncated: shown?.truncated === true, error: shown?.error ?? null, reading: active && !shown };
}
