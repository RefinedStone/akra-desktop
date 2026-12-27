import { useEffect, useMemo, useState } from "react";
import type { GitDiffSide } from "../../shared/gitDiffContext";
import type { TurnDiffFileSource } from "./diff";
import { captureTurnDiff, readTurnDiffContext, type TurnCaptureResult, type TurnContextResult, type TurnDiffCaptureSource, type TurnDiffScope } from "./turnDiffSnapshot";

const REASON: Record<Extract<TurnCaptureResult | TurnContextResult, { status: "unavailable" }>["reason"], string> = {
  size_limit: "변경이 너무 큽니다", binary: "글이 아닌 파일입니다", invalid_patch: "변경의 모양을 읽지 못했습니다",
  context_not_provided: "이 변경에 없는 줄입니다", range_limit: "없는 줄이거나, 한 번에 읽는 양을 넘습니다", snapshot_mismatch: "그 사이에 기록이 바뀌었습니다",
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
    <p>그 턴이 남긴 기록에서 읽습니다. 지금 파일은 보지 않습니다.</p>
    {capture?.status === "captured" && <>
      <details><summary>기록의 ID</summary><code data-testid="turn-source-id">{capture.snapshot.snapshotId}</code></details>
      <p>{capture.snapshot.old.status === "complete" && capture.snapshot.new.status === "complete"
        ? "파일 전체가 있습니다." : "바뀐 줄과 그 앞뒤만 있습니다."}</p>
      <div className="review-toolbar" style={{ flexWrap: "wrap" }}>
        <label>쪽 <select aria-label="기록에서 읽을 쪽" value={side} onChange={event => {
          const value = event.target.value;
          if (value === "old" || value === "new") { setSide(value); setResult(null); }
        }}><option value="old">변경 전</option><option value="new">변경 후</option></select></label>
        <label>첫 줄 <input aria-label="기록에서 읽을 첫 줄" type="number" min={1} value={start} style={{ width: 70 }}
          onChange={event => { setStart(Number.isFinite(event.target.valueAsNumber) ? event.target.valueAsNumber : ""); setResult(null); }} /></label>
        <label>끝 줄 <input aria-label="기록에서 읽을 끝 줄" type="number" min={1} value={end} style={{ width: 70 }}
          onChange={event => { setEnd(Number.isFinite(event.target.valueAsNumber) ? event.target.valueAsNumber : ""); setResult(null); }} /></label>
        <button type="button" className="button" disabled={!valid} onClick={read}>이 줄 읽기</button>
      </div>
      {result?.status === "available" && <pre data-testid="turn-source-excerpt" style={{ overflow: "auto", maxHeight: 300 }}>{result.text}</pre>}
      {result?.status === "unavailable" && <p role="status">읽지 못했습니다: {REASON[result.reason]}.</p>}
    </>}
    {capture?.status === "unavailable" && <p role="status">읽지 못했습니다: {REASON[capture.reason]}.</p>}
    {error && <p role="alert">기록을 읽지 못했습니다: {error}</p>}
    {capture === null && error === null && <p role="status">읽는 중…</p>}
  </section>;
}
