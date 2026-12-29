// 목표의 상태에서 사람이 할 수 있는 일을 고른다 (plan 51). 강조하는 일은 상태마다 하나이다. 가끔 쓰는 일은 메뉴에 있다.
import { CHAT_CONVERSATION } from "../../shared/delegatedChat";
import type { Goal } from "./goalControl";
import { criterionPolicy, requiresPull, trimCriterion } from "./goalCriterion";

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

/** An explicit PR criterion pins its slot and number. Keep the indices of the original plan. */
export function pullCriteria(goal: Pick<Goal, "tasks" | "index">) {
  const rows = (goal.tasks[goal.index]?.acceptanceCriteria ?? []).map((text, i) => ({ text, i, policy: criterionPolicy(text) }));
  const merges = rows.filter(row => row.policy.pull === "merge");
  const reviews = rows.filter(row => row.policy.pull === "review");
  const optional = rows.filter(row => row.policy.pull === "optional");
  const number = merges[0]?.policy.number ?? reviews[0]?.policy.number;
  if (rows.some(row => !row.policy.valid) || merges.length > 1 || reviews.length > 1
    || [...merges, ...reviews].some(row => row.policy.number !== number)) return null;
  const merge = merges.length ? merges : optional;
  if (!merge.length) return null;
  const review = reviews.length ? reviews : optional.filter(choice => merge.some(other => other.i !== choice.i));
  return { merge, review, number, mergeIndex: merges[0]?.i, reviewIndex: reviews[0]?.i };
}

/** 남은 단계마다 승인에 필요한 칸이 모두 있다. */
export const planComplete = (goal: Pick<Goal, "tasks" | "index">) => {
  const remaining = goal.tasks.slice(goal.index);
  return remaining.length > 0 && remaining.every(task =>
    task.title.trim() && task.scope?.trim() && task.deliverables?.length && task.acceptanceCriteria.length
      && task.acceptanceCriteria.every(text => !!trimCriterion(text) && criterionPolicy(text).valid));
};

export function goalMoves(goal: Goal): GoalMoves {
  const { phase } = goal;
  const finished = phase === "done" || phase === "cancelled";
  const active = phase === "running" || phase === "planning";
  const pausedActive = phase === "paused" && !!goal.hasActive;
  const unproven = !!goal.processUnconfirmed && !goal.pendingEvidence && !goal.verification;
  const waitsForPull = goal.tasks[goal.index]?.acceptanceCriteria.some(text => requiresPull(criterionPolicy(text)));
  const can: Record<GoalMove, boolean> = {
    retryNotSent: !!goal.canRetryNotSent,
    openSource: !!goal.canRetryNotSent && !!goal.manualConversationUrl && CHAT_CONVERSATION.test(goal.manualConversationUrl),
    confirmProcesses: unproven && (phase === "verify" ? !goal.hasActive : phase === "uncertain" && !!goal.hasActive && goal.recovery?.state === "ended"),
    answer: phase === "blocked" && !!goal.decisionQuestion,
    approve: phase === "review",
    confirm: phase === "verify" && !goal.projectGate && !waitsForPull,
    rework: phase === "verify" && !goal.projectGate && !waitsForPull,
    resume: !goal.projectGate && (phase === "paused" || phase === "blocked") && !goal.decisionQuestion && !goal.pull && !handoffPending(goal) && !(phase === "blocked" && waitsForPull),
    pause: active || phase === "queued",
    stop: active || pausedActive || (phase === "uncertain" && !!goal.recovery?.canStop),
    edit: phase === "review" || !!goal.canEditPlan,
    check: !finished,
    cancel: !pausedActive && goal.handoff?.stage !== "attaching"
      && ["blocked", "stopped", "review", "queued", "paused", "uncertain", "verify"].includes(phase),
    auto: !finished,
    autoHandoff: !finished && !goal.pull && !!goal.auto,
    linkPr: !goal.projectGate && !!goal.approved && pullCriteria(goal) !== null && !goal.processUnconfirmed && !goal.openingRoom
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
