import { type FormEvent, useEffect, useRef, useState } from "react";
import { locale, t } from "../../shared/i18n";
import { type AccountStatus, delegationWord } from "./delegationHints";
import { createTunnelRefresh } from "./tunnelRefresh";
import { connectionVerdict, delegationVerdict, type Verdict } from "./tunnelVerdict";
import type { DelegatedChatSettingsState } from "../../shared/delegatedChatSettings";
import { openSettings } from "../session/uiStore";
import type { TunnelControlRequest, TunnelImageJob, TunnelMonitorBridge, TunnelObservation } from "../../shared/tunnelMonitor";

const installs = { ready: t("work.installed"), missing: t("work.installMissing"), invalid: t("work.installInvalid") };
const connections = { connected: t("common.connected"), offline: t("work.notConnected"), unknown: t("common.unknown") };
const reasons = { config_missing: t("work.noConfig"), config_invalid: t("work.configError"), runtime_stopped: t("common.off"), runtime_unready: t("work.notReady"), stale: t("work.noContact"), failed: t("work.checkFailed") };
const delegations = { this_app: t("work.runsHere"), other_app: t("work.runsElsewhere"), waiting: t("work.waiting"), off: t("common.off"), unknown: t("work.checkFailed") };
const logins = { ready: t("common.signedIn"), login_required: t("work.signInNeeded"), challenge: t("common.needsCheck"), unknown: t("common.unknown"), off: t("work.delegationOff") };
const imageStates: Record<string, string> = {
  queued: t("work.waiting"), starting: t("work.imageStarting"), attaching: t("work.imageAttaching"), attached: t("work.imageAttached"),
  submitting: t("work.imageSubmitting"), submitted: t("work.imageSubmitted"), waiting: t("work.imageWaiting"), downloading: t("work.imageDownloading"),
  completed: t("common.done"), blocked: t("work.imageBlocked"), failed: t("common.failed"), interrupted: t("work.interrupted"), cancelled: t("work.imageCancelled"),
};

function evidence({ connection, reason, pollAgeSeconds }: TunnelObservation) {
  if (connection === "connected") return pollAgeSeconds === undefined ? "" : t("work.lastContact", { seconds: pollAgeSeconds });
  return reasons[reason ?? "failed"];
}

/** 시작한 뒤 이어질 때까지 다시 확인하는 간격과 가장 긴 시간이다. */
const START_POLL_MS = 3_000, START_WAIT_MS = 60_000;

function VerdictLine({ warn, text, next }: Verdict) {
  return <p role="status" className={warn ? "warning" : undefined}><strong>{text}</strong>{next && <> {next}</>}</p>;
}

/** 기록을 다시 읽으면(`revision`) 결과도 다시 읽는다. 그동안 앞의 그림을 둔다. */
function Preview({ bridge, job, revision }: { bridge: TunnelMonitorBridge; job: TunnelImageJob; revision: number }) {
  const [url, setUrl] = useState("");
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let current = true;
    setFailed(false);
    bridge.preview(job.id).then(value => { if (current) setUrl(value); },
      () => { if (current) setFailed(true); });
    return () => { current = false; };
  }, [bridge, job.id, revision]);
  if (failed) return <p role="alert">{t("work.savedResultFailed")}</p>;
  return url ? <img className="tunnel-preview" src={url} alt={job.requestId + ` ${t("work.imageResult")}`} onError={() => setFailed(true)} />
    : <p role="status">{t("work.readingResult")}</p>;
}

function ImageJobs({ bridge }: { bridge: TunnelMonitorBridge }) {
  const [list, setList] = useState<Awaited<ReturnType<TunnelMonitorBridge["images"]>> | null>(null);
  const [revision, setRevision] = useState(0);
  const [failed, setFailed] = useState(false);
  const [selected, select] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    setFailed(false);
    bridge.images().then(value => { if (current) setList(value); }, () => { if (current) setFailed(true); });
    return () => { current = false; };
  }, [bridge, revision]);
  return <section className="work-section">
    <h3>{t("work.imageJobs")}</h3>
    <p className="muted">{t("work.imageJobsHint")}</p>
    <button type="button" onClick={() => setRevision(value => value + 1)}>{t("work.refreshJobs")}</button>
    {failed ? <p role="alert">{t("work.jobsUnreadable")}</p>
      : !list ? <p role="status">{t("work.readingJobs")}</p> : <>
        {list.skipped > 0 && <p className="warning">{t("work.jobsSkipped", { count: list.skipped })}</p>}
        {!list.jobs.length && <p>{t("work.noImageJobs")}</p>}
        <ul>{list.jobs.map(job => <li className="work-item" key={job.id}>
          <strong>{job.requestId}</strong> · {imageStates[job.state] ?? t("common.unknown")}
          <div className="work-meta muted" title={job.id}>{new Date(job.updatedAt).toLocaleString(locale())}</div>
          {job.hasPreview && <button type="button" aria-expanded={selected === job.id}
            onClick={() => select(selected === job.id ? null : job.id)}>{selected === job.id ? t("work.closePreview") : t("work.showPreview")}</button>}
          {selected === job.id && job.hasPreview && <Preview bridge={bridge} job={job} revision={revision} />}
        </li>)}</ul>
      </>}
  </section>;
}

function TunnelControls({ bridge, connected, refresh, onStarted }: { bridge: TunnelMonitorBridge; connected: boolean; refresh: () => void; onStarted: (started: boolean) => void }) {
  const [configured, setConfigured] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState("");

  async function run(request: TunnelControlRequest) {
    setBusy(true);
    setFeedback("");
    try {
      const result = await bridge.control(request);
      if (result.status === "ok") {
        if (request.operation === "configure") setConfigured(true);
        if (request.operation === "start" || request.operation === "stop") onStarted(request.operation === "start");
        if (request.operation === "configuration") setConfigured(result.configured === true);
      } else {
        setFeedback(result.status === "busy" ? t("work.tunnelBusy")
          : result.status === "external" ? t("work.tunnelForeign") : t("work.tunnelFailed"));
      }
      return result.status;
    } catch {
      setFeedback(t("work.tunnelFailed"));
      return "failed";
    } finally {
      setBusy(false);
      if (request.operation !== "configuration") refresh();
    }
  }

  useEffect(() => {
    let current = true;
    bridge.control({ operation: "configuration" }).then(result => {
      if (!current) return;
      if (result.status === "ok") setConfigured(result.configured === true);
      else setFeedback(t("work.tunnelConfigUnknown"));
    }, () => { if (current) setFeedback(t("work.tunnelConfigUnknown")); });
    return () => { current = false; };
  }, [bridge]);

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = event.currentTarget;
    const data = new FormData(form);
    const tunnelId = String(data.get("tunnelId") ?? "").trim();
    const runtimeApiKey = String(data.get("runtimeApiKey") ?? "").trim();
    const status = await run({ operation: "configure", tunnelId, runtimeApiKey });
    if (status !== "busy") form.reset();
  }

  return <div>
    {configured === null && (feedback ? <button type="button" disabled={busy}
      onClick={() => void run({ operation: "configuration" })}>{t("work.checkConfigAgain")}</button> : <p role="status">{t("work.checkingConfig")}</p>)}
    {configured === false && <form className="work-form" onSubmit={save}>
      <label>Tunnel ID<input name="tunnelId" required maxLength={128} autoComplete="off" disabled={busy} /></label>
      <label>{t("work.runtimeKey")}<input name="runtimeApiKey" type="password" required maxLength={4096} autoComplete="off" disabled={busy} /></label>
      <button type="submit" disabled={busy}>{t("work.saveTunnelConfig")}</button>
    </form>}
    {configured && <div className="work-actions">
      <button type="button" disabled={busy || connected} onClick={() => void run({ operation: "start" })}>{t("work.startTunnel")}</button>
      <button type="button" disabled={busy} onClick={() => void run({ operation: "stop" })}>{t("work.stopTunnel")}</button>
    </div>}
    {busy && <p role="status">{t("work.tunnelWorking")}</p>}
    {feedback && <p role="alert">{feedback}</p>}
  </div>;
}

export function TunnelMonitor({ bridge, openDelegation, readAccount, delegationSettings }: { bridge: TunnelMonitorBridge; openDelegation?: () => void; readAccount?: () => Promise<AccountStatus>; delegationSettings?: DelegatedChatSettingsState | null }) {
  const [observation, setObservation] = useState<TunnelObservation | null>(null);
  const [loading, setLoading] = useState(true);
  const [failed, setFailed] = useState(false);
  const [startedAt, setStartedAt] = useState<number | null>(null);
  const [installation, setInstallation] = useState<"idle" | "working" | "failed">("idle");
  const [imagesOpen, setImagesOpen] = useState(false);
  const [account, setAccount] = useState<AccountStatus | null>(null);
  const [toolHosts, setToolHosts] = useState<Awaited<ReturnType<TunnelMonitorBridge["toolHosts"]>> | null>(null);
  const refreshRef = useRef<(() => void) | null>(null);
  useEffect(() => {
    let current = true;
    bridge.toolHosts().then(value => { if (current) setToolHosts(value); }, () => { if (current) setToolHosts({ status: "invalid", version: null, defaultToolHost: null, hosts: [] }); });
    const reader = createTunnelRefresh(bridge, readAccount, state => {
      // 창으로 돌아올 때마다 다시 읽는다. 새 답이 올 때까지 앞의 값을 둔다.
      setLoading(state.phase === "loading");
      if (state.phase === "failed") setFailed(true);
      if (state.phase !== "ready") return;
      setFailed(false);
      setObservation(state.observation);
      setAccount(state.account);
    });
    refreshRef.current = reader.refresh;
    window.addEventListener("focus", reader.refresh);
    reader.refresh();
    return () => {
      window.removeEventListener("focus", reader.refresh);
      reader.dispose();
      current = false;
      refreshRef.current = null;
    };
  }, [bridge, readAccount]);
  async function installTunnel() {
    setInstallation("working");
    try {
      await bridge.install();
      refreshRef.current?.();
      setInstallation("idle");
    } catch {
      setInstallation("failed");
    }
  }
  /** 마지막으로 읽은 상태이다. 읽지 못했으면 옛 값을 지금의 것으로 보이지 않는다. */
  const seen = failed ? null : observation;
  const connected = seen?.connection === "connected";
  // 읽기가 끝난 뒤에 다음 읽기를 정한다. 읽는 중에 다시 부르면 지금 읽는 답을 버린다.
  useEffect(() => {
    if (startedAt === null || loading) return;
    if (connected || Date.now() - startedAt > START_WAIT_MS) return setStartedAt(null);
    const timer = window.setTimeout(() => refreshRef.current?.(), START_POLL_MS);
    return () => window.clearTimeout(timer);
  }, [startedAt, connected, loading]);
  return <section className="work-panel" aria-label={t("work.tunnelState")}>
    <div className="work-header"><strong>{t("work.tunnelState")}</strong>
      <button type="button" disabled={loading} onClick={() => refreshRef.current?.()}>{t("work.refreshConnection")}</button></div>
    <div className="work-scroll">
      <section className="work-section" aria-label={t("work.pcTools")}>
        <h3>{t("work.pcTools")}</h3>
        {seen ? <VerdictLine {...connectionVerdict(seen)} />
          : failed ? <p role="alert">{t("work.stateUnreadable")}</p> : <p role="status">{t("work.checkingState")}</p>}
        {seen?.managedInstall === "available" && <button type="button" disabled={installation === "working"}
          onClick={() => void installTunnel()}>{t("work.installTunnel")}</button>}
        {installation === "working" && <p role="status">{t("work.verifyingInstall")}</p>}
        {installation === "failed" && <p role="alert">{t("work.installFailed")}</p>}
        {seen?.managedInstall === "invalid" && <p role="alert">{t("work.packageUnknown")}</p>}
        {observation?.managedControl && <TunnelControls bridge={bridge} connected={connected}
          refresh={() => refreshRef.current?.()} onStarted={(started) => setStartedAt(started ? Date.now() : null)} />}
      </section>
      <section className="work-section" aria-label={t("work.delegateToChatgpt")}>
        <h3>{t("work.delegateToChatgpt")}</h3>
        <VerdictLine {...delegationVerdict(delegationSettings, openDelegation !== undefined, seen, account)} />
        <div className="work-actions">
          {openDelegation && <button type="button" onClick={openDelegation}>{t("work.openDelegation")}</button>}
          <button type="button" onClick={() => openSettings("connect")}>{t("work.delegationSettings")}</button>
        </div>
      </section>
      <details className="work-section" data-testid="tunnel-facts">
        <summary>{t("work.detailedState")}</summary>
        <dl className="task-result-facts">
          <dt>{t("work.tunnelInstallation")}</dt><dd>{seen ? installs[seen.install] : t("common.unknown")}
            {seen?.managedInstall === "installed" && <div className="work-meta muted">{t("work.installInDesktop")}</div>}</dd>
          <dt>{t("work.serverConnection")}</dt><dd>{seen ? connections[seen.connection] : t("common.unknown")}
            {seen && <div className="work-meta muted">{evidence(seen)}</div>}</dd>
          <dt>{t("work.chatgptLogin")}</dt><dd>{seen ? logins[seen.chatLogin] : t("common.unknown")}</dd>
          <dt>{t("work.accountMatch")}</dt><dd>{readAccount ? delegationWord((seen && account) || "unknown") : openDelegation ? t("work.accountAfterFolder") : t("common.unknown")}</dd>
          <dt>{t("work.delegationRunner")}</dt><dd>{seen ? delegations[seen.delegation] : t("common.unknown")}</dd>
          <dt>{t("work.checkedAt")}</dt><dd>{observation ? new Date(observation.checkedAt).toLocaleString(locale()) : t("work.none")}</dd>
        </dl>
      </details>
      <section className="work-section" aria-label={t("work.toolPlaces")}>
        <h3>{t("work.toolPlaces")}</h3>
        {!toolHosts ? <p role="status">{t("common.loading")}</p>
          : toolHosts.status === "missing" ? <p className="muted">{t("work.noToolPlaces")}</p>
          : toolHosts.status === "invalid" ? <p className="warning" role="status">{t("work.toolsFileInvalid")}</p>
          : toolHosts.hosts.length === 0 ? <p className="muted">{t("work.toolPlacesEmpty")}</p>
          : <ul>{toolHosts.hosts.map(host => <li className="work-item" key={host.id}>
              <strong>{host.label}</strong>{host.id === toolHosts.defaultToolHost && <span className="muted"> · {t("work.default")}</span>}
              <div className="work-meta muted">{host.name} · {host.location === "remote" ? t("common.remote") : seen ? t("work.thisPcState", { state: connections[seen.connection] }) : t("common.thisPc")}</div>
            </li>)}</ul>}
      </section>
      <section className="work-section">
        <button type="button" aria-expanded={imagesOpen} onClick={() => setImagesOpen(!imagesOpen)}>{imagesOpen ? t("work.hideImageJobs") : t("work.showImageJobs")}</button>
      </section>
      {imagesOpen && <ImageJobs bridge={bridge} />}
    </div>
  </section>;
}
