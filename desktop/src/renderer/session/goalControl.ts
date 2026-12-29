import { locale, t } from "../../shared/i18n";

/** Plan 40. 이 경로는 ChatGPT PoC에만 존재한다. 주기 조회는 실행을 시작하지 않는다. */
export const GOAL_WORK_IN_PROGRESS = -32043;

export const goalReadinessLabels = {
  ready: t("session.goalReady"),
  loginRequired: t("session.goalLogin"),
  accountMismatch: t("session.goalAccountMismatch"),
  accountUnverified: t("session.goalAccountUnknown"),
  driverUnavailable: t("session.goalDriver"),
  manual: t("session.goalManual"),
  challenge: t("session.goalChallenge"),
} as const;
export type GoalReadiness = keyof typeof goalReadinessLabels;
export function parseGoalReadiness(value: unknown): GoalReadiness {
  const state = (value as { state?: unknown } | null)?.state;
  return typeof state === "string" && Object.hasOwn(goalReadinessLabels, state)
    ? state as GoalReadiness : "accountUnverified";
}
export function canDispatchGoal(readiness: GoalReadiness | undefined): boolean {
  return readiness === "ready";
}

interface TurnBlock {
  goalId: string;
  global: boolean;
  reason: string;
  canCheck: boolean;
  canRetryNotSent: boolean;
}

// 구버전 Gateway에서는 목록이 가진 실행권 정보만 사용한다.
export function blockingGoal(goals: Goal[] | null, threadId: string) {
  return goals?.find(goal => {
    const same = goal.threadId === threadId;
    if (goal.turnBlock) return goal.turnBlock.global || same;
    return goal.hasActive || goal.processUnconfirmed ||
      (goal.phase !== "cancelled" && goal.handoff && goal.handoff.stage !== "ready") ||
      (same && goal.approved && (goal.phase === "queued" || goal.phase === "verify"));
  });
}

export function blockedSendLabel(goal: Goal) {
  if (goal.canRetryNotSent || goal.turnBlock?.canRetryNotSent) return t("session.sendNotSent");
  if (goal.turnBlock?.reason === "handoff" || (goal.handoff && goal.handoff.stage !== "ready")) return t("session.sendHandover");
  if (goal.turnBlock?.reason === "processUnconfirmed" || (goal.processUnconfirmed && !goal.hasActive)) return t("session.sendExternalEnd");
  if (goal.turnBlock?.reason === "deliveryUnknown" || goal.recovery?.state === "deliveryUnknown" || goal.phase === "uncertain") {
    return t("session.sendUnknown");
  }
  if (goal.phase === "verify") return goal.pendingEvidence ? t("session.sendEvidence") : t("session.sendStepResult");
  return goalStatus(goal);
}

export const goalPhases = {
  planning: t("session.goalPlanning"), review: t("session.goalReview"), queued: t("session.goalQueued"), running: t("common.runningNow"),
  verify: t("session.goalVerify"), paused: t("common.pausedState"), blocked: t("common.needsCheck"), uncertain: t("session.goalUncertain"),
  stopping: t("session.goalStopping"), stopped: t("common.stopped"), done: t("common.done"), cancelled: t("common.cancelled"),
};

export interface GoalTask {
  id: string;
  title: string;
  dependsOn: string[];
  scope?: string;
  deliverables?: string[];
  acceptanceCriteria: string[];
}

export const toolReceiptLimitLabels = {
  legacyReader: t("session.toolsLegacyReader"),
  unknownWriter: t("session.toolsUnknownWriter"),
};

export const toolReceiptLabels = {
  unobserved: t("session.toolsUnobserved"),
  noToolHost: t("session.toolsNoHost"),
  remoteUnsupported: t("session.toolsRemote"),
  notConfigured: t("session.toolsNotSet"),
  unboundTurn: t("session.toolsUnbound"),
  missing: t("session.toolsMissing"),
  invalid: t("session.toolsInvalid"),
  expired: t("session.toolsExpired"),
  channelUnavailable: t("session.toolsChannel"),
  localAdvisory: t("session.toolsAdvisory"),
};

export const artifactChangeLabels = {
  changed: t("session.filesChanged"),
  unchanged: t("session.filesUnchanged"),
  unavailable: t("session.filesUnknown"),
};

export const recoveryLabels = {
  awaitingFreshObservation: t("session.liveAwaiting"), observing: t("session.liveObserving"), stalled: t("session.liveStalled"),
  pageDisconnected: t("session.livePageLost"), tunnelOffline: t("session.liveTunnel"), toolsActive: t("session.liveTools"),
  awaitingApproval: t("session.liveApproval"), awaitingUser: t("session.liveUser"), rateLimited: t("session.liveRateLimited"),
  loginRequired: t("session.liveLogin"), accountMismatch: t("session.liveMismatch"),
  accountUnverified: t("session.liveAccount"),
  notSent: t("session.liveNotSent"), deliveryUnknown: t("session.liveDelivery"), executionUnknown: t("session.liveExecution"), targetMismatch: t("session.liveTarget"),
  ended: t("session.liveEnded"), endedIncomplete: t("session.liveIncomplete"), stopping: t("session.liveStopping"), stopped: t("session.liveStopped"),
};

export const eventLabels = {
  status: t("common.status"), send: t("session.eventSend"), receipt: t("session.eventReceipt"), reconnected: t("session.eventReconnected"),
  followup: t("session.eventFollowup"), progress: t("session.eventProgress"), verification: t("common.verification"),
};

export const criterionSourceLabels = {
  workspaceFile: t("session.proofFile"), hostVerification: t("session.proofHost"), githubCheck: "GitHub CI", userReview: t("session.proofUser"),
};

export const criterionStatusLabels = {
  passed: t("common.passed"), failed: t("common.notMet"), pending: t("common.waiting"), unavailable: t("common.unknown"),
};

export const toolDenialLabels = {
  workspace: t("session.denyWorkspace"),
  role: t("session.denyRole"),
  command: t("session.denyCommand"),
  duplicate: t("session.denyDuplicate"),
  unsupported: t("session.denyUnsupported"),
};

export function toolReceiptLabel(receipt: NonNullable<Goal["toolReceipt"]>) {
  const reason = receipt.limit && toolReceiptLimitLabels[receipt.limit];
  return reason ? toolReceiptLabels[receipt.state] + " · " + reason : toolReceiptLabels[receipt.state];
}

export function toolPolicyLabel(goal: Goal) {
  if (!goal.approved) return t("session.policyPlanning");
  if (goal.recovery?.state === "awaitingApproval") return t("session.policyApproval");
  if (goal.toolDenial) return toolDenialLabels[goal.toolDenial];
  if (!goal.host || goal.toolReceipt?.state === "noToolHost") return t("session.policyNoHost");
  if (goal.toolReceipt?.state === "remoteUnsupported") return t("session.policyRemote");
  if (goal.hostEvidence && goal.hostEvidence !== "legacy") return t("session.policyBuild");
  return t("session.policyLegacy");
}

/** 기준의 원문은 바꾸지 않는다. 화면에서만 뜻으로 적는다. */
export function criterionLabel(criterion: string) {
  const paths = /^changes-only:(.+)$/s.exec(criterion)?.[1];
  return paths ? `${t("session.changesOnly")} · ` + paths.split(",").map(path => path.trim()).join(", ") : criterion;
}

export function budgetLabel({ remaining }: Goal) {
  if (remaining?.requests === undefined || remaining.until === undefined) return null;
  return t("session.budget", { count: remaining.requests, time: new Date(remaining.until).toLocaleString(locale()) });
}

interface GoalKey { id: string; revision: number }
export interface HostCapacity {
  token?: string; revision?: number; stopped?: boolean; override?: boolean; meter?: boolean;
  reason: "legacy" | "unsupported" | "unavailable" | "stopped" | "stale" | "external" | "full" | "room" | "managed" | "waiting" | "available";
  room?: number; managed?: number; total?: number; local?: number; ade?: number; used?: number | null; external?: number | null; meterStale?: boolean; waiting?: number;
}
interface PullLink { repository: string; number: number; base: string; head: string; mergeIndex: number; reviewIndex?: number }
interface GoalPull {
  link: PullLink; nextCheckAt: number; taskId: string;
  receipt?: { mergeCommit: string; mergedAt: number; mergedBy: string; reviewer?: string | null; observedAt: number } | null;
}
export interface Goal extends GoalKey {
  projectGate?: "wait" | "broken";
  planVersion?: number;
  sequence?: number;
  pull?: GoalPull;
  pullHistory?: GoalPull[];
  capacity?: HostCapacity;
  remaining?: {
    probes: number; reconnects: number; resumes: number; repairs: number;
    /** The total that the approval fixed. Only a goal that waits for its evidence has one. */
    requests?: number; until?: number;
  };
  probeAfter?: number | null;
  threadId: string;
  goal: string;
  phase: keyof typeof goalPhases;
  reason: string;
  recovery?: {
    state: keyof typeof recoveryLabels;
    nextAction: "observe" | "wait" | "review" | "confirm" | "stop" | "continue" | "none";
    pageObservedAt?: number | null;
    markerObservedAt?: number | null;
    tunnelObservedAt?: number | null;
    nextCheckAt?: number | null;
    canStop: boolean;
  } | null;
  backend: string;
  host: string;
  hostEvidence?: "legacy" | "unknown" | "active" | "settled";
  toolDenial?: keyof typeof toolDenialLabels | null;
  tasks: GoalTask[];
  planBeforeEdit?: GoalTask[] | null;
  planChangeReason?: string | null;
  canEditPlan?: boolean;
  canRetryNotSent?: boolean;
  turnBlock?: TurnBlock;
  manualConversationUrl?: string;
  approved?: boolean;
  /** Managed connections require separate tool approval. */
  auto?: boolean;
  /** 만들 때만 고른다. 자동 실행이 직접 확인할 기준을 통과 처리하지 않는다 (#3706). */
  verified?: boolean;
  autoHandoff?: boolean;
  handoffUsed?: boolean;
  openingRoom?: boolean;
  index: number;
  resumes: number;
  startedAt: number;
  progressAt: number;
  toolAt?: number | null;
  responseAt?: number | null;
  hasActive?: boolean;
  processUnconfirmed?: boolean;
  available: boolean;
  pendingEvidence?: boolean;
  verification?: {
    planVersion?: number;
    taskId: string;
    unresolvedFailures?: number[];
    attempt: number;
    status: keyof typeof criterionStatusLabels;
    source?: { githubRepository?: string | null } | null;
    nextCheckAt?: number | null;
    criteria: { index: number; source: keyof typeof criterionSourceLabels; status: keyof typeof criterionStatusLabels }[];
  } | null;
  toolReceipt?: { state: keyof typeof toolReceiptLabels; limit?: keyof typeof toolReceiptLimitLabels; observedAt?: number | null; expiresAt?: number | null };
  toolPending?: boolean;
  toolRunning?: boolean;
  answerProgressAt?: number | null;
  verifiedCheckpointAt?: number | null;
  userConfirmedFiles?: Array<{ taskId: string; confirmedAt: number; criteria: string[] }>;
  artifactChange?: keyof typeof artifactChangeLabels | null;
  calls: number;
  report?: string | null;
  checkpoints?: string[];
  decisionQuestion?: string;
  decisions?: Array<{ taskId: string; choice: string; reason: string }>;
  previousRooms?: string[];
  handoff?: {
    to: string;
    stage: "prepared" | "attaching" | "unconfirmed" | "ready";
    receivedAt?: number | null;
    verifiedAt?: number | null;
  } | null;
  continuations?: Array<{ taskId: string; verification?: { result: "passed" | "incomplete" | "unconfirmed" | "noProgress" } | null }>;
  events: { at: number; message: string; kind?: keyof typeof eventLabels }[];
}

export type GoalAction = "approve" | "pause" | "resume" | "stop" | "check" | "confirm" | "rework" | "cancel" | "retryNotSent" | "confirmProcesses";
export type GoalCommand =
  | (GoalKey & { action: "answer"; answer: string; confirmed: true })
  | (GoalKey & { action: "linkPr"; confirmed: true; link: PullLink })
  | (GoalKey & { action: "capacity"; confirmed: true; token: string; hostRevision: number; operation: "stop" | "resume" | "limits" | "reset"; room?: number; managed?: number; total?: number })
  | { action: "list" }
  | { action: "plan"; threadId: string; goal: string; requestId: string; backendId?: string; auto?: boolean; verified?: boolean }
  | (GoalKey & ({ action: "edit"; tasks: GoalTask[]; reason?: string } | { action: "auto" | "autoHandoff"; enabled: boolean } | { action: "handoff"; threadId: string; confirmed: true } | { action: GoalAction; confirmed?: boolean; unavailableConfirmed?: boolean }));
export type GoalPublish = GoalKey & {
  repository: string;
  confirmed: boolean;
  selection?: { epicIssue?: number; tasks: Array<{ taskId: string; issueNumber?: number }> };
};
export interface GoalPublication {
  preview: string;
  urls: string[];
  links?: Array<{ taskId: string | null; number: number; url: string }>;
}

export function progress(goal: Pick<Goal, "index" | "tasks">) {
  const total = goal.tasks.length;
  const completed = Math.min(Math.max(0, goal.index), total);
  return { total, completed, percent: total ? Math.round(completed / total * 1000) / 10 : 0 };
}

/** Mirrors CriterionSource::for_criterion before an explicit PR binding. */
export function criterionSource(text: string): keyof typeof criterionSourceLabels {
  if (/^(file|contains|changes-only):/.test(text)) return "workspaceFile";
  if (text.startsWith("host-check:")) return "hostVerification";
  if (/^(ci-check|pr-merge|pr-review):/.test(text)) return "githubCheck";
  return "userReview";
}

export function canConfirmVerification(goal: Goal) {
  return canConfirmStep(goal, false);
}

/** Explicit user attestation is separate from a machine pass and unavailable to automation. */
export function canConfirmUnavailableFiles(goal: Goal) {
  return goal.phase === "verify" && !!goal.approved && !goal.auto && !goal.hasActive
    && !goal.processUnconfirmed && !goal.decisionQuestion && !goal.verification?.unresolvedFailures?.length && canConfirmStep(goal, true);
}

function canConfirmStep(goal: Goal, unavailableFiles: boolean) {
  const task = goal.tasks[goal.index];
  if (goal.projectGate || goal.pendingEvidence || goal.pull || !task?.acceptanceCriteria.length
    || task.acceptanceCriteria.some(text => /^pr-(merge|review):/.test(text))) return false;
  const record = goal.verification;
  if (!record) return !unavailableFiles && task.acceptanceCriteria.every(text => criterionSource(text) === "userReview");
  if (unavailableFiles && (record.status !== "unavailable" || !record.criteria.some(row =>
    row.source === "workspaceFile" && row.status === "unavailable" && attestableFileCriterion(task.acceptanceCriteria[row.index] ?? "")))) return false;
  const awaitingUser = record.status === "unavailable"
    && record.criteria.some(row => row.status === "unavailable" && (row.source === "userReview" || unavailableFiles));
  if (record.taskId !== task.id || record.planVersion !== goal.planVersion || record.attempt !== goal.sequence
    || (record.status !== "passed" && !awaitingUser)
    || record.criteria.length !== task.acceptanceCriteria.length) return false;
  return task.acceptanceCriteria.every((text, index) => record.criteria.some(row =>
    row.index === index && row.source === criterionSource(text)
    && (row.status === "passed" || (row.status === "unavailable" && (row.source === "userReview" || unavailableFiles && attestableFileCriterion(text))))));
}

export function goalStatus(goal: Goal) {
  if (goal.processUnconfirmed && !goal.hasActive) return t("session.sendExternalEnd");
  if (goal.recovery?.state === "awaitingApproval" || goal.recovery?.state === "awaitingUser") {
    return recoveryLabels[goal.recovery.state];
  }
  return goalPhaseLabel(goal);
}

export function attentionKey(goal: Goal) {
  const recovery = goal.recovery?.state;
  const manualRecovery = goal.phase === "uncertain" && (
    goal.recovery?.nextAction !== "observe" || recovery === "stalled"
  );
  const manualCheck = goal.phase === "verify" && !goal.pendingEvidence;
  const manualTool = goal.phase === "running" && (recovery === "awaitingApproval" || recovery === "awaitingUser");
  const manualBlock = goal.phase === "blocked" && goal.handoff?.stage !== "prepared" && goal.handoff?.stage !== "attaching";
  if (!(manualBlock || goal.phase === "review" || manualRecovery || manualCheck || manualTool)) return null;
  const changedAt = goal.events.findLast(event => event.message === goal.reason)?.at ?? goal.startedAt;
  return JSON.stringify([goal.id, goal.phase, goal.index, recovery, changedAt]);
}

/** Goal snapshots carry durable transitions. Refreshes and new windows share the same notice keys. */
export function goalPhaseLabel(goal: Pick<Goal, "phase" | "recovery">): string {
  const recovery = goal.recovery?.state;
  if (goal.phase === "uncertain" && recovery &&
      ["notSent", "loginRequired", "accountMismatch", "accountUnverified"].includes(recovery)) {
    return recoveryLabels[recovery];
  }
  return goalPhases[goal.phase];
}

export function attentionNotices(goals: Goal[], seen: Set<string>) {
  const notices: string[] = [];
  for (const goal of goals) {
    const key = attentionKey(goal);
    if (!key || seen.has(key)) continue;
    const label = goal.recovery?.state === "awaitingApproval" ? recoveryLabels.awaitingApproval : goalPhaseLabel(goal);
    notices.push(label + " · " + goal.goal.slice(0, 60));
    seen.add(key);
  }
  return notices;
}

/** Portable relative-file predicates only, as in the domain's attestation policy. */
function attestableFileCriterion(text: string) {
  const match = /^(?:file:(.+)|contains:([^:]+):([\s\S]+))$/.exec(text);
  const path = match?.[1] ?? match?.[2];
  return !!path && (match?.[3] === undefined || !!match[3].trim()) && !/[\\:]/.test(path)
    && path.split("/").every(part => !!part && !part.startsWith("."));
}
