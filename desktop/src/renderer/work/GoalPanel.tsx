// 목표 패널이다 (plan 51 시안 C). 단계와 상세는 스크롤하고, 지금 할 일은 늘 패널 아래에 있다. 가끔 쓰는 일은 "⋯" 메뉴에 있다.
import { locale, t } from "../../shared/i18n";
import { askConfirm } from "../design/askConfirm";
import { MenuItem, PopMenu } from "../design/PopMenu";
import { type ReactNode, useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import type { TunnelObservation } from "../../shared/tunnelMonitor";
import type { DesktopSession } from "../session/desktopSession";
import { executionText } from "../session/akraExecution";
import { useConversationStore } from "../session/desktopStore";
import {
  artifactChangeLabels, attentionKey, budgetLabel, canConfirmVerification, canConfirmUnavailableFiles, criterionLabel, criterionSource, criterionSourceLabels, criterionStatusLabels,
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
import { useAction } from "./useAction";
import "./GoalPanel.css";

type Props = { newGoal(draft: string, again?: { device: string }): void; session?: DesktopSession; backendId: string; openThread(id: string): void };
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
  const device = goal?.host || (execution ? executionText(execution) : t("work.placeUnknown"));
  const start = !goal || goal.phase === "review";
  const label = start ? t("work.autoStart") : t("work.autoOn");
  // 동의는 지금 보이는 계획에만 적용한다. 다른 창이나 갱신이 목표를 바꾸면 열린 창을 닫고 다시 묻게 한다.
  useLayoutEffect(() => {
    if (!dialog.current?.open) return;
    dialog.current.close();
    toast(t("work.goalChanged"));
  }, [goal?.id, goal?.revision]);
  const toggle = () => {
    if (goal?.auto) { change(false, verified); return; }
    dialog.current?.showModal();
    cancel.current?.focus();
  };
  return { toggle, confirmation: (
    <dialog ref={dialog} className="confirm-dialog" aria-label={t("work.autoLabel")} aria-describedby={description}>
      <h3>{t("work.autoQuestion")}</h3>
      <div id={description}>
        <strong>{title.trim()}</strong>
        <p>{device}</p>
        <ul>
          <li>{verified ? t("work.autoPlanWait") : t("work.autoPlanPass")}</li>
          <li>{t("work.autoTools")}</li>
          <li>{verified ? t("work.autoOrder")
            : t("work.autoAdjust")}</li>
          <li>{t("work.autoLimits")}</li>
          {goal && budgetLabel(goal) && <li>{budgetLabel(goal)}</li>}
        </ul>
        <p>{t("work.autoStops")}</p>
      </div>
      {!goal && <label className="goal-verified"><input type="checkbox" checked={chosen}
        onChange={event => setChosen(event.currentTarget.checked)} />{t("work.checkMyself")}</label>}
      <div className="goal-actions">
        <button type="button" ref={cancel} onClick={() => dialog.current?.close()}>{t("common.cancel")}</button>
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
  if (!at || at > now) return t("common.unknown");
  const s = Math.floor((now - at) / 1000);
  return s < 60 ? t("conversation.seconds", { seconds: s }) : s < 3600 ? t("common.ageMinutes", { minutes: Math.floor(s / 60) }) : t("conversation.hoursMinutes", { hours: Math.floor(s / 3600), minutes: Math.floor(s % 3600 / 60) });
}
/** 지난 때이다. 모르는 때에는 "전" 을 붙이지 않는다. */
const ago = (at: number | null | undefined, now: number) => at && at <= now ? t("common.ago", { age: age(at, now) }) : t("common.unknown");

function PlanChanges({ before, after, reason }: { before: GoalTask[]; after: GoalTask[]; reason?: string | null }) {
  const original = new Map(before.map((task, index) => [task.id, { task, index }]));
  const retained = new Set(after.map(task => task.id));
  const changes = after.flatMap((task, index) => {
    const prior = original.get(task.id);
    if (!prior) return [<li key={task.id}>{t("work.planAdded", { id: task.id, title: task.title })}</li>];
    const fields = [
      [t("work.fieldOrder"), String(prior.index + 1), String(index + 1)],
      [t("work.fieldTitle"), prior.task.title, task.title],
      [t("work.fieldScope"), prior.task.scope ?? "", task.scope ?? ""],
      [t("work.fieldDependsOn"), prior.task.dependsOn.join(", "), task.dependsOn.join(", ")],
      [t("work.deliverables"), (prior.task.deliverables ?? []).join(" · "), (task.deliverables ?? []).join(" · ")],
      [t("work.criteria"), prior.task.acceptanceCriteria.join(" · "), task.acceptanceCriteria.join(" · ")],
    ].filter(([, previous, current]) => previous !== current);
    return fields.length ? [<li key={task.id}><strong>{task.id}</strong>
      <ul>{fields.map(([name, previous, current]) => <li key={name}>{name} · {previous || t("work.none")} → {current || t("work.none")}</li>)}</ul>
    </li>] : [];
  });
  changes.push(...before.filter(task => !retained.has(task.id)).map(task =>
    <li key={task.id}>{t("work.planRemoved", { id: task.id, title: task.title })}</li>));
  if (!changes.length) return null;
  return <details open={changes.length <= 3} data-testid="goal-plan-changes">
    <summary>{t("work.planChanges", { count: changes.length })}</summary>
    {reason && <p>{t("work.planReason", { reason })}</p>}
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
      <label>{t("work.stepToEdit")}
        <select ref={picker} value={selected} onChange={event => select(event.target.value)}>
          {draft.map((task, i) => <option key={task.id} value={task.id}>
            {i + 1} / {draft.length} · {i < completed ? t("work.stepDone", { title: task.title || t("work.newStep") }) : task.title || t("work.newStep")}
          </option>)}
        </select>
      </label>
    </div>
    {draft.map((task, i) => task.id === selected && <fieldset key={task.id} className="goal-fields" disabled={i < completed}>
      <label>{t("work.titleOf", { id: task.id })}
        <input value={task.title} onChange={event => change(i, { title: event.target.value })} />
      </label>
      <label>{t("work.scopeOf", { id: task.id })}
        <textarea value={task.scope ?? ""} onChange={event => change(i, { scope: event.target.value })} />
      </label>
      <label>{t("work.dependsOnIds")}
        <input value={task.dependsOn.join(",")} onChange={event => change(i, { dependsOn: event.target.value.split(",") })} />
      </label>
      <label>{t("work.deliverablesOf", { id: task.id })}
        <textarea value={(task.deliverables ?? []).join("\n")}
          onChange={event => change(i, { deliverables: event.target.value.split("\n") })} />
      </label>
      <label>{t("work.criteriaLines")}
        <textarea value={task.acceptanceCriteria.join("\n")}
          onChange={event => change(i, { acceptanceCriteria: event.target.value.split("\n") })} />
      </label>
      {i >= completed && <div className="goal-actions">
        <button type="button" aria-label={t("work.moveUpNamed", { id: task.id })} disabled={i === completed} onClick={() => move(i, -1)}>{t("work.up")}</button>
        <button type="button" aria-label={t("work.moveDownNamed", { id: task.id })} disabled={i === draft.length - 1} onClick={() => move(i, 1)}>{t("work.down")}</button>
        <button type="button" aria-label={t("work.deleteNamed", { id: task.id })} disabled={draft.length === completed + 1}
          onClick={() => {
            select((draft[i + 1] ?? draft[i - 1])?.id ?? "");
            setDraft(draft.filter(value => value.id !== task.id));
          }}>{t("common.delete")}</button>
      </div>}
    </fieldset>)}
    <label>{t("work.planWhy")}
      <input value={reason} onChange={event => update({ reason: event.target.value })} />
    </label>
    {outdated && !untouched && <p role="alert">{t("work.planOutdated")}</p>}
    <div className="goal-actions goal-edit-actions">
      <button type="button" disabled={draft.length >= 32} onClick={add}>{t("work.addStep")}</button>
      <button type="button" onClick={close}>{t("work.cancelEdit")}</button>
      <button className="primary" type="button" disabled={outdated} onClick={() => void send({
        action: "edit", ...key, reason: reason.trim(), tasks: draft.map((task, index) => index < completed ? task : ({
          ...task, title: task.title.trim(), scope: (task.scope ?? "").trim(),
          deliverables: lines((task.deliverables ?? []).join("\n")),
          dependsOn: task.dependsOn.map(value => value.trim()).filter(Boolean),
          acceptanceCriteria: lines(task.acceptanceCriteria.join("\n")) })),
      }).then(ok => { if (ok) close(); })}>{t("work.saveEdit")}</button>
    </div>
  </>;
}

function localTunnelLabel(observation: TunnelObservation | null, now: number) {
  if (!observation || observation.connection === "unknown") return t("work.tunnelUnknown");
  const connection = observation.connection === "offline" ? t("common.connectionLost") : t("common.connected");
  const poll = observation.lastControlPollAt;
  return [t("work.pcTunnel", { state: connection }), poll && t("work.controlContact", { time: ago(poll, now) })].filter(Boolean).join(" · ");
}

/** 완료 기준마다의 결과이다. 기록이 없어도 각 기준에 필요한 근거를 보여 준다. */
function Criteria({ goal }: { goal: Goal }) {
  const record = goal.verification;
  const task = goal.tasks.find(item => item.id === record?.taskId) ?? goal.tasks[goal.index];
  const repository = record?.source?.githubRepository;
  const criteria: NonNullable<Goal["verification"]>["criteria"] = record?.criteria
    ?? task?.acceptanceCriteria.map((text, index) => ({ index, source: criterionSource(text), status: "unavailable" })) ?? [];
  return <ul className="goal-criteria" aria-label={t("work.criteriaResults")}>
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
        <span>{name && criterionLabel(name)}</span>
        <small>{mine ? t("work.checkYourself") : `${from} · ${criterionStatusLabels[status]}`}</small>
        {url && <button type="button" onClick={() => void window.akra.github.openExternal(url)}>{t("work.openCi")}</button>}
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
    const preview = [goal.goal, t("work.handoffFrom", { thread: goal.threadId, host: goal.host }),
      t("work.handoffTo", { thread: threadId, place: execution ? executionText(execution) : t("work.placeUnknown") }),
      t("work.sameAccountOnly", { backend: goal.backend }), ...records, goal.tasks[goal.index]?.title, goal.report,
      t("work.resumesUsed", { count: goal.resumes }), t("work.handoffQuestion")];
    if (await askConfirm(preview.filter(Boolean).join("\n"), t("work.handoff"))) {
      void send({ action: "handoff", id: goal.id, revision: goal.revision, threadId, confirmed: true });
    }
  }
  return <details className="goal-directory">
    <summary>{t("work.otherGoals", { count: goals.length })}</summary>
    <ul>{goals.map(goal => <li key={goal.id}>
      <div>
        <strong title={goal.goal}>{goal.goal}</strong>
        <span title={goal.threadId}>{goalPhaseLabel(goal)} · {goal.host || t("work.deviceUnknown")} · {room(goal.threadId)}</span>
      </div>
      <button type="button" onClick={() => { revealGoal(goal); openThread(goal.threadId); }}>{t("work.openWorkChat")}</button>
      {empty && !goal.decisionQuestion && !goal.pull && ["blocked", "stopped"].includes(goal.phase) && (!goal.handoff || goal.handoff.stage === "ready") &&
        <button type="button" onClick={() => handoff(goal)}>{t("work.handoffHere")}</button>}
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
      <textarea aria-label={t("work.decisionAnswer")} value={answer} maxLength={1000}
        placeholder={t("work.decisionPlaceholder")} onChange={event => setDraft(key, event.currentTarget.value)} />
    </label>
    <span>{t("work.decisionHint")}</span>
    <div className="goal-actions goal-moves">
      <button type="submit" disabled={!ready || !answer.trim()} className="primary">{t("work.answerContinue")}</button>
    </div>
  </form>;
}

/** 이유를 패널 아래에 보이는 상태이다. 다른 상태에서는 실행 정보에 있다. */
const STOPPED: readonly Goal["phase"][] = ["verify", "blocked", "uncertain", "stopping", "stopped"];

const PROMPTS: Partial<Record<GoalMove, (goal: Goal) => string | undefined>> = {
  retryNotSent: () => t("work.askRetryNotSent"),
  confirmProcesses: goal => goal.phase === "verify"
    ? t("work.askProcessesEnded")
    : t("work.askProcessesUnseen"),
  confirm: goal => canConfirmUnavailableFiles(goal) ? t("work.askConfirmUnavailableFiles") : t("work.askConfirm"),
  rework: goal => goal.processUnconfirmed ? t("work.askRework") : undefined,
  stop: () => t("work.askStop"),
  cancel: goal => goal.phase === "uncertain" || goal.processUnconfirmed
    ? t("work.askCancelUncertain")
    : t("work.askCancel"),
};

const MOVE_LABELS: Record<Exclude<GoalMove, "answer" | "auto" | "autoHandoff">, string> = {
  approve: t("work.moveApprove"), edit: t("work.moveEdit"), confirm: t("work.moveConfirm"), rework: t("work.moveRework"), confirmProcesses: t("work.moveProcesses"),
  retryNotSent: t("work.moveRetryNotSent"), openSource: t("work.moveOpenSource"), resume: t("work.moveResume"), pause: t("work.movePause"), stop: t("work.moveStop"),
  check: t("work.moveCheck"), cancel: t("work.moveCancel"), linkPr: t("work.usePr"), publish: t("work.movePublish"),
};

function question(goal: Goal, move: GoalMove | null): string | null {
  const id = goal.tasks[goal.index]?.id;
  switch (move) {
    case "approve": return t("work.nextApprove");
    case "confirm": return t("work.nextConfirm", { id: id! });
    case "confirmProcesses": return t("work.nextProcesses");
    case "retryNotSent": return t("work.nextRetry", { id: id! });
    case "resume": return t("work.nextResume");
    default: return null;
  }
}

function openSource(goal: Goal) {
  void window.akra.delegatedChat.open(goal.manualConversationUrl).then(opened => {
    if (!opened) toast(t("work.targetNotOpened"));
  }).catch(() => toast(t("work.windowNotOpened")));
}

/** 사람을 기다리는 목표는 다른 색으로 보인다. */
function GoalState({ goal }: { goal: Goal }) {
  return <>
    <span className="goal-state" data-waiting={attentionKey(goal) !== null}>{goal.phase === "blocked" && goal.decisionQuestion ? t("work.decisionNeeded") : goalStatus(goal)}</span>
    {goal.auto && !["done", "cancelled"].includes(goal.phase) && <span className="goal-state" title={goal.verified ? t("work.autoOnWaits") : t("work.autoOnHint")}>{t("work.auto")}</span>}
  </>;
}

function GoalProgress({ goal }: { goal: Goal }) {
  const { total, completed, percent } = progress(goal);
  return total > 0 && <span className="goal-progress"><progress aria-label={t(goal.userConfirmedFiles?.length ? "work.completedIncludingUser" : "work.verified")} value={completed} max={total} />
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
          {task.dependsOn.length > 0 && <p>{t("work.dependsOn", { ids: task.dependsOn.join(", ") })}</p>}
          {task.scope && <p>{t("work.scope", { scope: task.scope })}</p>}
          {!!task.deliverables?.length && <><b>{t("work.deliverables")}</b><ul>{task.deliverables.map((value, j) => <li key={j}>{value}</li>)}</ul></>}
          {task.acceptanceCriteria.length > 0 && <b>{t("work.criteria")}</b>}
          <ul>{task.acceptanceCriteria.map((criterion, j) => <li key={j}>{criterionLabel(criterion)}</li>)}</ul>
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
    <span>{t("work.backendHost", { backend: goal.backend, host: goal.host || t("work.notSet") })}</span>
    <span>{t("work.elapsed", { elapsed: age(goal.startedAt, finished ? goal.events.at(-1)?.at ?? now : now), progress: ago(lastProgress, now) })}</span>
    {goal.verifiedCheckpointAt && <span>{t(goal.userConfirmedFiles?.length ? "work.lastCompleted" : "work.lastVerified", { time: ago(goal.verifiedCheckpointAt, now) })}</span>}
    {goal.artifactChange && <span>{artifactChangeLabels[goal.artifactChange]}</span>}
    <span>{t("work.autoResumes", { count: Math.max(goal.resumes, goal.continuations?.length ?? 0) })}</span>
    {goal.remaining && <span>{t("work.remaining", { probes: goal.remaining.probes, reconnects: goal.remaining.reconnects, resumes: goal.remaining.resumes, repairs: goal.remaining.repairs })}</span>}
    {!finished && budgetLabel(goal) && <span data-testid="goal-budget">{budgetLabel(goal)}</span>}
    {nextCheckAt && <span data-testid="goal-recovery-check">{t("work.nextCheck", { time: nextCheckAt <= now ? t("work.now") : new Date(nextCheckAt).toLocaleTimeString(locale()) })}</span>}
    {pageObservedAt && <span>{t("work.pageSeen", { time: ago(pageObservedAt, now) })}</span>}
    {goal.hostEvidence && goal.hostEvidence !== "legacy" && <span>{t("work.hostRun", { state: { active: t("common.running"), settled: t("work.hostSettled"), unknown: t("work.hostUnknown") }[goal.hostEvidence] })}</span>}
    <b>{t("common.tools")}</b>
    <span data-testid="goal-tool-policy">{toolPolicyLabel(goal)}</span>
    <span>{t("work.prReadOnly")}</span>
    {goal.hasActive && !remoteObservation && <span>{localTunnelLabel(tunnel, now)}</span>}
    {goal.toolReceipt && <span data-testid="goal-tool-receipt">
      {[toolReceiptLabel(goal.toolReceipt), goal.toolReceipt.observedAt && t("work.lastRecord", { time: ago(goal.toolReceipt.observedAt, now) })].filter(Boolean).join(" · ")}
    </span>}
    {goal.available && <>
      <span>{t("work.toolCalls", { count: goal.calls, asked: goal.toolAt ? ago(goal.toolAt, now) : t("work.none"), answered: goal.responseAt ? ago(goal.responseAt, now) : t("work.none") })}</span>
      {goal.toolPending && <span>{t("work.toolPending")}</span>}
      {goal.toolRunning && <span>{t("work.toolRunning")}</span>}
    </>}
    {goal.handoff?.stage === "ready" && phase !== "cancelled" && <>
      <b>{t("work.handoffTitle")}</b>
      <span>{goal.handoff.receivedAt ? t("work.handoffReceived") : t("work.handoffNotReceived")}</span>
      <span>{goal.handoff.verifiedAt ? t("work.handoffVerified") : t("work.handoffToVerify")}</span>
    </>}
    {goal.previousRooms?.map((room, i) => <button type="button" key={room} onClick={() => openThread(room)}>{t("work.openPrevious", { number: i + 1 })}</button>)}
  </div>;
}

type Section = "info" | "log" | "evidence" | "linkPr" | "publish";

/** 목표 하나이다. `head` 는 목표를 고르는 칸이고, `account` 는 계정에 문제가 있을 때의 안내이다. */
function GoalDetails({ goal, head, tail, account, accountItem, error, newGoal, again, openThread, send, session, threadId, now, executionReady }: {
  goal: Goal; head: ReactNode; tail: ReactNode; account: ReactNode; accountItem(close: () => void): ReactNode; error: ReactNode;
  newGoal: { label: string; menu: boolean; start(): void };
  /** 취소한 목표를 같은 글로 다시 시작한다. `here` 는 이 대화에 쓰던 목표가 있으면 없다. */
  again: { here?: () => void; elsewhere(): void } | null;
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
    if (!prompt || await askConfirm(prompt, t("work.confirm"))) void send({ action: move satisfies GoalAction, id, revision, ...(prompt ? { confirmed: true } : {}), ...(move === "confirm" && canConfirmUnavailableFiles(goal) ? { unavailableConfirmed: true } : {}) });
  };
  const blocked = (move: GoalMove) => move === "approve" ? !executionReady || !planComplete(goal)
    : move === "retryNotSent" ? !executionReady
    : move === "confirm" && (main !== "confirm" || !(canConfirmVerification(goal) || canConfirmUnavailableFiles(goal)));
  const button = (move: GoalMove) => move !== "answer" && move !== "auto" && move !== "autoHandoff" &&
    <button key={move} type="button" className={move === main ? "primary" : move === "stop" ? "goal-danger" : undefined} disabled={blocked(move)}
      onClick={() => void act(move)}>{move === "confirm" && canConfirmUnavailableFiles(goal) ? t("work.confirmUnavailableFiles") : MOVE_LABELS[move]}</button>;
  const pending = handoffPending(goal);
  const showEvidence = phase !== "verify" && !!(goal.report || goal.verification);
  const capacityHolds = !!goal.capacity && !["legacy", "unsupported", "available"].includes(goal.capacity.reason);
  const tabs = [...(showEvidence ? [["evidence", t("work.tabEvidence")] as const] : []), ["info", t("work.tabInfo")] as const, ["log", t("work.tabLog", { count: goal.events.length })] as const];
  const attempt = goal.continuations?.findLast(value => value.taskId === current?.id);
  const resumeStalled = attempt?.verification?.result === "noProgress"
    || (phase === "uncertain" && goal.recovery?.state === "stalled" && goal.resumes > 0);
  const recovery = resumeStalled ? t("work.resumeStalled")
    : goal.recovery && !finished && phase !== "paused" && !["observing", "ended", "stopped"].includes(goal.recovery.state)
      && recoveryLabels[goal.recovery.state] !== goalStatus(goal) ? recoveryLabels[goal.recovery.state] : null;
  const remaining = goal.tasks.slice(goal.index);
  return <>
    <header className="goal-head">
      {head}
      <div className="goal-actions"><GoalState goal={goal} /><GoalProgress goal={goal} />
        <PopMenu name={t("work.moreActions")} icon="more" testId="goal-menu">{close => {
          const item = (move: GoalMove, icon?: Parameters<typeof MenuItem>[0]["icon"]) => menu.includes(move) && move !== "answer" && move !== "auto" && move !== "autoHandoff"
            && <MenuItem icon={icon} onClick={() => { close(); void act(move); }}>{MOVE_LABELS[move]}</MenuItem>;
          return <>
            {menu.includes("auto") && <MenuItem on={goal.auto ?? false} icon="bolt" testId="goal-auto-toggle" onClick={() => { close(); automation.toggle(); }}>
              {goal.auto ? t("work.autoTurnOff") : t("work.autoTurnOn")}</MenuItem>}
            {menu.includes("autoHandoff") && <MenuItem on={goal.autoHandoff ?? false} disabled={goal.handoffUsed}
              onClick={() => { close(); void send({ action: "autoHandoff", id, revision, enabled: !goal.autoHandoff }); }}>
              {goal.handoffUsed ? t("work.handoffUsed") : t("work.handoffWhenFull")}</MenuItem>}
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
        {goal.userConfirmedFiles?.map((confirmation, i) =>
          <details key={i} data-testid="goal-user-file-confirmation">
            <summary>{confirmation.taskId} · {t("work.userConfirmedFiles")}</summary>
            <ul>{confirmation.criteria.map((text, index) => <li key={index}>{text}</li>)}</ul>
          </details>)}
        {!!goal.decisions?.length && <details className="goal-decisions">
          <summary>{t("work.decisions", { count: goal.decisions.length })}</summary>
          <ol>{goal.decisions.map(({ taskId, choice, reason }, i) => <li key={i}>
            <strong>{taskId} · {choice}</strong><div>{reason}</div>
          </li>)}</ol>
        </details>}
        <div className="goal-inspect" role="group" aria-label={t("work.goalDetails")}>{tabs.map(([name, label]) =>
          <button key={name} type="button" aria-expanded={section === name} onClick={() => setSection(section === name ? null : name)}>{label}</button>)}</div>
        {section === "evidence" && showEvidence && <>{goal.verification && <Criteria goal={goal} />}{goal.report && <pre>{goal.report}</pre>}</>}
        {section === "info" && <>
          <RunInfo goal={goal} now={now} openThread={openThread} />
          {!capacityHolds && <GoalHost key={goal.capacity?.token + "/" + goal.capacity?.revision} goal={goal} send={send} />}
        </>}
        {section === "log" && <ol className="goal-timeline" data-testid="goal-timeline">{goal.events.map((event, i) => <li key={i}>
          <time dateTime={new Date(event.at).toISOString()}>{new Date(event.at).toLocaleTimeString(locale())}</time>
          <strong>{eventLabels[event.kind ?? "status"]}</strong><span>{event.message}</span>
        </li>)}</ol>}
        {section === "publish" && menu.includes("publish") && <GoalPublicationPanel key={revision} goal={goal} session={session} />}
        {tail}
      </div>
      <footer className="goal-next" data-testid="goal-next">
        {error}{account}
        {question(goal, main) && <strong>{question(goal, main)}</strong>}
        {phase === "review" && <p>{t("work.goalSteps", { host: goal.host || t("work.deviceUnknown"), steps: remaining.length, criteria: remaining.reduce((count, task) => count + task.acceptanceCriteria.length, 0) })}{" "}
          {goal.auto ? t("work.autoIsOn") : t("work.askedSeparately")}</p>}
        {phase === "review" && !planComplete(goal) && <p role="alert">{t("work.planIncomplete")}</p>}
        {STOPPED.includes(phase) && <p className="goal-reason" role="status">{goal.reason}</p>}
        {recovery && <p>{recovery}</p>}
        {pending && goal.handoff && <div className="goal-actions">
          <span>{goal.handoff.stage === "unconfirmed" ? t("work.leaseUnknown") : t("work.leaseChecking")}</span>
          {threadId !== goal.handoff.to && <button type="button" onClick={() => openThread(goal.handoff!.to)}>{t("work.openHandoffTarget")}</button>}
        </div>}
        {phase === "verify" && <>
          <Criteria goal={goal} />
          {!goal.projectGate && !goal.pendingEvidence && !goal.processUnconfirmed && !canConfirmVerification(goal) &&
            <small>{t(canConfirmUnavailableFiles(goal) ? "work.unavailableFilesHint" : "work.verificationRequired")}</small>}
          {report && goal.report && <pre>{goal.report}</pre>}
        </>}
        {main === "answer" && <GoalDecision key={goal.index + "/" + goal.decisionQuestion} goal={goal} send={send} ready={executionReady} />}
        {goal.projectGate && <small>{goal.projectGate === "broken" ? t("work.projectBroken") : t("goalText.parent_pending")}</small>}
        {!goal.projectGate && !goal.decisionQuestion && !goal.pull && ["blocked", "stopped"].includes(phase) && !pending &&
          <small>{t("work.handoffHow")}</small>}
        {(main !== null && main !== "answer" || side.length > 0 || again || !newGoal.menu) && <div className="goal-actions goal-moves">
          {main && button(main)}{side.map(button)}
          {again?.here && <button type="button" title={t("work.goalAgainHint")} onClick={again.here}>{t("work.goalAgain")}</button>}
          {again && <button type="button" title={t("work.goalAgainHint")} onClick={again.elsewhere}>{t("work.goalAgainNewChat")}</button>}
          {!newGoal.menu && <button type="button" onClick={newGoal.start}>{newGoal.label}</button>}
          {phase === "verify" && goal.report && <button type="button" className="goal-link" aria-expanded={report} onClick={() => setReport(!report)}>{report ? t("work.hideReport") : t("work.showReport")}</button>}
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
      if (hasActive(useGoalFeed.getState().goals)) return setError(t("work.goalAppeared"));
      if (useUiStore.getState().draftTextRevisions[draftKey] !== revision) return setError(t("work.draftChanged"));
      const result = await changeGoal(session, { action: "plan", backendId, threadId, goal: draft.trim(), requestId, auto, ...(verified && { verified }) });
      const accepted = result.find(item => item.id === requestId && item.threadId === threadId);
      if (!accepted) throw new Error(t("work.goalNotAccepted"));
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
    {offline && <p role="alert">{t("work.draftOnlyUnknown")}</p>}
    {error && <p role="alert">{error}</p>}
    {memoryOnly && <p role="alert">{t("work.draftOnlyHere")}</p>}
    {tooLong && <p role="alert">{t("work.goalTooLong")}</p>}
    <textarea ref={input} aria-label={t("work.goalDraft")} value={draft} disabled={busy}
      placeholder={t("work.goalPlaceholder")} data-testid="goal-input"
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
        if (await askConfirm(t("work.askDeleteDraft"), t("common.delete"))) {
          setDraft(draftKey, "");
          request.current = null;
          setError("");
          input.current?.focus();
        }
      }}>{t("work.deleteDraft")}</button>}
      <span className="bar-spacer" />
      {occupied ? <>
        <span>{t("work.draftOnlyRunning")}</span>
        <button type="button" disabled={busy || !!offline} onClick={() => newGoal(draft)}>{t("work.goalInNewChat")}</button>
      </> : <fieldset disabled={unavailable}>
        <button type="button" data-testid="goal-auto-input" aria-haspopup="dialog" disabled={!draft.trim()} onClick={automation.toggle}>{t("work.autoTurnOn")}</button>
        {automation.confirmation}
        <button type="submit" className="primary" title="Ctrl / ⌘ + Enter">{t("work.requestPlan")}</button>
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
    {(offline || !connected) && <span className="goal-offline">{checkedAt ? t("work.lastCheck", { time: new Date(checkedAt).toLocaleTimeString(locale()) }) : t("work.stateFailed")}</span>}
    <GoalProgress goal={goal} />
    <button type="button" className="button" data-testid="goal-open" onClick={() => openPanel("goal")}>{t("work.openGoal")}</button>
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
  if (!session || !threadId) return <p className="muted goal-stale">{t("work.openChatForGoal")}</p>;
  // 한 번 보인 목표는 잠깐 끊겨도 닫지 않는다. 닫으면 쓰던 계획 수정과 답변을 잃는다. 그동안 GoalView 가 끊김을 알리고 잠근다.
  if (shown.current !== threadId) {
    const last = goalOf(goals, threadId);
    return <div className="goal-stale" role="status">{connected ? t("work.readingChat")
      : last ? t("work.offlineGoal", { time: new Date(checkedAt).toLocaleString(locale()), phase: goalPhaseLabel(last), goal: last.goal }) : t("common.connectionLost")}</div>;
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
  const sending = useAction(), recheck = useAction();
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
        setError(t("work.loginNotOpenedHost"));
      }
    } catch { setError(t("work.loginNotOpened")); }
    await readReadiness();
  };
  useEffect(() => {
    if (target?.threadId !== threadId || !goals) return;
    useGoalFeed.setState({ target: null });
    if (!goals.some(item => item.threadId === threadId && item.id === target.id)) {
      toast(t("work.goalMoved"));
      return;
    }
    select(target.id);
    setCreating(false);
    panel.current?.focus();
  }, [threadId, target, goals]);
  // 계정 확인은 몇 초가 걸릴 수 있다. 그동안 잠그지 않으면 두 번째로 누른 것이 성공한 요청 뒤에 오류를 남긴다.
  const send: Send = async input => {
    let accepted = false;
    await sending.run(async () => { accepted = await dispatch(input); });
    return accepted;
  };
  const dispatch: Send = async input => {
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
      setError(cause instanceof Error ? cause.message : String(cause));
      refreshGoals();
      return false;
    }
  };
  // 좋은 상태는 메뉴에만 있다. 문제가 있으면 지금 할 일의 위에 나온다.
  const account = readiness && !ready && !offline && <div className="goal-account" data-testid="goal-auth-readiness">
    <span role="status">{goalReadinessLabels[readiness]}</span>
    <button type="button" onClick={() => void openLogin()}>{t("work.openLogin")}</button>
    <button type="button" disabled={recheck.busy} onClick={() => void recheck.run(async () => { await readReadiness(); })}>{recheck.busy ? t("common.checking") : t("work.checkSignInAgain")}</button>
  </div>;
  const problems = (offline || error) && <>
    {offline && <p role="alert">{[t("work.updateFailed", { reason: offline }), checkedAt > 0 && t("work.lastCheck", { time: new Date(checkedAt).toLocaleString(locale()) })].filter(Boolean).join(" · ")}</p>}
    {error && <p role="alert">{error}</p>}
  </>;
  const tail = others.length > 0 && <OtherGoals goals={others} threadId={threadId} empty={empty && !current} openThread={openThread} send={send} />;
  return <section ref={panel} tabIndex={-1} className="goal-panel goal-side" aria-label={t("common.goal")} data-testid="goal-panel">
    {returnTo?.to === threadId && <div className="goal-actions goal-return">
      <button type="button" onClick={() => {
        useGoalFeed.setState({ returnTo: null });
        openThread(returnTo.from);
      }}>{t("work.backToChat")}</button>
      <span>{t("work.sendDraftYourself")}</span>
    </div>}
    <fieldset disabled={busy || sending.busy || !!offline || !goals}>
      {goal ? <GoalDetails key={goal.id} goal={goal} session={session} send={send} threadId={threadId} openThread={openThread} now={checkedAt} executionReady={ready}
        head={local.length === 1 ? <h3>{goal.goal}</h3>
          : <select aria-label={t("work.chooseGoal")} value={goal.id} onChange={event => { select(event.target.value); setCreating(false); }}>
            {local.map(item => <option key={item.id} value={item.id}>{item.goal} · {goalPhaseLabel(item)}</option>)}
          </select>}
        tail={tail} error={problems} account={account}
        accountItem={close => <MenuItem icon={ready ? "check" : "alert"} onClick={() => { close(); void readReadiness(); }}>
          {ready ? t("work.accountConfirmed") : t("work.accountCheckAgain")}</MenuItem>}
        again={goal.phase === "cancelled" && !creating ? { elsewhere: () => newGoal(goal.goal, { device: goal.host }),
          ...(!current && !draft && { here: () => { setDraft(key, goal.goal); setCreating(true); } }) } : null}
        newGoal={current ? { label: t("work.goalInNewChat"), menu: true, start: () => newGoal(draft ?? "") }
          : { label: draft ? t("work.continueDraft") : t("work.newGoal"), menu: creating, start: () => setCreating(true) }} />
      : <>
        <div className="goal-scroll">
          {!goals && !offline && <p role="status">{t("work.readingRuns")}</p>}
          {goals && <p>{t("work.noGoal")}</p>}
          {tail}
        </div>
        <footer className="goal-next" data-testid="goal-next">
          {problems}{account}
          {!creating && <div className="goal-actions">
            <button type="button" className="primary" onClick={() => setCreating(true)}>{draft ? t("work.continueGoalDraft") : t("work.startGoalHere")}</button>
          </div>}
        </footer>
      </>}
    </fieldset>
  </section>;
}
