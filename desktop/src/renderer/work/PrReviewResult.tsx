import { useEffect, useState } from "react";

import { t } from "../../shared/i18n";
import { T } from "../design/T";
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
  cancelled: t("common.cancelled"),
  diff_too_large: t("work.diffTooLarge"),
  source_unavailable: t("work.diffUnreadable"),
  backend_failed: t("work.reviewBackendFailed"),
  result_invalid: t("work.reviewInvalid"),
};

export type PrReviewMode = "off" | "observe" | "on";

const MODE_LABEL: Record<PrReviewMode, string> = { off: t("work.reviewsOff"), observe: t("work.reviewsLocal"), on: t("work.reviewsPosted") };
/** 급한 것부터 보인다. 모르는 값은 그대로 적고 뒤에 둔다. */
const SEVERITY_LABEL: Record<string, string> = { critical: t("work.critical"), high: t("work.priorityHigh"), medium: t("work.priorityMedium"), low: t("work.priorityLow") };
const SEVERITIES = Object.keys(SEVERITY_LABEL).reverse();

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
          ? "unsupported" : { error: t("work.savedReviewUnreadable") });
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
  const findings = result?.status === "reviewed" ? [...result.result.findings].sort((a, b) => SEVERITIES.indexOf(b.severity) - SEVERITIES.indexOf(a.severity)) : [];
  return (
    <section className="work-section" data-testid="pr-review-result">
      <div className="work-header">
        <h3>{t("work.delegatedReview", { number })}</h3>
        <button type="button" onClick={() => setRevision((value) => value + 1)} disabled={state === "loading"}>{t("work.refreshReview")}</button>
      </div>
      {state === "loading" && <p className="muted" role="status">{t("work.readingReview")}</p>}
      {typeof state === "object" && "error" in state && <p className="error" role="alert">{state.error}</p>}
      {loaded && <p className="muted">{[MODE_LABEL[loaded.mode] ?? loaded.mode, result?.status === "reviewed" && t("work.reviewedBy", { backend: result.backend })].filter(Boolean).join(" · ")}</p>}
      {loaded && !stored && <p className="muted">{t("work.noSavedReview")}</p>}
      {stored && (head && head !== stored.head
        ? <p className="warning" title={stored.head}><T k="work.reviewOfOlder" values={{ commit: <code>{stored.head.slice(0, 7)}</code> }} /></p>
        : <p className="muted" title={stored.head}><T k="work.reviewedCommit" values={{ commit: <code>{stored.head.slice(0, 7)}</code> }} /></p>)}
      {stored && !result && <p className="muted">{t("work.noReviewYet")}</p>}
      {result && result.status !== "reviewed" && <p className="muted">{STATUS_LABEL[result.status]}</p>}
      {result?.status === "reviewed" && <>
        <p className="delegation-text">{result.result.summary}</p>
        {findings.length === 0 ? <p className="muted">{t("work.noFindings")}</p> : (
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
