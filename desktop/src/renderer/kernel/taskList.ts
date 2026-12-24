// 작업 목록과 결과의 순수 계산이다 (plan 54). 화면은 `TaskEditor` 와 `TaskResultView` 에 있다.
import type { PlanningCriterionEvidenceState, PlanningTaskDetails, PlanningTaskStatus, TaskCriterionEvidenceState } from "../../shared/kernel-protocol/generated";
import { relativeTime } from "../git/gitGraph";

/** 목록의 순서이기도 하다. 사용자의 답이 필요한 작업이 먼저이다. */
export const TASK_STATUS_LABEL: Record<PlanningTaskStatus, string> = {
  awaiting_user: "답 필요", proposed: "제안", blocked: "막힘", in_progress: "진행 중", ready: "대기", done: "완료", cancelled: "취소",
};
const ORDER = Object.keys(TASK_STATUS_LABEL);

export const taskStatus = (task: PlanningTaskDetails): PlanningTaskStatus => task.fields.status ?? "awaiting_user";
export const isClosedTask = (task: PlanningTaskDetails): boolean => taskStatus(task) === "done" || taskStatus(task) === "cancelled";

/** 읽을 수 없는 시각은 받은 글 그대로 보인다. */
export function agoLabel(at: string): string {
  const time = Date.parse(at);
  return Number.isNaN(time) ? at : relativeTime(time / 1000, Date.now());
}

/** 찾는 글이 있으면 끝난 작업까지 제목과 작업 ID 로 찾는다. 없으면 열린 작업이나 끝난 작업만 준다. */
export function taskRows(tasks: readonly PlanningTaskDetails[], search: string, closed: boolean): PlanningTaskDetails[] {
  const wanted = search.trim().toLowerCase();
  return tasks
    .filter((task) => wanted ? `${task.fields.title}\n${task.task_id}`.toLowerCase().includes(wanted) : isClosedTask(task) === closed)
    .sort((a, b) => ORDER.indexOf(taskStatus(a)) - ORDER.indexOf(taskStatus(b)) || Date.parse(b.updated_at) - Date.parse(a.updated_at));
}

export type CriterionTone = "confirmed" | "waived" | "reported" | "failed" | "waiting";
export interface CriterionOutcome { tone: CriterionTone; label: string }

const REPORT_LABEL: Record<TaskCriterionEvidenceState, string | null> = {
  pending: null, pass: "작업자 보고: 통과", fail: "작업자 보고: 실패", blocked: "작업자 보고: 막힘", stale: "이전 기준의 보고",
  waived: "사람이 면제", human_passed: "사람이 확인: 통과", human_failed: "사람이 확인: 실패",
};

/**
 * 완료 기준 하나의 결과이다. Akra 가 직접 확인한 것과 작업자가 보고한 것을 따로 적는다. 작업자의 보고만으로는 확인했다고 하지 않는다.
 * 둘이 다르면 나쁜 쪽을 따른다.
 */
export function criterionOutcome({ criterion, state, host_verification: host }: PlanningCriterionEvidenceState): CriterionOutcome {
  const report = state ? REPORT_LABEL[state] : null;
  if (state === "waived") return { tone: "waived", label: report! };
  if (state === "human_passed" || state === "human_failed") return { tone: state === "human_passed" ? "confirmed" : "failed", label: report! };
  const reportedBad = state === "fail" || state === "blocked";
  if (!criterion.verification_recipe) {
    return { tone: reportedBad ? "failed" : state === "pass" ? "reported" : "waiting", label: report ?? (state === "pending" ? "아직 확인 안 함" : "확인할 수 없음") };
  }
  const passed = host?.state === "passed" && !host.unavailable;
  const failed = host?.state === "failed" && !host.unavailable;
  const akra = passed ? "Akra 가 확인" : failed ? "Akra 의 확인 실패" : "Akra 의 확인 대기";
  return { tone: failed || reportedBad ? "failed" : passed ? "confirmed" : "waiting", label: report ? `${akra} · ${report}` : akra };
}
