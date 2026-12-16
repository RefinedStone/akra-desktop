import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import type { TunnelObservation } from "../../shared/tunnelMonitor";
import { CHAT_CONVERSATION } from "../../shared/delegatedChat";
import type { DesktopSession } from "../session/desktopSession";
import { executionText } from "../session/akraExecution";
import { useConversationStore } from "../session/desktopStore";
import {
  artifactChangeLabels, canConfirmVerification, criterionSourceLabels, criterionStatusLabels,
  canDispatchGoal, goalReadinessLabels, type GoalReadiness, eventLabels, goalPhaseLabel, goalStatus, progress, recoveryLabels, toolReceiptLabels, toolReceiptLimitLabels, toolPolicyLabel,
  type Goal, type GoalAction, type GoalCommand, type GoalTask,
} from "../session/goalControl";
import { changeGoal, refreshGoals, revealGoal, useGoalFeed } from "../session/goalFeed";
import { Icon } from "../design/icons";
import { setDraft, toast, useUiStore } from "../session/uiStore";
import { goalDraftKey, remoteComposerKey } from "../conversation/composerAction";
import { GoalPublicationPanel } from "./GoalPublicationPanel";
import { GoalHost, GoalPullControl } from "./GoalHost";
import "./GoalPanel.css";

type Props = { newGoal(draft: string): void; session?: DesktopSession; backendId: string; openThread(id: string): void };
type Send = (input: GoalCommand) => Promise<boolean>;
function AutomationChoice({ title, goal, change }: {
  title: string; goal?: Goal; change(enabled: boolean): void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const description = useId();
  const execution = useConversationStore(state => state.transcript?.execution);
  const device = goal?.host || (execution ? executionText(execution) : "실행 위치 미확인");
  const start = !goal || goal.phase === "review";
  const label = start ? "자동 승인하고 시작" : "자동 승인 켜기";
  return <>
    <button type="button" data-testid={goal ? "goal-auto-toggle" : "goal-auto-input"}
      disabled={!title.trim()} aria-haspopup={goal?.auto ? undefined : "dialog"}
      className={goal?.auto ? "automation-on" : undefined}
      onClick={() => {
        if (goal?.auto) { change(false); return; }
        dialog.current?.showModal();
        cancel.current?.focus();
      }}>
      {goal?.auto ? "자동 실행 켜짐 · 끄기" : "자동 실행…"}
    </button>
    <dialog ref={dialog} className="automation-confirm" aria-label="이 목표의 자동 실행" aria-describedby={description}>
      <h3>이 목표를 자동으로 실행할까요?</h3>
      <div id={description}>
        <strong>{title.trim()}</strong>
        <p>{device}</p>
        <ul>
          <li>계획을 자동 승인하고 직접 확인 항목을 통과 처리합니다.</li>
          <li>관리 모드는 웹 도구 승인을 따로 받습니다. 기존 연결은 대기 중인 요청도 한 번씩 허용합니다.</li>
          <li>위임한 범위에서 방법과 독립 단계의 순서를 조정하고 주요 결정만 기록합니다.</li>
          <li>단계마다 보완과 이어가기를 각각 최대 3회 시도합니다. 답변이 필요한 경우 자동 반복을 멈춥니다.</li>
        </ul>
        <p>계정이나 대화가 다르면 멈춥니다. GitHub 이슈 발행은 별도로 확인합니다.</p>
      </div>
      <div className="goal-actions">
        <button type="button" ref={cancel} onClick={() => dialog.current?.close()}>취소</button>
        <button type="button" className="primary" onClick={() => {
          if (!dialog.current?.open) return;
          dialog.current.close();
          change(true);
        }}>{label}</button>
      </div>
    </dialog>
  </>;
}

function age(at: number | null | undefined, now: number) {
  if (!at || at > now) return "미확인";
  const s = Math.floor((now - at) / 1000);
  return s < 60 ? s + "초" : s < 3600 ? Math.floor(s / 60) + "분" : Math.floor(s / 3600) + "시간 " + Math.floor(s % 3600 / 60) + "분";
}

function PlanChanges({ before, after, reason }: { before: GoalTask[]; after: GoalTask[]; reason?: string | null }) {
  const original = new Map(before.map((task, index) => [task.id, { task, index }]));
  const retained = new Set(after.map(task => task.id));
  const changes = after.flatMap((task, index) => {
    const prior = original.get(task.id);
    if (!prior) return [<li key={task.id}>추가 · {task.id} {task.title}</li>];
    const fields = [
      ["순서", String(prior.index + 1), String(index + 1)],
      ["작업명", prior.task.title, task.title],
      ["작업 범위", prior.task.scope ?? "", task.scope ?? ""],
      ["선행 작업", prior.task.dependsOn.join(", "), task.dependsOn.join(", ")],
      ["산출물", (prior.task.deliverables ?? []).join(" · "), (task.deliverables ?? []).join(" · ")],
      ["완료 기준", prior.task.acceptanceCriteria.join(" · "), task.acceptanceCriteria.join(" · ")],
    ].filter(([, previous, current]) => previous !== current);
    return fields.length ? [<li key={task.id}><strong>{task.id}</strong>
      <ul>{fields.map(([name, previous, current]) => <li key={name}>{name} · {previous || "없음"} → {current || "없음"}</li>)}</ul>
    </li>] : [];
  });
  changes.push(...before.filter(task => !retained.has(task.id)).map(task =>
    <li key={task.id}>삭제 · {task.id} {task.title}</li>));
  if (!changes.length) return null;
  return <details open={changes.length <= 3} data-testid="goal-plan-changes">
    <summary>계획 변경 사항 · {changes.length}단계</summary>
    {reason && <p>변경 이유 · {reason}</p>}
    <ul>{changes}</ul>
  </details>;
}

function Review({ goal, send, executionReady }: { goal: Goal; send: Send; executionReady: boolean }) {
  const [draft, setDraft] = useState<GoalTask[] | null>(null);
  const [reason, setReason] = useState("");
  const [selected, select] = useState("");
  const issued = useRef(new Set([...goal.tasks, ...(goal.planBeforeEdit ?? [])].map(task => task.id)));
  const key = { id: goal.id, revision: goal.revision };
  const completed = goal.index;
  const lines = (text: string) => text.split("\n").map(value => value.trim()).filter(Boolean);
  const change = (index: number, value: Partial<GoalTask>) => setDraft(tasks =>
    tasks?.map((task, i) => i === index ? { ...task, ...value } : task) ?? null);
  const move = (index: number, offset: number) => setDraft(tasks => {
    if (!tasks || index < completed || index + offset < completed || index + offset >= tasks.length) return tasks;
    const next = [...tasks];
    const [task] = next.splice(index, 1);
    if (task) next.splice(index + offset, 0, task);
    return next;
  });
  const add = () => {
    let number = 1;
    while (issued.current.has("T" + number)) number += 1;
    const id = "T" + number;
    issued.current.add(id);
    select(id);
    setDraft(tasks => tasks && [...tasks, { id, title: "", scope: "", deliverables: [], dependsOn: [], acceptanceCriteria: [] }]);
  };
  if (draft) return <>
    <div className="goal-edit-picker">
      <label>편집할 단계
        <select value={selected} onChange={event => select(event.target.value)}>
          {draft.map((task, i) => <option key={task.id} value={task.id}>
            {i + 1} / {draft.length} · {task.title || "새 단계"}{i < completed ? " (완료)" : ""}
          </option>)}
        </select>
      </label>
    </div>
    {draft.map((task, i) => task.id === selected && <fieldset key={task.id} className="goal-fields" disabled={i < completed}>
      <label>{task.id} · 작업명
        <input value={task.title} onChange={event => change(i, { title: event.target.value })} />
      </label>
      <label>{task.id} · 작업 범위
        <textarea rows={2} value={task.scope ?? ""} onChange={event => change(i, { scope: event.target.value })} />
      </label>
      <label>선행 작업 ID · 쉼표로 구분
        <input value={task.dependsOn.join(",")} onChange={event => change(i, { dependsOn: event.target.value.split(",") })} />
      </label>
      <label>{task.id} · 산출물 · 한 줄에 하나
        <textarea rows={2} value={(task.deliverables ?? []).join("\n")}
          onChange={event => change(i, { deliverables: event.target.value.split("\n") })} />
      </label>
      <label>완료 기준 · 한 줄에 하나
        <textarea rows={3} value={task.acceptanceCriteria.join("\n")}
          onChange={event => change(i, { acceptanceCriteria: event.target.value.split("\n") })} />
      </label>
      {i >= completed && <div className="goal-actions">
        <button type="button" aria-label={task.id + " 위로 이동"} disabled={i === completed} onClick={() => move(i, -1)}>위로</button>
        <button type="button" aria-label={task.id + " 아래로 이동"} disabled={i === draft.length - 1} onClick={() => move(i, 1)}>아래로</button>
        <button type="button" aria-label={task.id + " 삭제"} disabled={draft.length === completed + 1}
          onClick={() => {
            select((draft[i + 1] ?? draft[i - 1])?.id ?? "");
            setDraft(tasks => tasks?.filter(value => value.id !== task.id) ?? null);
          }}>삭제</button>
      </div>}
    </fieldset>)}
    <label>계획 변경 이유
      <input value={reason} onChange={event => setReason(event.target.value)} />
    </label>
    <div className="goal-actions goal-edit-actions">
      <button type="button" disabled={draft.length >= 32} onClick={add}>단계 추가</button>
      <button type="button" onClick={() => { setDraft(null); setReason(""); }}>수정 취소</button>
      <button className="primary" type="button" onClick={() => void send({
        action: "edit", ...key, reason: reason.trim(), tasks: draft.map((task, index) => index < completed ? task : ({
          ...task, title: task.title.trim(), scope: (task.scope ?? "").trim(),
          deliverables: lines((task.deliverables ?? []).join("\n")),
          dependsOn: task.dependsOn.map(value => value.trim()).filter(Boolean),
          acceptanceCriteria: lines(task.acceptanceCriteria.join("\n")) })),
      }).then(ok => { if (ok) { setDraft(null); setReason(""); } })}>수정 저장</button>
    </div>
  </>;
  const remaining = goal.tasks.slice(completed);
  const scopes = [...new Set(remaining.map(task => task.scope?.trim()).filter(Boolean))];
  const ready = remaining.length > 0 && remaining.every(task =>
    task.title.trim() && task.scope?.trim() && task.deliverables?.length && task.acceptanceCriteria.length);
  return <>
    {goal.phase === "review" && <div className="goal-preview" data-testid="goal-preview">
      <div><b>{goal.host || "기기 미확인"} · 남은 {remaining.length}단계</b>
        <span>완료 기준 {remaining.reduce((count, task) => count + task.acceptanceCriteria.length, 0)}개</span>
      </div>
      <ol>{remaining.slice(0, 3).map(task => <li key={task.id} title={task.title}>{task.title}</li>)}</ol>
      {remaining.length > 3 && <span> 외 {remaining.length - 3}단계</span>}
      <p title={scopes.join(", ")}>변경 범위 · {scopes.slice(0, 2).join(", ") || "미지정"}
        {scopes.length > 2 && " 외 " + (scopes.length - 2) + "곳"}</p>
    </div>}
    {goal.planBeforeEdit && <PlanChanges before={goal.planBeforeEdit} after={goal.tasks} reason={goal.planChangeReason} />}
    {goal.phase === "review" && <p>{goal.auto ? "자동 실행이 켜져 있습니다. 계획을 수정한 뒤 승인하세요." : "승인하면 순서대로 실행합니다. 도구 승인과 GitHub 발행은 별도입니다."}</p>}
    <div className="goal-actions">
      <button type="button" onClick={event => {
        select((goal.tasks[completed] ?? goal.tasks[0])?.id ?? "");
        setDraft(goal.tasks);
        const container = event.currentTarget.closest(".goal-panel");
        requestAnimationFrame(() => {
          const picker = container?.querySelector<HTMLSelectElement>(".goal-edit-picker select");
          if (!container || !picker) return;
          picker.focus({ preventScroll: true });
          const top = container.querySelector(".goal-toggle")?.getBoundingClientRect().bottom;
          if (top) container.scrollBy(0, picker.getBoundingClientRect().top - top - 6);
        });
      }}>계획 수정</button>
      {goal.phase === "review" && <button type="button" className="primary" disabled={!ready || !executionReady}
        onClick={() => void send({ action: "approve", ...key })}>계획 승인 및 실행</button>}
    </div>
  </>;
}

function localTunnelLabel(observation: TunnelObservation | null, now: number) {
  if (!observation || observation.connection === "unknown") return "이 PC Tunnel 연결 미확인";
  const connection = observation.connection === "offline" ? "연결 끊김" : "연결됨";
  const poll = observation.lastControlPollAt;
  return "이 PC Tunnel " + connection + (poll ? " · 제어 통신 " + age(poll, now) + " 전" : "");
}

function VerificationDetails({ goal }: { goal: Goal }) {
  const record = goal.verification;
  const task = goal.tasks.find(item => item.id === record?.taskId);
  const repository = record?.source?.githubRepository;
  return <>
    {record && task && <ul className="goal-verification" aria-label="완료 기준별 결과">
      {record.criteria.map(criterion => {
        const name = task.acceptanceCriteria[criterion.index];
        const pull = criterion.source === "githubCheck" && /^ci-check:([1-9][0-9]*):/.exec(name ?? "");
        const url = pull && repository && /^[\w.-]+\/[\w.-]+$/.test(repository)
          && !repository.split("/").some(part => part === "." || part === "..")
          ? `https://github.com/${repository}/pull/${pull[1]}/checks` : null;
        return <li key={criterion.index}>
          <strong>{criterionStatusLabels[criterion.status]}</strong> · {criterion.source === "githubCheck" && goal.pull && [goal.pull.link.mergeIndex, goal.pull.link.reviewIndex].includes(criterion.index) ? "GitHub PR" : criterionSourceLabels[criterion.source]} · {name}
          {url && <button type="button" onClick={() => void window.akra.github.openExternal(url)}>CI 검증 열기</button>}
        </li>;
      })}
    </ul>}
    {goal.report && <pre>{goal.report}</pre>}
  </>;
}

function OtherGoals({ goals, threadId, empty, openThread, send }: {
  goals: Goal[]; threadId: string; empty: boolean; openThread(id: string): void; send: Send;
}) {
  const folders = useConversationStore(state => state.folders);
  const execution = useConversationStore(state => state.transcript?.execution);
  const names = new Map(folders.flatMap(folder => folder.threads.map(thread => [thread.id, thread.title] as const)));
  const room = (id: string) => names.get(id) ? names.get(id) + " · " + id.slice(-8) : id;
  function handoff(goal: Goal) {
    const records = goal.tasks.slice(0, goal.index).map((task, i) =>
      task.id + " · " + Array.from(goal.checkpoints?.[i] ?? "").slice(0, 512).join(""));
    const preview = [goal.goal, "출발 · " + goal.threadId + " · " + goal.host,
      "도착 · " + threadId + " · " + (execution ? executionText(execution) : "실행 위치 미확인"),
      goal.backend + " · 동일 계정 전용", ...records, goal.tasks[goal.index]?.title, goal.report,
      "사용한 자동 재개 " + goal.resumes + "회", "기존 실행 종료와 산출물을 확인하셨습니까? 현재 빈 대화로 남은 작업을 인계합니다."];
    if (window.confirm(preview.filter(Boolean).join("\n"))) {
      void send({ action: "handoff", id: goal.id, revision: goal.revision, threadId, confirmed: true });
    }
  }
  return <details className="goal-directory">
    <summary>다른 대화의 목표 {goals.length}</summary>
    <ul>{goals.map(goal => <li key={goal.id}>
      <div>
        <strong title={goal.goal}>{goal.goal}</strong>
        <span title={goal.threadId}>{goalPhaseLabel(goal)} · {goal.host || "기기 미확인"} · {room(goal.threadId)}</span>
      </div>
      <button type="button" onClick={() => { revealGoal(goal); openThread(goal.threadId); }}>작업 대화 열기</button>
      {empty && !goal.decisionQuestion && !goal.pull && ["blocked", "stopped"].includes(goal.phase) && (!goal.handoff || goal.handoff.stage === "ready") &&
        <button type="button" onClick={() => handoff(goal)}>현재 대화로 인계…</button>}
    </li>)}</ul>
  </details>;
}

function GoalDecision({ goal, send, ready }: { goal: Goal; send: Send; ready: boolean }) {
  const [answer, setAnswer] = useState("");
  return <form className="goal-decision" onSubmit={event => {
    event.preventDefault();
    if (!ready || !answer.trim()) return;
    void send({ action: "answer", id: goal.id, revision: goal.revision, answer: answer.trim(), confirmed: true });
  }}>
    <label>{goal.decisionQuestion}
      <textarea aria-label="목표 결정 답변" rows={2} value={answer} maxLength={1000}
        placeholder="진행 범위나 선택한 대안을 입력하세요" onChange={event => setAnswer(event.currentTarget.value)} />
    </label>
    <div className="goal-actions">
      <span>이 목표의 남은 단계에 적용합니다. 비밀번호나 키는 입력하지 마세요.</span>
      <button type="submit" disabled={!ready || !answer.trim()} className="primary">답변하고 계속</button>
    </div>
  </form>;
}

function GoalDetails({ goal, threadId, openThread, send, now, executionReady }: {
  goal: Goal; threadId: string; openThread(id: string): void; send: Send; now: number; executionReady: boolean;
}) {
  const { total, completed, percent } = progress(goal);
  const { id, revision, phase } = goal;
  const active = ["running", "planning"].includes(phase);
  const pausedActive = phase === "paused" && goal.hasActive;
  const confirmProcesses = goal.processUnconfirmed && !goal.hasActive && !goal.pendingEvidence && !goal.verification;
  const recovering = phase === "uncertain" && goal.recovery?.canStop;
  const pageObservedAt = goal.recovery?.pageObservedAt;
  const nextCheckAt = goal.pull?.nextCheckAt ?? goal.probeAfter ?? (phase === "verify" ? goal.verification?.nextCheckAt : goal.hasActive ? goal.recovery?.nextCheckAt : undefined);
  const finished = phase === "done" || phase === "cancelled";
  const lastProgress = Math.max(goal.answerProgressAt ?? 0, goal.verifiedCheckpointAt ?? 0);
  const attempt = goal.continuations?.findLast(value => value.taskId === goal.tasks[completed]?.id);
  const resumeStalled = attempt?.verification?.result === "noProgress"
    || (phase === "uncertain" && goal.recovery?.state === "stalled" && goal.resumes > 0);
  const [section, setSection] = useState<"steps" | "activity" | "history" | "evidence" | null>(null);
  useLayoutEffect(() => {
    if (phase === "running" || phase === "verify") setSection(null);
  }, [phase]);
  const toggle = (name: NonNullable<typeof section>) => setSection(value => value === name ? null : name);
  const showReason = ["verify", "blocked", "uncertain", "stopping", "stopped"].includes(phase);
  const current = !finished && phase !== "review" ? goal.tasks[completed] : undefined;
  const remoteObservation = goal.toolReceipt?.state === "remoteUnsupported";
  const [tunnel, setTunnel] = useState<TunnelObservation | null>(null);
  useEffect(() => {
    if (!goal.hasActive || remoteObservation || !window.akra?.tunnel) return;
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
  }, [goal.id, goal.hasActive, remoteObservation]);
  const action = (kind: GoalAction, prompt?: string) => {
    if (!prompt || window.confirm(prompt)) void send({ action: kind, id, revision, ...(prompt ? { confirmed: true } : {}) });
  };
  const handoffPending = phase !== "cancelled" && !!goal.handoff && goal.handoff.stage !== "ready";
  return <>
    <div className="goal-actions goal-progress-row">
      {current && <b title={current.title}>{current.id} · {current.title}</b>}
      {total > 0 && <><progress aria-label="검증 완료" value={completed} max={total} />
        <span data-testid="goal-progress">{completed} / {total} · {percent}%</span></>}
    </div>
    {showReason && <p className="goal-reason" role="status">{goal.reason}</p>}
    {goal.decisionQuestion && phase === "blocked" &&
      <GoalDecision key={id + "/" + goal.index + "/" + goal.decisionQuestion} goal={goal} send={send} ready={executionReady} />}
    {!!goal.decisions?.length && <details className="goal-decisions">
      <summary>주요 결정사항 {goal.decisions.length}</summary>
      <ol>{goal.decisions.map(({ taskId, choice, reason }, i) => <li key={i}>
        <strong>{taskId} · {choice}</strong><div>{reason}</div>
      </li>)}</ol>
    </details>}
    <GoalHost key={goal.id + "/" + goal.capacity?.token + "/" + goal.capacity?.revision} goal={goal} send={send} />
    <GoalPullControl key={goal.id + "/" + goal.index + "/" + goal.pull?.link.head} goal={goal} send={send} />
    {goal.handoff && phase !== "cancelled" && (handoffPending ? <div className="goal-actions">
      <span>{goal.handoff.stage === "unconfirmed" ? "대상 대화의 실행권 미확인" : "대상 대화의 실행권 확인 중"}</span>
      {threadId !== goal.handoff.to && <button type="button" onClick={() => openThread(goal.handoff!.to)}>인계 대상 대화 열기</button>}
    </div> : <div className="goal-metrics">
      <span>{goal.handoff.receivedAt ? "새 대화의 요청 수신 확인" : "새 대화의 요청 수신 미확인"}</span>
      <span>{goal.handoff.verifiedAt ? "인계 뒤 완료 조건 검증" : "인계 뒤 완료 조건 검증 대기"}</span>
    </div>)}
    {resumeStalled ? <strong>이어가기 후 진척 미확인</strong>
      : goal.recovery && !finished && phase !== "paused"
        && !["observing", "ended", "stopped"].includes(goal.recovery.state)
        && recoveryLabels[goal.recovery.state] !== goalPhaseLabel(goal)
        && <span>{recoveryLabels[goal.recovery.state]}</span>}
    <div className="goal-actions">
      {!finished && <AutomationChoice key={revision} title={goal.goal} goal={goal}
        change={enabled => void send({ action: "auto", id, revision, enabled })} />}
      {!finished && !goal.pull && goal.auto && <label><input type="checkbox" checked={!!goal.autoHandoff}
        disabled={goal.handoffUsed} onChange={e => void send({ action: "autoHandoff", id, revision, enabled: e.target.checked })} />
        {goal.handoffUsed ? "새 대화 인계 기회 사용" : "대화 길이 한도에서 같은 계정의 새 방으로 1회 인계"}</label>}
      {!finished && <button type="button" onClick={() => action("check")}><Icon name="refresh" size={14} />상태 재확인</button>}
      {goal.canRetryNotSent && goal.manualConversationUrl && CHAT_CONVERSATION.test(goal.manualConversationUrl) && <button type="button" onClick={() => {
        void window.akra.delegatedChat.open(goal.manualConversationUrl).then(opened => {
          if (!opened) toast("대상 대화를 열지 못했습니다. 위임 창에 기존 문서가 열려 있다면 초안을 보존한 뒤 직접 대상 대화로 이동하세요.");
        }).catch(() => toast("ChatGPT 위임 창을 열 수 없습니다."));
      }}>ChatGPT 원문 열기</button>}
      {goal.canRetryNotSent && <button type="button" className="primary" disabled={!executionReady} onClick={() => action("retryNotSent", "원래 대화의 입력창에 남은 초안을 확인하고 위임 창을 닫으셨습니까? 승인된 현재 단계만 재시도합니다.")}>미전송 단계 재시도</button>}
      {(active || phase === "queued") && <button type="button" onClick={() => action("pause")}>일시정지</button>}
      {!goal.decisionQuestion && !goal.pull && !handoffPending && !(phase === "blocked" && current?.acceptanceCriteria.some(value => /^pr-(merge|review):/.test(value))) && ["paused", "blocked"].includes(phase) && <button type="button" className="primary" onClick={() => action("resume")}>재개</button>}
      {phase === "uncertain" && goal.hasActive && goal.processUnconfirmed && goal.recovery?.state === "ended" && !goal.pendingEvidence && !goal.verification &&
        <button type="button" onClick={() => action("confirmProcesses", "관측 기록이 없는 요청입니다. 터널에서 모든 외부 실행의 종료를 직접 확인했습니까? 원본 응답을 검증 대기로 전환합니다.")}>외부 실행 종료 확인</button>}
      {(active || pausedActive || recovering) && <button type="button" className="goal-danger" onClick={() => action("stop", "현재 작업의 중단을 요청할까요? 외부 명령의 종료 여부는 별도로 확인해야 합니다.")}>작업 중단</button>}
      {!pausedActive && goal.handoff?.stage !== "attaching" &&
        ["blocked", "stopped", "review", "queued", "paused", "uncertain", "verify"].includes(phase) &&
        <button type="button" className="goal-danger" onClick={() => action("cancel", phase === "uncertain" || goal.processUnconfirmed
          ? "실행 여부가 불명확합니다. 외부 프로세스가 모두 종료됐음을 직접 확인하셨습니까? 확인한 경우에만 목표를 취소하세요."
          : "이 목표의 남은 작업을 취소할까요?")}>목표 취소</button>}
    </div>
    {!goal.decisionQuestion && !goal.pull && ["blocked", "stopped"].includes(phase) && !handoffPending &&
      <p>같은 기기의 빈 대화에서 ‘다른 대화의 목표’를 열어 인계할 수 있습니다.</p>}
    {(phase === "review" || goal.canEditPlan) && <Review key={revision} goal={goal} send={send} executionReady={executionReady} />}
    {phase === "verify" && <div className="goal-actions">
      {confirmProcesses &&
        <button type="button" className="primary" onClick={() => action("confirmProcesses", "이 요청의 외부 실행이 모두 끝났음을 직접 확인하셨습니까? 단계는 검증 대기로 유지합니다.")}>외부 실행 종료 확인</button>}
      <button type="button" onClick={() => action("rework", goal.processUnconfirmed ? "외부 실행이 모두 끝났음을 확인하셨습니까? 확인한 뒤에만 보완을 요청하세요." : undefined)}>보완 요청</button>
      <button type="button" className={confirmProcesses ? undefined : "primary"} disabled={confirmProcesses || !canConfirmVerification(goal)}
        onClick={() => action("confirm", "외부 실행 종료와 이 단계의 완료 기준을 직접 검증했습니까? 확인하면 다음 단계로 진행합니다.")}>검증 통과 확인</button>
    </div>}
    <div className="goal-inspect" role="group" aria-label="목표 상세">
      {(goal.report || goal.verification) && <button type="button" aria-expanded={section === "evidence"}
        onClick={() => toggle("evidence")}><Icon name="file" size={14} />검증 근거 보기</button>}
      <button type="button" aria-expanded={section === "steps"} onClick={() => toggle("steps")}>
        <Icon name="stack" size={14} />전체 단계 {total}</button>
      <button type="button" aria-expanded={section === "activity"} onClick={() => toggle("activity")}>
        <Icon name="sliders" size={14} />실행 정보</button>
      <button type="button" aria-expanded={section === "history"} onClick={() => toggle("history")}>
        <Icon name="clock" size={14} />실행 기록 {goal.events.length}</button>
    </div>
    {section === "evidence" && (goal.report || goal.verification) && <VerificationDetails goal={goal} />}
    {section === "steps" && <>
      <p className="goal-full-text">{goal.goal}</p>
      <ol className="goal-steps">
        {goal.tasks.map((task, i) => <li key={task.id} aria-current={i === completed && !finished && phase !== "review" ? "step" : undefined}>
          <details open={i === completed}>
            <summary>{i < completed ? "완료" : i === completed && phase !== "review" ? goalPhaseLabel(goal) : "대기"} · {task.id} {task.title}</summary>
            {task.dependsOn.length > 0 && <p>선행 작업 {task.dependsOn.join(", ")}</p>}
            {task.scope && <p>작업 범위 · {task.scope}</p>}
            {!!task.deliverables?.length && <><b>산출물</b><ul>{task.deliverables.map((value, j) => <li key={j}>{value}</li>)}</ul></>}
            {task.acceptanceCriteria.length > 0 && <b>완료 기준</b>}
            <ul>{task.acceptanceCriteria.map((criterion, j) => <li key={j}>{criterion}</li>)}</ul>
            {goal.checkpoints?.[i] && <pre>{goal.checkpoints[i]}</pre>}
          </details>
        </li>)}
      </ol>
    </>}
    {section === "activity" && <>
      {!showReason && <p className="goal-reason">{goal.reason}</p>}
      <div className="goal-metrics goal-stats">
        {goal.remaining && <span>남은 횟수 · 조회 {goal.remaining.probes} · 재연결 {goal.remaining.reconnects} · 이어가기 {goal.remaining.resumes} · 보완 {goal.remaining.repairs}</span>}
        {goal.hostEvidence && goal.hostEvidence !== "legacy" && <span>호스트 실행 · {{ active: "진행 중", settled: "종료 확인", unknown: "종료 증거 없음" }[goal.hostEvidence]}</span>}
        <span>PR 연결은 조회만 허용합니다. 외부 변경은 별도 권한이 필요합니다.</span>
        <span data-testid="goal-tool-policy">{toolPolicyLabel(goal)}</span>
        <span>백엔드 {goal.backend} · 도구 호스트 {goal.host || "미지정"}</span>
        <span>자동 재개 {Math.max(goal.resumes, goal.continuations?.length ?? 0)}회</span>
        <span>경과 {age(goal.startedAt, finished ? goal.events.at(-1)?.at ?? now : now)}</span>
        {goal.hasActive && !remoteObservation && <span>{localTunnelLabel(tunnel, now)}</span>}
        {pageObservedAt && <span>페이지 마지막 관측 {age(pageObservedAt, now)} 전</span>}
        {nextCheckAt && <span data-testid="goal-recovery-check">
          다음 확인 {nextCheckAt <= now ? "지금" : new Date(nextCheckAt).toLocaleTimeString()}
        </span>}
        <span>마지막 의미 있는 진척 {lastProgress ? age(lastProgress, now) + " 전" : "미확인"}</span>
        {goal.artifactChange && <span>{artifactChangeLabels[goal.artifactChange]}</span>}
        {goal.verifiedCheckpointAt && <span>마지막 검증 {age(goal.verifiedCheckpointAt, now)} 전</span>}
      </div>
      <div className="goal-metrics" aria-label="도구 관측">
        {goal.toolReceipt && <span data-testid="goal-tool-receipt">
          {toolReceiptLabels[goal.toolReceipt.state]}
          {goal.toolReceipt.limit && toolReceiptLimitLabels[goal.toolReceipt.limit] ? " · " + toolReceiptLimitLabels[goal.toolReceipt.limit] : ""}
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
    {!!goal.previousRooms?.length && <details><summary>이전 대화 {goal.previousRooms.length}개</summary>
      {goal.previousRooms.map((room, i) => <button type="button" key={room} onClick={() => openThread(room)}>이전 대화 {i + 1} 열기</button>)}
    </details>}
    </>}
    {section === "history" && <ol className="goal-timeline" data-testid="goal-timeline">{goal.events.map((event, i) => <li key={i}>
        <time dateTime={new Date(event.at).toISOString()}>{new Date(event.at).toLocaleTimeString()}</time>
        <strong>{eventLabels[event.kind ?? "status"]}</strong><span>{event.message}</span>
      </li>)}</ol>}
  </>;
}

export function GoalEditor({ session, draftKey, threadId, backendId, mode, newGoal }: {
  newGoal(draft: string): void;
  session: DesktopSession; draftKey: string; threadId: string; backendId: string; mode: React.ReactNode;
}) {
  const { busy, offline, goals } = useGoalFeed();
  const draft = useUiStore(state => state.drafts[draftKey] ?? "");
  const memoryOnly = useUiStore(state => state.memoryOnly[draftKey]);
  const [error, setError] = useState("");
  const request = useRef<string | null>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const tooLong = new TextEncoder().encode(draft.trim()).length > 16_000;
  const occupied = goals?.some(g => g.threadId === threadId && !["done", "cancelled"].includes(g.phase));
  const unavailable = occupied || busy || !!offline || !goals || tooLong || !draft.trim();
  useEffect(() => { input.current?.focus(); }, []);
  async function plan(auto: boolean) {
    const live = useGoalFeed.getState();
    if (unavailable || live.busy || live.goals !== goals) return;
    const revision = useUiStore.getState().draftTextRevisions[draftKey];
    const requestId = request.current ??= crypto.randomUUID();
    setError("");
    try {
      const gate = await session.goalReadiness(threadId);
      if (!canDispatchGoal(gate)) return setError(goalReadinessLabels[gate]);
      if (useGoalFeed.getState().goals !== goals || useUiStore.getState().draftTextRevisions[draftKey] !== revision) return;
      const result = await changeGoal(session, { action: "plan", backendId, threadId, goal: draft.trim(), requestId, auto });
      const accepted = result.find(item => item.id === requestId && item.threadId === threadId);
      if (!accepted) throw new Error("목표 접수를 확인하지 못했습니다. 초안을 유지합니다.");
      if (useUiStore.getState().draftTextRevisions[draftKey] === revision) setDraft(draftKey, "");
      if (input.current && useGoalFeed.getState().editing === threadId) revealGoal(accepted);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }
  return <form className="goal-panel goal-draft" onSubmit={event => {
    event.preventDefault();
    void plan(false);
  }}>
    {offline && <p role="alert">목표 상태를 확인할 수 없어 초안만 저장합니다.</p>}
    {error && <p role="alert">{error}</p>}
    {memoryOnly && <p role="alert">저장 공간이나 글자 수 제한으로 이 창에서만 보관합니다.</p>}
    {tooLong && <p role="alert">목표를 16,000바이트 이내로 줄여 주세요.</p>}
    <textarea ref={input} aria-label="목표 초안" rows={2} value={draft} disabled={busy}
      placeholder="달성할 목표와 완료 기준을 입력하세요" data-testid="goal-input"
      onChange={event => { request.current = null; setError(""); setDraft(draftKey, event.currentTarget.value); }}
      onKeyDown={event => {
        if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
          event.preventDefault();
          if (!event.repeat && !event.nativeEvent.isComposing && event.keyCode !== 229) void plan(false);
        }
      }} />
    <div className="goal-actions">
      {mode}
      {draft && <button type="button" className="discard" disabled={busy} onClick={() => {
        if (window.confirm("이 목표 초안을 삭제할까요?")) {
          setDraft(draftKey, "");
          request.current = null;
          setError("");
          input.current?.focus();
        }
      }}>초안 삭제</button>}
      <span className="bar-spacer" />
      {occupied ? <>
        <span>현재 목표가 끝날 때까지 초안만 저장합니다.</span>
        <button type="button" disabled={busy || !!offline} onClick={() => newGoal(draft)}>새 대화에서 목표 만들기</button>
      </> : <fieldset disabled={unavailable}>
        <AutomationChoice title={draft} change={auto => void plan(auto)} />
        <button type="submit" className="primary" title="Ctrl / ⌘ + Enter">계획 요청</button>
      </fieldset>}
    </div>
  </form>;
}

export function GoalPanel({ session, backendId, openThread, newGoal }: Props) {
  const threadId = useConversationStore(state => state.openThreadId);
  const connected = useConversationStore(state => state.connection?.phase === "connected");
  const loaded = useConversationStore(state => !!state.transcript && state.transcript.threadId === state.openThreadId);
  const empty = useConversationStore(state => state.transcript?.turns.length === 0);
  const { goals, checkedAt } = useGoalFeed();
  if (!session || !threadId) return null;
  if (!connected || !loaded) {
    const last = goals?.find(item => item.threadId === threadId && !["done", "cancelled"].includes(item.phase));
    return last && !connected ? <div className="goal-panel goal-stale" role="status">
      연결 끊김 · 마지막 확인 {new Date(checkedAt).toLocaleString()} · {goalPhaseLabel(last)} · {last.goal}
    </div> : null;
  }
  return <GoalView newGoal={newGoal} key={threadId} session={session} backendId={backendId} threadId={threadId} empty={empty} openThread={openThread} />;
}

function GoalView({ session, backendId, openThread, newGoal, threadId, empty }: Required<Props> & { threadId: string; empty: boolean }) {
  const [expanded, setExpanded] = useState(false);
  const panel = useRef<HTMLElement>(null);
  const { goals, busy, offline, checkedAt, target, returnTo, editing } = useGoalFeed();
  const [selected, select] = useState<string | null>(null);
  const creating = editing === threadId;
  const setCreating = (enabled: boolean) => useGoalFeed.setState({ editing: enabled ? threadId : null });
  const endpoint = useConversationStore(state => state.connection?.endpoint ?? "");
  const key = goalDraftKey(remoteComposerKey(endpoint, backendId, threadId));
  const draft = useUiStore(state => state.drafts[key]);
  const now = checkedAt;
  const [error, setError] = useState("");
  const local = goals?.filter(item => item.threadId === threadId) ?? [];
  const others = goals?.filter(item => item.threadId !== threadId) ?? [];
  const current = local.find(item => item.phase !== "done" && item.phase !== "cancelled");
  const goal = local.find(item => item.id === selected) ?? current ?? local[0];
  const [readiness, setReadiness] = useState<Record<string, GoalReadiness>>({});
  const checks = useRef(new Map<string, number>());
  const selectedThread = goal?.threadId ?? threadId;
  const readReadiness = useCallback(async (id: string) => {
    const seq = (checks.current.get(id) ?? 0) + 1;
    checks.current.set(id, seq);
    const state = await session.goalReadiness(id).catch(() => "accountUnverified" as const);
    if (checks.current.get(id) === seq) setReadiness(old => ({ ...old, [id]: state }));
    return state;
  }, [session]);
  const refreshReadiness = useCallback(() => Promise.all(
    [...new Set([threadId, selectedThread])].map(id => readReadiness(id))), [threadId, selectedThread, readReadiness]);
  useEffect(() => {
    if (!expanded) return;
    let closed = false;
    let timer: number;
    const refresh = async () => {
      await refreshReadiness();
      if (!closed) timer = window.setTimeout(refresh, 5_000);
    };
    void refresh();
    return () => { closed = true; window.clearTimeout(timer); };
  }, [expanded, refreshReadiness]);
  const planReady = canDispatchGoal(readiness[threadId]);
  const goalReady = canDispatchGoal(readiness[selectedThread]);
  const openLogin = async () => {
    try {
      if (!await window.akra.delegatedChat.open()) {
        setError("ChatGPT 로그인 창을 열지 못했습니다. 위임 실행기 연결을 확인하세요.");
      }
    } catch { setError("ChatGPT 로그인 창을 열지 못했습니다."); }
    await refreshReadiness();
  };
  useEffect(() => {
    if (target?.threadId !== threadId || !goals) return;
    useGoalFeed.setState({ target: null });
    if (!goals.some(item => item.threadId === threadId && item.id === target.id)) {
      toast("목표가 이동되었거나 더 이상 없습니다.");
      return;
    }
    select(target.id);
    setCreating(false);
    setExpanded(true);
    panel.current?.scrollTo(0, 0);
    panel.current?.querySelector<HTMLButtonElement>(".goal-toggle")?.focus();
  }, [threadId, target, goals]);
  // Bring the controls back into view on an actionable transition, not on every poll.
  useEffect(() => {
    if (!creating && goal && ["verify", "blocked", "uncertain", "review"].includes(goal.phase)) {
      panel.current?.scrollTo(0, 0);
    }
  }, [goal?.id, goal?.phase, creating]);
  const send: Send = async input => {
    if (useGoalFeed.getState().busy || offline) return false;
    setError("");
    try {
      // UI status is advisory. Re-read the exact target immediately before
      // execution-affecting controls; the Gateway also checks before dispatch.
      if (["plan", "approve", "retryNotSent", "resume", "rework", "answer"].includes(input.action)) {
        const target = input.action === "plan" ? input.threadId
          : "id" in input ? goals?.find(item => item.id === input.id)?.threadId : undefined;
        const gate = target ? await readReadiness(target) : "accountUnverified";
        if (!canDispatchGoal(gate)) {
          setError(goalReadinessLabels[gate]);
          return false;
        }
      }
      await changeGoal(session, input);
      if (["edit", "approve"].includes(input.action)) panel.current?.scrollTo(0, 0);
      return true;
    } catch (cause) {
      setError(String(cause));
      refreshGoals();
      return false;
    }
  };
  return <section ref={panel} className="goal-panel" data-testid="goal-panel">
    <button type="button" className="goal-toggle" aria-expanded={expanded} onClick={() => {
      if (!goal || creating) setCreating(!expanded && !goal);
      setExpanded(!expanded);
    }}>
      <Icon name="stack" />목표 실행
      {goal && <span className="goal-state">{expanded ? goalPhaseLabel(goal) : goalStatus(goal)}{!expanded && ` · ${progress(goal).percent}%`}</span>}
      {!expanded && offline && <span className="goal-offline">{checkedAt
        ? "마지막 확인 " + new Date(checkedAt).toLocaleTimeString() : "상태 확인 실패"}</span>}
      {!expanded && goal && <span className="goal-title">{goal.goal}</span>}
      <span>{expanded ? "접기" : "열기"}<Icon name={expanded ? "chevronDown" : "chevronRight"} size={14} /></span>
    </button>
    {returnTo?.to === threadId && <div className="goal-actions goal-return">
      <button type="button" onClick={() => {
        useGoalFeed.setState({ returnTo: null });
        openThread(returnTo.from);
      }}>작성하던 대화로 돌아가기</button>
      <span>초안은 직접 전송하세요.</span>
    </div>}
    {expanded && <div className="goal-content">
      {offline && <p role="alert">상태 갱신 실패 · {offline}{checkedAt > 0 && " · 마지막 확인 " + new Date(checkedAt).toLocaleString()}</p>}
      {error && <p role="alert">{error}</p>}
      <div className="goal-actions" data-testid="goal-auth-readiness">
        <strong role="status">{readiness[threadId] ? goalReadinessLabels[readiness[threadId]] : "ChatGPT 인증 상태 확인 중"}</strong>
        {selectedThread !== threadId && <span>선택 목표 · {readiness[selectedThread] ? goalReadinessLabels[readiness[selectedThread]] : "계정 확인 중"}</span>}
        {(!planReady || !goalReady) && <button type="button" onClick={() => void openLogin()}>ChatGPT 로그인 열기</button>}
        <button type="button" onClick={() => void refreshReadiness()}>인증 상태 재확인</button>
      </div>
      {!goals && !offline && <p role="status">실행 기록을 읽고 있습니다.</p>}
      <fieldset disabled={busy || !!offline || !goals}>
        {goal && <div className="goal-switcher">
          {local.length === 1 ? <strong title={goal.goal}>{goal.goal}</strong> :
          <select aria-label="목표 선택" value={goal.id} onChange={event => {
            select(event.target.value);
            setCreating(false);
            panel.current?.scrollTo(0, 0);
          }}>
            {local.map(item => <option key={item.id} value={item.id}>{item.goal} · {goalPhaseLabel(item)}</option>)}
          </select>}
          {current && !creating ? <button type="button" onClick={() => newGoal(draft ?? "")}>
            새 대화에서 목표 만들기
          </button> : <button type="button" aria-expanded={creating} onClick={() => setCreating(!creating)}>
            <Icon name={creating ? "close" : "plus"} size={14} />{creating ? "입력 접기" : draft ? "초안 계속" : "새 목표"}
          </button>}
        </div>}
        {!goal && <button type="button" aria-pressed={creating} onClick={() => setCreating(!creating)}>
          {creating ? "대화로 전환" : draft ? "목표 초안 계속" : "이 대화에서 목표 시작"}
        </button>}
        {goal && <>
          <GoalDetails key={goal.id} goal={goal} send={send} threadId={threadId} openThread={openThread} now={now} executionReady={goalReady} />
          {goal.approved && ["verify", "paused", "blocked", "done"].includes(goal.phase) &&
            <GoalPublicationPanel key={goal.id + ":" + goal.revision} goal={goal} session={session} />}
        </>}
        {others.length > 0 && <OtherGoals goals={others} threadId={threadId} empty={empty && !current}
          openThread={openThread} send={send} />}
      </fieldset>
    </div>}
  </section>;
}
