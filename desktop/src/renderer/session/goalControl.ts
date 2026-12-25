/** Plan 40. 이 경로는 ChatGPT PoC에만 존재한다. 주기 조회는 실행을 시작하지 않는다. */
export const GOAL_WORK_IN_PROGRESS = -32043;

export const goalReadinessLabels = {
  ready: "ChatGPT 계정 확인 완료",
  loginRequired: "ChatGPT 로그인 필요",
  accountMismatch: "기존 실행 계정과 불일치",
  accountUnverified: "ChatGPT 계정 확인 불가 · 로그인 후 기존 대화의 계정을 확인할 수 없으면 새 대화에서 목표를 시작하세요.",
  driverUnavailable: "ChatGPT 웹 실행기 연결 필요",
  manual: "ChatGPT 수동 창을 닫아 주세요",
  challenge: "ChatGPT 브라우저 확인 필요",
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
  if (goal.canRetryNotSent || goal.turnBlock?.canRetryNotSent) return "미전송 확인 · 해당 단계 재시도 가능";
  if (goal.turnBlock?.reason === "handoff" || (goal.handoff && goal.handoff.stage !== "ready")) return "인계 상태 확인 필요";
  if (goal.turnBlock?.reason === "processUnconfirmed" || (goal.processUnconfirmed && !goal.hasActive)) return "외부 실행 종료 확인 필요";
  if (goal.turnBlock?.reason === "deliveryUnknown" || goal.recovery?.state === "deliveryUnknown" || goal.phase === "uncertain") {
    return "기존 요청의 전송 여부 확인 필요";
  }
  if (goal.phase === "verify") return goal.pendingEvidence ? "검증 자료 대기" : "단계 결과 확인 필요";
  return goalStatus(goal);
}

export const goalPhases = {
  planning: "계획 작성 중", review: "계획 검토", queued: "순서 대기", running: "실행 중",
  verify: "결과 확인", paused: "일시정지", blocked: "확인 필요", uncertain: "실행 여부 불명",
  stopping: "중단 확인 중", stopped: "중단됨", done: "완료", cancelled: "취소됨",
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
  legacyReader: "읽기 버전 미확인 · 256 KiB 제한",
  unknownWriter: "호스트 관측 한도 미확인",
};

export const toolReceiptLabels = {
  unobserved: "도구 관측 대기",
  noToolHost: "지정된 도구 호스트 없음",
  remoteUnsupported: "원격 호스트의 도구 관측 미지원",
  notConfigured: "로컬 도구 관측 미설정",
  unboundTurn: "계정과 방이 확인된 턴 관측 대기",
  missing: "로컬 도구 기록 없음",
  invalid: "로컬 도구 기록을 확인할 수 없음",
  expired: "로컬 도구 기록 만료",
  channelUnavailable: "로컬 도구 관측 채널 중단",
  localAdvisory: "로컬 Tunnel 도구 기록 · 참고용",
};

export const artifactChangeLabels = {
  changed: "지정 파일 변경 확인",
  unchanged: "지정 파일 변경 없음",
  unavailable: "지정 파일 변경 여부 미확인",
};

export const recoveryLabels = {
  awaitingFreshObservation: "최신 관측 대기", observing: "기존 요청 관측 중", stalled: "진척 정체",
  pageDisconnected: "작업 대화 연결 끊김", tunnelOffline: "Tunnel 연결 끊김", toolsActive: "도구 실행 중",
  awaitingApproval: "도구 승인 대기", awaitingUser: "사용자 조치 대기", rateLimited: "사용량 제한",
  loginRequired: "ChatGPT 로그인 필요 · 미전송", accountMismatch: "계정 불일치 · 미전송",
  accountUnverified: "계정 확인 필요 · 미전송",
  notSent: "미전송 확인", deliveryUnknown: "전송 확인 불가", executionUnknown: "실행 종료 미확인", targetMismatch: "계정 또는 작업 대화 불일치",
  ended: "요청 종료 확인", endedIncomplete: "미완료 조건 확인", stopping: "중지 확인 중", stopped: "사용자 중지",
};

export const eventLabels = {
  status: "상태", send: "전송", receipt: "수신", reconnected: "재연결",
  followup: "후속 요청", progress: "진척", verification: "검증",
};

export const criterionSourceLabels = {
  workspaceFile: "작업 파일", hostVerification: "호스트 검증", githubCheck: "GitHub CI", userReview: "직접 확인",
};

export const criterionStatusLabels = {
  passed: "통과", failed: "미충족", pending: "대기 중", unavailable: "미확인",
};

export const toolDenialLabels = {
  workspace: "승인된 작업공간과 경로를 확인하세요",
  role: "현재 역할에 허용되지 않은 도구입니다",
  command: "호스트에 등록한 빌드·검증 명령만 실행할 수 있습니다",
  duplicate: "이미 요청한 변경입니다. 기존 결과를 확인하세요",
  unsupported: "호스트에서 지원하지 않는 도구입니다",
};

export function toolReceiptLabel(receipt: NonNullable<Goal["toolReceipt"]>) {
  const reason = receipt.limit && toolReceiptLimitLabels[receipt.limit];
  return reason ? toolReceiptLabels[receipt.state] + " · " + reason : toolReceiptLabels[receipt.state];
}

export function toolPolicyLabel(goal: Goal) {
  if (!goal.approved) return "계획 작성 · 도구 사용 안 함";
  if (goal.recovery?.state === "awaitingApproval") return "웹 도구 승인 대기 · 요청 내용을 확인하세요";
  if (goal.toolDenial) return toolDenialLabels[goal.toolDenial];
  if (!goal.host || goal.toolReceipt?.state === "noToolHost") return "도구 호스트 미지정";
  if (goal.toolReceipt?.state === "remoteUnsupported") return "원격 호스트 기능 확인 불가";
  if (goal.hostEvidence && goal.hostEvidence !== "legacy") return "구현 · 작업공간 파일과 등록 명령 허용 · 외부 게시 제외";
  return "기존 연결 · 모델과 커넥터의 도구 노출 여부 미확인";
}

/** 기준의 원문은 바꾸지 않는다. 화면에서만 뜻으로 적는다. */
export function criterionLabel(criterion: string) {
  const paths = /^changes-only:(.+)$/s.exec(criterion)?.[1];
  return paths ? "이 경로만 변경 · " + paths.split(",").map(path => path.trim()).join(", ") : criterion;
}

export function budgetLabel({ remaining }: Goal) {
  if (remaining?.requests === undefined || remaining.until === undefined) return null;
  return `승인한 예산 · 새 요청 ${remaining.requests}회 남음 · ${new Date(remaining.until).toLocaleString()}까지`;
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
    taskId: string;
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
  | (GoalKey & ({ action: "edit"; tasks: GoalTask[]; reason?: string } | { action: "auto" | "autoHandoff"; enabled: boolean } | { action: "handoff"; threadId: string; confirmed: true } | { action: GoalAction; confirmed?: boolean }));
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

export function canConfirmVerification(goal: Goal) {
  if (goal.pendingEvidence) return false;
  const verification = goal.verification;
  return !verification || (["passed", "unavailable"].includes(verification.status)
    && verification.criteria.every(criterion => criterion.status === "passed"
      || (criterion.status === "unavailable" && criterion.source === "userReview")));
}

export function goalStatus(goal: Goal) {
  if (goal.processUnconfirmed && !goal.hasActive) return "외부 실행 종료 확인 필요";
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
