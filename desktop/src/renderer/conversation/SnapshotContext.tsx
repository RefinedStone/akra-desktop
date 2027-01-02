import { useEffect, useRef, useState } from "react";
import type { AkraBridge, GitDiffSnapshot } from "../../shared/bridge";
import type { GitDiffContextResult } from "../../shared/gitDiffContext";
import { t } from "../../shared/i18n";
import type { DiffSelection } from "./diffCoordinates";
import { lineName } from "./fileAttachment";

export const CONTEXT_REASON = {
  size_limit: t("conversation.contextTooLarge"),
  binary: t("conversation.contextBinary"),
  unsupported_entry: t("conversation.contextNotFile"),
  invalid_utf8: t("conversation.contextNotUtf8"),
  snapshot_expired: t("conversation.contextExpired"),
  scope_mismatch: t("conversation.contextOther"),
  range_limit: t("conversation.contextRange"),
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
      <strong>{selection.side === "old" ? t("conversation.old") : t("conversation.new")} {lineName(selection.startLine, selection.endLine)}</strong>
      <button type="button" className="button" disabled={info?.status !== "complete" ||
        selection.endLine - selection.startLine + 1 + (padding + 10) * 2 > 200}
        onClick={() => setPadding((value) => value + 10)}>{t("conversation.moreLines")}</button>
    </div>
    {info === undefined && <p>{t("conversation.aroundUnreadable")}</p>}
    {info?.status === "complete" && info.lineCount === 0 && <p>{t("conversation.noLinesHere")}</p>}
    {reason && <p role="status">{t("conversation.aroundUnreadableBecause", { reason })}</p>}
    {error && <p role="alert">{error}</p>}
    {info?.status === "complete" && info.lineCount > 0 && state === null && !error && <p>{t("conversation.readingAround")}</p>}
    {state?.status === "available" && <>
      {!state.current && <p role="status">{t("conversation.changedThenCode")}</p>}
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
