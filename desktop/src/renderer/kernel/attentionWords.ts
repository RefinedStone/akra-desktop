// 커널의 확인 항목을 사람이 읽을 글로 바꾼다. 항목의 `next` 는 에이전트에게 주는 다음 단계이므로 화면에 쓰지 않는다.
import { t } from "../../shared/i18n";
import type { AttentionCause } from "../../shared/kernel-protocol/generated";

const CAUSE: Record<AttentionCause, string> = {
  approval_pending: t("kernel.causeApproval"),
  task_proposed: t("kernel.causeProposed"),
  pr_validation_blocked: t("kernel.causePrBlocked"),
  pr_validation_failed: t("kernel.causePrFailed"),
  issue_decision_pending: t("kernel.causeDecision"),
  planning_invalid: t("kernel.causePlanning"),
  auto_follow_paused: t("kernel.causeFollow"),
  task_awaiting_user: t("kernel.causeTaskWaits"),
  turn_failed: t("kernel.causeTurnFailed"),
  turn_interrupted: t("kernel.causeTurnStopped"),
  turn_lost: t("kernel.causeTurnLost"),
  criteria_not_met: t("kernel.causeCriteria"),
  evidence_stale: t("kernel.causeEvidence"),
  pr_creation_offered: t("kernel.causeOffer"),
};

/** 표에 없는 값(더 새로운 커널)은 그대로 보인다. */
export const attentionCauseText = (cause: AttentionCause): string => CAUSE[cause] ?? cause;
