import { kernelTextOf, language } from "../../shared/i18n";
import type { IssueListReason, IssueTriageReasonState } from "./protocol";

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
