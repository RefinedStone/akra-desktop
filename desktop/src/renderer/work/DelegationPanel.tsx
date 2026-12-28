import { type FormEvent, useCallback, useEffect, useRef, useState } from "react";

import { CHAT_CONVERSATION, type DelegatedChatSession } from "../../shared/delegatedChat";
import { locale, t } from "../../shared/i18n";
import { copyText } from "../conversation/copyText";
import { Markdown } from "../conversation/Markdown";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { setFormDraft, useFormDraft, useUiStore } from "../session/uiStore";
import { useAction } from "./useAction";
import { type AccountStatus, delegationWord } from "./delegationHints";

export interface DelegationSummary {
  id: string;
  label: string;
  status: string;
  backend: string;
  updatedAt: number;
}

export interface DelegationDetail extends DelegationSummary {
  hint?: string;
  canCancel: boolean;
  loginRequired?: boolean;
  canRetry?: boolean;
  conversationUrl?: string;
  result?: string;
  reason?: string;
  attempts?: readonly string[];
  fallbacks?: readonly string[];
  evidence?: readonly { source: string; observedAt: string; text?: string }[];
}

export interface DelegationJobs {
  jobs: readonly DelegationSummary[];
  myTurn: readonly { id: string; reason: string }[];
}

export interface DelegationBackend {
  name: string;
  status: string;
  details: readonly string[];
  hint?: string;
  needsLogin: boolean;
}

export interface DelegationActions {
  /** 장부만 읽는다. */
  jobs(): Promise<DelegationJobs>;
  /** Gateway 가 Codex 를 띄워 확인한다. 느리므로 패널을 열 때, 사람이 새로 고칠 때, 로그인 창을 닫을 때만 부른다. */
  backends(): Promise<readonly DelegationBackend[]>;
  onManualClosed(listener: () => void): () => void;
  accountStatus(): Promise<AccountStatus>;
  detail(id: string): Promise<DelegationDetail>;
  submit(text: string, session: DelegatedChatSession, key: string): Promise<string>;
  cancel(id: string): Promise<void>;
  retry(id: string, key: string): Promise<string>;
  openLogin(url?: string): Promise<void>;
}

type ReadState<T> =
  | { phase: "loading" }
  | { phase: "ready"; value: T }
  | { phase: "failed"; message: string; unsupported: boolean };

function readError(cause: unknown): Extract<ReadState<never>, { phase: "failed" }> {
  return {
    phase: "failed",
    message: cause instanceof Error ? cause.message : String(cause),
    unsupported: cause instanceof JsonRpcError && cause.code === -32601,
  };
}

/**
 * `version` 이 바뀔 때마다 읽는다. 읽는 중에 여러 번 바뀌면 끝난 뒤 한 번만 더 읽는다. Gateway 는 한 연결의 요청을 차례로
 * 처리하므로, 밀린 읽기가 사람의 취소를 늦추지 않게 한다. 다시 읽는 동안 앞의 값을 그대로 둔다.
 */
function useRead<T>(read: () => Promise<T>, enabled: boolean, version: string): ReadState<T> & { reading: boolean } {
  const [state, setState] = useState<ReadState<T>>({ phase: "loading" });
  const [reading, setReading] = useState(false);
  const [finished, setFinished] = useState(0);
  const running = useRef(false);
  const readVersion = useRef<string | null>(null);
  useEffect(() => {
    if (!enabled) readVersion.current = null;
    if (!enabled || running.current || readVersion.current === version) return;
    running.current = true;
    setReading(true);
    readVersion.current = version;
    void read().then(
      (value) => setState({ phase: "ready", value }),
      (cause: unknown) => setState(readError(cause)),
    ).finally(() => {
      running.current = false;
      setReading(false);
      setFinished((count) => count + 1);
    });
  }, [read, enabled, version, finished]);
  return { ...state, reading };
}

function DelegationDetailView({
  actions,
  id,
  version,
  reload,
  refresh,
  refreshing,
  openLogin,
  select,
  onQuote,
}: {
  actions: DelegationActions;
  id: string;
  version: string;
  /** 장부를 다시 읽는다. */
  reload(): void;
  /** 장부와 백엔드의 상태를 다시 읽는다. */
  refresh(): void;
  refreshing: boolean;
  openLogin(): Promise<void>;
  select(id: string): void;
  onQuote?: ((text: string) => void) | undefined;
}) {
  const state = useRead(useCallback(() => actions.detail(id), [actions, id]), true, version);
  const cancelAction = useAction();
  const login = useAction();
  const retry = useRef<string | null>(null);

  if (state.phase === "loading") return <p className="muted work-section" role="status">{t("work.readingDetail")}</p>;
  if (state.phase === "failed") return <p className="error work-section" role="alert">{state.message}</p>;
  const task = state.value;
  const trace = [
    { title: t("work.attempts"), lines: task.attempts ?? [] },
    { title: t("work.fallbacks"), lines: task.fallbacks ?? [] },
  ].filter(({ lines }) => lines.length > 0);
  return (
    <section className="work-section" data-testid="delegation-detail">
      <p className="delegation-text delegation-instruction">{task.label}</p>
      <div className="work-meta muted">{task.status} · {task.backend} · {new Date(task.updatedAt).toLocaleString(locale())}</div>
      {task.reason && <p className="muted">{task.reason}</p>}
      {task.hint && <p className="warning" data-testid="delegation-hint">{task.hint}</p>}
      <div className="delegation-actions">
        {task.loginRequired && <>
          <button type="button" disabled={login.busy} onClick={() => void login.run(openLogin)}>{t("work.checkAccount")}</button>
          <button type="button" disabled={refreshing} onClick={refresh}>{refreshing ? t("common.checking") : t("work.checkSame")}</button>
        </>}
        {task.conversationUrl && (
          <button type="button" disabled={cancelAction.busy} onClick={() => void cancelAction.run(
            () => actions.openLogin(task.conversationUrl),
          )}>{t("work.openChat")}</button>
        )}
        {task.canRetry && (
          <button type="button" disabled={cancelAction.busy} onClick={() => void cancelAction.run(async () => {
            retry.current ??= crypto.randomUUID();
            select(await actions.retry(id, retry.current));
            retry.current = null;
            reload();
          })}>{t("work.delegateAgain")}</button>
        )}
        {task.canCancel && (
          <button type="button" disabled={cancelAction.busy} onClick={() => void cancelAction.run(async () => {
            await actions.cancel(id);
            reload();
          })}>{cancelAction.busy ? t("work.cancelling") : t("work.cancelDelegation")}</button>
        )}
      </div>
      {login.error && <p role="alert" className="error">{login.error}</p>}
      {cancelAction.error && <p className="error" role="alert">{cancelAction.error}</p>}
      {task.result != null && (
        <>
          <h3>{t("work.result")}</h3>
          <div data-testid="delegation-result"><Markdown text={task.result} images={false} internalLinks={false} /></div>
          <div className="delegation-actions">
            {onQuote && <button type="button" onClick={() => onQuote(task.result!)}>{t("work.quote")}</button>}
            <button type="button" onClick={() => copyText(task.result!, t("work.resultCopied"))}>{t("work.copyResult")}</button>
          </div>
        </>
      )}
      <details data-testid="delegation-trace">
        <summary className="muted">{t("work.record")}</summary>
        <p className="muted delegation-text">{t("work.delegationId", { id: task.id })}</p>
        {trace.map(({ title, lines }) => <div key={title}>
          <h3>{title}</h3>
          <ul>{lines.map((line, index) => <li key={index}>{line}</li>)}</ul>
        </div>)}
        {!!task.evidence?.length && (
          <>
            <h3>{t("work.evidence")}</h3>
            <ul>{task.evidence.map((item, index) => (
              <li key={index} className="work-item">
                <div className="work-meta muted">{item.source} · <time dateTime={item.observedAt}>{new Date(item.observedAt).toLocaleString(locale())}</time></div>
                {item.text && <p className="delegation-text">{item.text}</p>}
              </li>
            ))}</ul>
          </>
        )}
      </details>
    </section>
  );
}

/** 목록의 한 줄이다. 지시 글의 첫 줄로 구별한다. `note` 는 사람이 할 일이다. */
function DelegationRow({ task, note, selected, select }: { task: DelegationSummary; note?: string; selected: boolean; select(id: string): void }) {
  return (
    <li>
      <button type="button" className="delegation-row" aria-pressed={selected} onClick={() => select(task.id)} data-testid={`delegation-job-${task.id}`}>
        <span className="delegation-row-title">{task.label}</span>
        <span className={note ? "warning" : "muted"}>{note ?? task.status}</span>
      </button>
    </li>
  );
}

type DelegationTarget = { mode: DelegatedChatSession["mode"]; chatUrl: string };
/** `id` 는 초안 하나의 이름이다. 접수되어 초안을 지우면 다음 초안은 새 이름을 받는다. */
type DelegationForm = DelegationTarget & { text: string; id: string };

/** 답을 잃은 뒤 같은 초안의 같은 글을 같은 대상에 다시 내면 같은 키이다. 글에서 만들므로 앱을 다시 켜도 같다. */
async function submissionKey(id: string, text: string, target: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(JSON.stringify([text, target])));
  return `${id}-${Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("")}`;
}

/** `changes` 는 커널이 위임이 바뀔 때마다 올리는 수이다. 바뀌면 목록과 고른 위임을 다시 읽는다. `retry` 는 커널에 붙지 못했을 때만 있다. `onQuote` 는 결과를 받을 입력창이 있을 때만 있다. */
export function DelegationPanel({ workspace, actions, changes, ready, message, retry, onQuote }: { workspace: string | null; actions: DelegationActions; changes: number; ready: boolean; message: string; retry?: (() => void) | undefined; onQuote?: ((text: string) => void) | undefined }) {
  const draftKey = `delegation:${workspace ?? ""}`;
  // 접수한 뒤에도 고른 대상은 패널을 닫을 때까지 남는다.
  const [lastTarget, setLastTarget] = useState<DelegationTarget>({ mode: "new", chatUrl: "" });
  const form: DelegationForm = useFormDraft<DelegationForm>(draftKey) ?? { ...lastTarget, text: "", id: crypto.randomUUID() };
  const { text: draft, mode, chatUrl } = form;
  const edit = (change: Partial<DelegationForm>) => setFormDraft(draftKey, { ...form, ...change });
  const [selected, setSelected] = useState<string | null>(null);
  const [reloads, setReloads] = useState(0);
  const [refreshes, setRefreshes] = useState(0);
  const submitAction = useAction();
  const loginAction = useAction();
  const reload = useCallback(() => setReloads((value) => value + 1), []);
  const refresh = useCallback(() => setRefreshes((value) => value + 1), []);
  // 로그인 창을 닫으면 계정이 바뀌었을 수 있다. 어느 단추로 열었든 한 번 다시 읽는다.
  const awaitingLogin = useRef(false);
  useEffect(() => actions.onManualClosed(() => {
    if (!awaitingLogin.current) return;
    awaitingLogin.current = false;
    refresh();
  }), [actions, refresh]);
  const openLogin = useCallback(async () => {
    awaitingLogin.current = true;
    try { await actions.openLogin(); } catch (error) { awaitingLogin.current = false; throw error; }
  }, [actions]);
  const version = `${changes}:${reloads}:${refreshes}`;
  const list = useRead(actions.jobs, ready, version);
  const status = useRead(actions.backends, ready && list.phase !== "loading", String(refreshes));

  function submit(event: FormEvent) {
    event.preventDefault();
    const text = draft.trim();
    if (!text || !ready || list.phase !== "ready") return;
    const target = mode === "continue" ? chatUrl.trim() : "";
    if (mode === "continue" && !CHAT_CONVERSATION.test(target)) return;
    void submitAction.run(async () => {
      const submitted = useUiStore.getState().drafts[draftKey];
      const session: DelegatedChatSession = mode === "continue" ? { mode, chatUrl: target } : { mode };
      const id = await actions.submit(text, session, await submissionKey(form.id, text, target));
      setLastTarget({ mode, chatUrl });
      // 기다리는 동안 패널을 다시 열고 고친 글은 지우지 않는다.
      if (useUiStore.getState().drafts[draftKey] === submitted) setFormDraft(draftKey, null);
      setSelected(id);
      reload();
    });
  }

  const unsupported = list.phase === "failed" && list.unsupported;
  const validTarget = mode === "new" || CHAT_CONVERSATION.test(chatUrl.trim());
  const jobs = list.phase === "ready" ? list.value.jobs : [];
  const waiting = list.phase === "ready" ? list.value.myTurn : [];
  const backends = status.phase === "ready" ? status.value : [];
  const others = jobs.filter(({ id }) => !waiting.some((item) => item.id === id));
  return (
    <section className="work-panel" aria-label={t("work.chatgptDelegation")} data-testid="delegation-panel">
      <div className="work-header">
        <strong>{t("work.chatgptDelegation")}</strong>
        <div className="work-actions">
          {selected && <button type="button" onClick={() => setSelected(null)}>{t("work.newDelegation")}</button>}
          {retry ? <button type="button" onClick={retry}>{t("common.retry")}</button>
            : <button type="button" disabled={!ready || list.phase === "loading" || status.reading} onClick={refresh}>{status.reading ? t("common.checking") : t("common.refresh")}</button>}
        </div>
      </div>
      {!ready && <p className="muted work-section" role="status">{message}</p>}
      {ready && !unsupported && (
        <details className="work-section delegation-backends" data-testid="delegation-backends" open={backends.some(({ needsLogin, hint }) => needsLogin || hint)}>
          <summary>{status.phase === "loading" ? t("work.checkingBoth") : status.phase === "failed" ? t("work.stateUnknown", { reason: status.message })
            : backends.map((backend) => `${backend.name} ${backend.status}`).join(" · ")}</summary>
          <ul>{backends.map((backend) => (backend.details.length > 0 || backend.hint) && (
            <li key={backend.name}>
              <span className="muted">{[backend.name, ...backend.details].join(" · ")}</span>
              {backend.hint && <p className="warning">{backend.hint}</p>}
            </li>
          ))}</ul>
          <button type="button" disabled={loginAction.busy} onClick={() => void loginAction.run(openLogin)}>
            {loginAction.busy ? t("work.opening") : t("work.openLogin")}
          </button>
          {loginAction.error && <p className="error" role="alert">{loginAction.error}</p>}
        </details>
      )}
      {ready && <div className="delegation-list">
        {list.phase === "loading" && <p className="muted" role="status">{t("work.readingList")}</p>}
        {list.phase === "failed" && (
          <p className="error" role="alert">{unsupported ? t("work.delegationUnsupported") : list.message}</p>
        )}
        {waiting.length > 0 && <section data-testid="delegation-my-turn">
          <h3>{t("work.myTurn", { count: waiting.length })}</h3>
          <ul>{waiting.map(({ id, reason }) => (
            <DelegationRow key={id} selected={selected === id} select={setSelected} note={reason === "login_required" ? t("work.accountCheckNeeded") : delegationWord(reason)}
              task={jobs.find((job) => job.id === id) ?? { id, label: t("work.delegationLabel", { id: id.slice(0, 12) }), status: "", backend: "", updatedAt: 0 }} />
          ))}</ul>
        </section>}
        {list.phase === "ready" && (others.length > 0 || waiting.length === 0) && <section>
          {waiting.length > 0 && <h3>{t("work.otherDelegations")}</h3>}
          {others.length === 0 ? <p className="muted">{t("work.noDelegations")}</p>
            : <ul>{others.map((task) => <DelegationRow key={task.id} task={task} selected={selected === task.id} select={setSelected} />)}</ul>}
        </section>}
      </div>}
      <div className="delegation-lower" key={selected}>
        {ready && selected ? <DelegationDetailView key={selected} actions={actions} id={selected} version={version} reload={reload} refresh={refresh} refreshing={status.reading} openLogin={openLogin} select={setSelected} onQuote={onQuote} />
          : <form className="work-section work-form delegation-form" onSubmit={submit}>
            <label>
              {t("work.instruction")}
              <textarea value={draft} rows={4} disabled={submitAction.busy || unsupported} onChange={(event) => edit({ text: event.target.value })} />
            </label>
            <label>
              {t("work.targetChat")}
              <select value={mode} disabled={submitAction.busy || unsupported} onChange={(event) => edit({ mode: event.target.value === "continue" ? "continue" : "new" })}>
                <option value="new">{t("work.newChat")}</option>
                <option value="continue">{t("work.existingChat")}</option>
              </select>
            </label>
            {mode === "continue" && <label>
              {t("work.chatAddress")}
              <input type="url" value={chatUrl} disabled={submitAction.busy || unsupported} onChange={(event) => edit({ chatUrl: event.target.value })} required />
              <span className="muted">{t("work.chatAddressHint")}</span>
            </label>}
            <button type="submit" disabled={!ready || !validTarget || !draft.trim() || submitAction.busy || list.phase !== "ready"}>
              {submitAction.busy ? t("work.submitting") : t("work.delegateText")}
            </button>
            {submitAction.error && <p className="error" role="alert">{submitAction.error}</p>}
          </form>}
      </div>
    </section>
  );
}
