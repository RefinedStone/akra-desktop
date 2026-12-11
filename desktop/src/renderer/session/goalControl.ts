/** Plan 40. 이 경로는 ChatGPT PoC에만 존재한다. 주기 조회는 실행을 시작하지 않는다. */
export const GOAL_WORK_IN_PROGRESS = -32043;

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

export interface GoalKey { id: string; revision: number }
export interface Goal extends GoalKey {
  threadId: string;
  goal: string;
  phase: keyof typeof goalPhases;
  reason: string;
  recovery?: {
    state: string;
    nextAction: "observe" | "wait" | "review" | "confirm" | "stop" | "continue" | "none";
    pageObservedAt?: number | null;
    markerObservedAt?: number | null;
    tunnelObservedAt?: number | null;
    nextCheckAt?: number | null;
    canStop: boolean;
  } | null;
  backend: string;
  host: string;
  tasks: GoalTask[];
  planBeforeEdit?: GoalTask[] | null;
  planChangeReason?: string | null;
  canEditPlan?: boolean;
  index: number;
  resumes: number;
  startedAt: number;
  progressAt: number;
  toolAt?: number | null;
  responseAt?: number | null;
  hasActive?: boolean;
  processUnconfirmed?: boolean;
  available: boolean;
  toolReceipt?: { state: keyof typeof toolReceiptLabels; observedAt?: number | null; expiresAt?: number | null };
  toolPending?: boolean;
  toolRunning?: boolean;
  answerProgressAt?: number | null;
  verifiedCheckpointAt?: number | null;
  artifactChange?: keyof typeof artifactChangeLabels | null;
  calls: number;
  report?: string | null;
  checkpoints?: string[];
  previousRooms?: string[];
  events: { at: number; message: string }[];
}

export type GoalAction = "approve" | "pause" | "resume" | "stop" | "check" | "confirm" | "rework" | "cancel";
export type GoalCommand =
  | { action: "list" }
  | { action: "plan"; threadId: string; goal: string; requestId: string }
  | (GoalKey & ({ action: "edit"; tasks: GoalTask[]; reason?: string } | { action: "handoff"; threadId: string; confirmed: true } | { action: GoalAction; confirmed?: boolean }));
export type GoalPublish = GoalKey & { repository: string; confirmed: boolean };
export interface GoalPublication { preview: string; urls: string[] }

export function progress(goal: Pick<Goal, "index" | "tasks">) {
  const total = goal.tasks.length;
  const completed = Math.min(Math.max(0, goal.index), total);
  return { total, completed, percent: total ? Math.round(completed / total * 1000) / 10 : 0 };
}

export function attentionKey(goal: Goal) {
  if (!["blocked", "uncertain", "verify", "review"].includes(goal.phase)) return null;
  return JSON.stringify([goal.id, goal.phase, goal.index, goal.reason]);
}

/** 현재 활성 경고만 보존한다. 갱신된 시계나 새 revision은 재알림 근거가 아니다. */
export function attentionNotices(goals: Goal[], seen: Set<string>) {
  const next = new Set<string>();
  const notices: string[] = [];
  for (const goal of goals) {
    const key = attentionKey(goal);
    if (!key) continue;
    if (!seen.has(key)) notices.push(goalPhases[goal.phase] + " · " + goal.goal.slice(0, 60));
    next.add(key);
  }
  seen.clear();
  for (const key of next) seen.add(key);
  return notices;
}
