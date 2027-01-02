import { t } from "../../shared/i18n";
import { codexTooOldNote, tooOldCodex } from "../session/codexVersion";
import type { IssueArbiterWaitReason, IssueDecisionBasisRecord, IssueDecisionFactRecord, IssueDetailAnswer, KernelEvent } from "./protocol";

export type IssueArbiterFinishedRecord = Extract<Extract<KernelEvent, { type: "recorded" }>["event"], { kind: "issue_decision_arbiter_finished" }>;

export const ISSUE_ARBITER_WAIT_TEXT: Record<IssueArbiterWaitReason, string> = {
  low_confidence: t("kernel.arbiterUnsure"),
  blockers_present: t("kernel.arbiterBlockers"),
  invalid_response: t("kernel.arbiterInvalid"),
  outcome_unknown: t("kernel.arbiterUnknown"),
  model_unavailable: t("kernel.arbiterModel"),
  budget_exhausted: t("kernel.arbiterBudget"),
  evidence_unavailable: t("kernel.arbiterEvidence"),
  evidence_changed: t("kernel.arbiterChanged"),
  context_unavailable: t("kernel.arbiterContext"),
};

/** 옛 Codex 로는 중재자를 부르지 않는다. 커널은 까닭을 `model_unavailable` 로만 적으므로, Gateway 의 판으로 할 일을 더한다. */
export function issueArbiterWaitText(reason: IssueArbiterWaitReason, codexVersion: string | null | undefined): string {
  const old = reason === "model_unavailable" ? tooOldCodex(codexVersion) : null;
  return old ? `${ISSUE_ARBITER_WAIT_TEXT[reason]} ${codexTooOldNote(old)}` : ISSUE_ARBITER_WAIT_TEXT[reason];
}

export function isIssueArbiterWaitReason(value: unknown): value is IssueArbiterWaitReason {
  return typeof value === "string" && Object.hasOwn(ISSUE_ARBITER_WAIT_TEXT, value);
}

export function issueDecisionAnswerOrigin(by?: IssueDecisionFactRecord["answer_by"]): string | null {
  switch (by) {
    case "human": return t("kernel.answeredByPerson");
    case "agent": return t("kernel.answeredByAgent");
    case "default": return t("kernel.answeredByDeadline");
    case "arbiter": return t("kernel.answeredByArbiter");
    default: return null;
  }
}

function sameBasis(left: IssueDecisionBasisRecord, right: IssueDecisionBasisRecord): boolean {
  return left.policy_version === right.policy_version && left.gate_revision === right.gate_revision
    && (left.authorization_epoch ?? 0) === (right.authorization_epoch ?? 0)
    && (left.work_order_id ?? null) === (right.work_order_id ?? null)
    && (left.field_hash?.version ?? null) === (right.field_hash?.version ?? null)
    && (left.field_hash?.sha256 ?? null) === (right.field_hash?.sha256 ?? null)
    && (left.delivery?.base_commit_sha ?? null) === (right.delivery?.base_commit_sha ?? null)
    && (left.delivery?.source_commit_sha ?? null) === (right.delivery?.source_commit_sha ?? null);
}

/** 과거 이벤트의 Open fact는 알림 허가가 아니다. 현재 조회의 결정/이력과 일치할 때만 알린다. */
export function currentIssueArbiterNotice(event: IssueArbiterFinishedRecord, detail: IssueDetailAnswer): "applied" | "waiting" | null {
  if (detail.status !== "ready" || detail.revision < event.revision) return null;
  const fact = event.decision;
  if (event.outcome.kind === "waiting" && fact.state === "open") {
    const current = detail.open_decisions?.find((request) => request.id === fact.decision_id);
    return current?.state === "open" && current.on_timeout === "arbiter"
      && current.arbiter_wait?.reason === event.outcome.reason
      && current.kind === fact.kind && current.gate === fact.gate && sameBasis(current.basis, fact.basis)
      ? "waiting" : null;
  }
  if (event.outcome.kind === "applied" && fact.state === "answered" && fact.answer_by === "arbiter") {
    const current = detail.decision_history?.find((entry) => entry.decision.decision_id === fact.decision_id)?.decision;
    return current?.state === "answered" && current.answer_by === "arbiter" && current.option === fact.option
      && current.kind === fact.kind && current.gate === fact.gate && sameBasis(current.basis, fact.basis)
      ? "applied" : null;
  }
  return null;
}
