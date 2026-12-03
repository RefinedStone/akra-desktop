import { useEffect, useState } from "react";
import type { DelegatedChatSettingsState } from "../../shared/delegatedChatSettings";
import { useUiStore } from "../session/uiStore";
import { delegatedChatSettingsText } from "../views/useDelegatedChatSettings";
import type { TunnelImageJob, TunnelMonitorBridge, TunnelObservation } from "../../shared/tunnelMonitor";

const installs = { ready: "설치됨", missing: "설치 파일 없음", invalid: "설치 확인 필요" };
const connections = { connected: "연결됨", offline: "오프라인", unknown: "미확인" };
const reasons = { config: "설정 없음", runtime: "런타임 꺼짐", stale: "poll 지연", failed: "확인 실패" };
const delegations = { this_app: "이 앱이 실행 중", other_app: "다른 앱이 사용 중", waiting: "대기", off: "꺼짐" };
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

export function TunnelMonitor({ bridge, openDelegation, readAccount, delegationSettings }: { bridge: TunnelMonitorBridge; openDelegation?: () => void; readAccount?: () => Promise<string>; delegationSettings?: DelegatedChatSettingsState | null }) {
  const [observation, setObservation] = useState<TunnelObservation | null>(null);
  const [phase, setPhase] = useState<"loading" | "ready" | "failed">("loading");
  const [revision, setRevision] = useState(0);
  const [imagesOpen, setImagesOpen] = useState(false);
  const [account, setAccount] = useState("미확인");
  useEffect(() => {
    let current = true;
    setAccount("미확인");
    if (readAccount) void readAccount().then(value => { if (current) setAccount(value); }, () => {});
    return () => { current = false; };
  }, [readAccount, revision]);
  useEffect(() => {
    let current = true;
    setPhase("loading");
    bridge.observe().then(value => {
      if (current) { setObservation(value); setPhase("ready"); }
    }, () => { if (current) setPhase("failed"); });
    return () => { current = false; };
  }, [bridge, revision]);
  const loading = phase === "loading";
  // Check again when the window regains focus. No listener while a check is in flight.
  useEffect(() => {
    if (loading) return;
    const refresh = () => setRevision(value => value + 1);
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, [loading]);
  return <section className="work-panel" aria-label="Tunnel 연결 상태">
    <div className="work-header"><strong>Tunnel 연결 상태</strong>
      <button type="button" disabled={loading} onClick={() => setRevision(value => value + 1)}>연결 상태 다시 확인</button></div>
    <div className="work-scroll"><section className="work-section">
      {phase === "loading" && <p role="status">상태 확인 중…</p>}
      {phase === "failed" && <p role="alert">현재 상태를 읽을 수 없습니다. Tunnel Launcher에서 연결을 확인하세요.</p>}
      {observation && <p className="muted">마지막 조회 · {new Date(observation.checkedAt).toLocaleString()}</p>}
      <dl className="task-result-facts">
        <dt>Tunnel 설치</dt><dd>{phase === "ready" && observation ? installs[observation.install] : "미확인"}</dd>
        <dt>컨트롤 플레인 연결</dt><dd>{phase === "ready" && observation ? connections[observation.connection] : "미확인"}
          {phase === "ready" && observation && <div className="work-meta muted">{evidence(observation)}</div>}</dd>
        <dt>ChatGPT 로그인</dt><dd>{phase === "ready" && observation ? logins[observation.chatLogin] : "미확인"}</dd>
        <dt>Codex 계정 일치</dt><dd>{readAccount ? account : openDelegation ? "작업 폴더를 선택하면 확인" : "미확인"}</dd>
        <dt>ChatGPT 위임</dt><dd>{delegationSettings ? delegatedChatSettingsText(delegationSettings) : openDelegation ? "활성화됨" : "이 환경에서 꺼짐"}</dd>
        <dt>위임 실행기</dt><dd>{phase === "ready" && observation ? delegations[observation.delegation] : "미확인"}</dd>
      </dl>
      {phase === "ready" && observation?.connection !== "connected" && <p className="muted">Tunnel Launcher에서 상태를 확인한 뒤 다시 조회하세요.</p>}
      {openDelegation && <button type="button" onClick={openDelegation}>위임에서 계정 확인</button>}
      <button type="button" onClick={() => useUiStore.setState({ overlay: "settings" })}>ChatGPT 위임 설정</button>
    </section><section className="work-section">
      <button type="button" aria-expanded={imagesOpen} onClick={() => setImagesOpen(!imagesOpen)}>{imagesOpen ? "이미지 작업 닫기" : "이미지 작업 보기"}</button>
    </section>{imagesOpen && <ImageJobs bridge={bridge} />}</div>
  </section>;
}
