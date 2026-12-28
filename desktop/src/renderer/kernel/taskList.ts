// 작업 목록과 결과의 순수 계산이다 (plan 54). 화면은 `TaskEditor` 와 `TaskResultView` 에 있다.
import { t } from "../../shared/i18n";
import type { PlanningCriterionEvidenceState, PlanningTaskDetails, PlanningTaskStatus, TaskCriterionEvidenceState } from "../../shared/kernel-protocol/generated";
import { typedFilter } from "../design/typedFilter";
import { relativeTime } from "../git/gitGraph";
import type { TaskFields } from "./protocol";
import type { TaskResultAnswer } from "./taskAuthoring";

/** 목록의 순서이기도 하다. 사용자의 답이 필요한 작업이 먼저이다. */
export const TASK_STATUS_LABEL: Record<PlanningTaskStatus, string> = {
  awaiting_user: t("kernel.taskAwaiting"), proposed: t("kernel.taskProposed"), blocked: t("common.blocked"), in_progress: t("common.running"), ready: t("kernel.taskReady"), done: t("common.done"), cancelled: t("kernel.taskCancelled"),
};
const ORDER = Object.keys(TASK_STATUS_LABEL);

export const taskStatus = (task: PlanningTaskDetails): PlanningTaskStatus => task.fields.status ?? "awaiting_user";
export const isClosedTask = (task: PlanningTaskDetails): boolean => taskStatus(task) === "done" || taskStatus(task) === "cancelled";

/** 사람이 고를 수 있는 상태이다. `saved` 는 저장된 상태이고, 새 작업이면 `null` 이다. 끝난 작업의 상태는 커널도 바꾸지 않는다. */
export function taskStatusChoices(saved: PlanningTaskStatus | null): PlanningTaskStatus[] {
  if (saved === null) return ["awaiting_user", "ready"];
  if (saved === "done" || saved === "cancelled" || saved === "in_progress") return [saved];
  const open: PlanningTaskStatus[] = ["awaiting_user", "ready", "done", "cancelled"];
  return open.includes(saved) ? open : [saved, ...open];
}

/** 고른 상태로 저장하면 무엇이 되는지 말한다. */
export function taskStatusNote(status: PlanningTaskStatus, saved: PlanningTaskStatus | null): string {
  if (status === "in_progress") return "";
  // 작업자가 가진 작업은 커널이 저장을 거절한다. 질문의 답은 이 창에서 하지 않는다.
  const withQuestion = (text: string) => saved === "awaiting_user" ? t("kernel.withQuestion", { text }) : text;
  if (status === "ready") return withQuestion(t("kernel.readyNote"));
  if (status !== "done" && status !== "cancelled") {
    return withQuestion(saved === null ? t("kernel.notReadyNew")
      : t("kernel.notReady"));
  }
  return status === saved ? t("kernel.closedNote") : withQuestion(t("kernel.closingNote"));
}

/** 사람이 대화로 시작할 수 있는지이다. 실행 대기는 커널이 시작할 수 있으므로, 같은 일을 두 번 하지 않게 뺀다. */
export const startsByHand = (status: PlanningTaskStatus): boolean => status === "awaiting_user" || status === "proposed" || status === "blocked";

/**
 * 방금 읽은 결과로 본, 새 대화로 시작하면 안 되는 이유이다. 답을 기다리는 작업은 작업자가 아직 가지고 있을 수 있다. 그러면 같은 일을 두 번 한다.
 * 끝난 실행의 값은 커널이 저장을 허락하는 값과 같다 (`sqlite_planning_authority_adapter/runtime_projection.rs`).
 */
export function startRefusal({ status, task, runtime_available, sessions }: Pick<TaskResultAnswer, "status" | "task" | "runtime_available" | "sessions">): string | null {
  if (status !== "available" || !task) return t("kernel.startUnread");
  if (!startsByHand(taskStatus(task))) return t("kernel.startStatus", { status: TASK_STATUS_LABEL[taskStatus(task)] });
  if (!runtime_available) return t("kernel.startOwnerUnknown");
  return sessions.some(({ completion_state }) => !["cleaned", "failed", "aborted"].includes(completion_state.trim()))
    ? t("kernel.startOwned") : null;
}

/** 작업을 새 대화의 입력창에 넣을 글이다. 대화에서 만든 작업은 설명이 제목으로 시작하므로 제목을 되풀이하지 않는다. */
export function taskStartText({ title, description, acceptance }: TaskFields): string {
  const body = description?.trim() ?? "";
  const criteria = (acceptance ?? []).map(({ scenario }) => `- ${scenario}`).join("\n");
  return [body.startsWith(title.trim()) ? "" : title.trim(), body, criteria && t("kernel.draftCriteria", { criteria })].filter(Boolean).join("\n\n");
}

/** 읽을 수 없는 시각은 받은 글 그대로 보인다. */
export function agoLabel(at: string): string {
  const time = Date.parse(at);
  return Number.isNaN(time) ? at : relativeTime(time / 1000, Date.now());
}

/** 찾는 글이 있으면 끝난 작업까지 제목과 작업 ID 로 찾는다. 없으면 열린 작업이나 끝난 작업만 준다. */
export function taskRows(tasks: readonly PlanningTaskDetails[], search: string, closed: boolean): PlanningTaskDetails[] {
  const wanted = search.trim().toLowerCase();
  const text = (task: PlanningTaskDetails) => `${task.fields.title}\n${task.task_id}`;
  return typedFilter(tasks, search, (task) => wanted ? text(task).toLowerCase().includes(wanted) : isClosedTask(task) === closed, text)
    .sort((a, b) => ORDER.indexOf(taskStatus(a)) - ORDER.indexOf(taskStatus(b)) || Date.parse(b.updated_at) - Date.parse(a.updated_at));
}

type CriterionTone = "confirmed" | "waived" | "reported" | "failed" | "waiting";
export interface CriterionOutcome { tone: CriterionTone; label: string }

const REPORT_LABEL: Record<TaskCriterionEvidenceState, string | null> = {
  pending: null, pass: t("kernel.reportPassed"), fail: t("kernel.reportFailed"), blocked: t("kernel.reportBlocked"), stale: t("kernel.reportStale"),
  waived: t("kernel.waivedByPerson"), human_passed: t("kernel.personSaidPassed"), human_failed: t("kernel.personSaidFailed"),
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
    return { tone: reportedBad ? "failed" : state === "pass" ? "reported" : "waiting", label: report ?? (state === "pending" ? t("kernel.notCheckedYet") : t("kernel.cannotCheck")) };
  }
  const passed = host?.state === "passed" && !host.unavailable;
  const failed = host?.state === "failed" && !host.unavailable;
  const akra = passed ? t("kernel.akraPassed") : failed ? t("kernel.akraFailed") : t("kernel.akraPending");
  return { tone: failed || reportedBad ? "failed" : passed ? "confirmed" : "waiting", label: report ? `${akra} · ${report}` : akra };
}
