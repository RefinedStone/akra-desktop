import { t } from "../../shared/i18n";
import type { IssueAutomationAnswer, IssueDecisionRequestState, IssueDetailAnswer, IssueEventReference, KernelCommand } from "./protocol";

export type ReadyIssueDetail = Extract<IssueDetailAnswer, { status: "ready" }>;
export type IssueAutonomyLevel = Extract<KernelCommand, { type: "set_issue_autonomy" }>["level"];
export type IssueAutonomyView = Extract<IssueAutomationAnswer, { status: "ready" }>["autonomy"];
export type IssueInterventionName = Extract<KernelCommand, { type:
  "hold_issue" | "release_issue" | "steer_issue" | "take_over_issue" |
  "retriage_issue" | "cancel_issue_work" | "track_issue" | "untrack_issue"
}>["type"];
export type IssueConversationTarget = ReadyIssueDetail["conversation"];

/** RPC 완료와 구분한 명령 결과다. 사용자 초안은 succeeded일 때만 비운다. */
export type IssueCommandOutcome = "succeeded" | "cancelled" | "rejected" | "failed" | "unknown" | "unavailable";

export const ISSUE_AUTONOMY_LABEL: Record<string, string> = {
  off: t("kernel.modeOff"), observe: t("kernel.modeObserve"), propose: t("kernel.modePropose"), gated: t("kernel.modeStepApproval"), auto: t("kernel.modeAuto"),
};

export const ISSUE_ACTION_LABEL: Record<IssueInterventionName, string> = {
  hold_issue: t("kernel.holdIssue"), release_issue: t("kernel.releaseIssue"), steer_issue: t("kernel.steerIssue"),
  take_over_issue: t("kernel.takeOver"), retriage_issue: t("kernel.retriage"),
  cancel_issue_work: t("kernel.cancelWork"), track_issue: t("kernel.track"), untrack_issue: t("kernel.untrack"),
};

export const ISSUE_DECISION_STATE_LABEL: Record<string, string> = {
  open: t("kernel.decisionOpen"), answered: t("kernel.decisionAnswered"), expired: t("kernel.decisionExpired"), withdrawn: t("kernel.decisionWithdrawn"), superseded: t("kernel.decisionSuperseded"),
};

export const ISSUE_DECISION_KIND_LABEL: Record<string, string> = {
  start_approval: t("kernel.kindStart"), spec_confirmation: t("kernel.kindSpec"), plan_approval: t("kernel.kindPlan"),
  risk_exception: t("kernel.kindRisk"), issue_changed: t("kernel.kindChanged"), failure_recovery: t("kernel.kindFailure"), agent_question: t("kernel.kindQuestion"), close_approval: t("kernel.kindClose"),
};

export function issueTextBytes(value: string): number {
  return new TextEncoder().encode(value).length;
}

export interface IssueDecisionDraft {
  readonly criteria?: import("./protocol").TaskAcceptanceCriterion[];
  readonly option: string;
  readonly note: string;
}

export interface IssueInterventionDraft {
  readonly message: string;
  readonly steering: boolean;
  readonly cancelling: boolean;
}

export const EMPTY_ISSUE_DECISION_DRAFT: IssueDecisionDraft = { option: "", note: "" };

export function issueDraftIdentity(issue: IssueEventReference): string {
  return JSON.stringify([issue.provider, issue.server_id, issue.repository_id, issue.issue_id, issue.project_scope.workspace_dir]);
}

export function decisionDraftIdentity(request: IssueDecisionRequestState): string {
  const basis = request.basis;
  return JSON.stringify([
    issueDraftIdentity(request.subject.issue), request.id, request.revision, request.kind, request.gate, request.state,
    basis.policy_version, basis.gate_revision, basis.authorization_epoch ?? 0, basis.work_order_id ?? null,
    basis.field_hash?.version ?? null, basis.field_hash?.sha256 ?? null,
    basis.delivery?.base_commit_sha ?? null, basis.delivery?.source_commit_sha ?? null,
  ]);
}

/** 목록 전체 판이나 관찰 시각 대신 실제 작업 대상과 공개·허가 기준으로 사용자 지시 초안을 묶는다. */
export function interventionDraftIdentity(detail: ReadyIssueDetail): string {
  const observation = detail.item.current;
  const content = observation.status === "observed" ? observation.content : null;
  const control = detail.control;
  return JSON.stringify([
    issueDraftIdentity(detail.item.issue), detail.item.work?.work_order_id ?? null, [...(detail.item.work?.task_ids ?? [])].sort(),
    control?.authorization_epoch ?? null, control?.tracked ?? null, control?.held ?? null, control?.taken_over ?? null, control?.cancelled ?? null,
    observation.status, observation.status === "observed" ? observation.remote_state : null,
    content?.kind ?? null, content?.policy_version ?? null, content?.basis.field_hash.version ?? null, content?.basis.field_hash.sha256 ?? null,
    detail.item.triage?.policy_version ?? null, detail.conversation?.kind ?? null,
    detail.conversation?.kind === "thread" ? detail.conversation.thread_id : null,
  ]);
}
