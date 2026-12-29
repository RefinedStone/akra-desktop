use super::*;
use crate::application::port::inbound::stored_command_port::StoredCommandRejection;
use crate::domain::kernel_spec::KernelCommandKind;
use crate::domain::pr_creation_offer::PrCreationOfferResolution;
use crate::kernel_protocol::{KernelCommandInput, sample_commands};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Executor(Option<StoredCommandOutcome>);
impl StoredCommandPort for Executor {
    fn execute(&self, _: StoredCommand) -> anyhow::Result<StoredCommandOutcome> {
        self.0
            .clone()
            .ok_or_else(|| anyhow::anyhow!("injected failure after possible commit"))
    }
}

struct CountCatchUp(Arc<AtomicUsize>);
impl KernelFeature for CountCatchUp {
    fn name(&self) -> &'static str {
        "catch_up_count"
    }
    fn catch_up(&mut self, _: Instant, _: &mut KernelJournal) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
    fn run(&mut self, _: Instant, _: &mut KernelJournal) -> bool {
        false
    }
}

// Independent expectation keyed by wire kind. In particular, one stored
// intervention represents eight distinct issue commands.
fn expected(kind: KernelCommandKind) -> StoredFollowUp {
    use KernelCommandKind::*;
    match kind {
        SetIssueAutomationMode
        | SetIssueAutonomy
        | RetryIssueAccountQuota
        | ApplyIssueCommentRequest
        | AnswerIssueDecision
        | AskIssueDecision
        | HoldIssue
        | ReleaseIssue
        | SteerIssue
        | TakeOverIssue
        | RetriageIssue
        | CancelIssueWork
        | TrackIssue
        | UntrackIssue => StoredFollowUp::Issue,
        SetIssueBindingPaused => StoredFollowUp::BindingPause,
        PrepareEvidence | RecordEvidence | WaiveCriterion | RequestTaskVerification => {
            StoredFollowUp::Evidence
        }
        DecidePrCreationOffer => StoredFollowUp::PrCreation,
        CreateTask
        | HandOverWork
        | UpdateTask
        | DeleteTask
        | CreateDirection
        | UpdateDirection
        | DeleteDirection
        | ExportPlanningFiles
        | ApplyPlanningFiles
        | PromoteDraft
        | SaveParallelAgentProfiles => StoredFollowUp::RefreshPlanning,
        _ => panic!("unclassified stored command {kind:?}"),
    }
}

fn run(command: &StoredCommand, end: Option<StoredCommandOutcome>) -> Vec<KernelEvent> {
    let expected = expected(command.kind());
    assert_eq!(
        StoredFollowUp::for_command(command),
        expected,
        "{:?}",
        command.kind()
    );
    let (mut runtime, _) = recording_runtime_for_test();
    runtime.attach_kernel_event_log(Arc::new(MemoryKernelEventLog::default()), "/workspace");
    let calls = Arc::new(AtomicUsize::new(0));
    runtime.attach_feature(Box::new(CountCatchUp(calls.clone())));
    calls.store(0, Ordering::SeqCst);
    runtime.attach_stored_commands(Arc::new(Executor(end.clone())), "/workspace");
    runtime.issue_automation_keepalive.set(true);
    let admission = runtime.admit_command(&KernelCommandDescriptor {
        command: command.kind(),
        thread_id: String::new(),
        fingerprint: "test".into(),
        caller: None,
        idempotency_key: None,
        confirmed: true,
    });
    let ClientCommandDispatch::Ran {
        outcome,
        stored: Some(stored),
        ..
    } = runtime.dispatch_stored_command(command.clone(), Some(admission), None, None)
    else {
        panic!("expected stored command")
    };
    assert_eq!(
        calls.load(Ordering::SeqCst),
        usize::from(expected == StoredFollowUp::Evidence),
        "{expected:?}"
    );
    assert_eq!(
        !runtime.issue_automation_keepalive.get(),
        matches!(
            expected,
            StoredFollowUp::Issue | StoredFollowUp::BindingPause
        ),
        "{expected:?}"
    );
    assert_eq!(
        runtime.published_issue_change,
        expected == StoredFollowUp::BindingPause,
        "{expected:?}"
    );
    assert_eq!(
        !matches!(outcome, NativeClientDispatchOutcome::Parallel(_)),
        expected == StoredFollowUp::RefreshPlanning,
        "{expected:?}"
    );
    let events: Vec<_> = runtime
        .take_published_kernel_records()
        .into_iter()
        .map(|r| r.event)
        .collect();
    assert!(matches!(
        events.first(),
        Some(KernelEvent::CommandReceived { op_id: 1, .. })
    ));
    match end {
        Some(StoredCommandOutcome::Rejected(rejection)) => assert!(
            matches!(events.last(), Some(KernelEvent::CommandRejected { op_id: 1, reason, .. }) if *reason == rejection.reason)
        ),
        other => {
            let expected_end = if other.is_some() {
                crate::domain::kernel_event::OperationEnd::Done
            } else {
                crate::domain::kernel_event::OperationEnd::Failed
            };
            assert!(
                matches!(events.last(), Some(KernelEvent::CommandCompleted { op_id: 1, result, .. }) if *result == expected_end)
            );
            assert_eq!(
                matches!(stored, StoredCommandEnd::Failed(_)),
                other.is_none()
            );
        }
    }
    events
}

fn stored_commands() -> impl Iterator<Item = StoredCommand> {
    sample_commands()
        .into_iter()
        .filter_map(|c| match c.into_input("/workspace").unwrap() {
            KernelCommandInput::Stored(command) => Some(command),
            _ => None,
        })
}

#[test]
fn every_stored_command_runs_only_its_recovery_on_error_and_declared_rejections() {
    let mut variants = std::collections::HashSet::new();
    for command in stored_commands() {
        variants.insert(std::mem::discriminant(&command));
        assert_eq!(run(&command, None).len(), 2);
        for &reason in command.kind().spec().rejections {
            let rejected = StoredCommandOutcome::Rejected(StoredCommandRejection {
                reason,
                message: "test".into(),
                planning_revision: None,
            });
            assert_eq!(run(&command, Some(rejected)).len(), 2);
        }
    }
    assert_eq!(variants.len(), 24);
}

#[test]
fn successful_commands_recover_without_reloading_unrelated_projections() {
    use crate::domain::issue_automation::{
        IssueAutomationBindingId,
        binding_pause::{IssueBindingPauseIntent, StoredIssueBindingPauseCommand},
    };
    for command in stored_commands() {
        let done = match &command {
            StoredCommand::SetIssueBindingPaused {
                command_id,
                binding_id,
                paused,
                expected_revision,
            } => StoredCommandResult::IssueBindingPauseRequested {
                command: Box::new(StoredIssueBindingPauseCommand {
                    intent: IssueBindingPauseIntent {
                        command_id: command_id.clone(),
                        binding_id: IssueAutomationBindingId::new(binding_id).unwrap(),
                        paused: *paused,
                        expected_revision: *expected_revision,
                        resume_basis: None,
                    },
                    accepted_revision: expected_revision + 1,
                    receipt: None,
                }),
            },
            StoredCommand::ExportPlanningFiles => StoredCommandResult::PlanningFilesExported {
                directory: "/workspace".into(),
                paths: vec![],
            },
            StoredCommand::RetryIssueAccountQuota { .. } => {
                StoredCommandResult::IssueAccountQuotaRetryRequested { accepted: false }
            }
            StoredCommand::RequestTaskVerification { .. } => {
                StoredCommandResult::TaskVerificationRequested {
                    attempt_id: "attempt".into(),
                    changed: true,
                }
            }
            _ => continue,
        };
        assert_eq!(
            run(&command, Some(StoredCommandOutcome::Done(done))).len(),
            2
        );
    }
}

#[test]
fn pr_decision_records_only_actual_changes_before_closing_and_never_refreshes_planning() {
    let command = stored_commands()
        .find(|c| matches!(c, StoredCommand::DecidePrCreationOffer { .. }))
        .unwrap();
    for (changed, resolution) in [
        (false, PrCreationOfferResolution::Registered),
        (true, PrCreationOfferResolution::Registered),
        (true, PrCreationOfferResolution::Revalidated),
    ] {
        let done = StoredCommandResult::PrCreationOfferDecided {
            thread_id: "thread".into(),
            repository: "owner/repo".into(),
            number: 42,
            resolution,
            review: None,
            changed,
            revision: 1,
            head_sha: "a".repeat(40),
            expires_at: 1,
        };
        let events = run(&command, Some(StoredCommandOutcome::Done(done)));
        assert_eq!(events.len(), 2 + usize::from(changed));
        if changed && resolution == PrCreationOfferResolution::Revalidated {
            assert!(matches!(
                events[1],
                KernelEvent::PrCreationOffered { number: 42, .. }
            ));
        } else if changed {
            assert!(matches!(
                events[1],
                KernelEvent::PrCreationOfferResolved { number: 42, .. }
            ));
        }
    }
}
