import { useEffect, useRef, useState } from "react";

import type { GitBranchSummary, GitPullRequest } from "../../shared/bridge";
import { t } from "../../shared/i18n";
import { toast } from "../session/uiStore";
import type { WorkingTree } from "./WorkingTreePanel";

export function mergedPullRequest(summary: GitBranchSummary): GitPullRequest | null {
  if (!summary.ok || !summary.branch || !summary.headOid) return null;
  const pr = summary.pullRequest;
  return pr?.state === "MERGED" && pr.headOid === summary.headOid ? pr : null;
}

export function mergedThreadPullRequest(tree: WorkingTree): GitPullRequest | null {
  return tree.panel.phase === "loaded" && tree.panel.result.ok && tree.branch.phase === "loaded"
    && tree.branch.summary.ok && tree.branch.summary.branch === tree.panel.result.branch
    ? mergedPullRequest(tree.branch.summary) : null;
}

const SNOOZE_MS = 60 * 60 * 1000;
const prefix = "akra:merged-thread-snooze:";

function snoozedUntil(key: string): number {
  try { return Number(localStorage.getItem(key)) || 0; }
  catch { return 0; }
}

export function MergedThreadOffer({ identity, number, returnTo, archive }: {
  identity: string; number: number; /** 폴더를 되돌릴 브랜치이다. */ returnTo?: string; archive(returning: boolean): Promise<void>;
}) {
  const key = prefix + identity;
  const [until, setUntil] = useState(() => snoozedUntil(key));
  const [busy, setBusy] = useState(false);
  const [returning, setReturning] = useState(true);
  const card = useRef<HTMLElement>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const sync = (event: StorageEvent) => {
      if (event.key === key || event.key === null) setUntil(snoozedUntil(key));
    };
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, [key]);
  useEffect(() => {
    if (until <= Date.now()) return;
    const timer = window.setTimeout(() => setUntil(0), until - Date.now());
    return () => window.clearTimeout(timer);
  }, [until]);
  if (until > Date.now()) return null;
  const later = () => {
    const deadline = Date.now() + SNOOZE_MS;
    try { localStorage.setItem(key, String(deadline)); } catch { /* Keep the choice for this window. */ }
    setUntil(deadline);
  };
  const confirm = async () => {
    setError(null);
    setBusy(true);
    try { await archive(returning); }
    catch (failure) {
      const message = failure instanceof Error ? failure.message : String(failure);
      // 기다리는 동안 새 턴을 시작하면 카드가 없어진다.
      if (card.current) setError(message); else toast(message);
    }
    finally { setBusy(false); }
  };
  return <section ref={card} className="offer" data-testid="merged-thread-offer" aria-label={t("conversation.cleanMerged")}>
    <strong>{t("conversation.mergedOffer", { number })}</strong>
    <p>{t("conversation.mergedHint")}</p>
    {returnTo && <label className="offer-check">
      <input type="checkbox" checked={returning} disabled={busy} onChange={(event) => setReturning(event.target.checked)} />{t("conversation.returnFolder", { base: returnTo })}
    </label>}
    {error && <p role="alert">{error}</p>}
    <div className="offer-buttons">
      <button type="button" className="button primary" disabled={busy} onClick={() => void confirm()}>{busy ? t("conversation.cleaning") : t("conversation.clean")}</button>
      <button type="button" className="button" disabled={busy} onClick={later}>{t("conversation.later")}</button>
    </div>
  </section>;
}
