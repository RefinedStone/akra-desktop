// plan 45 의 고른 시안 B 이다: 입력창 옆의 "dot 에 보내기 ▾", 입력창 위의 일의 수, 옆 패널 "dot 일".
// Codex 대화에는 dot 일을 끼우지 않는다. 컴포넌트는 값과 콜백만 받는다 (plan 44 R3).
import { useEffect, useState } from "react";
import { create } from "zustand";

import type { Delegation, DotBackendStatus, DotSettings } from "../../shared/kernel-protocol/generated";
import { openPanel } from "../session/uiStore";
import type { ComposerDraft } from "./Composer";
import { type DotActions, dotCardView, nextPage, dotCountText, dotSendView, failureText, unusable, watching } from "./dotDelegationView";

/** 끝나지 않은 일이 있을 때 목록을 다시 읽는 간격이다. 위임 변경 이벤트가 없는 옛 Gateway 를 위한 것이다. */
const POLL_MS = 5000;
/** dot 을 쓸 수 없을 때 (멈춤, 회로) 상태를 다시 읽는 간격이다. */
const STATUS_POLL_MS = 30_000;
/** kernel 이 한 번에 주는 일의 수이다. 이만큼 오면 앞 페이지가 더 있을 수 있다. */
const PAGE = 100;

interface DotJobsState {
  /** 붙은 kernel 이 열린 대화의 작업공간일 때만 있다. */
  readonly actions: DotActions | undefined;
  readonly threadId: string | null;
  readonly status: DotBackendStatus | null;
  /** 새것부터이다. 첫 페이지는 다시 읽고, 앞 페이지는 사람이 더 볼 때 붙인다. */
  readonly page: readonly Delegation[];
  readonly older: readonly Delegation[];
  readonly more: boolean;
  /** 늘리면 상태와 첫 페이지를 다시 읽는다. */
  readonly version: number;
}

const EMPTY = { status: null, page: [], older: [], more: false } as const;
export const useDotJobs = create<DotJobsState>(() => ({ actions: undefined, threadId: null, version: 0, ...EMPTY }));

const refresh = () => useDotJobs.setState((state) => ({ version: state.version + 1 }));

/** 이 대화의 dot 일이다. 새것부터이다. */
function allJobs({ page, older }: Pick<DotJobsState, "page" | "older">): Delegation[] {
  const seen = new Set(page.map((job) => job.id));
  return [...page, ...older.filter((job) => !seen.has(job.id))];
}

/** 열린 대화의 dot 상태와 일 목록을 읽는다. 대화를 열 때, 위임이 바뀔 때 (`revision`), 동작한 뒤에 읽는다. */
export function useDotJobsFeed(actions: DotActions | undefined, threadId: string | null, revision: number) {
  const version = useDotJobs((state) => state.version);
  useEffect(() => {
    useDotJobs.setState({ actions: threadId ? actions : undefined, threadId, ...EMPTY });
  }, [actions, threadId]);
  useEffect(() => {
    if (!actions || !threadId) return;
    let live = true;
    // 이전 Gateway 의 "없는 method" 나 읽기 오류에서는 아무것도 그리지 않는다 (plan 44 R4).
    void Promise.all([actions.status(), actions.list(threadId)]).then(([status, page]) => {
      if (live) useDotJobs.setState((state) => ({ status, ...nextPage(state, page, PAGE) }));
    }, () => undefined);
    return () => { live = false; };
  }, [actions, threadId, revision, version]);

  const waiting = useDotJobs((state) => state.page.some((job) => watching(job, Date.now())));
  const stale = useDotJobs((state) => unusable(state.status));
  useEffect(() => {
    if (!waiting && !stale) return;
    const timer = window.setTimeout(refresh, waiting ? POLL_MS : STATUS_POLL_MS);
    return () => window.clearTimeout(timer);
  }, [waiting, stale, version, revision]);
}

async function loadOlder() {
  const state = useDotJobs.getState();
  const last = allJobs(state).at(-1);
  if (!state.actions || !state.threadId || !last) return;
  const older = await state.actions.list(state.threadId, last.id);
  if (useDotJobs.getState().threadId !== state.threadId) return;
  useDotJobs.setState((current) => ({ older: [...current.older, ...older], more: older.length >= PAGE }));
}

/** 입력창 옆의 "dot 에 보내기 ▾" 와 고르기 창이다. dot 은 입력창의 글만 받는다. */
export function DotSendButton({ draft }: { draft: ComposerDraft }) {
  const actions = useDotJobs((state) => state.actions);
  const threadId = useDotJobs((state) => state.threadId);
  const status = useDotJobs((state) => state.status);
  const page = useDotJobs((state) => state.page);
  const view = dotSendView(status, page);
  const [open, setOpen] = useState(false);
  const [picked, setPicked] = useState<DotSettings | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (!actions || !threadId || !view) return null;
  const settings = picked ?? view.initial;
  const text = draft.text.trim();
  const blocked = draft.attached ? "dot 에는 글만 보냅니다. 첨부를 빼고 보내세요." : view.blocked;

  const send = async () => {
    setBusy(true);
    setError(null);
    const first = allJobs(useDotJobs.getState()).length === 0;
    // 응답을 기다리는 동안 새로 쓴 글은 지우지 않는다.
    const clear = draft.hold();
    try {
      await actions.send(threadId, text, settings, status?.target_version ?? null);
      clear();
      setOpen(false);
      setPicked(null);
      if (first) openPanel("dot-jobs");
    } catch (failure) {
      // 글은 입력창에 남는다. dot 이 바뀌었으면 다시 읽어 새 dot 을 보인다.
      setError(failureText(failure instanceof Error ? failure.message : String(failure)));
    } finally {
      setBusy(false);
      refresh();
    }
  };

  return (
    <span className="dot-send">
      {open && (
        <div className="dot-send-pop" data-testid="dot-send-pop">
          <strong>dot 에 보내기 · {view.name}</strong>
          <p className="muted">dot 은 입력창의 글만 받습니다. 앞 대화는 가지 않습니다.</p>
          {view.models.length > 0 && (
            <label className="muted dot-send-model">모델
              <select data-testid="dot-model" value={settings?.model ?? ""} onChange={(event) => setPicked({ ...settings, model: event.target.value })}>
                {view.models.map((model) => <option key={model}>{model}</option>)}
              </select>
            </label>
          )}
          {view.efforts.length > 0 && (
            <div role="radiogroup" aria-label="effort" className="goal-mode">
              {view.efforts.map((effort) => (
                <button key={effort} type="button" role="radio" aria-checked={settings?.effort === effort}
                  data-testid="dot-effort-chip" onClick={() => setPicked({ ...settings, effort })}>{effort}</button>
              ))}
            </div>
          )}
          {blocked && <p className="warning" data-testid="dot-send-blocked">{blocked}</p>}
          {error && <p className="error" data-testid="dot-send-error">{error}</p>}
          <div className="dot-send-actions">
            <button type="button" className="button" onClick={() => setOpen(false)}>닫기</button>
            <button type="button" className="button primary" data-testid="dot-send-confirm" disabled={busy || !text || blocked !== null}
              onClick={() => void send()}>
              {view.queues ? "줄에 세우기" : "보내기"}
            </button>
          </div>
        </div>
      )}
      <button type="button" className="button" data-testid="dot-send-menu" aria-expanded={open}
        title={blocked ?? undefined} onClick={() => { setOpen(!open); setError(null); }}>
        dot 에 보내기 ▾
      </button>
    </span>
  );
}

/** 입력창 위의 줄이다: 이 대화의 dot 일의 수와 "dot 일 보기". 일이 없으면 줄이 없다. */
export function DotJobsLine() {
  const count = useDotJobs((state) => (state.actions ? dotCountText(allJobs(state)) : null));
  if (!count) return null;
  return (
    <div className="dot-jobs-line" data-testid="dot-jobs-line">
      <span className="badge">{count}</span>
      <button type="button" className="subtle-button" data-testid="dot-jobs-open" onClick={() => openPanel("dot-jobs")}>dot 일 보기</button>
    </div>
  );
}

function DotJob({ job, name, actions, onQuote }: { job: Delegation; name: string; actions: DotActions; onQuote(text: string): void }) {
  const view = dotCardView(job, name);
  const [result, setResult] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const done = view.tone === "result";
  useEffect(() => {
    if (!done) return;
    let live = true;
    void actions.result(job.id).then((text) => { if (live) setResult(text); }, () => undefined);
    return () => { live = false; };
  }, [actions, job.id, done]);

  const act = async (work: () => Promise<string | null>) => {
    setBusy(true);
    setError(null);
    try {
      const refused = await work();
      if (refused) setError(failureText(refused));
    } catch (failure) {
      setError(failureText(failure instanceof Error ? failure.message : String(failure)));
    } finally {
      setBusy(false);
      refresh();
    }
  };
  const badge = view.tone === "result" ? "badge badge-ok" : view.tone === "working" || view.tone === "queued" ? "badge" : "badge badge-bad";
  return (
    <li className="dot-card" data-testid="dot-job">
      <div className="dot-card-head">
        <span className={badge}>{view.badge}</span>
        {view.settings && <span className="muted">{view.settings}</span>}
        {view.origin && <span className="muted">{view.origin}</span>}
        <span className="muted dot-card-meta">{view.meta}</span>
      </div>
      {job.instruction_preview && <p className="delegation-text">{job.instruction_preview}</p>}
      {view.message && <p className="muted">{view.message}</p>}
      {done && (
        <>
          <p className="delegation-text dot-job-result" data-testid="dot-job-result">{result ?? "결과를 읽는 중…"}</p>
          {view.usage && <p className="muted">{view.usage}</p>}
        </>
      )}
      <div className="dot-card-actions">
        {done && result && <button type="button" className="button primary" data-testid="dot-handoff" onClick={() => onQuote(result)}>Codex 에 넘기기</button>}
        {done && result && <button type="button" className="button" onClick={() => void navigator.clipboard.writeText(result)}>복사</button>}
        {view.canCancel && (
          <button type="button" className="button" data-testid="dot-cancel" disabled={busy}
            onClick={() => void act(async () => (await actions.cancel(job.id)).refused)}>취소 (보내지 않음)</button>
        )}
        {view.canRetry && (
          <button type="button" className="button" data-testid="dot-retry" disabled={busy}
            onClick={() => void act(async () => { await actions.retry(job.id); return null; })}>다시 맡기기</button>
        )}
      </div>
      {error && <p className="error">{error}</p>}
    </li>
  );
}

/** 옆 패널 "dot 일" 이다: 이 대화의 일, 오래된 것부터. "Codex 에 넘기기" 는 결과를 입력창에 인용한다. */
export function DotJobsPanel({ onQuote }: { onQuote(text: string): void }) {
  const actions = useDotJobs((state) => state.actions);
  const name = useDotJobs((state) => state.status?.name ?? "dot");
  const page = useDotJobs((state) => state.page);
  const older = useDotJobs((state) => state.older);
  const jobs = allJobs({ page, older });
  const more = useDotJobs((state) => state.more);
  if (!actions) return <p className="muted panel-empty">대화를 열고 저장소 커널에 연결하면 그 대화의 dot 일이 보입니다.</p>;
  return (
    <div className="dot-jobs" data-testid="dot-jobs-panel">
      <p className="muted">{name} · 한 번에 일 하나. 뒤 일은 줄에서 기다립니다.</p>
      {more && <button type="button" className="subtle-button" data-testid="dot-jobs-older" onClick={() => void loadOlder().catch(() => undefined)}>앞 일 더 보기</button>}
      {jobs.length === 0 && <p className="muted">이 대화에서 dot 에 보낸 일이 없습니다.</p>}
      <ol className="dot-jobs-list">
        {[...jobs].reverse().map((job) => <DotJob key={job.id} job={job} name={name} actions={actions} onQuote={onQuote} />)}
      </ol>
    </div>
  );
}
