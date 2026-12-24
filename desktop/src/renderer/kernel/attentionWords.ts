// 커널의 확인 항목을 사람이 읽을 글로 바꾼다. 항목의 `next` 는 에이전트에게 주는 다음 단계이므로 화면에 쓰지 않는다.
import type { AttentionCause, AttentionSubjectKind } from "../../shared/kernel-protocol/generated";

const CAUSE: Record<AttentionCause, string> = {
  approval_pending: "승인 요청에 답하세요.",
  task_proposed: "제안된 작업을 받을지 정하세요.",
  pr_validation_blocked: "PR 검증이 막혔습니다. PR 을 확인하세요.",
  pr_validation_failed: "PR 검증이 실패했습니다. PR 을 확인하세요.",
  issue_decision_pending: "이슈의 결정에 답하세요.",
  planning_invalid: "작업 계획을 읽을 수 없습니다. 계획을 확인하세요.",
  auto_follow_paused: "자동 진행이 멈췄습니다. 이어서 할지 정하세요.",
  task_awaiting_user: "작업이 답을 기다립니다.",
  turn_failed: "턴이 실패했습니다. 대화를 확인하세요.",
  turn_interrupted: "턴이 중단되었습니다. 대화를 확인하세요.",
  turn_lost: "턴의 결과를 확인하지 못했습니다. 대화를 확인하세요.",
  criteria_not_met: "완료 기준을 통과하지 못했습니다. 작업 결과를 확인하세요.",
  evidence_stale: "검증 증거가 지금 상태와 맞지 않습니다. 작업 결과를 확인하세요.",
  pr_creation_offered: "만든 PR 을 Akra 에 등록할지 정하세요.",
};

const SUBJECT: Record<AttentionSubjectKind, string> = {
  thread: "대화", task: "작업", pull_request: "PR", issue_decision: "이슈", repository: "저장소",
};

/** 표에 없는 값(더 새로운 커널)은 그대로 보인다. */
export const attentionCauseText = (cause: AttentionCause): string => CAUSE[cause] ?? cause;
export const attentionSubjectText = (kind: AttentionSubjectKind): string => SUBJECT[kind] ?? kind;
