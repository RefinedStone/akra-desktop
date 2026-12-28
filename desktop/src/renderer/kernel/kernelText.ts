import { kernelReasonOf, kernelTextOf, language, t } from "../../shared/i18n";
import type { IssueActionState, IssueAutomationPolicyProblemState, IssueAutomationPolicySettingState, IssueAutonomyChoiceState, IssueDecisionResolutionReasonState, IssueDecisionText, IssueExecutionDetailState, IssueListReason, IssueTimelineEntryState, IssueTriageReasonState } from "./protocol";

/** 목록의 이유이다. 작업 상태나 판정 이유의 code 가 없으면 옛 Gateway 이므로 받은 글을 보인다. */
export function issueReasonText({ code, summary, work_state, triage_code }: IssueListReason): string {
  if (code === "workflow") return work_state ? kernelTextOf(`issueWork.${work_state}`, summary) : summary;
  if (code === "triage") return triage_code ? kernelTextOf(`triageReason.${triage_code}`, summary) : summary;
  return kernelTextOf(`issueReason.${code}`, summary);
}

/** 판정의 이유와 다음 행동이다. 예산은 상한이 0 인 것과 다 쓴 것이 다르다. 옛 Gateway 는 이것을 말하지 않는다. */
export function triageReasonText({ code, summary, next_summary, exhausted_limits }: IssueTriageReasonState): { summary: string; next: string } {
  if (code !== "budget_exhausted") return { summary: kernelTextOf(`triageReason.${code}`, summary), next: kernelTextOf(`triageNext.${code}`, next_summary) };
  if (!exhausted_limits) return { summary, next: next_summary };
  const text = exhausted_limits.length > 0 ? "start_budget_wait" : code;
  const limits = exhausted_limits.map((limit) => kernelTextOf(`budgetLimit.${limit}`, limit)).join(language() === "ko" ? "·" : ", ");
  return { summary: kernelTextOf(`triageReason.${text}`, summary, { limits }), next: kernelTextOf(`triageNext.${text}`, next_summary) };
}

export const actionReasonText = ({ reason, reason_code }: IssueActionState): string | undefined =>
  reason_code ? kernelTextOf(`issueAction.${reason_code}`, reason ?? "") : reason ?? undefined;

export const autonomyReasonText = ({ reason, reason_code }: IssueAutonomyChoiceState): string | undefined =>
  reason_code ? kernelTextOf(`issueAutonomy.${reason_code}`, reason ?? "") : reason ?? undefined;

export const decisionEndText = (reason: IssueDecisionResolutionReasonState | null | undefined): string | undefined =>
  reason ? kernelTextOf(`issueDecisionEnd.${reason.code}`, reason.summary) : undefined;

/** 결정의 질문과 선택지이다. 에이전트나 사람이 쓴 글에는 code 가 없다. */
export const decisionText = (sent: string, code: IssueDecisionText | null | undefined): string =>
  code ? kernelTextOf(`issueDecision.${code}`, sent) : sent;

export function timelineText({ code, summary, attempts }: IssueTimelineEntryState): string {
  if (!code) return summary;
  const record = kernelTextOf(`issueRecord.${code}`, summary);
  // 모르는 code 이면 받은 글에 이미 횟수가 있다.
  return attempts && record !== summary ? t("kernel.recordAttempts", { record, execution: attempts.execution, verification: attempts.verification }) : record;
}

type IssueExecutionReady = Extract<IssueExecutionDetailState, { status: "ready" }>;

/** 실행 횟수를 다 썼으면 끝난 이유를 먼저 말하고 그 뒤에 덧붙인다. */
export function recoveryText({ recovery, terminal_class }: Pick<IssueExecutionReady, "recovery" | "terminal_class">): { summary: string; next: string } | null {
  if (!recovery) return null;
  const reasons = recovery.reason === "attempts_exhausted" && terminal_class ? [terminal_class, recovery.reason] : [recovery.reason];
  // 받은 글에는 두 이유가 함께 있다. 하나라도 모르는 code 이면 받은 글만 보인다.
  const joined = (texts: readonly string[], sent: string) => (texts.every(Boolean) ? texts.join(" ") : sent);
  return {
    summary: joined(reasons.map((reason) => kernelTextOf(`issueRecovery.${reason}`, "")), recovery.summary),
    next: joined(reasons.map((reason) => kernelTextOf(`issueRecoveryNext.${reason}`, "")), recovery.next_summary),
  };
}

/** 관문의 설정은 `gates.<수준>.<위험>.<관문>` 이다. 다른 설정은 key 마다 글이 있다. */
export function policySettingText({ key, label }: Pick<IssueAutomationPolicySettingState, "key" | "label">): string {
  const [head, mode, risk, gate] = key.split(".");
  if (head !== "gates") return kernelTextOf(`policySetting.${key}` as "policySetting.schema_version", label);
  const modeText = kernelTextOf(`policyMode.${mode}` as "policyMode.auto", "");
  const riskText = kernelTextOf(`policyRisk.${risk}` as "policyRisk.low", "");
  const gateText = kernelTextOf(`policyGate.${gate}` as "policyGate.start", "");
  return modeText && riskText && gateText ? t("kernel.policyGateSetting", { mode: modeText, risk: riskText, gate: gateText }) : label;
}

/** 이 앱이 모르는 이유이면 받은 설명과 다음 행동을 함께 보인다. */
export function policyProblemText({ scope, reason, summary, next_summary }: IssueAutomationPolicyProblemState): { summary: string; next: string } {
  const own = kernelReasonOf(`policyProblem.${reason}` as "policyProblem.other", "policyProblem.other", summary);
  if (own === summary) return { summary, next: next_summary };
  const next = scope !== "effective" && reason === "source_unavailable" ? `${scope}_unavailable` as const : scope;
  return { summary: own, next: kernelTextOf(`policyProblemNext.${next}`, next_summary) };
}
