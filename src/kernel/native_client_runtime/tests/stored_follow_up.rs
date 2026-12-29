use super::*;
use crate::application::port::inbound::stored_command_port::task_evidence::PrepareTaskEvidenceRequest;
use std::sync::atomic::{AtomicUsize, Ordering};

struct FailingExecutor;
impl StoredCommandPort for FailingExecutor {
    fn execute(&self, _: StoredCommand) -> anyhow::Result<StoredCommandOutcome> {
        anyhow::bail!("injected failure after possible commit")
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

#[test]
fn stored_commands_run_only_their_own_recovery_even_after_an_executor_error() {
    use StoredCommand::*;
    let cases = [
        (
            SetIssueAutomationMode {
                mode: IssueCollectionMode::Off,
            },
            StoredFollowUp::Issue,
        ),
        (
            SetIssueBindingPaused {
                command_id: "pause".into(),
                binding_id: "b".into(),
                paused: true,
                expected_revision: 1,
            },
            StoredFollowUp::BindingPause,
        ),
        (
            PrepareEvidence {
                request: PrepareTaskEvidenceRequest {
                    request_id: "p".into(),
                    task_id: "t".into(),
                    criterion_id: "c".into(),
                    scope_id: "s".into(),
                    expected_acceptance_revision: 1,
                },
            },
            StoredFollowUp::Evidence,
        ),
        (ExportPlanningFiles, StoredFollowUp::RefreshPlanning),
        (
            DecidePrCreationOffer {
                repository: "owner/repo".into(),
                number: 1,
                revision: 1,
                decision: crate::domain::pr_creation_offer::OfferDecision::IgnoreOnce,
                evidence: None,
            },
            StoredFollowUp::PrCreation,
        ),
    ];
    for (command, expected) in cases {
        let (mut runtime, _) = recording_runtime_for_test();
        let calls = Arc::new(AtomicUsize::new(0));
        runtime.attach_feature(Box::new(CountCatchUp(calls.clone())));
        calls.store(0, Ordering::SeqCst);
        runtime.attach_stored_commands(Arc::new(FailingExecutor), "/workspace");
        runtime.issue_automation_keepalive.set(true);
        let ClientCommandDispatch::Ran {
            outcome,
            stored: Some(StoredCommandEnd::Failed(_)),
            ..
        } = runtime.dispatch_stored_command(command, None, None, None)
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
    }
}
