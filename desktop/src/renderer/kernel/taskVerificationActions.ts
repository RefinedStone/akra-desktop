import { t } from "../../shared/i18n";
import type { KernelCommand, PlanningState, TaskEvidenceTaskState } from "./protocol";
import type { PlanningEvidenceFreshness } from "./kernelConnection";

export type TaskVerificationTarget = Pick<Extract<KernelCommand, { type: "request_task_verification" }>,
  "task_id" | "criterion_id" | "scope_id" | "expected_acceptance_revision">;

export interface TaskVerificationRequestView {
  /** `replayed`: the kernel confirmed the original request but a replay carries no attempt, so the next click is a new request. */
  status: "sending" | "accepted" | "replayed" | "unknown" | "rejected";
  requestId: string;
  attemptId: string | null;
  message: string;
}
export type TaskVerificationRequests = Readonly<Record<string, TaskVerificationRequestView>>;

export function verificationTarget(task: TaskEvidenceTaskState, criterionId: string): TaskVerificationTarget {
  return {
    task_id: task.scope.task_id, criterion_id: criterionId, scope_id: task.scope.scope_id,
    expected_acceptance_revision: task.scope.acceptance_revision,
  };
}

export function verificationTargetKey(target: TaskVerificationTarget): string {
  return JSON.stringify([target.task_id, target.criterion_id, target.scope_id, target.expected_acceptance_revision]);
}

/** UI eligibility never replaces the kernel's current lease/scope checks. */
export function verificationBlockReason(
  snapshot: PlanningState["task_evidence"], freshness: PlanningEvidenceFreshness,
  target: TaskVerificationTarget, request?: TaskVerificationRequestView,
): string | null {
  if (freshness !== "current" || !snapshot || snapshot.unavailable) return t("kernel.verifyReadFirst");
  const task = snapshot.tasks.find((entry) => entry.scope.task_id === target.task_id);
  if (!task || task.unavailable || task.scope.scope_id !== target.scope_id
    || task.scope.acceptance_revision !== target.expected_acceptance_revision) return t("kernel.verifyScope");
  const entry = task.criteria.find((item) => item.criterion.id === target.criterion_id);
  if (!entry || entry.criterion.channel !== "command" || !entry.criterion.verification_recipe) {
    return t("kernel.verifyNoRecipe");
  }
  if (task.source?.kind !== "running_lease") return t("kernel.verifyRunningOnly");
  if (request?.status === "sending") return t("kernel.requestSending");
  const host = entry.host_verification;
  if (host?.phase === "running" || (host?.phase === "pending" && host.attempt)) return t("kernel.verifyQueued");
  if (request?.status === "accepted") {
    const observed = request.attemptId !== null && host?.phase === "finished"
      && host.attempt?.attempt_id === request.attemptId;
    if (!observed) return t("kernel.verifySettling");
  }
  return null;
}
