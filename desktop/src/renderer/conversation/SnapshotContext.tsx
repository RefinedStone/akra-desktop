import { useEffect, useRef, useState } from "react";
import type { AkraBridge, GitDiffSnapshot } from "../../shared/bridge";
import type { GitDiffContextResult } from "../../shared/gitDiffContext";
import type { DiffSelection } from "./diffCoordinates";
import { lineSpan } from "./fileAttachment";

export const CONTEXT_REASON = {
  size_limit: "파일이 1 MiB 보다 큽니다",
  binary: "글이 아닌 파일입니다",
  unsupported_entry: "일반 파일이 아닙니다 (서브모듈, 링크 등)",
  invalid_utf8: "UTF-8 로 쓴 글이 아닙니다",
  snapshot_expired: "읽은 지 오래되어 버렸습니다. 새로 고치고 줄을 다시 고르세요",
  scope_mismatch: "다른 저장소나 다른 비교의 줄입니다",
  range_limit: "없는 줄이거나, 한 번에 읽는 양(200줄, 64 KiB)을 넘습니다",
} as const;

export function SnapshotContext({ cwd, snapshot, selection, git, whitespace, reveal }: {
  readonly cwd: string; readonly snapshot: GitDiffSnapshot; readonly selection: DiffSelection;
  readonly git: Pick<AkraBridge, "gitDiffContext">;
  readonly whitespace: boolean;
  readonly reveal: boolean;
}) {
  const [padding, setPadding] = useState(10);
  const [state, setState] = useState<GitDiffContextResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const panel = useRef<HTMLDivElement>(null);
  const info = snapshot.contents?.[selection.side];
  useEffect(() => {
    setPadding(10);
  }, [selection.side, selection.startLine, selection.endLine]);
  useEffect(() => {
    setState(null); setError(null);
    if (info?.status !== "complete" || info.lineCount === 0) return;
    let active = true;
    const contextPadding = Math.min(padding, Math.floor((200 - (selection.endLine - selection.startLine + 1)) / 2));
    const startLine = Math.max(1, selection.startLine - contextPadding);
    const endLine = Math.min(info.lineCount, selection.endLine + contextPadding);
    git.gitDiffContext(cwd, { snapshotId: snapshot.snapshotId, source: snapshot.source,
      side: selection.side, startLine, endLine }).then((result) => {
      if (!active) return;
      if (result.status === "available" && (result.snapshotId !== snapshot.snapshotId ||
        result.source !== snapshot.source || result.side !== selection.side ||
        result.startLine !== startLine || result.endLine !== endLine)) return;
      setState(result);
    }, (failure: unknown) => {
      if (active) setError(failure instanceof Error ? failure.message : String(failure));
    });
    return () => { active = false; };
  }, [cwd, snapshot.snapshotId, snapshot.source, info, selection.side, selection.startLine, selection.endLine, padding, git]);
  useEffect(() => {
    if (reveal && state?.status === "available") {
      panel.current?.querySelector(`[data-context-line="${selection.startLine}"]`)?.scrollIntoView({ block: "center" });
    }
  }, [state, selection.startLine, reveal]);

  const reason = info?.status === "unavailable" ? CONTEXT_REASON[info.reason]
    : state?.status === "unavailable" ? CONTEXT_REASON[state.reason] : null;
  const lines = state?.status === "available" ? state.text.split("\n") : [];
  if (lines.at(-1) === "") lines.pop();
  return <div ref={panel} className="snapshot-context" data-testid="snapshot-context" data-snapshot={snapshot.snapshotId}>
    <div className="review-toolbar">
      <strong>{selection.side === "old" ? "변경 전" : "변경 후"} {lineSpan(selection.startLine, selection.endLine)}번째 줄</strong>
      <button type="button" className="button" disabled={info?.status !== "complete" ||
        selection.endLine - selection.startLine + 1 + (padding + 10) * 2 > 200}
        onClick={() => setPadding((value) => value + 10)}>앞뒤 10줄 더 보기</button>
    </div>
    {info === undefined && <p>앞뒤 줄을 읽지 못했습니다.</p>}
    {info?.status === "complete" && info.lineCount === 0 && <p>이쪽에는 줄이 없습니다.</p>}
    {reason && <p role="status">앞뒤 줄을 읽지 못했습니다: {reason}.</p>}
    {error && <p role="alert">{error}</p>}
    {info?.status === "complete" && info.lineCount > 0 && state === null && !error && <p>앞뒤 줄을 읽는 중…</p>}
    {state?.status === "available" && <>
      {!state.current && <p role="status">고른 뒤에 파일이나 비교하는 커밋이 바뀌었습니다. 고를 때의 코드입니다.</p>}
      <pre>{lines.map((text, index) => {
        const line = state.startLine + index;
        return <div key={line} data-context-line={line} data-selected={line >= selection.startLine && line <= selection.endLine}>
          <span className="snapshot-line-number">{line}</span><code>{whitespace
            ? text.replace(/\r$/, "").replace(/ /g, "\u00b7").replace(/\t/g, "\u2192   ")
            : text.replace(/\r$/, "")}</code>
        </div>;
      })}</pre>
    </>}
  </div>;
}
