import { askConfirm } from "../design/askConfirm";
import { useState } from "react";
import type { Goal, GoalCommand, HostCapacity } from "../session/goalControl";

type Props = { goal: Goal; send(input: GoalCommand): Promise<boolean> };
const reasons: Record<HostCapacity["reason"], string> = {
  legacy: "기존 순차 모드 · 호스트 한도 제어 꺼짐", unsupported: "원격 또는 관측 경로 없음",
  unavailable: "호스트 설정 또는 연결 확인 필요", stopped: "새 배정 중지됨",
  stale: "외부 부하 측정 만료 · 최신 측정 필요", external: "외부 부하로 배정 대기",
  full: "호스트 한도 도달", room: "대화 한도 도달", managed: "ADE 한도 도달",
  waiting: "순서 또는 작업 공간 대기", available: "한도 여유",
};

export function GoalHost({ goal, send }: Props) {
  const c = goal.capacity;
  const [room, setRoom] = useState(String(c?.room ?? 1));
  const [managed, setManaged] = useState(String(c?.managed ?? 1));
  const [total, setTotal] = useState(String(c?.total ?? 1));
  if (!c) return null;
  if (!c.token || c.revision === undefined) return <small>{reasons[c.reason]}</small>;
  const limits = { room: Number(room), managed: Number(managed), total: Number(total) };
  const valid = Object.values(limits).every(n => Number.isInteger(n) && n >= 1 && n <= 1024)
    && limits.room <= limits.managed && limits.managed <= limits.total;
  async function change(operation: "limits" | "reset" | "stop" | "resume") {
    if (!c?.token || c.revision === undefined) return;
    const request = {
      stop: "새 배정을 모두 중지합니다. 실행 중인 작업은 유지됩니다.",
      resume: "대기 중인 작업의 새 배정을 허용합니다.",
      limits: "대화 " + room + " · ADE " + managed + " · 호스트 " + total + " 한도를 적용합니다.",
      reset: "호스트 파일의 기본 한도를 사용합니다.",
    };
    if (await askConfirm(goal.host + " · 이 호스트를 공유하는 모든 대화에 적용합니다.\n" + request[operation], "적용")) {
      void send({ action: "capacity", id: goal.id, revision: goal.revision, confirmed: true,
        token: c.token, hostRevision: c.revision, operation, ...(operation === "limits" ? limits : {}) });
    }
  }
  return <div className="goal-host" data-testid="goal-capacity">
    <div className="goal-actions">
      <strong>{goal.host} · {reasons[c.reason]}</strong>
      <span>대화 {c.local}/{c.room} · ADE {c.ade}/{c.managed} · 전체 {c.meterStale || c.used == null ? "?" : c.used}/{c.total}</span>
      <button type="button" className={c.stopped ? undefined : "goal-danger"} onClick={() => change(c.stopped ? "resume" : "stop")}>
        {c.stopped ? "새 배정 재개" : "새 배정 전체 중지"}</button>
    </div>
    {c.stopped && c.meterStale && <small>외부 부하 측정 만료 · 점유 미확인</small>}
    <details>
      <summary>ADE 대기 {c.waiting} · 외부 {c.meterStale || c.external == null ? "미확인" : c.external} · 한도 설정</summary>
      <p>점유 / 한도 · {c.override ? "사용자 설정" : "호스트 기본값"} · {c.meter ? "외부 측정 포함" : "호스트가 관측한 호출만 집계"}</p>
      <div className="goal-actions">
        <label>대화 N <input type="number" min={1} max={1024} value={room} onChange={e => setRoom(e.target.value)} /></label>
        <label>ADE M <input type="number" min={1} max={1024} value={managed} onChange={e => setManaged(e.target.value)} /></label>
        <label>호스트 전체 <input type="number" min={1} max={1024} value={total} onChange={e => setTotal(e.target.value)} /></label>
        <button type="button" disabled={!valid} onClick={() => change("limits")}>한도 적용</button>
        {c.override && <button type="button" onClick={() => change("reset")}>기본값 복원</button>}
      </div>
      {!valid && <p>1 ≤ 대화 ≤ ADE ≤ 호스트 ≤ 1024 범위의 정수를 입력하세요.</p>}
      <small>공유 작업 공간은 한도에 여유가 있어도 순서대로 실행합니다. 상태 조회는 점유하지 않습니다.</small>
    </details>
  </div>;
}

export function GoalPullControl({ goal, send }: Props) {
  const task = goal.tasks[goal.index];
  const current = goal.pull;
  const previous = current ?? goal.pullHistory?.at(-1);
  const receipt = previous?.receipt;
  const criteria = task?.acceptanceCriteria ?? [];
  const choices = criteria.map((text, i) => ({ text, i })).filter(({ text }) => !/^(file|contains|ci-check|host-check):/.test(text));
  const canLink = goal.approved && choices.length > 0 && !goal.processUnconfirmed && !goal.openingRoom
    && (!goal.handoff || goal.handoff.stage === "ready") && ["queued", "blocked", "verify", "uncertain"].includes(goal.phase);
  const [repo, setRepo] = useState(current?.link.repository ?? "");
  const [number, setNumber] = useState(current ? String(current.link.number) : "");
  const [head, setHead] = useState(current?.link.head ?? "");
  const [base, setBase] = useState(current?.link.base ?? "");
  const [merge, setMerge] = useState(String(current?.link.mergeIndex ?? choices.find(x => x.text.startsWith("pr-merge:"))?.i ?? ""));
  const [review, setReview] = useState(String(current?.link.reviewIndex ?? choices.find(x => x.text.startsWith("pr-review:"))?.i ?? ""));
  if (!canLink && !previous) return null;
  const valid = /^[\w.-]+\/[\w.-]+$/.test(repo) && /^[a-f\d]{40}$/i.test(head) && base.trim()
    && Number.isSafeInteger(Number(number)) && Number(number) > 0 && merge !== "" && review !== merge;
  async function connect() {
    if (!valid || !await askConfirm(repo + "#" + number + " → " + base + "\n" + head + "\n머지 조건 · " + criteria[Number(merge)]
      + (review !== "" ? "\n독립 승인 조건 · " + criteria[Number(review)] : "")
      + "\n이 단계의 추가 전송을 중단하고 GitHub에서 확인합니다. 조건을 모두 충족하면 단계를 완료합니다.", "연결")) return;
    void send({ action: "linkPr", id: goal.id, revision: goal.revision, confirmed: true,
      link: { repository: repo, number: Number(number), head: head.toLowerCase(), base: base.trim(),
        mergeIndex: Number(merge), ...(review !== "" ? { reviewIndex: Number(review) } : {}) } });
  }
  return <div className="goal-host">
    {previous && <div>
      <strong>{previous.taskId} · {previous.link.repository}#{previous.link.number} → {previous.link.base}</strong>
      {receipt && <p>머지 확인 · {receipt.mergeCommit.slice(0, 12)} · {receipt.mergedBy} · {new Date(receipt.mergedAt).toLocaleString()}
        {previous.link.reviewIndex != null && " · 독립 승인 " + (receipt.reviewer ?? "미확인")}</p>}
      {current && goal.phase === "blocked" && <small>추가 전송 중단 · 다음 조회 {new Date(current.nextCheckAt).toLocaleTimeString()}</small>}
    </div>}
    {canLink && <details>
      <summary>{current ? "PR 연결 수정" : "기존 PR로 완료 조건 확인"}</summary>
      <div className="goal-actions">
        <label>저장소 <input value={repo} placeholder="owner/repo" onChange={e => setRepo(e.target.value)} /></label>
        <label>PR 번호 <input type="number" min={1} value={number} onChange={e => setNumber(e.target.value)} /></label>
        <label>대상 브랜치 <input value={base} onChange={e => setBase(e.target.value)} /></label>
        <label>검토한 head SHA <input value={head} maxLength={40} onChange={e => setHead(e.target.value)} /></label>
        <label>머지 조건 <select value={merge} onChange={e => setMerge(e.target.value)}>
          <option value="">선택하세요</option>
          {choices.filter(x => !x.text.startsWith("pr-review:")).map(x => <option key={x.i} value={x.i}>{x.text}</option>)}
        </select></label>
        <label>독립 승인 조건 <select value={review} onChange={e => setReview(e.target.value)}>
          <option value="">요구하지 않음</option>
          {choices.filter(x => !x.text.startsWith("pr-merge:")).map(x => <option key={x.i} value={x.i}>{x.text}</option>)}
        </select></label>
        <button type="button" disabled={!valid} onClick={connect}>PR 연결 확인</button>
      </div>
    </details>}
  </div>;
}
