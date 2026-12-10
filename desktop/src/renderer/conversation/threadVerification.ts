import type { TaskAcceptanceCriterion } from "../../shared/kernel-protocol/generated";
import { isTaskEvidenceState } from "../kernel/taskEvidenceValidation";
import type { TaskResultAnswer } from "../kernel/taskAuthoring";
import { targetKey, type DraftTarget } from "./fileAttachment";

const prefix = "akra:thread-task:";

export function verificationLinkScope(target: DraftTarget, kernelId: string): string {
  return JSON.stringify([kernelId, targetKey(target)]);
}

export function readVerificationTask(scope: string): string | null {
  try {
    const id = localStorage.getItem(prefix + scope);
    return id && id.length <= 4096 ? id : null;
  }
  catch { return null; }
}

export function linkVerificationTask(scope: string, taskId: string): boolean {
  try { localStorage.setItem(prefix + scope, taskId); return true; }
  catch { return false; }
}

export type ThreadVerification = {
  taskId: string; title: string; acceptanceRevision: number;
  scopeId?: string;
  state: "unavailable" | "pending" | "has_evidence";
  missing: TaskAcceptanceCriterion | null;
};

export function threadVerification(result: TaskResultAnswer): ThreadVerification | null {
  const task = result.status === "available" ? result.task : null;
  if (!task?.fields.acceptance?.length || task.fields.status === "cancelled") return null;
  const base = {taskId: task.task_id, title: task.fields.title, acceptanceRevision: task.acceptance_revision};
  const scope = isTaskEvidenceState(result.evidence) && !result.evidence.unavailable
    ? result.evidence.tasks.find(entry => entry.scope.task_id === task.task_id && entry.scope.acceptance_revision === task.acceptance_revision)
    : undefined;
  if (!scope || scope.unavailable || scope.criteria.length !== task.fields.acceptance.length) {
    return {...base, state: "unavailable", missing: null};
  }
  const projected = new Map(scope.criteria.map(entry => [entry.criterion.id, entry]));
  if (!task.fields.acceptance.every(criterion => {
    const entry = projected.get(criterion.id);
    return entry?.state && entry.criterion.scenario === criterion.scenario && entry.criterion.channel === criterion.channel;
  })) {
    return {...base, state: "unavailable", missing: null};
  }
  const missing = task.fields.acceptance.find(criterion => {
    const evidence = projected.get(criterion.id);
    const host = evidence?.host_verification?.state;
    if (host === "passed" || host === "failed") return false;
    return evidence?.state === "pending" || evidence?.state === "stale";
  }) ?? null;
  return {...base, scopeId: scope.scope.scope_id, state: missing ? "pending" : "has_evidence", missing};
}
