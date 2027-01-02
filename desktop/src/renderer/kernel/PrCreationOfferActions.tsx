import { useEffect, useRef, useState } from "react";
import { t } from "../../shared/i18n";
import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import type { PrCreationOfferDecision, PrCreationOfferOutcome } from "./kernelConnection";

/** 커널이 답한 지금 상태의 이름이다. 다른 창이 먼저 정했어도 같은 이름이다. */
const STATE_LABEL: Record<PrCreationOfferOutcome["state"], string> = {
  registered: t("kernel.registered"),
  ignored: t("kernel.ignored"),
  expired: t("kernel.expired"),
  evidence_changed: t("kernel.offerChanged"),
  revalidated: t("kernel.offerRevalidated"),
  superseded: t("kernel.offerSuperseded"),
};

const STATE_DETAIL: Partial<Record<PrCreationOfferOutcome["state"], string>> = {
  evidence_changed: t("kernel.offerChangedWhy"),
  revalidated: t("kernel.offerRevalidatedWhy"),
  superseded: t("kernel.offerSupersededWhy"),
};

const REVIEW_DETAIL: Record<NonNullable<PrCreationOfferOutcome["review"]>, string> = {
  started: t("kernel.reviewStarted"),
  review_off: t("kernel.reviewOff"),
  unavailable: t("kernel.reviewFailed"),
};

function expired(item: AttentionItem, now: number): boolean {
  return item.expires_at !== undefined && item.expires_at !== null && Date.parse(item.expires_at) <= now;
}

function describe(outcome: PrCreationOfferOutcome): string {
  const detail = outcome.review ? REVIEW_DETAIL[outcome.review] : STATE_DETAIL[outcome.state];
  return detail ? `${STATE_LABEL[outcome.state]} · ${detail}` : STATE_LABEL[outcome.state];
}

/**
 * PR 생성 제안의 두 버튼이다 (#2819). 판단은 커널이 한다. 보내는 동안 두 버튼을 막는다. 답은 커널이 말한 지금 상태
 * (등록됨, 무시함, 만료됨, 변경됨)이다. 답은 그 판에만 붙는다: 목록이 새 판을 가져오면 버튼이 다시 나온다.
 */
export function PrCreationOfferActions({ item, onDecide }: { item: AttentionItem; onDecide(item: AttentionItem, decision: PrCreationOfferDecision): Promise<PrCreationOfferOutcome> }) {
  const sending = useRef(false);
  const [pending, setPending] = useState<PrCreationOfferDecision | null>(null);
  const [answer, setAnswer] = useState<{ revision: string; outcome: PrCreationOfferOutcome } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!item.expires_at) return;
    const left = Date.parse(item.expires_at) - Date.now();
    if (!(left > 0)) return;
    const timer = window.setTimeout(() => setNow(Date.now()), Math.min(left + 50, 2_147_483_647));
    return () => window.clearTimeout(timer);
  }, [item.expires_at]);
  const outcome = answer?.revision === String(item.revision) ? answer.outcome : null;
  if (outcome === null && expired(item, now)) {
    return <div className="offer-actions" data-testid="pr-offer-actions"><span className="muted">{t("kernel.expired")}</span></div>;
  }
  if (outcome !== null) {
    return <div className="offer-actions" data-testid="pr-offer-actions"><span role="status">{describe(outcome)}</span></div>;
  }
  const decide = (decision: PrCreationOfferDecision) => {
    // 렌더 전에 온 두 번째 누름도 막는다.
    if (sending.current) return;
    sending.current = true;
    const revision = String(item.revision);
    setPending(decision);
    setError(null);
    onDecide(item, decision)
      .then((result) => setAnswer({ revision, outcome: result }),
        (reason: unknown) => setError(t("kernel.decisionNotSent", { reason: reason instanceof Error ? reason.message : String(reason) })))
      .finally(() => { sending.current = false; setPending(null); });
  };
  return <div className="offer-actions" data-testid="pr-offer-actions">
    <button type="button" className="button" disabled={pending !== null} onClick={() => decide("register")}>{t("kernel.register")}</button>
    <button type="button" className="button" disabled={pending !== null} onClick={() => decide("ignore_once")}>{t("kernel.ignoreOnce")}</button>
    {error && <span role="alert">{error}</span>}
  </div>;
}
