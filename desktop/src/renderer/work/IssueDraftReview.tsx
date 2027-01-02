import { useState } from "react";
import { t } from "../../shared/i18n";
import { useDesktopStore } from "../session/desktopStore";
import type { DelegationActions, DelegationDetail } from "./DelegationPanel";
import { Icon } from "../design/icons";
import type { IssueDraftField, IssueDraftPreview, IssueDraftTarget, IssueDraftText } from "./issueDraft";
import { readReview, revisedField } from "./draftReviewSuggestions";
import type { GatewayRequest } from "./notionHub";

type Preview = Extract<IssueDraftPreview, { status: "ready" }>;
type Job = { readonly id: string; readonly basis: Preview; readonly detail?: DelegationDetail };
type Props = {
  readonly target: IssueDraftTarget; readonly preview: Preview | null; readonly text: IssueDraftText;
  readonly jobs: Pick<DelegationActions, "detail" | "cancel">; readonly request: GatewayRequest;
  readonly disabled: boolean; onEdit(field: IssueDraftField, next: string, spans: IssueDraftText["spans"]): void;
};
export function IssueDraftReview({ target, preview, text, jobs, request, disabled, onEdit }: Props) {
  const attached = useDesktopStore(state => state.kernel.phase === "attached" && state.kernel.workspace === target.cwd);
  const [job, setJob] = useState<Job | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    setNotice("");
    try { await action(); }
    catch (error) { setNotice(error instanceof Error ? error.message : t("work.reviewUnknown")); }
    finally { setBusy(false); }
  };
  const start = () => run(async () => {
    if (!preview?.publishable || disabled || !attached) return;
    const { id } = await request<{id: string}>("akra/issue/review", { draft: { target, text }, approval: preview.approval, idempotencyKey: crypto.randomUUID() });
    const queued = { id, basis: preview };
    setJob(queued);
    setJob({ ...queued, detail: await jobs.detail(id) });
  });
  const refresh = (cancel: boolean) => run(async () => {
    if (!job || !attached) return;
    if (cancel) await jobs.cancel(job.id);
    setJob({ ...job, detail: await jobs.detail(job.id) });
  });
  const detail = job?.detail;
  const reply = detail?.result ? readReview(detail.result) : null;
  const stale = job !== null && preview !== job.basis;
  return <details className="issue-create-auto" data-testid="issue-draft-advice">
    <summary><Icon name="message" size={13} />{[t("work.copyReview"), job && (detail?.status ?? t("work.accepted"))].filter(Boolean).join(": ")}</summary>
    <div className="issue-create-advice">
    <p className="muted">{t("work.reviewHint")}</p>
    {!attached && <p>{t("work.reviewNeedsFolder")}</p>}
    <button type="button" className="button" disabled={disabled || busy || !attached || !preview?.publishable || Boolean(job && (!detail || detail.canCancel))} onClick={() => void start()}>{t("work.requestReview")}</button>
    {job && <>
      <p role="status">{detail?.status ?? t("work.accepted")} {detail?.reason}</p>
      <div className="issue-create-row"><button type="button" className="button" disabled={busy || !attached} onClick={() => void refresh(false)}>{t("work.checkReview")}</button>
      {detail?.canCancel && <button type="button" className="button" disabled={busy || !attached} onClick={() => void refresh(true)}>{t("work.cancelReview")}</button>}</div>
      {stale && <p>{t("work.reviewOutdated")}</p>}
      {detail?.result && !reply && <p>{t("work.reviewFormat")}</p>}
      {reply && ("refusal" in reply ? <p>{t("work.reviewRefused", { reason: reply.refusal })}</p> : reply.suggestions.length === 0 ? <p>{t("work.noSuggestions")}</p> : <ul>{reply.suggestions.map((item, index) => {
        const next = preview && !stale ? revisedField(text, preview.sharedCopy, item) : null;
        return <li key={index}><strong>{item.field === "title" ? t("common.title") : t("work.body")}: {item.problem}</strong><pre><del>{item.originalText}</del></pre><pre>{item.suggestedText}</pre>
          <button type="button" className="button" disabled={disabled || busy || !attached || next === null} onClick={() => { if (next !== null) onEdit(next.field, next.value, next.spans); }}>{t("work.applySuggestion")}</button></li>;
      })}</ul>)}
    </>}
    {notice && <p role="alert">{notice}</p>}
    </div>
  </details>;
}
