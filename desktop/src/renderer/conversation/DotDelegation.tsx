// plan 43 의 고른 시안 A 이다: 대화 위의 dot 줄과 대화 끝의 카드. 컴포넌트는 값과 콜백만 받는다 (plan 44 R3).
import { useCallback, useEffect, useState } from "react";

import type { Delegation, DotBackendStatus } from "../../shared/kernel-protocol/generated";
import { type DotActions, type DotBarView, type DotCardView, dotBarView, dotCardView, failureText, lastRequest, unusable, watching } from "./dotDelegationView";
import type { TurnView } from "./transcript";

/** 맡긴 일이 끝나지 않았을 때 그 위임을 다시 읽는 간격이다. 원장 읽기 하나이다. */
const POLL_MS = 5000;
/** dot 을 쓸 수 없을 때 (멈춤, 회로) 상태를 다시 읽는 간격이다. */
const STATUS_POLL_MS = 30_000;

export function DotBar({ view, busy, error, onSend }: { view: DotBarView; busy: boolean; error: string | null; onSend(): void }) {
  return (
    <div className="dot-bar" data-testid="dot-entry">
      <span className={view.ready ? "badge badge-ok" : "badge badge-bad"}>{view.label}</span>
      <button type="button" className="button" data-testid="dot-send" disabled={!view.canSend || busy} onClick={onSend}>
        이 대화의 일을 dot 에 맡기기
      </button>
      {error ? <span className="error">{error}</span> : view.note && <span className={view.ready ? "muted" : "warning"}>{view.note}</span>}
    </div>
  );
}

export function DotCard({ view, result, busy, error, onRetry, onCancel, onContinue }: {
  view: DotCardView; result: string | null; busy: boolean; error: string | null; onRetry(): void; onCancel(): void; onContinue?(text: string): void;
}) {
  const badge = view.tone === "result" ? "badge badge-ok" : view.tone === "working" ? "badge" : "badge badge-bad";
  return (
    <div className="dot-card" data-testid="dot-card-a">
      <div className="dot-card-head">
        <strong>dot 에 맡긴 일</strong>
        <span className={badge}>{view.badge}</span>
        <span className="muted dot-card-meta">{view.meta}</span>
      </div>
      {view.message && <p>{view.message}</p>}
      {view.tone === "result" && (
        <>
          <p className="delegation-text" data-testid="dot-result">{result ?? "결과를 읽는 중…"}</p>
          {view.usage && <p className="muted">{view.usage}</p>}
          {onContinue && result && (
            <button type="button" className="button primary" data-testid="dot-continue" onClick={() => onContinue(result)}>
              결과로 이어서 대화하기
            </button>
          )}
        </>
      )}
      {view.canCancel && (
        <button type="button" className="button" data-testid="dot-cancel" disabled={busy} onClick={onCancel}>취소</button>
      )}
      {view.canRetry && (
        <button type="button" className="button" data-testid="dot-retry" disabled={busy} onClick={onRetry}>다시 맡기기</button>
      )}
      {error && <p className="error">{error}</p>}
    </div>
  );
}

/** 열린 대화의 dot 위임 상태이다. 대화를 열 때와 맡길 때 읽고, 맡긴 일이 끝날 때까지 그 위임만 다시 읽는다. */
export function useThreadDot(actions: DotActions | undefined, threadId: string, turns: readonly TurnView[], onSettled?: () => void) {
  const [status, setStatus] = useState<DotBackendStatus | null>(null);
  const [delegation, setDelegation] = useState<Delegation | null>(null);
  const [result, setResult] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  /** 마지막 동작의 실패이다. 그 동작의 단추 옆 (dot 줄이나 카드) 에 보인다. */
  const [error, setError] = useState<{ at: "bar" | "card"; text: string } | null>(null);
  const [load, setLoad] = useState(0);
  const [tick, setTick] = useState(0);
  const [statusTick, setStatusTick] = useState(0);

  useEffect(() => {
    setStatus(null);
    setDelegation(null);
  }, [actions, threadId]);
  useEffect(() => {
    if (!actions) return;
    let live = true;
    // 이전 Gateway 의 "없는 method" 나 읽기 오류에서는 아무것도 그리지 않는다 (plan 44 R4).
    void Promise.all([actions.status(), actions.find(threadId)]).then(([nextStatus, nextDelegation]) => {
      if (!live) return;
      setStatus(nextStatus);
      setDelegation(nextDelegation);
    }, () => undefined);
    return () => { live = false; };
  }, [actions, threadId, load]);

  const id = delegation?.id;
  const running = delegation !== null && watching(delegation, Date.now());
  useEffect(() => {
    if (!actions || !id || !running) return;
    let live = true;
    const timer = window.setTimeout(() => {
      void actions.read(id).then((next) => {
        if (!live) return;
        if (next) setDelegation(next);
        // 사용량 기록까지 본 뒤에 주의 목록을 읽는다: 사용량 멈춤은 그 기록과 함께 생긴다.
        if (next && !watching(next, Date.now())) onSettled?.();
        setTick((value) => value + 1);
      }, () => { if (live) setTick((value) => value + 1); });
    }, POLL_MS);
    return () => { live = false; window.clearTimeout(timer); };
  }, [actions, id, running, tick, onSettled]);

  const stale = unusable(status);
  useEffect(() => {
    if (!actions || !stale) return;
    let live = true;
    const timer = window.setTimeout(() => {
      void actions.status().then((next) => { if (live) setStatus(next); }, () => undefined)
        .finally(() => { if (live) setStatusTick((value) => value + 1); });
    }, STATUS_POLL_MS);
    return () => { live = false; window.clearTimeout(timer); };
  }, [actions, stale, statusTick]);

  const succeeded = delegation?.state === "succeeded";
  useEffect(() => {
    setResult(null);
    if (!actions || !id || !succeeded) return;
    let live = true;
    void actions.result(id).then((text) => { if (live) setResult(text); }, () => undefined);
    return () => { live = false; };
  }, [actions, id, succeeded]);

  const act = useCallback(async (at: "bar" | "card", work: () => Promise<Delegation>) => {
    setBusy(true);
    setError(null);
    try {
      setDelegation(await work());
    } catch (failure) {
      setError({ at, text: failureText(failure instanceof Error ? failure.message : String(failure)) });
    } finally {
      setBusy(false);
      // 응답을 잃었어도 kernel 이 받은 일이 보이게 다시 읽는다.
      setLoad((value) => value + 1);
    }
  }, []);

  const request = lastRequest(turns);
  const bar = dotBarView(status, delegation, request);
  const card = delegation ? dotCardView(delegation, status?.name ?? "dot") : null;
  return {
    bar, card, result, busy,
    barError: error?.at === "bar" ? error.text : null,
    cardError: error?.at === "card" ? error.text : null,
    send: () => { if (actions && request) void act("bar", () => actions.send(threadId, request)); },
    retry: () => { if (actions && delegation) void act("card", () => actions.retry(delegation.id)); },
    cancel: () => { if (actions && delegation) void act("card", () => actions.cancel(delegation.id)); },
  };
}
