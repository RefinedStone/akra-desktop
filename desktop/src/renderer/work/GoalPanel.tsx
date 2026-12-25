// 목표 패널이다 (plan 51 시안 C). 단계와 상세는 스크롤하고, 지금 할 일은 늘 패널 아래에 있다. 가끔 쓰는 일은 "⋯" 메뉴에 있다.
import { askConfirm } from "../design/askConfirm";
import { MenuItem, PopMenu } from "../design/PopMenu";
import { type ReactNode, useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import type { TunnelObservation } from "../../shared/tunnelMonitor";
import type { DesktopSession } from "../session/desktopSession";
import { executionText } from "../session/akraExecution";
import { useConversationStore } from "../session/desktopStore";
import {
  artifactChangeLabels, attentionKey, canConfirmVerification, criterionSourceLabels, criterionStatusLabels,
  canDispatchGoal, goalReadinessLabels, type GoalReadiness, eventLabels, goalPhaseLabel, goalStatus, progress, recoveryLabels, toolReceiptLabel, toolPolicyLabel,
  type Goal, type GoalAction, type GoalCommand, type GoalTask,
} from "../session/goalControl";
import { goalMoves, handoffPending, planComplete, type GoalMove } from "../session/goalMoves";
import { changeGoal, refreshGoals, revealGoal, useGoalFeed } from "../session/goalFeed";
import { Icon } from "../design/icons";
import { isDockOpen, openPanel, setDraft, setFormDraft, toast, useFormDraft, useUiStore } from "../session/uiStore";
import { goalDraftKey, remoteComposerKey } from "../conversation/composerAction";
import { GoalPublicationPanel } from "./GoalPublicationPanel";
import { GoalHost, GoalPullControl } from "./GoalHost";
import "./GoalPanel.css";

type Props = { newGoal(draft: string): void; session?: DesktopSession; backendId: string; openThread(id: string): void };
type Send = (input: GoalCommand) => Promise<boolean>;
/** 자동 실행을 켜기 전에 확인을 받는다. 메뉴는 누르면 닫히므로 확인 창은 메뉴 밖에 그린다. */
function useAutomation({ title, goal, change }: {
  title: string; goal?: Goal; change(enabled: boolean, verified: boolean): void;
}) {
  const [chosen, setChosen] = useState(false);
  const verified = goal ? !!goal.verified : chosen;
  const dialog = useRef<HTMLDialogElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const description = useId();
  const execution = useConversationStore(state => state.transcript?.execution);
  const device = goal?.host || (execution ? executionText(execution) : "실행 위치 미확인");
  const start = !goal || goal.phase === "review";
  const label = start ? "자동 승인하고 시작" : "자동 승인 켜기";
  // 동의는 지금 보이는 계획에만 적용한다. 다른 창이나 갱신이 목표를 바꾸면 열린 창을 닫고 다시 묻게 한다.
  useLayoutEffect(() => {
    if (!dialog.current?.open) return;
    dialog.current.close();
    toast("목표가 바뀌었습니다. 내용을 확인하고 자동 실행을 다시 켜세요.");
  }, [goal?.id, goal?.revision]);
  const toggle = () => {
    if (goal?.auto) { change(false, verified); return; }
    dialog.current?.showModal();
    cancel.current?.focus();
  };
  return { toggle, confirmation: (
    <dialog ref={dialog} className="confirm-dialog" aria-label="이 목표의 자동 실행" aria-describedby={description}>
      <h3>이 목표를 자동으로 실행할까요?</h3>
      <div id={description}>
        <strong>{title.trim()}</strong>
        <p>{device}</p>
        <ul>
          <li>{verified ? "계획을 자동 승인합니다. 직접 확인할 기준은 통과 처리하지 않고 기다립니다." : "계획을 자동 승인하고 직접 확인 항목을 통과 처리합니다."}</li>
          <li>관리 모드는 웹 도구 승인을 따로 받습니다. 기존 연결은 대기 중인 요청도 한 번씩 허용합니다.</li>
          <li>{verified ? "승인한 순서대로 합니다. 막힌 단계가 있으면 독립 단계를 먼저 하고 주요 결정만 기록합니다."
            : "위임한 범위에서 방법과 독립 단계의 순서를 조정하고 주요 결정만 기록합니다."}</li>
          <li>단계마다 보완과 이어가기를 각각 최대 3회 시도합니다. 답변이 필요한 경우 자동 반복을 멈춥니다.</li>
        </ul>
        <p>계정이나 대화가 다르면 멈춥니다. GitHub 이슈 발행은 별도로 확인합니다.</p>
      </div>
      {!goal && <label className="goal-verified"><input type="checkbox" checked={chosen}
        onChange={event => setChosen(event.currentTarget.checked)} />직접 확인할 기준은 제가 확인합니다</label>}
      <div className="goal-actions">
        <button type="button" ref={cancel} onClick={() => dialog.current?.close()}>취소</button>
        <button type="button" className="primary" onClick={() => {
          if (!dialog.current?.open) return;
          dialog.current.close();
          change(true, verified);
        }}>{label}</button>
      </div>
    </dialog>
  ) };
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

/** 쓰던 계획 수정이다. `revision` 과 `index` 는 고치기 시작한 계획의 것이다. */
type PlanEdit = { revision: number; index: number; tasks: GoalTask[]; reason: string };
const planDraftKey = (goal: Goal) => `goal-plan:${goal.id}`;

function PlanEditor({ goal, send, close }: { goal: Goal; send: Send; close(): void }) {
  // 고치기 시작한 계획이다. 그사이에 계획이 바뀌면 이 글은 남기고 저장만 막는다.
  const [opened] = useState(goal);
  const stored = useFormDraft<PlanEdit>(planDraftKey(goal));
  const edit: PlanEdit = stored ?? { revision: opened.revision, index: opened.index, tasks: opened.tasks, reason: "" };
  const { tasks: draft, reason, index: completed } = edit;
  const update = (value: Partial<PlanEdit>) => setFormDraft(planDraftKey(goal), { ...edit, ...value });
  const setDraft = (tasks: GoalTask[]) => update({ tasks });
  const [selected, select] = useState((draft[completed] ?? draft[0])?.id ?? "");
  const picker = useRef<HTMLSelectElement>(null);
  useEffect(() => { picker.current?.focus(); }, []);
  const outdated = goal.revision !== edit.revision;
  const untouched = !stored;
  useEffect(() => { if (outdated && untouched) close(); }, [outdated, untouched]);
  const issued = useRef(new Set([...goal.tasks, ...(goal.planBeforeEdit ?? []), ...draft].map(task => task.id)));
  const key = { id: goal.id, revision: edit.revision };
  const lines = (text: string) => text.split("\n").map(value => value.trim()).filter(Boolean);
  const change = (index: number, value: Partial<GoalTask>) => setDraft(
    draft.map((task, i) => i === index ? { ...task, ...value } : task));
  const move = (index: number, offset: number) => {
    if (index < completed || index + offset < completed || index + offset >= draft.length) return;
    const next = [...draft];
    const [task] = next.splice(index, 1);
    if (task) next.splice(index + offset, 0, task);
    setDraft(next);
  };
  const add = () => {
    let number = 1;
    while (issued.current.has("T" + number)) number += 1;
    const id = "T" + number;
    issued.current.add(id);
    select(id);
    setDraft([...draft, { id, title: "", scope: "", deliverables: [], dependsOn: [], acceptanceCriteria: [] }]);
  };
  return <>
    <div className="goal-edit-picker">
      <label>편집할 단계
        <select ref={picker} value={selected} onChange={event => select(event.target.value)}>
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
            setDraft(draft.filter(value => value.id !== task.id));
          }}>삭제</button>
      </div>}
    </fieldset>)}
    <label>계획 변경 이유
      <input value={reason} onChange={event => update({ reason: event.target.value })} />
    </label>
    {outdated && !untouched && <p role="alert">그사이에 목표가 바뀌어 이 수정은 저장할 수 없습니다. 필요한 글을 복사하고 ‘수정 취소’를 누른 뒤 다시 수정하세요.</p>}
    <div className="goal-actions goal-edit-actions">
      <button type="button" disabled={draft.length >= 32} onClick={add}>단계 추가</button>
      <button type="button" onClick={close}>수정 취소</button>
      <button className="primary" type="button" disabled={outdated} onClick={() => void send({
        action: "edit", ...key, reason: reason.trim(), tasks: draft.map((task, index) => index < completed ? task : ({
          ...task, title: task.title.trim(), scope: (task.scope ?? "").trim(),
          deliverables: lines((task.deliverables ?? []).join("\n")),
          dependsOn: task.dependsOn.map(value => value.trim()).filter(Boolean),
          acceptanceCriteria: lines(task.acceptanceCriteria.join("\n")) })),
      }).then(ok => { if (ok) close(); })}>수정 저장</button>
    </div>
  </>;
}

function localTunnelLabel(observation: TunnelObservation | null, now: number) {
  if (!observation || observation.connection === "unknown") return "이 PC Tunnel 연결 미확인";
  const connection = observation.connection === "offline" ? "연결 끊김" : "연결됨";
  const poll = observation.lastControlPollAt;
  return "이 PC Tunnel " + connection + (poll ? " · 제어 통신 " + age(poll, now) + " 전" : "");
}

/** 완료 기준마다의 결과이다. 검증 기록이 없으면 기준을 모두 직접 확인한다. */
function Criteria({ goal }: { goal: Goal }) {
  const record = goal.verification;
  const task = goal.tasks.find(item => item.id === record?.taskId) ?? goal.tasks[goal.index];
  const repository = record?.source?.githubRepository;
  const criteria: NonNullable<Goal["verification"]>["criteria"] = record?.criteria
    ?? task?.acceptanceCriteria.map((_, index) => ({ index, source: "userReview", status: "unavailable" })) ?? [];
  return <ul className="goal-criteria" aria-label="완료 기준별 결과">
    {criteria.map(({ index, source, status }) => {
      const name = task?.acceptanceCriteria[index];
      const mine = source === "userReview" && status !== "passed";
      const pull = source === "githubCheck" && /^ci-check:([1-9][0-9]*):/.exec(name ?? "");
      const url = pull && repository && /^[\w.-]+\/[\w.-]+$/.test(repository)
        && !repository.split("/").some(part => part === "." || part === "..")
        ? `https://github.com/${repository}/pull/${pull[1]}/checks` : null;
      const from = source === "githubCheck" && goal.pull && [goal.pull.link.mergeIndex, goal.pull.link.reviewIndex].includes(index)
        ? "GitHub PR" : criterionSourceLabels[source];
      return <li key={index} data-status={mine ? "mine" : status}>
        <Icon name={status === "passed" ? "check" : mine ? "eye" : status === "pending" ? "clock" : "alert"} size={14} />
        <span>{name}</span>
        <small>{mine ? "직접 확인하세요" : `${from} · ${criterionStatusLabels[status]}`}</small>
        {url && <button type="button" onClick={() => void window.akra.github.openExternal(url)}>CI 검증 열기</button>}
      </li>;
    })}
  </ul>;
}

function OtherGoals({ goals, threadId, empty, openThread, send }: {
  goals: Goal[]; threadId: string; empty: boolean; openThread(id: string): void; send: Send;
}) {
  const folders = useConversationStore(state => state.folders);
  const execution = useConversationStore(state => state.transcript?.execution);
  const names = new Map(folders.flatMap(folder => folder.threads.map(thread => [thread.id, thread.title] as const)));
  const room = (id: string) => names.get(id) ? names.get(id) + " · " + id.slice(-8) : id;
  async function handoff(goal: Goal) {
    const records = goal.tasks.slice(0, goal.index).map((task, i) =>
      task.id + " · " + Array.from(goal.checkpoints?.[i] ?? "").slice(0, 512).join(""));
    const preview = [goal.goal, "출발 · " + goal.threadId + " · " + goal.host,
      "도착 · " + threadId + " · " + (execution ? executionText(execution) : "실행 위치 미확인"),
      goal.backend + " · 동일 계정 전용", ...records, goal.tasks[goal.index]?.title, goal.report,
      "사용한 자동 재개 " + goal.resumes + "회", "기존 실행 종료와 산출물을 확인하셨습니까? 현재 빈 대화로 남은 작업을 인계합니다."];
    if (await askConfirm(preview.filter(Boolean).join("\n"), "인계")) {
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
  const key = `goal-answer:${goal.id}/${goal.index}/${goal.decisionQuestion}`;
  const answer = useUiStore(state => state.drafts[key] ?? "");
  return <form className="goal-decision" onSubmit={event => {
    event.preventDefault();
    if (!ready || !answer.trim()) return;
    void send({ action: "answer", id: goal.id, revision: goal.revision, answer: answer.trim(), confirmed: true })
      // 기다리는 동안 고친 답은 지우지 않는다.
      .then(ok => { if (ok && useUiStore.getState().drafts[key] === answer) setDraft(key, ""); });
  }}>
    <label><strong>{goal.decisionQuestion}</strong>
      <textarea aria-label="목표 결정 답변" rows={2} value={answer} maxLength={1000}
        placeholder="진행 범위나 선택한 대안을 입력하세요" onChange={event => setDraft(key, event.currentTarget.value)} />
    </label>
    <span>이 목표의 남은 단계에 적용합니다. 비밀번호나 키는 입력하지 마세요.</span>
    <div className="goal-actions goal-moves">
      <button type="submit" disabled={!ready || !answer.trim()} className="primary">답변하고 계속</button>
    </div>
  </form>;
}

/** 이유를 패널 아래에 보이는 상태이다. 다른 상태에서는 실행 정보에 있다. */
const STOPPED: readonly Goal["phase"][] = ["verify", "blocked", "uncertain", "stopping", "stopped"];

const PROMPTS: Partial<Record<GoalMove, (goal: Goal) => string | undefined>> = {
  retryNotSent: () => "원래 대화의 입력창에 남은 초안을 확인하고 위임 창을 닫으셨습니까? 승인된 현재 단계만 재시도합니다.",
  confirmProcesses: goal => goal.phase === "verify"
    ? "이 요청의 외부 실행이 모두 끝났음을 직접 확인하셨습니까? 단계는 검증 대기로 유지합니다."
    : "관측 기록이 없는 요청입니다. 터널에서 모든 외부 실행의 종료를 직접 확인했습니까? 원본 응답을 검증 대기로 전환합니다.",
  confirm: () => "외부 실행 종료와 이 단계의 완료 기준을 직접 검증했습니까? 확인하면 다음 단계로 진행합니다.",
  rework: goal => goal.processUnconfirmed ? "외부 실행이 모두 끝났음을 확인하셨습니까? 확인한 뒤에만 보완을 요청하세요." : undefined,
  stop: () => "현재 작업의 중단을 요청할까요? 외부 명령의 종료 여부는 별도로 확인해야 합니다.",
  cancel: goal => goal.phase === "uncertain" || goal.processUnconfirmed
    ? "실행 여부가 불명확합니다. 외부 프로세스가 모두 종료됐음을 직접 확인하셨습니까? 확인한 경우에만 목표를 취소하세요."
    : "이 목표의 남은 작업을 취소할까요?",
};

const MOVE_LABELS: Record<Exclude<GoalMove, "answer" | "auto" | "autoHandoff">, string> = {
  approve: "계획 승인 및 실행", edit: "계획 수정", confirm: "검증 통과 확인", rework: "보완 요청", confirmProcesses: "외부 실행 종료 확인",
  retryNotSent: "미전송 단계 재시도", openSource: "ChatGPT 원문 열기", resume: "재개", pause: "일시정지", stop: "작업 중단",
  check: "상태 재확인", cancel: "목표 취소", linkPr: "기존 PR로 완료 조건 확인", publish: "GitHub 이슈 발행",
};

function question(goal: Goal, move: GoalMove | null): string | null {
  const id = goal.tasks[goal.index]?.id;
  switch (move) {
    case "approve": return "이 계획으로 시작할까요?";
    case "confirm": return `${id} 결과가 맞습니까?`;
    case "confirmProcesses": return "외부 실행이 모두 끝났습니까?";
    case "retryNotSent": return `보내지 못한 ${id} 을 다시 보낼까요?`;
    case "resume": return "멈춘 목표를 이어서 할까요?";
    default: return null;
  }
}

function openSource(goal: Goal) {
  void window.akra.delegatedChat.open(goal.manualConversationUrl).then(opened => {
    if (!opened) toast("대상 대화를 열지 못했습니다. 위임 창에 기존 문서가 열려 있다면 초안을 보존한 뒤 직접 대상 대화로 이동하세요.");
  }).catch(() => toast("ChatGPT 위임 창을 열 수 없습니다."));
}

/** 사람을 기다리는 목표는 다른 색으로 보인다. */
function GoalState({ goal }: { goal: Goal }) {
  return <>
    <span className="goal-state" data-waiting={attentionKey(goal) !== null}>{goal.phase === "blocked" && goal.decisionQuestion ? "결정 필요" : goalStatus(goal)}</span>
    {goal.auto && !["done", "cancelled"].includes(goal.phase) && <span className="goal-state" title={goal.verified ? "자동 실행이 켜져 있습니다. 직접 확인할 기준은 기다립니다" : "자동 실행이 켜져 있습니다"}>자동</span>}
  </>;
}

function GoalProgress({ goal }: { goal: Goal }) {
  const { total, completed, percent } = progress(goal);
  return total > 0 && <span className="goal-progress"><progress aria-label="검증 완료" value={completed} max={total} />
    <span data-testid="goal-progress">{completed} / {total} · {percent}%</span></span>;
}

function GoalSteps({ goal }: { goal: Goal }) {
  const { phase, index } = goal;
  const running = !["review", "done", "cancelled"].includes(phase);
  const current = useRef<HTMLLIElement>(null);
  // 단계가 많으면 지금 단계가 아래에 있다.
  useEffect(() => { current.current?.scrollIntoView({ block: "nearest" }); }, [index]);
  return <ol className="goal-steps">
    {goal.tasks.map((task, i) => {
      const now = i === index && running;
      return <li key={task.id} ref={now ? current : undefined} aria-current={now ? "step" : undefined} data-done={i < index}>
        <span className="goal-dot">{i < index ? <Icon name="check" size={12} /> : i + 1}</span>
        <details>
          <summary>{task.id} · {task.title}{phase === "review" && task.scope && <small>{task.scope}</small>}</summary>
          {task.dependsOn.length > 0 && <p>선행 작업 {task.dependsOn.join(", ")}</p>}
          {task.scope && <p>작업 범위 · {task.scope}</p>}
          {!!task.deliverables?.length && <><b>산출물</b><ul>{task.deliverables.map((value, j) => <li key={j}>{value}</li>)}</ul></>}
          {task.acceptanceCriteria.length > 0 && <b>완료 기준</b>}
          <ul>{task.acceptanceCriteria.map((criterion, j) => <li key={j}>{criterion}</li>)}</ul>
          {goal.checkpoints?.[i] && <pre>{goal.checkpoints[i]}</pre>}
        </details>
      </li>;
    })}
  </ol>;
}

function RunInfo({ goal, now, openThread }: { goal: Goal; now: number; openThread(id: string): void }) {
  const { phase } = goal;
  const finished = phase === "done" || phase === "cancelled";
  const pageObservedAt = goal.recovery?.pageObservedAt;
  const nextCheckAt = goal.pull?.nextCheckAt ?? goal.probeAfter ?? (phase === "verify" ? goal.verification?.nextCheckAt : goal.hasActive ? goal.recovery?.nextCheckAt : undefined);
  const lastProgress = Math.max(goal.answerProgressAt ?? 0, goal.verifiedCheckpointAt ?? 0);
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
  return <div className="goal-info">
    {goal.reason && !STOPPED.includes(phase) && <span>{goal.reason}</span>}
    <span>백엔드 {goal.backend} · 도구 호스트 {goal.host || "미지정"}</span>
    <span>경과 {age(goal.startedAt, finished ? goal.events.at(-1)?.at ?? now : now)} · 마지막 의미 있는 진척 {lastProgress ? age(lastProgress, now) + " 전" : "미확인"}</span>
    {goal.verifiedCheckpointAt && <span>마지막 검증 {age(goal.verifiedCheckpointAt, now)} 전</span>}
    {goal.artifactChange && <span>{artifactChangeLabels[goal.artifactChange]}</span>}
    <span>자동 재개 {Math.max(goal.resumes, goal.continuations?.length ?? 0)}회</span>
    {goal.remaining && <span>남은 횟수 · 조회 {goal.remaining.probes} · 재연결 {goal.remaining.reconnects} · 이어가기 {goal.remaining.resumes} · 보완 {goal.remaining.repairs}</span>}
    {nextCheckAt && <span data-testid="goal-recovery-check">다음 확인 {nextCheckAt <= now ? "지금" : new Date(nextCheckAt).toLocaleTimeString()}</span>}
    {pageObservedAt && <span>페이지 마지막 관측 {age(pageObservedAt, now)} 전</span>}
    {goal.hostEvidence && goal.hostEvidence !== "legacy" && <span>호스트 실행 · {{ active: "진행 중", settled: "종료 확인", unknown: "종료 증거 없음" }[goal.hostEvidence]}</span>}
    <b>도구</b>
    <span data-testid="goal-tool-policy">{toolPolicyLabel(goal)}</span>
    <span>PR 연결은 조회만 허용합니다. 외부 변경은 별도 권한이 필요합니다.</span>
    {goal.hasActive && !remoteObservation && <span>{localTunnelLabel(tunnel, now)}</span>}
    {goal.toolReceipt && <span data-testid="goal-tool-receipt">
      {toolReceiptLabel(goal.toolReceipt)}
      {goal.toolReceipt.observedAt ? " · 마지막 기록 " + age(goal.toolReceipt.observedAt, now) + " 전" : ""}
    </span>}
    {goal.available && <>
      <span>도구 요청 {goal.calls}회 · 마지막 요청 {goal.toolAt ? age(goal.toolAt, now) + " 전" : "없음"} · 마지막 응답 {goal.responseAt ? age(goal.responseAt, now) + " 전" : "없음"}</span>
      {goal.toolPending && <span>도구 응답 대기</span>}
      {goal.toolRunning && <span>외부 명령 실행 관측</span>}
    </>}
    {goal.handoff?.stage === "ready" && phase !== "cancelled" && <>
      <b>인계</b>
      <span>{goal.handoff.receivedAt ? "새 대화의 요청 수신 확인" : "새 대화의 요청 수신 미확인"}</span>
      <span>{goal.handoff.verifiedAt ? "인계 뒤 완료 조건 검증" : "인계 뒤 완료 조건 검증 대기"}</span>
    </>}
    {goal.previousRooms?.map((room, i) => <button type="button" key={room} onClick={() => openThread(room)}>이전 대화 {i + 1} 열기</button>)}
  </div>;
}

type Section = "info" | "log" | "evidence" | "linkPr" | "publish";

/** 목표 하나이다. `head` 는 목표를 고르는 칸이고, `account` 는 계정에 문제가 있을 때의 안내이다. */
function GoalDetails({ goal, head, tail, account, accountItem, error, newGoal, openThread, send, session, threadId, now, executionReady }: {
  goal: Goal; head: ReactNode; tail: ReactNode; account: ReactNode; accountItem(close: () => void): ReactNode; error: ReactNode;
  newGoal: { label: string; menu: boolean; start(): void };
  openThread(id: string): void; send: Send; session: DesktopSession; threadId: string; now: number; executionReady: boolean;
}) {
  const { id, revision, phase } = goal;
  const { main, side, menu } = goalMoves(goal);
  const current = goal.tasks[goal.index];
  const finished = phase === "done" || phase === "cancelled";
  const [section, setSection] = useState<Section | null>(null);
  // 쓰던 수정이 있으면 그 화면으로 연다.
  const [editing, setEditing] = useState(() => !!useUiStore.getState().drafts[planDraftKey(goal)]);
  const [report, setReport] = useState(false);
  // 메뉴에서 연 칸만 닫는다. 읽고 있는 정보와 기록은 상태가 바뀌어도 남는다.
  useEffect(() => { setSection(open => open === "linkPr" || open === "publish" ? null : open); setReport(false); }, [phase]);
  const automation = useAutomation({ title: goal.goal, goal, change: enabled => void send({ action: "auto", id, revision, enabled }) });
  const act = async (move: GoalMove) => {
    if (move === "edit") return setEditing(true);
    if (move === "linkPr" || move === "publish") return setSection(move);
    if (move === "openSource") return openSource(goal);
    if (move === "answer" || move === "auto" || move === "autoHandoff") return;
    const prompt = PROMPTS[move]?.(goal);
    if (!prompt || await askConfirm(prompt, "확인")) void send({ action: move satisfies GoalAction, id, revision, ...(prompt ? { confirmed: true } : {}) });
  };
  const blocked = (move: GoalMove) => move === "approve" ? !executionReady || !planComplete(goal)
    : move === "retryNotSent" ? !executionReady
    : move === "confirm" && (main !== "confirm" || !canConfirmVerification(goal));
  const button = (move: GoalMove) => move !== "answer" && move !== "auto" && move !== "autoHandoff" &&
    <button key={move} type="button" className={move === main ? "primary" : move === "stop" ? "goal-danger" : undefined} disabled={blocked(move)}
      onClick={() => void act(move)}>{MOVE_LABELS[move]}</button>;
  const pending = handoffPending(goal);
  const showEvidence = phase !== "verify" && !!(goal.report || goal.verification);
  const capacityHolds = !!goal.capacity && !["legacy", "unsupported", "available"].includes(goal.capacity.reason);
  const tabs = [...(showEvidence ? [["evidence", "검증 근거"] as const] : []), ["info", "실행 정보"] as const, ["log", `실행 기록 ${goal.events.length}`] as const];
  const attempt = goal.continuations?.findLast(value => value.taskId === current?.id);
  const resumeStalled = attempt?.verification?.result === "noProgress"
    || (phase === "uncertain" && goal.recovery?.state === "stalled" && goal.resumes > 0);
  const recovery = resumeStalled ? "이어가기 후 진척 미확인"
    : goal.recovery && !finished && phase !== "paused" && !["observing", "ended", "stopped"].includes(goal.recovery.state)
      && recoveryLabels[goal.recovery.state] !== goalStatus(goal) ? recoveryLabels[goal.recovery.state] : null;
  const remaining = goal.tasks.slice(goal.index);
  return <>
    <header className="goal-head">
      {head}
      <div className="goal-actions"><GoalState goal={goal} /><GoalProgress goal={goal} />
        <PopMenu name="목표의 다른 동작" icon="more" testId="goal-menu">{close => {
          const item = (move: GoalMove, icon?: Parameters<typeof MenuItem>[0]["icon"]) => menu.includes(move) && move !== "answer" && move !== "auto" && move !== "autoHandoff"
            && <MenuItem icon={icon} onClick={() => { close(); void act(move); }}>{MOVE_LABELS[move]}</MenuItem>;
          return <>
            {menu.includes("auto") && <MenuItem on={goal.auto ?? false} icon="bolt" testId="goal-auto-toggle" onClick={() => { close(); automation.toggle(); }}>
              {goal.auto ? "자동 실행 끄기" : "자동 실행…"}</MenuItem>}
            {menu.includes("autoHandoff") && <MenuItem on={goal.autoHandoff ?? false} disabled={goal.handoffUsed}
              onClick={() => { close(); void send({ action: "autoHandoff", id, revision, enabled: !goal.autoHandoff }); }}>
              {goal.handoffUsed ? "새 대화 인계 기회 사용" : "대화가 가득 차면 새 대화로 1회 인계"}</MenuItem>}
            {item("edit", "pencil")}{item("check", "refresh")}{item("linkPr", "pullRequest")}{item("publish", "popOut")}
            {newGoal.menu && <MenuItem icon="plus" onClick={() => { close(); newGoal.start(); }}>{newGoal.label}</MenuItem>}
            <hr />
            {accountItem(close)}
            {menu.includes("cancel") && <><hr />{item("cancel", "close")}</>}
          </>;
        }}</PopMenu>
        {automation.confirmation}
      </div>
    </header>
    {editing ? <>
      <div className="goal-scroll"><PlanEditor goal={goal} send={send} close={() => { setFormDraft(planDraftKey(goal), null); setEditing(false); }} /></div>
      {error && <footer className="goal-next">{error}</footer>}
    </> : <>
      <div className="goal-scroll">
        {goal.planBeforeEdit && <PlanChanges before={goal.planBeforeEdit} after={goal.tasks} reason={goal.planChangeReason} />}
        {capacityHolds && <GoalHost key={goal.capacity?.token + "/" + goal.capacity?.revision} goal={goal} send={send} />}
        <GoalPullControl key={goal.index + "/" + goal.pull?.link.head} goal={goal} send={send} open={section === "linkPr"} />
        <GoalSteps goal={goal} />
        {!!goal.decisions?.length && <details className="goal-decisions">
          <summary>주요 결정사항 {goal.decisions.length}</summary>
          <ol>{goal.decisions.map(({ taskId, choice, reason }, i) => <li key={i}>
            <strong>{taskId} · {choice}</strong><div>{reason}</div>
          </li>)}</ol>
        </details>}
        <div className="goal-inspect" role="group" aria-label="목표 상세">{tabs.map(([name, label]) =>
          <button key={name} type="button" aria-expanded={section === name} onClick={() => setSection(section === name ? null : name)}>{label}</button>)}</div>
        {section === "evidence" && showEvidence && <>{goal.verification && <Criteria goal={goal} />}{goal.report && <pre>{goal.report}</pre>}</>}
        {section === "info" && <>
          <RunInfo goal={goal} now={now} openThread={openThread} />
          {!capacityHolds && <GoalHost key={goal.capacity?.token + "/" + goal.capacity?.revision} goal={goal} send={send} />}
        </>}
        {section === "log" && <ol className="goal-timeline" data-testid="goal-timeline">{goal.events.map((event, i) => <li key={i}>
          <time dateTime={new Date(event.at).toISOString()}>{new Date(event.at).toLocaleTimeString()}</time>
          <strong>{eventLabels[event.kind ?? "status"]}</strong><span>{event.message}</span>
        </li>)}</ol>}
        {section === "publish" && menu.includes("publish") && <GoalPublicationPanel key={revision} goal={goal} session={session} />}
        {tail}
      </div>
      <footer className="goal-next" data-testid="goal-next">
        {error}{account}
        {question(goal, main) && <strong>{question(goal, main)}</strong>}
        {phase === "review" && <p>{goal.host || "기기 미확인"}에서 {remaining.length}단계를 차례로 합니다. 완료 기준은 {remaining.reduce((count, task) => count + task.acceptanceCriteria.length, 0)}개입니다. {goal.auto
          ? "자동 실행이 켜져 있습니다." : "도구 승인과 GitHub 발행은 따로 묻습니다."}</p>}
        {phase === "review" && !planComplete(goal) && <p role="alert">작업 범위, 산출물, 완료 기준이 빠진 단계가 있습니다. 계획을 수정하세요.</p>}
        {STOPPED.includes(phase) && <p className="goal-reason" role="status">{goal.reason}</p>}
        {recovery && <p>{recovery}</p>}
        {pending && goal.handoff && <div className="goal-actions">
          <span>{goal.handoff.stage === "unconfirmed" ? "대상 대화의 실행권 미확인" : "대상 대화의 실행권 확인 중"}</span>
          {threadId !== goal.handoff.to && <button type="button" onClick={() => openThread(goal.handoff!.to)}>인계 대상 대화 열기</button>}
        </div>}
        {phase === "verify" && <>
          <Criteria goal={goal} />
          {report && goal.report && <pre>{goal.report}</pre>}
        </>}
        {main === "answer" && <GoalDecision key={goal.index + "/" + goal.decisionQuestion} goal={goal} send={send} ready={executionReady} />}
        {!goal.decisionQuestion && !goal.pull && ["blocked", "stopped"].includes(phase) && !pending &&
          <small>같은 기기의 빈 대화에서 ‘다른 대화의 목표’를 열어 인계할 수 있습니다.</small>}
        {(main !== null && main !== "answer" || side.length > 0 || !newGoal.menu) && <div className="goal-actions goal-moves">
          {main && button(main)}{side.map(button)}
          {!newGoal.menu && <button type="button" onClick={newGoal.start}>{newGoal.label}</button>}
          {phase === "verify" && goal.report && <button type="button" className="goal-link" aria-expanded={report} onClick={() => setReport(!report)}>{report ? "보고 접기" : "보고 보기"}</button>}
        </div>}
      </footer>
    </>}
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
  const hasActive = (list: Goal[] | null) => list?.some(g => g.threadId === threadId && !["done", "cancelled"].includes(g.phase));
  const occupied = hasActive(goals);
  const unavailable = occupied || busy || !!offline || !goals || tooLong || !draft.trim();
  useEffect(() => { input.current?.focus(); }, []);
  async function plan(auto: boolean, verified = false) {
    const live = useGoalFeed.getState();
    if (unavailable || live.busy || live.goals !== goals) return;
    const revision = useUiStore.getState().draftTextRevisions[draftKey];
    const requestId = request.current ??= crypto.randomUUID();
    setError("");
    try {
      const gate = await session.goalReadiness(threadId);
      if (!canDispatchGoal(gate)) return setError(goalReadinessLabels[gate]);
      // 확인하는 동안 목록을 다시 읽으면 배열은 늘 새것이다. 이 대화에 새 목표가 생겼는지만 본다.
      if (hasActive(useGoalFeed.getState().goals)) return setError("그사이에 이 대화에 진행 중인 목표가 생겼습니다. 목표 패널을 확인하세요.");
      if (useUiStore.getState().draftTextRevisions[draftKey] !== revision) return setError("그사이에 목표 초안이 바뀌었습니다. 내용을 확인하고 다시 요청하세요.");
      const result = await changeGoal(session, { action: "plan", backendId, threadId, goal: draft.trim(), requestId, auto, ...(verified && { verified }) });
      const accepted = result.find(item => item.id === requestId && item.threadId === threadId);
      if (!accepted) throw new Error("목표 접수를 확인하지 못했습니다. 초안을 유지합니다.");
      // 이 선택을 모르는 이전 Gateway 는 직접 확인할 기준을 통과 처리한다. 그래서 자동 실행을 끈다.
      if (verified && !accepted.verified) {
        await changeGoal(session, { action: "auto", id: accepted.id, revision: accepted.revision, enabled: false });
        toast("이 Gateway는 직접 확인할 기준을 남기지 못합니다. 자동 실행을 껐습니다.");
      }
      if (useUiStore.getState().draftTextRevisions[draftKey] === revision) setDraft(draftKey, "");
      if (input.current && useGoalFeed.getState().editing === threadId) revealGoal(accepted);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }
  const automation = useAutomation({ title: draft, change: (auto, verified) => void plan(auto, verified) });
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
      {draft && <button type="button" className="discard" disabled={busy} onClick={async () => {
        if (await askConfirm("이 목표 초안을 삭제할까요?", "삭제")) {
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
        <button type="button" data-testid="goal-auto-input" aria-haspopup="dialog" disabled={!draft.trim()} onClick={automation.toggle}>자동 실행…</button>
        {automation.confirmation}
        <button type="submit" className="primary" title="Ctrl / ⌘ + Enter">계획 요청</button>
      </fieldset>}
    </div>
  </form>;
}

/** 이 대화에서 보일 목표이다: 끝나지 않은 것, 없으면 마지막 것. */
function goalOf(goals: Goal[] | null, threadId: string | null) {
  const local = goals?.filter(item => item.threadId === threadId) ?? [];
  return local.find(item => item.phase !== "done" && item.phase !== "cancelled") ?? local[0];
}

/** 이보다 좁으면 대화가 너무 좁아지므로 저절로 열지 않는다. */
const AUTO_OPEN_MIN_WIDTH = 1152;
/** 이 창에서 사람이 패널을 닫은 목표이다. 다시 저절로 열지 않는다. */
const closedGoals = new Set<string>();

/** 대화 위의 한 줄이다. 목표 패널이 보이지 않을 때만 있다. 패널을 저절로 여는 규칙(plan 51 §3)도 여기에 있다. */
export function GoalLine() {
  const threadId = useConversationStore(state => state.openThreadId);
  const connected = useConversationStore(state => state.connection?.phase === "connected");
  const { goals, offline, checkedAt, target } = useGoalFeed();
  const panel = useUiStore(state => state.panel);
  const goal = goalOf(goals, threadId);
  const unfinished = !!goal && !["done", "cancelled"].includes(goal.phase);
  const step = unfinished && goal.tasks[goal.index];
  const before = useRef(panel);
  useEffect(() => {
    if (before.current === "goal" && panel === null && goal) closedGoals.add(goal.id);
    before.current = panel;
  }, [panel, goal?.id]);
  useEffect(() => {
    const ui = useUiStore.getState();
    if (!goal || !unfinished || closedGoals.has(goal.id) || ui.panel !== null || isDockOpen(ui) || window.innerWidth <= AUTO_OPEN_MIN_WIDTH) return;
    useUiStore.setState({ panel: "goal", panelMaximized: false });
  }, [goal?.id, unfinished]);
  // 현황판이나 입력창에서 고른 목표는 다른 패널이 열려 있어도 보인다.
  useEffect(() => { if (target && target.threadId === threadId && goals) openPanel("goal"); }, [target, threadId, goals]);
  if (panel === "goal" || !goal) return null;
  return <div className="goal-line" data-testid="goal-line">
    <GoalState goal={goal} />
    <span className="goal-title" title={goal.goal}>{goal.goal}{step && <small> · {step.id} {step.title}</small>}</span>
    {(offline || !connected) && <span className="goal-offline">{checkedAt ? "마지막 확인 " + new Date(checkedAt).toLocaleTimeString() : "상태 확인 실패"}</span>}
    <GoalProgress goal={goal} />
    <button type="button" className="button" data-testid="goal-open" onClick={() => openPanel("goal")}>목표 열기</button>
  </div>;
}

export function GoalPanel({ session, backendId, openThread, newGoal }: Props) {
  const threadId = useConversationStore(state => state.openThreadId);
  const connected = useConversationStore(state => state.connection?.phase === "connected");
  const loaded = useConversationStore(state => !!state.transcript && state.transcript.threadId === state.openThreadId);
  const empty = useConversationStore(state => state.transcript?.turns.length === 0);
  const { goals, checkedAt } = useGoalFeed();
  const shown = useRef<string | null>(null);
  if (connected && loaded) shown.current = threadId;
  if (!session || !threadId) return <p className="muted goal-stale">ChatGPT 대화를 열면 목표가 보입니다.</p>;
  // 한 번 보인 목표는 잠깐 끊겨도 닫지 않는다. 닫으면 쓰던 계획 수정과 답변을 잃는다. 그동안 GoalView 가 끊김을 알리고 잠근다.
  if (shown.current !== threadId) {
    const last = goalOf(goals, threadId);
    return <div className="goal-stale" role="status">{connected ? "대화를 읽고 있습니다."
      : last ? `연결 끊김 · 마지막 확인 ${new Date(checkedAt).toLocaleString()} · ${goalPhaseLabel(last)} · ${last.goal}` : "연결 끊김"}</div>;
  }
  return <GoalView newGoal={newGoal} key={threadId} session={session} backendId={backendId} threadId={threadId} empty={empty} openThread={openThread} />;
}

function GoalView({ session, backendId, openThread, newGoal, threadId, empty }: Required<Props> & { threadId: string; empty: boolean }) {
  const panel = useRef<HTMLElement>(null);
  const { goals, busy, offline, checkedAt, target, returnTo, editing } = useGoalFeed();
  const [selected, select] = useState<string | null>(null);
  const creating = editing === threadId;
  const setCreating = (enabled: boolean) => useGoalFeed.setState({ editing: enabled ? threadId : null });
  const endpoint = useConversationStore(state => state.connection?.endpoint ?? "");
  const key = goalDraftKey(remoteComposerKey(endpoint, backendId, threadId));
  const draft = useUiStore(state => state.drafts[key]);
  const [error, setError] = useState("");
  const local = goals?.filter(item => item.threadId === threadId) ?? [];
  const others = goals?.filter(item => item.threadId !== threadId) ?? [];
  const current = local.find(item => item.phase !== "done" && item.phase !== "cancelled");
  const goal = local.find(item => item.id === selected) ?? goalOf(goals, threadId);
  const [readiness, setReadiness] = useState<GoalReadiness>();
  const check = useRef(0);
  const readReadiness = useCallback(async () => {
    const seq = ++check.current;
    const state = await session.goalReadiness(threadId).catch(() => "accountUnverified" as const);
    if (check.current === seq) setReadiness(state);
    return state;
  }, [session, threadId]);
  useEffect(() => {
    let closed = false;
    let timer: number;
    const refresh = async () => {
      await readReadiness();
      if (!closed) timer = window.setTimeout(refresh, 5_000);
    };
    void refresh();
    return () => { closed = true; window.clearTimeout(timer); };
  }, [readReadiness]);
  const ready = canDispatchGoal(readiness);
  const openLogin = async () => {
    try {
      if (!await window.akra.delegatedChat.open()) {
        setError("ChatGPT 로그인 창을 열지 못했습니다. 위임 실행기 연결을 확인하세요.");
      }
    } catch { setError("ChatGPT 로그인 창을 열지 못했습니다."); }
    await readReadiness();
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
    panel.current?.focus();
  }, [threadId, target, goals]);
  const send: Send = async input => {
    if (useGoalFeed.getState().busy || offline) return false;
    setError("");
    try {
      // UI status is advisory. Re-read the exact target immediately before
      // execution-affecting controls; the Gateway also checks before dispatch.
      if (["approve", "retryNotSent", "resume", "rework", "answer"].includes(input.action)) {
        const gate = await readReadiness();
        if (!canDispatchGoal(gate)) {
          setError(goalReadinessLabels[gate]);
          return false;
        }
      }
      await changeGoal(session, input);
      return true;
    } catch (cause) {
      setError(String(cause));
      refreshGoals();
      return false;
    }
  };
  // 좋은 상태는 메뉴에만 있다. 문제가 있으면 지금 할 일의 위에 나온다.
  const account = readiness && !ready && !offline && <div className="goal-account" data-testid="goal-auth-readiness">
    <span role="status">{goalReadinessLabels[readiness]}</span>
    <button type="button" onClick={() => void openLogin()}>ChatGPT 로그인 열기</button>
    <button type="button" onClick={() => void readReadiness()}>인증 상태 재확인</button>
  </div>;
  const problems = (offline || error) && <>
    {offline && <p role="alert">상태 갱신 실패 · {offline}{checkedAt > 0 && " · 마지막 확인 " + new Date(checkedAt).toLocaleString()}</p>}
    {error && <p role="alert">{error}</p>}
  </>;
  const tail = others.length > 0 && <OtherGoals goals={others} threadId={threadId} empty={empty && !current} openThread={openThread} send={send} />;
  return <section ref={panel} tabIndex={-1} className="goal-panel goal-side" aria-label="목표" data-testid="goal-panel">
    {returnTo?.to === threadId && <div className="goal-actions goal-return">
      <button type="button" onClick={() => {
        useGoalFeed.setState({ returnTo: null });
        openThread(returnTo.from);
      }}>작성하던 대화로 돌아가기</button>
      <span>초안은 직접 전송하세요.</span>
    </div>}
    <fieldset disabled={busy || !!offline || !goals}>
      {goal ? <GoalDetails key={goal.id} goal={goal} session={session} send={send} threadId={threadId} openThread={openThread} now={checkedAt} executionReady={ready}
        head={local.length === 1 ? <h3>{goal.goal}</h3>
          : <select aria-label="목표 선택" value={goal.id} onChange={event => { select(event.target.value); setCreating(false); }}>
            {local.map(item => <option key={item.id} value={item.id}>{item.goal} · {goalPhaseLabel(item)}</option>)}
          </select>}
        tail={tail} error={problems} account={account}
        accountItem={close => <MenuItem icon={ready ? "check" : "alert"} onClick={() => { close(); void readReadiness(); }}>
          {ready ? "ChatGPT 계정 확인됨 · 다시 확인" : "ChatGPT 계정 다시 확인"}</MenuItem>}
        newGoal={current ? { label: "새 대화에서 목표 만들기", menu: true, start: () => newGoal(draft ?? "") }
          : { label: draft ? "초안 계속" : "새 목표", menu: creating, start: () => setCreating(true) }} />
      : <>
        <div className="goal-scroll">
          {!goals && !offline && <p role="status">실행 기록을 읽고 있습니다.</p>}
          {goals && <p>이 대화에는 목표가 없습니다. 목표를 쓰면 계획을 만들고, 승인한 뒤 단계마다 실행하고 확인합니다.</p>}
          {tail}
        </div>
        <footer className="goal-next" data-testid="goal-next">
          {problems}{account}
          {!creating && <div className="goal-actions">
            <button type="button" className="primary" onClick={() => setCreating(true)}>{draft ? "목표 초안 계속" : "이 대화에서 목표 시작"}</button>
          </div>}
        </footer>
      </>}
    </fieldset>
  </section>;
}
