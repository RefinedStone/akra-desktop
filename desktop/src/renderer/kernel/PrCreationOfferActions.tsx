import { useEffect, useRef, useState } from "react";
import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import type { PrCreationOfferDecision, PrCreationOfferOutcome } from "./kernelConnection";

const OUTCOME_TEXT: Record<Exclude<PrCreationOfferOutcome, "superseded">, string> = {
  registered: "등록했습니다. 방어 리뷰를 한 번 시작했습니다.",
  registered_review_off: "등록했습니다. PR 리뷰가 꺼져 있어 리뷰하지 않았습니다.",
  ignored: "이번 PR 은 무시했습니다.",
  evidence_changed: "PR 이나 작업 트리가 바뀌어 등록하지 않았습니다.",
};

function expired(item: AttentionItem, now: number): boolean {
  return item.expires_at !== undefined && item.expires_at !== null && Date.parse(item.expires_at) <= now;
}

/**
 * PR 생성 제안의 두 버튼이다 (#2819). 판단은 커널이 한다. 보내는 동안 두 버튼을 막고, 같은 결정은 같은 키로 보낸다.
 * 마감이 지났거나 커널이 이미 끝난 제안이라고 답하면 버튼 없이 "만료됨" 만 보인다.
 */
export function PrCreationOfferActions({ item, onDecide }: { item: AttentionItem; onDecide(item: AttentionItem, decision: PrCreationOfferDecision): Promise<PrCreationOfferOutcome> }) {
  const sending = useRef(false);
  const [pending, setPending] = useState<PrCreationOfferDecision | null>(null);
  const [outcome, setOutcome] = useState<PrCreationOfferOutcome | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!item.expires_at) return;
    const left = Date.parse(item.expires_at) - Date.now();
    if (!(left > 0)) return;
    const timer = window.setTimeout(() => setNow(Date.now()), Math.min(left + 50, 2_147_483_647));
    return () => window.clearTimeout(timer);
  }, [item.expires_at]);
  if (outcome === "superseded" || (outcome === null && expired(item, now))) {
    return <div className="fleet-card-meta" data-testid="pr-offer-actions"><span className="muted">만료됨</span></div>;
  }
  if (outcome !== null) {
    return <div className="fleet-card-meta" data-testid="pr-offer-actions"><span role="status">{OUTCOME_TEXT[outcome]}</span></div>;
  }
  const decide = (decision: PrCreationOfferDecision) => {
    // 렌더 전에 온 두 번째 누름도 막는다.
    if (sending.current) return;
    sending.current = true;
    setPending(decision);
    setError(null);
    onDecide(item, decision)
      .then(setOutcome, (reason: unknown) => setError("결정을 보내지 못했습니다: " + (reason instanceof Error ? reason.message : String(reason))))
      .finally(() => { sending.current = false; setPending(null); });
  };
  return <div className="fleet-card-meta" data-testid="pr-offer-actions">
    <button type="button" className="button" disabled={pending !== null} onClick={() => decide("register")}>등록</button>
    <button type="button" className="button" disabled={pending !== null} onClick={() => decide("ignore_once")}>이번만 무시</button>
    {error && <span role="alert">{error}</span>}
  </div>;
}
