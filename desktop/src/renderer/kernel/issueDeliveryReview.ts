import { t } from "../../shared/i18n";
import type { IssueDecisionRequestState } from "./protocol";

const REASON_LABEL = {
  protected_path: t("kernel.protectedPath"),
  diff_too_large: t("kernel.diffTooLarge"),
  binary_diff: t("kernel.binaryDiff"),
} as const;

/** 저장된 결정의 근거를 표시한다. 위험도나 전달 허가는 클라이언트에서 판정하지 않는다. */
export function issueDeliveryReview(request: IssueDecisionRequestState) {
  const range = request.basis.delivery;
  const review = request.delivery_review;
  if (request.kind !== "risk_exception" || request.gate !== "delivery"
    || !request.basis.work_order_id || !range || !review) return null;
  return {
    baseSha: range.base_commit_sha,
    sourceSha: range.source_commit_sha,
    files: t("kernel.count", { count: review.changed_files }),
    lines: review.changed_lines == null ? t("kernel.linesUnknown") : t("kernel.linesChanged", { count: review.changed_lines }),
    reasons: review.reasons.map((code) => ({ code, label: REASON_LABEL[code] })),
  };
}
