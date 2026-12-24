import { useEffect, useState } from "react";

import { JsonRpcError } from "../rpc/jsonRpcClient";

type StoredState = "cancelled" | "diff_too_large" | "source_unavailable" | "backend_failed" | "result_invalid";
export interface StoredPrReview {
  head: string;
  result: { status: StoredState } | {
    status: "reviewed";
    backend: string;
    result: { summary: string; findings: { path: string; line: number; severity: string; body: string }[] };
  } | null;
}

const STATUS_LABEL: Record<StoredState, string> = {
  cancelled: "취소됨",
  diff_too_large: "변경 내용이 너무 큽니다.",
  source_unavailable: "변경 내용을 읽지 못했습니다.",
  backend_failed: "검토 백엔드가 실패했습니다.",
  result_invalid: "검토 결과 형식이 올바르지 않습니다.",
};

export type PrReviewMode = "off" | "observe" | "on";

const MODE_LABEL: Record<PrReviewMode, string> = { off: "새 검토 꺼짐", observe: "결과는 이 컴퓨터에만 저장", on: "결과를 GitHub 댓글로도 작성" };
/** 급한 것부터 보인다. 모르는 값은 그대로 적고 뒤에 둔다. */
const SEVERITIES = ["high", "medium", "low"];
const SEVERITY_LABEL: Record<string, string> = { high: "높음", medium: "보통", low: "낮음" };
const severityRank = (severity: string) => (SEVERITIES.indexOf(severity) + SEVERITIES.length + 1) % (SEVERITIES.length + 1);

export function PrReviewResult({ number, head, read }: {
  number: number;
  /** PR 의 지금 커밋이다. 검토한 커밋과 다르면 이전 커밋의 검토라고 적는다. */
  head: string | undefined;
  read(number: number): Promise<{ review: StoredPrReview | null; mode: PrReviewMode }>;
}) {
  const [state, setState] = useState<{ review: StoredPrReview | null; mode: PrReviewMode } | { error: string } | "loading" | "unsupported">("loading");
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    let current = true;
    setState("loading");
    void read(number).then(
      (value) => { if (current) setState(value); },
      (error: unknown) => {
        if (current) setState(error instanceof JsonRpcError && (error.code === -32601 || error.code === -32602)
          ? "unsupported" : { error: "저장된 검토 결과를 읽지 못했습니다." });
      },
    );
    return () => { current = false; };
  }, [number, read, revision]);
  if (state === "unsupported") return null;
  const loaded = typeof state === "object" && "review" in state ? state : null;
  const stored = loaded?.review ?? null;
  // 이 저장소는 위임 검토를 쓰지 않는다. 적을 것이 없다.
  if (loaded?.mode === "off" && !stored) return null;
  const result = stored?.result;
  const findings = result?.status === "reviewed" ? [...result.result.findings].sort((a, b) => severityRank(a.severity) - severityRank(b.severity)) : [];
  return (
    <section className="work-section" data-testid="pr-review-result">
      <div className="work-header">
        <h3>PR #{number} 위임 검토</h3>
        <button type="button" onClick={() => setRevision((value) => value + 1)} disabled={state === "loading"}>검토 새로 고침</button>
      </div>
      {state === "loading" && <p className="muted" role="status">검토 결과 읽는 중…</p>}
      {typeof state === "object" && "error" in state && <p className="error" role="alert">{state.error}</p>}
      {loaded && <p className="muted">{[MODE_LABEL[loaded.mode] ?? loaded.mode, result?.status === "reviewed" && `검토한 곳: ${result.backend}`].filter(Boolean).join(" · ")}</p>}
      {loaded && !stored && <p className="muted">저장된 검토가 없습니다.</p>}
      {stored && (head && head !== stored.head
        ? <p className="warning" title={stored.head}>이전 커밋 <code>{stored.head.slice(0, 7)}</code> 의 검토입니다. 그 뒤의 변경은 보지 않았습니다.</p>
        : <p className="muted" title={stored.head}>검토한 커밋 <code>{stored.head.slice(0, 7)}</code></p>)}
      {stored && !result && <p className="muted">아직 검토 결과가 없습니다.</p>}
      {result && result.status !== "reviewed" && <p className="muted">{STATUS_LABEL[result.status]}</p>}
      {result?.status === "reviewed" && <>
        <p className="delegation-text">{result.result.summary}</p>
        {findings.length === 0 ? <p className="muted">발견 사항이 없습니다.</p> : (
          <ul>{findings.map((item, index) => (
            <li className="work-item" key={index}>
              <strong>{SEVERITY_LABEL[item.severity] ?? item.severity}</strong> · <code className="delegation-text">{item.path}:{item.line}</code>
              <p className="delegation-text">{item.body}</p>
            </li>
          ))}</ul>
        )}
      </>}
    </section>
  );
}
