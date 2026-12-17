use super::{AttentionCause, AttentionItem, AttentionSubjectKind, item};
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityDistributorQueueRecord;
use crate::domain::kernel_event::{KernelEvent, RecordedKernelEvent, TurnEndOutcome};
use crate::domain::planning::delivery_evidence::TaskDeliveryEvidenceReason;

pub(crate) fn terminal_turn_item(record: RecordedKernelEvent) -> Option<AttentionItem> {
    let (thread_id, turn_id, outcome) = match record.event {
        KernelEvent::TurnEnded {
            thread_id,
            turn_id,
            outcome,
            ..
        } => (thread_id, turn_id, outcome?),
        KernelEvent::ObservedTurnEnded {
            thread_id,
            turn_id,
            outcome,
        } => {
            return observed_turn_item(
                thread_id,
                turn_id,
                outcome,
                record.sequence,
                record.recorded_at,
            );
        }
        _ => return None,
    };
    let (cause, summary) = match outcome {
        TurnEndOutcome::Failed => (AttentionCause::TurnFailed, "The kernel turn failed."),
        TurnEndOutcome::Interrupted => (
            AttentionCause::TurnInterrupted,
            "The kernel turn was interrupted.",
        ),
        TurnEndOutcome::Lost => (
            AttentionCause::TurnLost,
            "The kernel lost the turn before completion.",
        ),
        TurnEndOutcome::Completed | TurnEndOutcome::Unknown => return None,
    };
    Some(item(
        cause,
        AttentionSubjectKind::Thread,
        thread_id,
        format!("turn:{turn_id}:{}", record.sequence),
        summary.to_owned(),
        Some(record.recorded_at),
    ))
}

/// 클라이언트 턴은 실패만 항목이 된다. 중단은 사람이 직접 멈춘 것이므로 알리지 않는다 (#2818).
fn observed_turn_item(
    thread_id: String,
    turn_id: String,
    outcome: TurnEndOutcome,
    sequence: i64,
    recorded_at: String,
) -> Option<AttentionItem> {
    if outcome != TurnEndOutcome::Failed {
        return None;
    }
    Some(item(
        AttentionCause::TurnFailed,
        AttentionSubjectKind::Thread,
        thread_id,
        format!("turn:{turn_id}:{sequence}"),
        "The client turn failed.".to_owned(),
        Some(recorded_at),
    ))
}

pub(crate) fn delivery_wait_items(
    row: PlanningAuthorityDistributorQueueRecord,
) -> Vec<AttentionItem> {
    let Some(observation) = row
        .evidence_observations
        .iter()
        .find(|observation| Some(observation.stage) == row.evidence_wait)
    else {
        return Vec::new();
    };
    observation
        .reasons
        .iter()
        .filter_map(|reason| {
            let (cause, summary) = match reason {
                TaskDeliveryEvidenceReason::CriteriaNotMet => (
                    AttentionCause::CriteriaNotMet,
                    "Delivery is waiting for unmet criteria.",
                ),
                TaskDeliveryEvidenceReason::EvidenceStale => (
                    AttentionCause::EvidenceStale,
                    "Delivery is waiting for current evidence.",
                ),
                TaskDeliveryEvidenceReason::CriteriaMissing
                | TaskDeliveryEvidenceReason::EvidenceMissing
                | TaskDeliveryEvidenceReason::EvidenceUnavailable
                | TaskDeliveryEvidenceReason::IntegrationSourceMismatch
                | TaskDeliveryEvidenceReason::AutoRequiresEnforce
                | TaskDeliveryEvidenceReason::AutoRequiresMachineCriterion => return None,
            };
            let revision = format!(
                "delivery:{}:{}:{}:{}:{}",
                row.queue_item_id,
                observation.stage.label(),
                observation.evidence_revision,
                observation.observed_at,
                reason.label()
            );
            Some(item(
                cause,
                AttentionSubjectKind::Task,
                row.task_id.clone(),
                revision,
                summary.to_owned(),
                Some(observation.observed_at.clone()),
            ))
        })
        .collect()
}

/*
 * 기다리는 PR 생성 제안 하나이다 (#2819). 대상은 `<저장소>#<번호>` 이고 판은 저장한 행의 판이다. 같은 관찰을 다시
 * 받아도 행이 하나이므로 항목도 하나이다.
 */
/// plan 43 §5.5: 마지막 두 dot 작업이 계정 사용량을 상한보다 많이 바꿔 `dot_room` 회로를 열었다. 판은 회로가 끝나는
/// 시각이다.
pub(crate) fn dot_usage_hold_item(until_ms: i64) -> AttentionItem {
    use crate::domain::delegation::usage::DOT_USAGE_CEILING_PERCENT;
    let mut hold = item(
        AttentionCause::DotUsageCeiling,
        AttentionSubjectKind::Repository,
        "dot_room".to_owned(),
        until_ms.to_string(),
        format!(
            "dot 위임을 멈췄습니다: 마지막 두 dot 작업이 각각 계정 사용량을 {DOT_USAGE_CEILING_PERCENT}%p 넘게 \
             바꿨습니다. 회로가 끝날 때까지 dot 에 보내지 않습니다."
        ),
        None,
    );
    hold.expires_at = chrono::DateTime::from_timestamp_millis(until_ms)
        .map(|until| until.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    hold
}

pub(crate) fn pr_creation_offer_item(
    stored: &crate::application::port::outbound::pr_creation_offer_port::StoredPrCreationOffer,
    expires_at: String,
) -> AttentionItem {
    let pr = stored.offer.pr();
    let mut offer = item(
        AttentionCause::PrCreationOffered,
        AttentionSubjectKind::PullRequest,
        format!("{}#{}", pr.repository(), pr.number()),
        stored.revision.to_string(),
        format!(
            "PR #{} 이 만들어졌습니다. Akra PR 흐름에 등록할까요?",
            pr.number()
        ),
        None,
    );
    offer.expires_at = Some(expires_at);
    offer
}
