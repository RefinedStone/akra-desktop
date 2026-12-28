// plan 45 의 고른 시안 B 이다: 입력창 옆의 "dot 에 보내기 ▾", 입력창 위의 일의 수, 옆 패널 "dot 일".
// Codex 대화에는 dot 일을 끼우지 않는다. 컴포넌트는 값과 콜백만 받는다 (plan 44 R3).
import { useEffect, useState } from "react";
import { create } from "zustand";

import { t } from "../../shared/i18n";
import type { Delegation, DotBackendStatus, DotSettings } from "../../shared/kernel-protocol/generated";
import { openPanel } from "../session/uiStore";
import type { ComposerDraft } from "./Composer";
import { copyText } from "./copyText";
import { type DotActions, DOT_JOBS_PAGE, dotCardView, readJobs, dotCountText, dotSendView, failureText, unusable, watching } from "./dotDelegationView";
import { Markdown } from "./Markdown";

/** 끝나지 않은 일이 있을 때 목록을 다시 읽는 간격이다. 위임 변경 이벤트가 없는 옛 Gateway 를 위한 것이다. */
const POLL_MS = 5000;
/** dot 을 쓸 수 없을 때 (멈춤, 회로) 상태를 다시 읽는 간격이다. */
const STATUS_POLL_MS = 30_000;
interface DotJobsState {
  /** 붙은 kernel 이 열린 대화의 작업공간일 때만 있다. */
  readonly actions: DotActions | undefined;
  readonly threadId: string | null;
  readonly status: DotBackendStatus | null;
  /** 이 대화의 일, 새것부터이다. 읽을 때마다 `pages` 만큼 처음부터 통째로 바꾼다. */
  readonly jobs: readonly Delegation[];
  /** 사람이 펼친 페이지 수이다. */
  readonly pages: number;
  readonly more: boolean;
  /** 늘리면 상태와 목록을 다시 읽는다. */
  readonly version: number;
}

const EMPTY = { status: null, jobs: [], pages: 1, more: false } as const;
export const useDotJobs = create<DotJobsState>(() => ({ actions: undefined, threadId: null, version: 0, ...EMPTY }));

const refresh = () => useDotJobs.setState((state) => ({ version: state.version + 1 }));

/** 열린 대화의 dot 상태와 일 목록을 읽는다. 대화를 열 때, 위임이 바뀔 때 (`revision`), 동작한 뒤에, 더 펼칠 때 읽는다. */
export function useDotJobsFeed(actions: DotActions | undefined, threadId: string | null, revision: number) {
  const version = useDotJobs((state) => state.version);
  const pages = useDotJobs((state) => state.pages);
  useEffect(() => {
    useDotJobs.setState({ actions: threadId ? actions : undefined, threadId, ...EMPTY });
  }, [actions, threadId]);
  useEffect(() => {
    if (!actions || !threadId) return;
    let live = true;
    // 이전 Gateway 의 "없는 method" 나 읽기 오류에서는 아무것도 그리지 않는다 (plan 44 R4).
    void Promise.all([actions.status(), readJobs(actions, threadId, pages)]).then(([status, read]) => {
      if (live) useDotJobs.setState({ status, ...read });
    }, () => undefined);
    return () => { live = false; };
  }, [actions, threadId, revision, version, pages]);

  const waiting = useDotJobs((state) => state.jobs.some((job) => watching(job, Date.now())));
  const stale = useDotJobs((state) => unusable(state.status));
  useEffect(() => {
    if (!waiting && !stale) return;
    const timer = window.setTimeout(refresh, waiting ? POLL_MS : STATUS_POLL_MS);
    return () => window.clearTimeout(timer);
  }, [waiting, stale, version, revision]);
}

/** 한 페이지 더 펼친다. 지금 보이는 일의 수에서 정하므로 응답 전에 두 번 눌러도 한 페이지이다. */
function loadOlder() {
  useDotJobs.setState((state) => ({ pages: Math.ceil(state.jobs.length / DOT_JOBS_PAGE) + 1 }));
}

/** 입력창 옆의 "dot 에 보내기 ▾" 와 고르기 창이다. dot 은 입력창의 글만 받는다. */
export function DotSendButton({ draft }: { draft: ComposerDraft }) {
  const actions = useDotJobs((state) => state.actions);
  const threadId = useDotJobs((state) => state.threadId);
  const status = useDotJobs((state) => state.status);
  const jobs = useDotJobs((state) => state.jobs);
  const view = dotSendView(status, jobs);
  const [open, setOpen] = useState(false);
  const [picked, setPicked] = useState<DotSettings | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (!actions || !threadId || !view) return null;
  const settings = picked ?? view.initial;
  const text = draft.text.trim();
  const blocked = draft.attached ? t("conversation.dotTextOnly") : view.blocked;

  const send = async () => {
    setBusy(true);
    setError(null);
    const first = useDotJobs.getState().jobs.length === 0;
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
          <strong>{t("conversation.dotSendTo", { name: view.name })}</strong>
          <p className="muted">{t("conversation.dotOnlyComposer")}</p>
          {view.models.length > 0 && (
            <label className="muted dot-send-model">{t("conversation.model")}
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
            <button type="button" className="button" onClick={() => setOpen(false)}>{t("common.close")}</button>
            <button type="button" className="button primary" data-testid="dot-send-confirm" disabled={busy || !text || blocked !== null}
              onClick={() => void send()}>
              {view.queues ? t("conversation.dotQueue") : t("common.send")}
            </button>
          </div>
        </div>
      )}
      <button type="button" className="button" data-testid="dot-send-menu" aria-expanded={open}
        title={blocked ?? undefined} onClick={() => { setOpen(!open); setError(null); }}>
        {t("conversation.dotSendMenu")}
      </button>
    </span>
  );
}

/** 입력창 위의 줄이다: 이 대화의 dot 일의 수와 "dot 일 보기". 일이 없으면 줄이 없다. */
export function DotJobsLine() {
  const count = useDotJobs((state) => (state.actions ? dotCountText(state.jobs) : null));
  if (!count) return null;
  return (
    <div className="dot-jobs-line" data-testid="dot-jobs-line">
      <span className="badge">{count}</span>
      <button type="button" className="subtle-button" data-testid="dot-jobs-open" onClick={() => openPanel("dot-jobs")}>{t("conversation.dotJobs")}</button>
    </div>
  );
}

function DotJob({ job, name, actions, onQuote }: { job: Delegation; name: string; actions: DotActions; onQuote?(text: string): void }) {
  const view = dotCardView(job, name);
  /** 결과 읽기의 끝이다. `null` 은 아직 읽는 중이다. */
  const [read, setRead] = useState<{ text: string | null; error: string | null } | null>(null);
  const [reads, setReads] = useState(0);
  const result = read?.text;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const done = view.tone === "result";
  useEffect(() => {
    if (!done) return;
    let live = true;
    setRead(null);
    void actions.result(job.id).then((text) => { if (live) setRead({ text, error: null }); }, (failure: unknown) => {
      if (live) setRead({ text: null, error: failureText(failure instanceof Error ? failure.message : String(failure)) });
    });
    return () => { live = false; };
  }, [actions, job.id, done, reads]);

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
          {read?.error
            ? <p className="error" role="alert">{t("conversation.resultUnreadable", { reason: read.error })}</p>
            : <div data-testid="dot-job-result">{result ? <Markdown text={result} images={false} internalLinks={false} />
              : <p className="muted">{read ? t("conversation.resultEmpty") : t("conversation.readingResult")}</p>}</div>}
          {view.usage && <p className="muted">{view.usage}</p>}
        </>
      )}
      <div className="dot-card-actions">
        {read?.error && <button type="button" className="button" onClick={() => setReads((count) => count + 1)}>{t("common.retry")}</button>}
        {done && result && <button type="button" className="button primary" data-testid="dot-handoff" disabled={!onQuote}
          title={onQuote ? undefined : t("conversation.handoffElsewhere")} onClick={() => onQuote?.(result)}>{t("conversation.handToCodex")}</button>}
        {done && result && <button type="button" className="button" onClick={() => copyText(result, t("conversation.resultCopied"))}>{t("common.copy")}</button>}
        {view.canCancel && (
          <button type="button" className="button" data-testid="dot-cancel" disabled={busy}
            onClick={() => void act(async () => (await actions.cancel(job.id)).refused)}>{t("conversation.dotCancel")}</button>
        )}
        {view.canRetry && (
          <button type="button" className="button" data-testid="dot-retry" disabled={busy}
            onClick={() => void act(async () => { await actions.retry(job.id); return null; })}>{t("conversation.delegateAgain")}</button>
        )}
      </div>
      {error && <p className="error">{error}</p>}
    </li>
  );
}

/** 옆 패널 "dot 일" 이다: 이 대화의 일, 오래된 것부터. "Codex 에 넘기기" 는 결과를 입력창에 인용한다. 입력창이 없으면 `onQuote` 도 없다. */
export function DotJobsPanel({ onQuote }: { onQuote?(text: string): void }) {
  const actions = useDotJobs((state) => state.actions);
  const name = useDotJobs((state) => state.status?.name ?? "dot");
  const jobs = useDotJobs((state) => state.jobs);
  const more = useDotJobs((state) => state.more);
  if (!actions) return <p className="muted empty">{t("conversation.dotNeedsConversation")}</p>;
  return (
    <div className="dot-jobs" data-testid="dot-jobs-panel">
      <p className="muted">{t("conversation.dotOneByOne", { name })}</p>
      {more && <button type="button" className="subtle-button" data-testid="dot-jobs-older" onClick={loadOlder}>{t("conversation.dotOlder")}</button>}
      {jobs.length === 0 && <p className="muted">{t("conversation.dotNone")}</p>}
      <ol className="dot-jobs-list">
        {[...jobs].reverse().map((job) => <DotJob key={job.id} job={job} name={name} actions={actions} onQuote={onQuote} />)}
      </ol>
    </div>
  );
}
