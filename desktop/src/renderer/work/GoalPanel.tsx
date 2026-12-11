import { useEffect, useRef, useState } from "react";
import type { TunnelObservation } from "../../shared/tunnelMonitor";
import type { DesktopSession } from "../session/desktopSession";
import { useConversationStore } from "../session/desktopStore";
import { artifactChangeLabels, attentionNotices, goalPhases, progress, toolReceiptLabels, type Goal, type GoalAction, type GoalCommand, type GoalTask } from "../session/goalControl";
import { toast } from "../session/uiStore";
import { GoalPublicationPanel } from "./GoalPublicationPanel";
import "./GoalPanel.css";

type Props = { session?: DesktopSession; openThread(id: string): void };
type Send = (input: GoalCommand) => Promise<boolean>;

function age(at: number | null | undefined, now: number) {
  if (!at || at > now) return "미확인";
  const s = Math.floor((now - at) / 1000);
  return s < 60 ? s + "초" : s < 3600 ? Math.floor(s / 60) + "분" : Math.floor(s / 3600) + "시간 " + Math.floor(s % 3600 / 60) + "분";
}

function Review({ goal, send }: { goal: Goal; send: Send }) {
  const [draft, setDraft] = useState<GoalTask[] | null>(null);
  const key = { id: goal.id, revision: goal.revision };
  const change = (index: number, value: Partial<GoalTask>) => setDraft(tasks =>
    tasks?.map((task, i) => i === index ? { ...task, ...value } : task) ?? null);
  if (draft) return <>
    {draft.map((task, i) => <div key={task.id} className="goal-fields">
      <label>{task.id} · 작업명
        <input value={task.title} onChange={event => change(i, { title: event.target.value })} />
      </label>
      <label>선행 작업 ID · 쉼표로 구분
        <input value={task.dependsOn.join(",")} onChange={event => change(i, { dependsOn: event.target.value.split(",") })} />
      </label>
      <label>완료 기준 · 한 줄에 하나
        <textarea rows={3} value={task.acceptanceCriteria.join("\n")}
          onChange={event => change(i, { acceptanceCriteria: event.target.value.split("\n") })} />
      </label>
    </div>)}
    <div className="goal-actions">
      <button type="button" onClick={() => setDraft(null)}>수정 취소</button>
      <button className="primary" type="button" onClick={() => void send({
        action: "edit", ...key, tasks: draft.map(task => ({ ...task, title: task.title.trim(),
          dependsOn: task.dependsOn.map(value => value.trim()).filter(Boolean),
          acceptanceCriteria: task.acceptanceCriteria.map(value => value.trim()).filter(Boolean) })),
      }).then(ok => { if (ok) setDraft(null); })}>수정 저장</button>
    </div>
  </>;
  return <>
    <p>파일 확인은 <code>file:상대경로</code>, 내용 확인은 <code>contains:상대경로:문자열</code>로 지정합니다. 그 외 기준은 직접 검증하세요.</p>
    <p>승인하면 이 계획을 순서대로 실행합니다. 도구 승인과 GitHub 발행은 별도입니다.</p>
    <div className="goal-actions">
      <button type="button" onClick={() => setDraft(goal.tasks)}>계획 수정</button>
      <button type="button" className="primary" onClick={() => void send({ action: "approve", ...key })}>계획 승인 및 실행</button>
    </div>
  </>;
}

function localTunnelLabel(observation: TunnelObservation | null, now: number) {
  if (!observation || observation.connection === "unknown") return "이 PC Tunnel 연결 미확인";
  const connection = observation.connection === "offline" ? "연결 끊김" : "연결됨";
  const poll = observation.lastControlPollAt;
  return "이 PC Tunnel " + connection + (poll ? " · 제어 통신 " + age(poll, now) + " 전" : "");
}

function GoalDetails({ goal, threadId, empty, openThread, send, now }: {
  goal: Goal; threadId: string; empty: boolean; openThread(id: string): void; send: Send; now: number;
}) {
  const { total, completed, percent } = progress(goal);
  const { id, revision, phase } = goal;
  const active = ["running", "planning"].includes(phase);
  const pausedActive = phase === "paused" && goal.hasActive;
  const recovering = phase === "uncertain" && goal.recovery?.canStop;
  const pageObservedAt = goal.recovery?.pageObservedAt;
  const nextCheckAt = goal.hasActive ? goal.recovery?.nextCheckAt : undefined;
  const finished = phase === "done" || phase === "cancelled";
  const [tunnel, setTunnel] = useState<TunnelObservation | null>(null);
  useEffect(() => {
    if (!goal.hasActive || !window.akra?.tunnel) return;
    let closed = false;
    let timer: number;
    async function refresh() {
      try {
        const observed = await window.akra.tunnel.observe();
        if (!closed) setTunnel(observed);
      } catch {
        if (!closed) setTunnel(null);
      } finally {
        if (!closed) timer = window.setTimeout(refresh, 30_000);
      }
    }
    void refresh();
    return () => { closed = true; window.clearTimeout(timer); };
  }, [goal.id, goal.hasActive]);
  const action = (kind: GoalAction, prompt?: string) => {
    if (!prompt || window.confirm(prompt)) void send({ action: kind, id, revision, ...(prompt ? { confirmed: true } : {}) });
  };
  const handoff = ["blocked", "stopped"].includes(phase) && threadId !== goal.threadId && empty;
  return <>
    <div className="goal-actions">
      <strong>{goalPhases[phase]}</strong>
      {total > 0 && <><progress aria-label="검증 완료" value={completed} max={total} />
        <span data-testid="goal-progress">{completed} / {total} · {percent}%</span></>}
      {goal.threadId === threadId ? <span>현재 대화</span> :
        <button type="button" onClick={() => openThread(goal.threadId)}>작업 대화 열기</button>}
    </div>
    <p className="goal-reason" role="status">{goal.reason}</p>
    {goal.tasks[completed] && phase !== "review" && !finished && <b>현재 단계 · {goal.tasks[completed].title}</b>}
    <div className="goal-metrics">
      <span>{goal.backend} · {goal.host}</span>
      <span>자동 재개 {goal.resumes}회</span>
      <span>경과 {age(goal.startedAt, finished ? goal.events.at(-1)?.at ?? now : now)}</span>
      {goal.hasActive && <span>{localTunnelLabel(tunnel, now)}</span>}
      {pageObservedAt && <span>페이지 마지막 관측 {age(pageObservedAt, now)} 전</span>}
      {nextCheckAt && <span data-testid="goal-recovery-check">
        다음 확인 {nextCheckAt <= now ? "지금" : new Date(nextCheckAt).toLocaleTimeString()}
      </span>}
      <span>응답 변화 {goal.answerProgressAt ? age(goal.answerProgressAt, now) + " 전" : "미확인"}</span>
      {goal.artifactChange && <span>{artifactChangeLabels[goal.artifactChange]}</span>}
      {goal.verifiedCheckpointAt && <span>마지막 검증 {age(goal.verifiedCheckpointAt, now)} 전</span>}
    </div>
    <div className="goal-metrics" aria-label="도구 관측">
      {goal.toolReceipt && <span data-testid="goal-tool-receipt">
        {toolReceiptLabels[goal.toolReceipt.state]}
        {goal.toolReceipt.observedAt ? " · 마지막 기록 " + age(goal.toolReceipt.observedAt, now) + " 전" : ""}
      </span>}
      {goal.available && <>
        <span>도구 요청 {goal.calls}회</span>
        <span>마지막 요청 {goal.toolAt ? age(goal.toolAt, now) + " 전" : "없음"}</span>
        <span>마지막 응답 {goal.responseAt ? age(goal.responseAt, now) + " 전" : "없음"}</span>
        {goal.toolPending && <span>도구 응답 대기</span>}
        {goal.toolRunning && <span>외부 명령 실행 관측</span>}
      </>}
    </div>
    <div className="goal-actions">
      {!finished && <button type="button" onClick={() => action("check")}>상태 재확인</button>}
      {(active || phase === "queued") && <button type="button" onClick={() => action("pause")}>일시정지</button>}
      {["paused", "blocked"].includes(phase) && <button type="button" onClick={() => action("resume")}>재개</button>}
      {(active || pausedActive || recovering) && <button type="button" onClick={() => action("stop", "현재 작업의 중단을 요청할까요? 외부 명령의 종료 여부는 별도로 확인해야 합니다.")}>작업 중단</button>}
      {!pausedActive && ["blocked", "stopped", "review", "queued", "paused", "uncertain", "verify"].includes(phase) &&
        <button type="button" onClick={() => action("cancel", phase === "uncertain" || goal.processUnconfirmed
          ? "실행 여부가 불명확합니다. 외부 프로세스가 모두 종료됐음을 직접 확인하셨습니까? 확인한 경우에만 목표를 취소하세요."
          : "이 목표의 남은 작업을 취소할까요?")}>목표 취소</button>}
      {handoff && <button type="button" onClick={() => {
        const progressRecords = goal.tasks.slice(0, completed).map((task, i) =>
          task.id + " · " + Array.from(goal.checkpoints?.[i] ?? "").slice(0, 512).join(""));
        const preview = [goal.goal, goal.backend + " · " + goal.host, "동일 계정 전용 · 대상 " + threadId,
          ...progressRecords, goal.tasks[completed]?.title, goal.report, "사용한 자동 재개 " + goal.resumes + "회",
          "기존 실행 종료와 산출물을 확인하셨습니까? 현재 빈 대화로 남은 작업을 인계합니다."];
        if (window.confirm(preview.filter(Boolean).join("\n"))) {
          void send({ action: "handoff", id, revision, threadId, confirmed: true });
        }
      }}>현재 대화로 인계</button>}
    </div>
    {["blocked", "stopped"].includes(phase) && !handoff &&
      <p>인계하려면 같은 도구 호스트의 빈 대화에서 이 목표를 선택하세요.</p>}
    <ol className="goal-steps">
      {goal.tasks.map((task, i) => <li key={task.id} aria-current={i === completed && !finished && phase !== "review" ? "step" : undefined}>
        <details open={i === completed || phase === "review"}>
          <summary>{i < completed ? "완료" : i === completed && phase !== "review" ? goalPhases[phase] : "대기"} · {task.id} {task.title}</summary>
          {task.dependsOn.length > 0 && <p>선행 작업 {task.dependsOn.join(", ")}</p>}
          <ul>{task.acceptanceCriteria.map((criterion, j) => <li key={j}>{criterion}</li>)}</ul>
          {goal.checkpoints?.[i] && <pre>{goal.checkpoints[i]}</pre>}
        </details>
      </li>)}
    </ol>
    {phase === "review" && <Review key={revision} goal={goal} send={send} />}
    {goal.report && <details open={phase === "verify"}><summary>작업 결과와 검증 근거</summary><pre>{goal.report}</pre></details>}
    {phase === "verify" && <div className="goal-actions">
      <button type="button" onClick={() => action("rework", goal.processUnconfirmed ? "외부 실행이 모두 끝났음을 확인하셨습니까? 확인한 뒤에만 보완을 요청하세요." : undefined)}>보완 요청</button>
      <button type="button" className="primary" onClick={() => action("confirm", "외부 실행 종료와 이 단계의 완료 기준을 직접 검증했습니까? 확인하면 다음 단계로 진행합니다.")}>검증 통과 확인</button>
    </div>}
    {!!goal.previousRooms?.length && <details><summary>이전 대화 {goal.previousRooms.length}개</summary>
      {goal.previousRooms.map((room, i) => <button type="button" key={room} onClick={() => openThread(room)}>이전 대화 {i + 1} 열기</button>)}
    </details>}
    <details><summary>실행 기록 {goal.events.length}건</summary>
      <ol>{goal.events.map((event, i) => <li key={i}><time>{new Date(event.at).toLocaleTimeString()}</time> · {event.message}</li>)}</ol>
    </details>
  </>;
}

export function GoalPanel({ session, openThread }: Props) {
  const threadId = useConversationStore(state => state.openThreadId);
  const connected = useConversationStore(state => state.connection?.phase === "connected");
  const loaded = useConversationStore(state => !!state.transcript && state.transcript.threadId === state.openThreadId);
  const empty = useConversationStore(state => state.transcript?.turns.length === 0);
  if (!session || !threadId || !connected || !loaded) return null;
  return <GoalView key={threadId} session={session} threadId={threadId} empty={empty} openThread={openThread} />;
}

function GoalView({ session, openThread, threadId, empty }: Required<Props> & { threadId: string; empty: boolean }) {
  const [expanded, setExpanded] = useState(false);
  const [goals, setGoals] = useState<Goal[] | null>(null);
  const [selected, select] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [now, setNow] = useState(Date.now);
  const [error, setError] = useState("");
  const [offline, setOffline] = useState("");
  const [busy, setBusy] = useState(false);
  const sending = useRef(false);
  const epoch = useRef(0);
  const seen = useRef(new Set<string>());
  const requestId = useRef<string | null>(null);
  const goal = goals?.find(item => item.id === selected) ?? goals?.find(item => item.threadId === threadId) ?? goals?.[0];
  const observe = expanded || goals !== null;
  useEffect(() => {
    if (!observe) return;
    let closed = false;
    let timer: number;
    async function refresh() {
      const before = epoch.current;
      try {
        if (sending.current) return;
        const value = await session.goalControl({ action: "list" });
        if (closed || before !== epoch.current) return;
        setNow(Date.now());
        setGoals(value);
        setOffline("");
        for (const message of attentionNotices(value, seen.current)) toast(message);
      } catch (cause) {
        if (!closed && before === epoch.current) setOffline(String(cause));
      } finally {
        if (!closed) timer = window.setTimeout(refresh, 4_000);
      }
    }
    void refresh();
    return () => { closed = true; window.clearTimeout(timer); };
  }, [observe, session]);
  const send: Send = async input => {
    if (sending.current || offline) return false;
    sending.current = true;
    ++epoch.current;
    setBusy(true);
    setError("");
    try {
      const result = await session.goalControl(input);
      setGoals(result);
      setNow(Date.now());
      if (input.action === "plan") {
        select(result.find(item => item.threadId === threadId && !goals?.some(old => old.id === item.id))?.id ?? null);
        requestId.current = null;
        setDraft("");
      }
      return true;
    } catch (cause) {
      setError(String(cause));
      return false;
    } finally {
      sending.current = false;
      setBusy(false);
    }
  };
  return <section className="goal-panel" data-testid="goal-panel">
    <button type="button" className="goal-toggle" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
      목표 실행 {goal && <span>· {goalPhases[goal.phase]} {progress(goal).percent}%</span>}
      <span>{expanded ? "접기" : "열기"}</span>
    </button>
    {expanded && <div className="goal-content">
      {offline && <p role="alert">상태 갱신 실패 · {offline}</p>}
      {error && <p role="alert">{error}</p>}
      {!goals && !offline && <p role="status">실행 기록을 읽고 있습니다.</p>}
      <fieldset disabled={busy || !!offline || !goals}>
        <form onSubmit={event => {
          event.preventDefault();
          if (!draft.trim()) return;
          requestId.current ??= crypto.randomUUID();
          void send({ action: "plan", threadId, goal: draft.trim(), requestId: requestId.current });
        }}>
          <label>이 대화에서 새 목표 계획하기
            <textarea rows={2} value={draft} placeholder="예: Diff 가독성을 개선하고 회귀 테스트 추가"
              onChange={event => { setDraft(event.target.value); requestId.current = null; }} data-testid="goal-input" />
          </label>
          <button type="submit" disabled={!draft.trim()}>계획 요청</button>
        </form>
        {goal && <>
          <select aria-label="목표 선택" value={goal.id} onChange={event => select(event.target.value)}>
            {goals?.map(item => <option key={item.id} value={item.id}>{goalPhases[item.phase]} · {item.goal}</option>)}
          </select>
          <GoalDetails key={goal.id} goal={goal} send={send} empty={empty} threadId={threadId} openThread={openThread} now={now} />
          {["review", "verify", "paused", "blocked", "done"].includes(goal.phase) &&
            <GoalPublicationPanel key={goal.id + ":" + goal.revision} goal={goal} session={session} />}
        </>}
      </fieldset>
    </div>}
  </section>;
}
