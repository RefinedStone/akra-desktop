// 목표의 상태에서 사람이 할 수 있는 일을 고른다 (plan 51). 강조하는 일은 상태마다 하나이다. 가끔 쓰는 일은 메뉴에 있다.
import { CHAT_CONVERSATION } from "../../shared/delegatedChat";
import { criterionSource, type Goal } from "./goalControl";

export type GoalMove =
  | "approve" | "edit" | "confirm" | "rework" | "answer" | "confirmProcesses" | "retryNotSent" | "openSource" | "resume"
  | "pause" | "stop" | "check" | "cancel" | "auto" | "autoHandoff" | "linkPr" | "publish";

export interface GoalMoves {
  /** 지금 할 일이다. 사람을 기다리지 않으면 null 이다. */
  main: GoalMove | null;
  side: GoalMove[];
  menu: GoalMove[];
}

export const handoffPending = (goal: Pick<Goal, "phase" | "handoff">) => goal.phase !== "cancelled" && !!goal.handoff && goal.handoff.stage !== "ready";

/** 완료 기준 중 사람이 PR 로 확인할 수 있는 것이다. 기계가 확인하는 기준은 뺀다. */
export const pullCriteria = (goal: Pick<Goal, "tasks" | "index">) => (goal.tasks[goal.index]?.acceptanceCriteria ?? [])
  .map((text, i) => ({ text, i })).filter(({ text }) =>
    criterionSource(text) === "userReview" || /^pr-(merge|review):/.test(text));

/** 남은 단계마다 승인에 필요한 칸이 모두 있다. */
export const planComplete = (goal: Pick<Goal, "tasks" | "index">) => {
  const remaining = goal.tasks.slice(goal.index);
  return remaining.length > 0 && remaining.every(task =>
    task.title.trim() && task.scope?.trim() && task.deliverables?.length && task.acceptanceCriteria.length);
};

export function goalMoves(goal: Goal): GoalMoves {
  const { phase } = goal;
  const finished = phase === "done" || phase === "cancelled";
  const active = phase === "running" || phase === "planning";
  const pausedActive = phase === "paused" && !!goal.hasActive;
  const unproven = !!goal.processUnconfirmed && !goal.pendingEvidence && !goal.verification;
  const waitsForPull = phase === "blocked" && goal.tasks[goal.index]?.acceptanceCriteria.some(value => /^pr-(merge|review):/.test(value));
  const can: Record<GoalMove, boolean> = {
    retryNotSent: !!goal.canRetryNotSent,
    openSource: !!goal.canRetryNotSent && !!goal.manualConversationUrl && CHAT_CONVERSATION.test(goal.manualConversationUrl),
    confirmProcesses: unproven && (phase === "verify" ? !goal.hasActive : phase === "uncertain" && !!goal.hasActive && goal.recovery?.state === "ended"),
    answer: phase === "blocked" && !!goal.decisionQuestion,
    approve: phase === "review",
    confirm: phase === "verify" && !goal.projectGate,
    rework: phase === "verify" && !goal.projectGate,
    resume: !goal.projectGate && (phase === "paused" || phase === "blocked") && !goal.decisionQuestion && !goal.pull && !handoffPending(goal) && !waitsForPull,
    pause: active || phase === "queued",
    stop: active || pausedActive || (phase === "uncertain" && !!goal.recovery?.canStop),
    edit: phase === "review" || !!goal.canEditPlan,
    check: !finished,
    cancel: !pausedActive && goal.handoff?.stage !== "attaching"
      && ["blocked", "stopped", "review", "queued", "paused", "uncertain", "verify"].includes(phase),
    auto: !finished,
    autoHandoff: !finished && !goal.pull && !!goal.auto,
    linkPr: !goal.projectGate && !!goal.approved && pullCriteria(goal).length > 0 && !goal.processUnconfirmed && !goal.openingRoom
      && (!goal.handoff || goal.handoff.stage === "ready") && ["queued", "blocked", "verify", "uncertain"].includes(phase),
    publish: !!goal.approved && ["verify", "paused", "blocked", "done"].includes(phase),
  };
  const pick = (moves: GoalMove[]) => moves.filter(move => can[move]);
  const main = pick(["retryNotSent", "confirmProcesses", "answer", "approve", "confirm", "resume"])[0] ?? null;
  const side = pick(["confirm", "rework", "resume", ...(phase === "review" ? ["edit"] as const : []), "openSource",
    ...(phase === "uncertain" ? ["check"] as const : []), "pause", "stop"]).filter(move => move !== main);
  const menu = pick(["auto", "autoHandoff", "edit", "check", "linkPr", "publish", "cancel"]).filter(move => !side.includes(move));
  return { main, side, menu };
}
