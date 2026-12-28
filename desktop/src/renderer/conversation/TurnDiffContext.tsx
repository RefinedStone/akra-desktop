import { useEffect, useMemo, useState } from "react";
import type { GitDiffSide } from "../../shared/gitDiffContext";
import { t } from "../../shared/i18n";
import type { TurnDiffFileSource } from "./diff";
import { captureTurnDiff, readTurnDiffContext, type TurnCaptureResult, type TurnContextResult, type TurnDiffCaptureSource, type TurnDiffScope } from "./turnDiffSnapshot";

const REASON: Record<Extract<TurnCaptureResult | TurnContextResult, { status: "unavailable" }>["reason"], string> = {
  size_limit: t("conversation.sourceTooLarge"), binary: t("conversation.contextBinary"), invalid_patch: t("conversation.sourceInvalid"),
  context_not_provided: t("conversation.sourceMissing"), range_limit: t("conversation.sourceRange"), snapshot_mismatch: t("conversation.sourceChanged"),
};

export function TurnDiffContext({ source, scope }: { readonly source: TurnDiffFileSource; readonly scope: TurnDiffScope }) {
  const { origin, input: { kind, text }, file: { path, movePath } } = source;
  // Streaming message deltas replace display objects without changing the recorded source.
  const captureSource = useMemo<TurnDiffCaptureSource>(() => ({ origin, input: { kind, text }, file: { path, movePath } }),
    [origin, kind, text, path, movePath]);
  const [captured, setCaptured] = useState<{
    readonly source: TurnDiffCaptureSource; readonly scope: TurnDiffScope; readonly result: TurnCaptureResult;
  } | null>(null);
  const capture = captured?.source === captureSource && captured.scope === scope ? captured.result : null;
  const [result, setResult] = useState<TurnContextResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [side, setSide] = useState<GitDiffSide>("new");
  const [start, setStart] = useState<number | "">(1);
  const [end, setEnd] = useState<number | "">(1);
  useEffect(() => {
    let active = true;
    setCaptured(null); setResult(null); setError(null);
    void captureTurnDiff(captureSource, scope).then(value => {
      if (!active) return;
      setCaptured({ source: captureSource, scope, result: value });
      if (value.status === "captured") {
        const initial = value.snapshot.new.firstLine !== null ? "new" : "old";
        setSide(initial);
        setStart(value.snapshot[initial].firstLine ?? 1);
        setEnd(value.snapshot[initial].firstLine ?? 1);
      }
    }, (failure: unknown) => {
      if (active) setError(failure instanceof Error ? failure.message : String(failure));
    });
    return () => { active = false; };
  }, [captureSource, scope]);
  const valid = typeof start === "number" && typeof end === "number" &&
    Number.isSafeInteger(start) && Number.isSafeInteger(end) && start >= 1 && end >= start;
  const read = () => {
    if (capture?.status === "captured" && valid) setResult(readTurnDiffContext(capture.snapshot, {
      snapshotId: capture.snapshot.snapshotId, side, startLine: start, endLine: end,
    }));
  };
  return <section className="diff-hint" data-testid="turn-source">
    <p>{t("conversation.sourceHint")}</p>
    {capture?.status === "captured" && <>
      <details><summary>{t("conversation.sourceId")}</summary><code data-testid="turn-source-id">{capture.snapshot.snapshotId}</code></details>
      <p>{capture.snapshot.old.status === "complete" && capture.snapshot.new.status === "complete"
        ? t("conversation.sourceWhole") : t("conversation.sourcePart")}</p>
      <div className="review-toolbar" style={{ flexWrap: "wrap" }}>
        <label>{t("conversation.side")} <select aria-label={t("conversation.sourceSide")} value={side} onChange={event => {
          const value = event.target.value;
          if (value === "old" || value === "new") { setSide(value); setResult(null); }
        }}><option value="old">{t("conversation.old")}</option><option value="new">{t("conversation.new")}</option></select></label>
        <label>{t("conversation.firstLineShort")} <input aria-label={t("conversation.sourceFirst")} type="number" min={1} value={start} style={{ width: 70 }}
          onChange={event => { setStart(Number.isFinite(event.target.valueAsNumber) ? event.target.valueAsNumber : ""); setResult(null); }} /></label>
        <label>{t("conversation.lastLine")} <input aria-label={t("conversation.sourceLast")} type="number" min={1} value={end} style={{ width: 70 }}
          onChange={event => { setEnd(Number.isFinite(event.target.valueAsNumber) ? event.target.valueAsNumber : ""); setResult(null); }} /></label>
        <button type="button" className="button" disabled={!valid} onClick={read}>{t("conversation.readLines")}</button>
      </div>
      {result?.status === "available" && <pre data-testid="turn-source-excerpt" style={{ overflow: "auto", maxHeight: 300 }}>{result.text}</pre>}
      {result?.status === "unavailable" && <p role="status">{t("conversation.sourceFailed", { reason: REASON[result.reason] })}</p>}
    </>}
    {capture?.status === "unavailable" && <p role="status">{t("conversation.sourceFailed", { reason: REASON[capture.reason] })}</p>}
    {error && <p role="alert">{t("conversation.recordFailed", { reason: error })}</p>}
    {capture === null && error === null && <p role="status">{t("common.loading")}</p>}
  </section>;
}
