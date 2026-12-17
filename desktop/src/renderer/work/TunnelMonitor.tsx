import { type FormEvent, useEffect, useRef, useState } from "react";
import { createTunnelRefresh } from "./tunnelRefresh";
import type { DelegatedChatSettingsState } from "../../shared/delegatedChatSettings";
import { useUiStore } from "../session/uiStore";
import { delegatedChatSettingsText } from "../views/useDelegatedChatSettings";
import type { TunnelControlRequest, TunnelImageJob, TunnelMonitorBridge, TunnelObservation } from "../../shared/tunnelMonitor";

const installs = { ready: "설치됨", missing: "설치 파일 없음", invalid: "설치 확인 필요" };
const connections = { connected: "연결됨", offline: "오프라인", unknown: "미확인" };
const reasons = { config_missing: "설정 없음", config_invalid: "설정 파일 오류", runtime_stopped: "런타임 꺼짐", runtime_unready: "런타임 준비 안 됨", stale: "poll 지연", failed: "확인 실패" };
const delegations = { this_app: "이 앱이 실행 중", other_app: "다른 앱이 사용 중", waiting: "대기", off: "꺼짐", unknown: "확인 실패" };
const logins = { ready: "로그인됨", login_required: "로그인 필요", challenge: "확인 필요", unknown: "미확인", off: "위임 꺼짐" };
const imageStates: Record<string, string> = {
  queued: "대기", starting: "시작 중", attaching: "첨부 중", attached: "첨부 완료",
  submitting: "제출 중", submitted: "제출됨", waiting: "결과 대기", downloading: "다운로드 중",
  completed: "완료", blocked: "차단", failed: "실패", interrupted: "중단", cancelled: "취소",
};

function evidence({ connection, reason, pollAgeSeconds }: TunnelObservation) {
  if (connection === "connected") return pollAgeSeconds === undefined ? "" : `마지막 poll ${pollAgeSeconds}초 전`;
  return reasons[reason ?? "failed"];
}

function Preview({ bridge, job }: { bridge: TunnelMonitorBridge; job: TunnelImageJob }) {
  const [url, setUrl] = useState("");
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let current = true;
    bridge.preview(job.id).then(value => { if (current) setUrl(value); },
      () => { if (current) setFailed(true); });
    return () => { current = false; };
  }, [bridge, job.id]);
  if (failed) return <p role="alert">보관된 결과를 열 수 없습니다. 작업 기록을 다시 읽으세요.</p>;
  return url ? <img className="tunnel-preview" src={url} alt={job.requestId + " 이미지 결과"} onError={() => setFailed(true)} />
    : <p role="status">결과 읽는 중…</p>;
}

function ImageJobs({ bridge }: { bridge: TunnelMonitorBridge }) {
  const [list, setList] = useState<Awaited<ReturnType<TunnelMonitorBridge["images"]>> | null>(null);
  const [revision, setRevision] = useState(0);
  const [failed, setFailed] = useState(false);
  const [selected, select] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    setFailed(false);
    setList(null);
    bridge.images().then(value => { if (current) setList(value); }, () => { if (current) setFailed(true); });
    return () => { current = false; };
  }, [bridge, revision]);
  return <section className="work-section">
    <h3>이미지 작업</h3>
    <p className="muted">이 PC의 현재 사용자 · Tunnel 작업자가 마지막으로 기록한 상태입니다.</p>
    <button type="button" onClick={() => setRevision(value => value + 1)}>작업 기록 다시 읽기</button>
    {failed ? <p role="alert">작업 기록을 읽을 수 없습니다. Tunnel 작업자 폴더를 확인하세요.</p>
      : !list ? <p role="status">작업 기록 읽는 중…</p> : <>
        {list.skipped > 0 && <p className="warning">읽을 수 없는 기록 {list.skipped}개</p>}
        {!list.jobs.length && <p>표시할 이미지 작업이 없습니다.</p>}
        <ul>{list.jobs.map(job => <li className="work-item" key={job.id}>
          <strong>{job.requestId}</strong> · {imageStates[job.state] ?? "미확인"}
          <div className="work-meta muted"><code>{job.id}</code> · {new Date(job.updatedAt).toLocaleString()}</div>
          {job.hasPreview && <button type="button" aria-expanded={selected === job.id}
            onClick={() => select(selected === job.id ? null : job.id)}>{selected === job.id ? "미리보기 닫기" : "결과 미리보기"}</button>}
          {selected === job.id && job.hasPreview && <Preview bridge={bridge} job={job} />}
        </li>)}</ul>
      </>}
  </section>;
}

function TunnelControls({ bridge, connected, refresh }: { bridge: TunnelMonitorBridge; connected: boolean; refresh: () => void }) {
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
        if (request.operation === "configuration") setConfigured(result.configured === true);
      } else {
        setFeedback(result.status === "busy" ? "다른 Tunnel 작업이 진행 중입니다. 잠시 뒤 다시 시도하세요." : "Tunnel 관리 작업에 실패했습니다. 다시 시도하세요.");
      }
      return result.status;
    } catch {
      setFeedback("Tunnel 관리 작업에 실패했습니다. 다시 시도하세요.");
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
      else setFeedback("Tunnel 설정 상태를 확인할 수 없습니다.");
    }, () => { if (current) setFeedback("Tunnel 설정 상태를 확인할 수 없습니다."); });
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

  return <section className="work-section" aria-label="Desktop Tunnel 관리">
    {configured === null && (feedback ? <button type="button" disabled={busy}
      onClick={() => void run({ operation: "configuration" })}>설정 상태 다시 확인</button> : <p role="status">Tunnel 설정 확인 중…</p>)}
    {configured === false && <form className="work-form" onSubmit={save}>
      <label>Tunnel ID<input name="tunnelId" required maxLength={128} autoComplete="off" disabled={busy} /></label>
      <label>Runtime API 키<input name="runtimeApiKey" type="password" required maxLength={4096} autoComplete="off" disabled={busy} /></label>
      <button type="submit" disabled={busy}>Tunnel 설정 저장</button>
    </form>}
    {configured && <>
      <button type="button" disabled={busy || connected} onClick={() => void run({ operation: "start" })}>Tunnel 시작</button>
      <button type="button" disabled={busy} onClick={() => void run({ operation: "stop" })}>Tunnel 중지</button>
    </>}
    {busy && <p role="status">Tunnel 작업 중…</p>}
    {feedback && <p role="alert">{feedback}</p>}
  </section>;
}

export function TunnelMonitor({ bridge, openDelegation, readAccount, delegationSettings }: { bridge: TunnelMonitorBridge; openDelegation?: () => void; readAccount?: () => Promise<string>; delegationSettings?: DelegatedChatSettingsState | null }) {
  const [observation, setObservation] = useState<TunnelObservation | null>(null);
  const [phase, setPhase] = useState<"loading" | "ready" | "failed">("loading");
  const [installation, setInstallation] = useState<"idle" | "working" | "failed">("idle");
  const [imagesOpen, setImagesOpen] = useState(false);
  const [account, setAccount] = useState("미확인");
  const [toolHosts, setToolHosts] = useState<Awaited<ReturnType<TunnelMonitorBridge["toolHosts"]>> | null>(null);
  const refreshRef = useRef<(() => void) | null>(null);
  useEffect(() => {
    let current = true;
    bridge.toolHosts().then(value => { if (current) setToolHosts(value); }, () => { if (current) setToolHosts({ status: "invalid", version: null, defaultToolHost: null, hosts: [] }); });
    const reader = createTunnelRefresh(bridge, readAccount, state => {
      setPhase(state.phase);
      if (state.phase === "ready") {
        setObservation(state.observation);
        setAccount(state.account);
      } else {
        setAccount("미확인");
      }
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
  const loading = phase === "loading";
  return <section className="work-panel" aria-label="Tunnel 연결 상태">
    <div className="work-header"><strong>Tunnel 연결 상태</strong>
      <button type="button" disabled={loading} onClick={() => refreshRef.current?.()}>연결 상태 다시 확인</button></div>
    <div className="work-scroll"><section className="work-section">
      {phase === "loading" && <p role="status">상태 확인 중…</p>}
      {phase === "failed" && <p role="alert">현재 상태를 읽을 수 없습니다. Tunnel Launcher에서 연결을 확인하세요.</p>}
      {observation && <p className="muted">마지막 조회 · {new Date(observation.checkedAt).toLocaleString()}</p>}
      <dl className="task-result-facts">
        <dt>Tunnel 설치</dt><dd>{phase === "ready" && observation ? installs[observation.install] : "미확인"}
          {phase === "ready" && observation?.managedInstall === "installed" && <div className="work-meta muted">Desktop에서 설치</div>}</dd>
        <dt>컨트롤 플레인 연결</dt><dd>{phase === "ready" && observation ? connections[observation.connection] : "미확인"}
          {phase === "ready" && observation && <div className="work-meta muted">{evidence(observation)}</div>}</dd>
        <dt>ChatGPT 로그인</dt><dd>{phase === "ready" && observation ? logins[observation.chatLogin] : "미확인"}</dd>
        <dt>Codex 계정 일치</dt><dd>{readAccount ? account : openDelegation ? "작업 폴더를 선택하면 확인" : "미확인"}</dd>
        <dt>ChatGPT 위임</dt><dd>{delegationSettings ? delegatedChatSettingsText(delegationSettings) : openDelegation ? "활성화됨" : "이 환경에서 꺼짐"}</dd>
        <dt>위임 실행기</dt><dd>{phase === "ready" && observation ? delegations[observation.delegation] : "미확인"}</dd>
      </dl>
      {phase === "ready" && observation?.managedInstall === "available" && <button type="button" disabled={installation === "working"}
        onClick={() => void installTunnel()}>Tunnel 설치</button>}
      {installation === "working" && <p role="status">Tunnel 설치본을 읽고 검증하는 중…</p>}
      {installation === "failed" && <p role="alert">Tunnel 설치에 실패했습니다. 다시 시도하세요.</p>}
      {phase === "ready" && observation?.managedInstall === "invalid" && <p role="alert">Desktop의 Tunnel 설치본을 확인할 수 없습니다.</p>}
      {observation?.managedControl && <TunnelControls bridge={bridge} connected={observation.connection === "connected"}
        refresh={() => refreshRef.current?.()} />}
      {phase === "ready" && observation?.connection !== "connected" && !observation?.managedControl && <p className="muted">Tunnel Launcher에서 상태를 확인한 뒤 다시 조회하세요.</p>}
      <section className="work-section" aria-label="ChatGPT 도구 실행 위치">
        <h3>ChatGPT 도구 실행 위치</h3>
        {!toolHosts ? <p role="status">도구 host 설정 읽는 중…</p>
          : toolHosts.status === "missing" ? <p className="muted">tools.json이 없습니다. Gateway가 ChatGPT 계정에 연결된 Tunnel connector를 원격 host로 찾아 새 대화의 선택지에 보입니다.</p>
          : toolHosts.status === "invalid" ? <p className="warning" role="status">도구 host 설정을 읽을 수 없습니다. Gateway의 tools.json을 확인하세요. 안전을 위해 목록을 표시하지 않습니다.</p>
          : toolHosts.hosts.length === 0 ? <p className="muted">등록된 도구 host가 없습니다. 새 대화는 도구 없이 시작합니다.</p>
          : <ul>{toolHosts.hosts.map(host => <li className="work-item" key={host.id}>
              <strong>{host.label}</strong>{host.id === toolHosts.defaultToolHost && <span className="muted"> · 기본값</span>}
              <div className="work-meta muted">{host.name} · {host.location === "local" ? "이 PC" : "원격"}</div>
              <div>{host.location === "local" ? (phase === "ready" && observation ? installs[observation.install] + " · " + connections[observation.connection] : "이 PC 상태 미확인") : "원격 · 확인 안 함"}</div>
            </li>)}</ul>}
      </section>
      {openDelegation && <button type="button" onClick={openDelegation}>위임에서 계정 확인</button>}
      <button type="button" onClick={() => useUiStore.setState({ overlay: "settings" })}>ChatGPT 위임 설정</button>
    </section><section className="work-section">
      <button type="button" aria-expanded={imagesOpen} onClick={() => setImagesOpen(!imagesOpen)}>{imagesOpen ? "이미지 작업 닫기" : "이미지 작업 보기"}</button>
    </section>{imagesOpen && <ImageJobs bridge={bridge} />}</div>
  </section>;
}
