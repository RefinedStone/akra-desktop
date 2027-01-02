//! Pure journal planning for stored commands. Owners still admit and execute the command,
//! and run path-specific effects. KernelJournal owns numbering and persistence.

use crate::application::port::inbound::stored_command_port::{StoredCommand, StoredCommandResult};
use crate::domain::issue_automation::decision::{IssueDecisionFact, IssueDecisionState};
use crate::domain::kernel_event::{KernelEvent, OperationEnd};
use crate::domain::kernel_spec::ReasonCode;

/// One exhaustive policy for live and command-only execution. A new stored
/// command must explicitly choose its follow-up, even on rejection or error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoredFollowUp {
    Issue,
    BindingPause,
    Evidence,
    PrCreation,
    RefreshPlanning,
}

impl StoredFollowUp {
    pub(crate) fn for_command(command: &StoredCommand) -> Self {
        use StoredCommand::*;
        match command {
            SetIssueAutomationMode { .. }
            | SetIssueAutonomy { .. }
            | RetryIssueAccountQuota { .. }
            | AnswerIssueDecision { .. }
            | AskIssueDecision { .. }
            | InterveneIssue { .. }
            | ApplyIssueCommentRequest { .. } => Self::Issue,
            SetIssueBindingPaused { .. } => Self::BindingPause,
            PrepareEvidence { .. }
            | RecordEvidence { .. }
            | WaiveCriterion { .. }
            | RequestTaskVerification { .. } => Self::Evidence,
            DecidePrCreationOffer { .. } => Self::PrCreation,
            CreateTask { .. }
            | HandOverWork { .. }
            | UpdateTask { .. }
            | DeleteTask { .. }
            | CreateDirection { .. }
            | UpdateDirection { .. }
            | DeleteDirection { .. }
            | ExportPlanningFiles
            | ApplyPlanningFiles
            | PromoteDraft { .. }
            | SaveParallelAgentProfiles { .. } => Self::RefreshPlanning,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum StoredCommandRecordEnd<'a> {
    /// Reset succeeds without a stored-command result.
    Done(Option<&'a StoredCommandResult>),
    Rejected(ReasonCode),
    /// The caller retains ownership of the path-specific public failure text.
    Failed(&'a str),
}

pub(super) struct LiveStoredCommandRecords {
    /// Record after applying the live projection and before closing the operation.
    pub(super) follow_up: Vec<KernelEvent>,
    pub(super) closing: Option<KernelEvent>,
}

pub(super) fn live(
    op_id: Option<i64>,
    caller: Option<&str>,
    end: StoredCommandRecordEnd<'_>,
) -> LiveStoredCommandRecords {
    LiveStoredCommandRecords {
        follow_up: follow_up(end, caller, DecisionRecordPolicy::FactState),
        // Live stored commands have always closed without a thread coordinate.
        closing: op_id.map(|op_id| closing(op_id, "", end)),
    }
}

/// The command-only owner appends this whole plan after execution, with the closing event first.
pub(crate) fn command_only(
    op_id: i64,
    thread_id: &str,
    caller: Option<&str>,
    end: StoredCommandRecordEnd<'_>,
) -> impl Iterator<Item = KernelEvent> {
    std::iter::once(closing(op_id, thread_id, end)).chain(follow_up(
        end,
        caller,
        DecisionRecordPolicy::ResultKind,
    ))
}

fn closing(op_id: i64, thread_id: &str, end: StoredCommandRecordEnd<'_>) -> KernelEvent {
    let thread_id = thread_id.to_string();
    match end {
        StoredCommandRecordEnd::Done(result) => KernelEvent::CommandCompleted {
            op_id,
            thread_id,
            result: OperationEnd::Done,
            reason: None,
            detail: None,
            task_mutation: result.and_then(StoredCommandResult::task_mutation_record),
        },
        StoredCommandRecordEnd::Rejected(reason) => KernelEvent::CommandRejected {
            op_id,
            thread_id,
            reason,
        },
        StoredCommandRecordEnd::Failed(detail) => KernelEvent::CommandCompleted {
            op_id,
            thread_id,
            result: OperationEnd::Failed,
            reason: None,
            detail: Some(detail.to_string()),
            task_mutation: None,
        },
    }
}

enum DecisionRecordPolicy {
    FactState,
    ResultKind,
}

/// Live decision notifications have always described the committed fact's state.
pub(super) fn live_issue_decision(fact: &IssueDecisionFact, revision: u64) -> KernelEvent {
    if fact.state == IssueDecisionState::Open {
        KernelEvent::issue_decision_requested(fact, revision)
    } else {
        KernelEvent::issue_decision_resolved(fact, revision)
    }
}

fn follow_up(
    end: StoredCommandRecordEnd<'_>,
    caller: Option<&str>,
    decisions: DecisionRecordPolicy,
) -> Vec<KernelEvent> {
    let StoredCommandRecordEnd::Done(Some(result)) = end else {
        return Vec::new();
    };
    let event = match result {
        StoredCommandResult::IssueAutomationModeChanged {
            previous,
            projection,
            changed: true,
        } => KernelEvent::issue_automation_mode_changed(
            *previous,
            projection.state.config.mode,
            projection.state.epoch,
            projection.state.revision,
            caller,
        ),
        StoredCommandResult::IssueDecisionRequested {
            fact,
            changed: true,
            catalog_revision,
        } => match decisions {
            DecisionRecordPolicy::FactState => live_issue_decision(fact, *catalog_revision),
            DecisionRecordPolicy::ResultKind => {
                KernelEvent::issue_decision_requested(fact, *catalog_revision)
            }
        },
        StoredCommandResult::IssueDecisionResolved {
            fact,
            changed: true,
            catalog_revision,
            ..
        } => match decisions {
            DecisionRecordPolicy::FactState => live_issue_decision(fact, *catalog_revision),
            DecisionRecordPolicy::ResultKind => {
                KernelEvent::issue_decision_resolved(fact, *catalog_revision)
            }
        },
        StoredCommandResult::IssueIntervened { receipt } => {
            return KernelEvent::issue_intervened(receipt);
        }
        _ => return Vec::new(),
    };
    vec![event]
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::domain::issue_automation::collection::{
        IssueCollectionConfig, IssueCollectionMode, IssueCollectionProjection,
        StoredIssueCollection,
    };

    fn mode_result(changed: bool) -> StoredCommandResult {
        StoredCommandResult::IssueAutomationModeChanged {
            previous: Some(IssueCollectionMode::Off),
            projection: Box::new(IssueCollectionProjection {
                state: StoredIssueCollection {
                    config: IssueCollectionConfig {
                        mode: IssueCollectionMode::Observe,
                    },
                    epoch: 4,
                    revision: 11,
                    binding_id: None,
                    discovery_cursor: None,
                    resync_cursor: None,
                    status: Default::default(),
                },
                binding: None,
                catalog_revision: 2,
                account_quota: Default::default(),
            }),
            changed,
        }
    }

    fn event_json(event: KernelEvent) -> Value {
        serde_json::to_value(event).expect("journal event serializes")
    }

    #[test]
    fn changed_mode_golden_preserves_distinct_order_and_unrecorded_live_behavior() {
        let result = mode_result(true);
        let end = StoredCommandRecordEnd::Done(Some(&result));
        let caller = Some("akra-cli");
        let mode = json!({
            "kind": "issue_automation_mode_changed", "previous": "off", "mode": "observe",
            "epoch": 4, "revision": 11, "by": "command", "caller": "akra-cli"
        });
        let completed =
            json!({"kind": "command_completed", "op_id": 42, "thread_id": "", "result": "done"});
        let running = live(Some(42), caller, end);
        assert_eq!(
            running
                .follow_up
                .into_iter()
                .chain(running.closing)
                .map(event_json)
                .collect::<Vec<_>>(),
            vec![mode.clone(), completed.clone()]
        );
        assert_eq!(
            command_only(42, "", caller, end)
                .map(event_json)
                .collect::<Vec<_>>(),
            vec![completed, mode.clone()]
        );
        let unrecorded = live(None, caller, end);
        assert!(unrecorded.closing.is_none());
        assert_eq!(
            unrecorded
                .follow_up
                .into_iter()
                .map(event_json)
                .collect::<Vec<_>>(),
            vec![mode]
        );
    }

    #[test]
    fn unchanged_mode_yields_no_follow_up() {
        let result = mode_result(false);
        let end = StoredCommandRecordEnd::Done(Some(&result));
        let running = live(Some(42), None, end);
        assert!(running.follow_up.is_empty());
        assert!(running.closing.is_some());
        assert_eq!(command_only(42, "", None, end).count(), 1);
    }

    #[test]
    fn decision_policy_and_multiple_follow_ups_keep_their_path_contracts() {
        use crate::domain::issue_automation::decision::{
            IssueDecisionBasis, IssueDecisionId, IssueDecisionKind, IssueDecisionOutcome,
            IssueDecisionSubject,
        };
        use crate::domain::issue_automation::intervention::IssueInterventionReceipt;
        use crate::domain::issue_automation::policy::IssueAutomationGate;
        use crate::domain::issue_work::{IssueProjectScope, IssueProvider, IssueReference};

        let issue = IssueReference {
            provider: IssueProvider::GitHub,
            server_id: "github.com".into(),
            repository_id: "R_fixture".into(),
            issue_id: "I_fixture".into(),
            project_scope: IssueProjectScope {
                workspace_dir: "/workspace/fixture".into(),
            },
        };
        let fact = |state| {
            Box::new(IssueDecisionFact {
                decision_id: IssueDecisionId::new("decision-fixture").unwrap(),
                subject: IssueDecisionSubject::Issue(issue.clone()),
                gate: IssueAutomationGate::Start,
                kind: IssueDecisionKind::AgentQuestion,
                basis: IssueDecisionBasis {
                    authorization_epoch: 0,
                    policy_version: "fixture".into(),
                    field_hash: None,
                    work_order_id: None,
                    gate_revision: 1,
                    delivery: None,
                },
                state,
                answer_by: None,
                option: None,
                delivery_review: None,
            })
        };
        // The deliberately contradictory variants exercise each planning policy in isolation.
        let resolved_with_open_fact = StoredCommandResult::IssueDecisionResolved {
            fact: fact(IssueDecisionState::Open),
            outcome: IssueDecisionOutcome::Answered,
            changed: true,
            catalog_revision: 9,
        };
        let request_with_closed_fact = |changed| StoredCommandResult::IssueDecisionRequested {
            fact: fact(IssueDecisionState::Superseded),
            changed,
            catalog_revision: 9,
        };
        let held_issue = |changed| StoredCommandResult::IssueIntervened {
            receipt: Box::new(IssueInterventionReceipt {
                issue: issue.clone(),
                command_id: "hold-fixture".into(),
                action: "hold_issue".into(),
                work_order_id: Some("work-fixture".into()),
                authorization_epoch: 2,
                changed,
                delivery: None,
                handoff: None,
            }),
        };

        for (result, expected_live, expected_offline) in [
            (
                resolved_with_open_fact,
                &["issue_decision_requested", "command_completed"][..],
                &["command_completed", "issue_decision_resolved"][..],
            ),
            (
                request_with_closed_fact(true),
                &["issue_decision_resolved", "command_completed"][..],
                &["command_completed", "issue_decision_requested"][..],
            ),
            (
                request_with_closed_fact(false),
                &["command_completed"][..],
                &["command_completed"][..],
            ),
            (
                held_issue(true),
                &[
                    "issue_held",
                    "issue_work_permit_revoked",
                    "command_completed",
                ][..],
                &[
                    "command_completed",
                    "issue_held",
                    "issue_work_permit_revoked",
                ][..],
            ),
            (
                held_issue(false),
                &["command_completed"][..],
                &["command_completed"][..],
            ),
        ] {
            let end = StoredCommandRecordEnd::Done(Some(&result));
            let recorded = live(Some(42), None, end);
            assert_eq!(
                recorded
                    .follow_up
                    .iter()
                    .chain(recorded.closing.iter())
                    .map(KernelEvent::kind)
                    .collect::<Vec<_>>(),
                expected_live
            );
            assert_eq!(
                command_only(42, "", None, end)
                    .map(|event| event.kind())
                    .collect::<Vec<_>>(),
                expected_offline
            );
        }
    }

    #[test]
    fn completion_golden_preserves_task_coordinates_rejection_and_failure_text() {
        let result = StoredCommandResult::TaskUpdated {
            task_id: "task-1".to_string(),
            planning_revision: 8,
        };
        for (end, expected) in [
            (
                StoredCommandRecordEnd::Done(Some(&result)),
                json!({
                    "kind": "command_completed", "op_id": 42, "thread_id": "", "result": "done",
                    "task_mutation": {"task_id": "task-1", "planning_revision": 8}
                }),
            ),
            (
                StoredCommandRecordEnd::Rejected(ReasonCode::PlanningRevisionStale),
                json!({
                    "kind": "command_rejected", "op_id": 42, "thread_id": "",
                    "reason": "planning_revision_stale"
                }),
            ),
            (
                StoredCommandRecordEnd::Failed("effect failed"),
                json!({
                    "kind": "command_completed", "op_id": 42, "thread_id": "", "result": "failed",
                    "detail": "effect failed"
                }),
            ),
        ] {
            let running = live(Some(42), None, end);
            assert!(running.follow_up.is_empty());
            assert_eq!(event_json(running.closing.unwrap()), expected);
            let mut offline = expected;
            offline["thread_id"] = json!("offline-coordinate");
            assert_eq!(
                command_only(42, "offline-coordinate", None, end)
                    .map(event_json)
                    .collect::<Vec<_>>(),
                vec![offline]
            );
        }
    }
}
