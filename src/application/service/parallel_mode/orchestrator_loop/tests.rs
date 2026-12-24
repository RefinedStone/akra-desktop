use super::test_support::*;
use super::{
    ParallelDispatchTurnCompleted, ParallelDispatchWorkerRequest, ParallelDispatchWorkerRunResult,
    ParallelDispatchWorkerSettlement, ParallelDispatchWorkerStreamState,
    ParallelModeDispatchExecutionContext, dispatch_parallel_queue_pool,
    emit_parallel_worker_stream_event, run_parallel_dispatch_official_completion,
    run_parallel_dispatch_worker, settle_parallel_dispatch_worker,
    sync_parallel_dispatch_worker_event,
};
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use crate::application::port::conversation_stream::ConversationStreamEvent;
use crate::application::port::outbound::parallel_agent_profile_repository_port::ParallelAgentProfileRepositoryPort;
use crate::application::port::outbound::parallel_agent_worker_port::{
    ParallelAgentWorkerPort, ParallelAgentWorkerStreamRequest,
};
use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
use crate::application::service::parallel_agent_profile::ParallelAgentProfileService;
use crate::application::service::parallel_mode::automation_guard::ParallelModeAutomationGuard;
use crate::application::service::parallel_mode::turn::ParallelModeTurnService;
use crate::application::service::parallel_mode::{
    ParallelModeOrchestratorLoopEvent, ParallelModeService,
};
use crate::application::service::planning::PlanningServices;
use crate::domain::parallel_mode::{
    ParallelModeAutomationTrigger, ParallelModeControlPlaneWorkerEventKind,
    ParallelModeSlotLeaseRequest, ParallelModeSlotLeaseState,
};
use crate::domain::turn_terminal::{
    ConversationTurnApplicationDelivery, ConversationTurnApplicationDeliveryFailure,
    ConversationTurnError, ConversationTurnTerminalOutcome, ConversationTurnTerminalReceipt,
    ConversationTurnTerminalUncertainty,
};
use anyhow::{Result, anyhow};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
mod automatic_verification;
mod continuation;
mod worker_evidence;

struct FailingParallelAgentProfileRepository;

impl ParallelAgentProfileRepositoryPort for FailingParallelAgentProfileRepository {
    fn load_profile_config_json(&self, _workspace_dir: &str) -> Result<Option<String>> {
        Err(anyhow!("profile repository rejected an unsafe path"))
    }

    fn save_profile_config_json(&self, _workspace_dir: &str, _body: &str) -> Result<()> {
        Err(anyhow!("profile repository is read-only"))
    }
}

fn test_turn_service() -> ParallelModeTurnService {
    ParallelModeTurnService::new(test_parallel_service(Arc::new(
        SqlitePlanningAuthorityAdapter::new(),
    )))
}

fn test_parallel_service(authority: Arc<SqlitePlanningAuthorityAdapter>) -> ParallelModeService {
    crate::test_utils::install_test_runtime_roots();
    ParallelModeService::new(
        authority,
        Arc::new(NoopGithubAutomationPort),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    )
}

#[test]
fn dispatch_profile_loading_propagates_repository_failure() {
    let service = test_parallel_service(Arc::new(SqlitePlanningAuthorityAdapter::new()))
        .with_parallel_agent_profile_service(ParallelAgentProfileService::new(Arc::new(
            FailingParallelAgentProfileRepository,
        )));

    let error = service
        .load_dispatch_agent_profiles("/tmp/profile-repository-failure")
        .expect_err("unsafe profile repository failure must block dispatch");

    assert!(error.contains("profile repository rejected an unsafe path"));
}

fn test_planning_services(authority: Arc<SqlitePlanningAuthorityAdapter>) -> PlanningServices {
    PlanningServices::from_ports(
        Arc::new(FilesystemPlanningWorkspaceAdapter::new()),
        authority.clone(),
        authority,
        Arc::new(NoopPlanningWorkerPort),
    )
}

#[derive(Debug, Clone, Copy)]
enum WorkerExit {
    Ok,
    Err,
    Panic,
}

#[derive(Debug)]
struct ScriptedParallelAgentWorkerPort {
    events: Mutex<Vec<ConversationStreamEvent>>,
    producer_receipt: ConversationTurnTerminalReceipt,
    exit: WorkerExit,
}

impl ScriptedParallelAgentWorkerPort {
    fn new(events: Vec<ConversationStreamEvent>, exit: WorkerExit) -> Self {
        let producer_receipt = events
            .iter()
            .find_map(|event| match event {
                ConversationStreamEvent::TurnTerminal { receipt } => Some(receipt.clone()),
                _ => None,
            })
            .unwrap_or_else(|| completed_receipt("turn-scripted", Vec::new()));
        Self {
            events: Mutex::new(events),
            producer_receipt,
            exit,
        }
    }

    fn with_producer_receipt(
        events: Vec<ConversationStreamEvent>,
        exit: WorkerExit,
        producer_receipt: ConversationTurnTerminalReceipt,
    ) -> Self {
        Self {
            events: Mutex::new(events),
            producer_receipt,
            exit,
        }
    }
}

impl ParallelAgentWorkerPort for ScriptedParallelAgentWorkerPort {
    fn run_isolated_new_thread_stream(
        &self,
        _request: ParallelAgentWorkerStreamRequest<'_>,
        event_sender: crate::application::port::conversation_stream::ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        let events = self
            .events
            .lock()
            .expect("scripted worker events mutex should not be poisoned")
            .clone();
        for event in events {
            event_sender
                .send(event)
                .expect("worker reducer should still receive scripted events");
        }
        match self.exit {
            WorkerExit::Ok => Ok(self.producer_receipt.clone()),
            WorkerExit::Err => Err(anyhow!("scripted worker port failed")),
            WorkerExit::Panic => panic!("scripted worker port panicked"),
        }
    }
}

fn scripted_thread_prepared() -> ConversationStreamEvent {
    ConversationStreamEvent::ThreadPrepared {
        thread_id: "thread-scripted".to_string(),
        title: "Scripted worker".to_string(),
        cwd: "/tmp/workspace/.akra-pool/slot-1".to_string(),
        runtime_envelope: Box::default(),
    }
}

fn run_scripted_worker(
    events: Vec<ConversationStreamEvent>,
    exit: WorkerExit,
) -> ParallelDispatchWorkerRunResult {
    run_scripted_worker_with_request(worker_request_with_secret_bodies(), events, exit)
}

fn run_scripted_worker_with_request(
    request: ParallelDispatchWorkerRequest,
    events: Vec<ConversationStreamEvent>,
    exit: WorkerExit,
) -> ParallelDispatchWorkerRunResult {
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let turn_service = ParallelModeTurnService::new(test_parallel_service(authority.clone()));
    let planning = test_planning_services(authority);
    run_parallel_dispatch_worker(
        request,
        Arc::new(ScriptedParallelAgentWorkerPort::new(events, exit)),
        turn_service,
        planning,
    )
}

fn run_scripted_worker_with_producer_receipt(
    events: Vec<ConversationStreamEvent>,
    producer_receipt: ConversationTurnTerminalReceipt,
) -> ParallelDispatchWorkerRunResult {
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let turn_service = ParallelModeTurnService::new(test_parallel_service(authority.clone()));
    let planning = test_planning_services(authority);
    run_parallel_dispatch_worker(
        worker_request_with_secret_bodies(),
        Arc::new(ScriptedParallelAgentWorkerPort::with_producer_receipt(
            events,
            WorkerExit::Ok,
            producer_receipt,
        )),
        turn_service,
        planning,
    )
}

fn with_test_event_logging<T>(action: impl FnOnce() -> T) -> T {
    use tracing_subscriber::prelude::*;

    let subscriber = tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new(format!(
            "{}=debug",
            crate::diagnostics::trace_event_log::AKRA_EVENT_TARGET
        )))
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::sink));
    tracing::subscriber::with_default(subscriber, action)
}

#[test]
fn outer_dispatch_worker_panic_emits_one_redacted_stream_failure() {
    let workspace = TempGitWorkspace::new("parallel-outer-worker-panic-settlement");
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    test_planning_services(authority.clone())
        .workspace
        .initialize_simple_workspace(workspace.path())
        .expect("planning authority should initialize");
    run_git(Path::new(workspace.path()), &["add", "."]);
    run_git(
        Path::new(workspace.path()),
        &["commit", "-qm", "initialize planning authority"],
    );
    run_git(
        Path::new(workspace.path()),
        &["push", "-q", "origin", "prerelease"],
    );
    let parallel_service = test_parallel_service(authority);
    parallel_service
        .reset_pool_on_parallel_initial_setup_report(workspace.path())
        .expect("parallel pool should initialize");
    let lease = parallel_service
        .acquire_slot_lease(
            workspace.path(),
            ParallelModeSlotLeaseRequest::from_task_identity("task-a", "Task A"),
        )
        .expect("worker slot should lease");
    let turn_service = ParallelModeTurnService::new(parallel_service.clone());
    let (tx, rx) = mpsc::channel();
    settle_parallel_dispatch_worker(
        ParallelDispatchWorkerSettlement {
            workspace_directory: workspace.path().to_string(),
            automation_epoch_id: 7,
            task_id: "task-a".to_string(),
            task_title: "Task A".to_string(),
            expected_lease: lease.clone(),
            turn_service,
            outer_tx: tx,
        },
        || panic!("SECRET-DISPATCH-PANIC"),
    );

    let event = rx
        .recv_timeout(Duration::from_secs(1))
        .expect("a panicking worker should still emit a terminal event");
    let ParallelModeOrchestratorLoopEvent::WorkerEvent(event) = event else {
        panic!("dispatch worker must emit a worker completion");
    };
    assert_eq!(event.workspace_directory, workspace.path());
    assert_eq!(event.epoch_id, 7);
    assert_eq!(event.task_id, "task-a");
    assert_eq!(
        event.kind,
        ParallelModeControlPlaneWorkerEventKind::StreamFailed
    );
    assert!(
        event
            .notices
            .iter()
            .any(|notice| notice.contains("failed unexpectedly"))
    );
    assert!(
        event
            .notices
            .iter()
            .all(|notice| !notice.contains("SECRET-DISPATCH-PANIC"))
    );
    assert!(
        matches!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected)),
        "a worker panic must settle exactly once"
    );

    let supervisor = parallel_service.build_passive_supervisor_snapshot(workspace.path(), None);
    let roster_entry = supervisor
        .roster
        .entries
        .iter()
        .find(|entry| entry.slot_id == lease.slot_id)
        .expect("the exact lease should remain inspectable after panic settlement");
    assert_eq!(roster_entry.state_label, "failed");
    assert!(
        !roster_entry.counts_as_active(),
        "panic settlement must not leave a live-looking worker"
    );
}

#[test]
fn blocked_host_commit_does_not_consume_official_refresh_order() {
    let workspace = TempGitWorkspace::new("parallel-host-commit-no-order-gap");
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let parallel_service = test_parallel_service(authority.clone());
    parallel_service
        .reset_pool_on_parallel_initial_setup_report(workspace.path())
        .expect("parallel pool should initialize");
    let lease = parallel_service
        .acquire_slot_lease(
            workspace.path(),
            ParallelModeSlotLeaseRequest::from_task_identity(
                "task-no-order-gap",
                "Do not consume refresh order",
            ),
        )
        .expect("worker slot should lease");
    parallel_service
        .mark_workspace_slot_running(&lease.worktree_path)
        .expect("worker slot should become running");
    let guard = ParallelModeAutomationGuard::default();
    guard.activate(workspace.path().to_string(), 11);
    let turn_service =
        ParallelModeTurnService::new(parallel_service.clone()).with_automation_guard(guard);
    let planning = test_planning_services(authority);
    let mut request = worker_request_with_secret_bodies();
    request.planning_workspace_directory = workspace.path().to_string();
    request.worktree_directory = lease.worktree_path.clone();
    request.automation_epoch_id = 11;
    request.expected_lease = lease.clone();
    request.handoff_task.task_id = lease.task_id.clone();
    request.handoff_task.task_title = lease.task_title.clone();

    let outcome = run_parallel_dispatch_official_completion(
        &request,
        &turn_service,
        &planning,
        &ParallelDispatchTurnCompleted::from_receipt(completed_receipt(
            "turn-no-order-gap",
            Vec::new(),
        ))
        .expect("confirmed completed receipt should build official completion input"),
        Some("completed without file changes"),
    );

    assert!(!outcome.official_completion_refresh_succeeded);
    assert!(
        outcome
            .notices
            .iter()
            .any(|notice| notice.contains("no tree changes")),
        "notices: {:?}",
        outcome.notices
    );
    assert_eq!(
        parallel_service
            .reserve_workspace_official_completion_refresh_order(&lease.worktree_path)
            .expect("first refresh order should reserve after blocked host commit"),
        Some(1),
        "blocked host commit must not leave a durable refresh-order gap"
    );
}

#[test]
fn scripted_worker_run_classifies_missing_completion_error_and_panic_paths() {
    let missing_completion = run_scripted_worker(Vec::new(), WorkerExit::Ok);
    assert_eq!(
        missing_completion.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::LaunchFailed
    );
    assert!(
        missing_completion
            .notices
            .iter()
            .any(|notice| notice.contains("without a terminal receipt event"))
    );

    let port_error = run_scripted_worker(Vec::new(), WorkerExit::Err);
    assert_eq!(
        port_error.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::LaunchFailed
    );
    assert!(
        port_error
            .notices
            .iter()
            .any(|notice| notice.contains("returned an error"))
    );

    let panic_result = run_scripted_worker(Vec::new(), WorkerExit::Panic);
    assert_eq!(
        panic_result.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::LaunchFailed
    );
    assert!(
        panic_result
            .notices
            .iter()
            .any(|notice| notice.contains("panicked"))
    );
}

#[test]
fn scripted_worker_rejects_unconfirmed_receipt_without_terminal_projection() {
    let unconfirmed = ConversationTurnTerminalReceipt::completed(
        "thread-scripted",
        "turn-sink-disconnected",
        Vec::new(),
    )
    .with_application_delivery(ConversationTurnApplicationDelivery::Unconfirmed(
        ConversationTurnApplicationDeliveryFailure::Disconnected,
    ));
    let result = run_scripted_worker_with_producer_receipt(Vec::new(), unconfirmed);

    assert_eq!(
        result.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::LaunchFailed
    );
    assert!(
        result
            .notices
            .iter()
            .any(|notice| notice.contains("without a terminal receipt event")),
        "notices: {:?}",
        result.notices
    );
}

#[test]
fn scripted_worker_run_keeps_started_failures_as_stream_failures() {
    let result = run_scripted_worker(
        vec![
            scripted_thread_prepared(),
            ConversationStreamEvent::TurnStarted {
                turn_id: "turn-started".to_string(),
                runtime_request: Box::default(),
            },
        ],
        WorkerExit::Err,
    );

    assert_eq!(
        result.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::StreamFailed
    );
    assert!(
        result
            .notices
            .iter()
            .any(|notice| notice.contains("returned an error"))
    );
}

#[test]
fn scripted_worker_rejects_non_completed_or_unconfirmed_terminal_receipts() {
    let failed_error = ConversationTurnError::new("worker failed", None::<&str>, None);
    let receipts = [
        ConversationTurnTerminalReceipt::new(
            "thread-scripted",
            "turn-interrupted",
            ConversationTurnTerminalOutcome::Interrupted,
        )
        .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed),
        ConversationTurnTerminalReceipt::new(
            "thread-scripted",
            "turn-failed",
            ConversationTurnTerminalOutcome::Failed {
                error: failed_error.clone(),
            },
        )
        .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed),
        ConversationTurnTerminalReceipt::new(
            "thread-scripted",
            "turn-unknown",
            ConversationTurnTerminalOutcome::Unknown {
                reason: ConversationTurnTerminalUncertainty::NonRetryErrorGraceExpired,
                observed_error: Some(failed_error),
            },
        )
        .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed),
        ConversationTurnTerminalReceipt::completed(
            "thread-scripted",
            "turn-unconfirmed",
            Vec::new(),
        )
        .with_application_delivery(ConversationTurnApplicationDelivery::Unconfirmed(
            ConversationTurnApplicationDeliveryFailure::DeadlineExceeded,
        )),
    ];

    for receipt in receipts {
        let result = run_scripted_worker(
            vec![
                scripted_thread_prepared(),
                ConversationStreamEvent::TurnStarted {
                    turn_id: receipt.turn_id.clone(),
                    runtime_request: Box::default(),
                },
                ConversationStreamEvent::TurnTerminal {
                    receipt: receipt.clone(),
                },
            ],
            WorkerExit::Ok,
        );

        assert_eq!(
            result.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::StreamFailed
        );
        assert!(
            result
                .notices
                .iter()
                .any(|notice| notice.contains("not confirmed completed")),
            "notices: {:?}",
            result.notices
        );
    }
}

#[test]
fn scripted_worker_rejects_mismatched_event_and_producer_receipts() {
    let observed = completed_receipt("turn-observed", Vec::new());
    let result = run_scripted_worker_with_producer_receipt(
        vec![
            scripted_thread_prepared(),
            ConversationStreamEvent::TurnStarted {
                turn_id: observed.turn_id.clone(),
                runtime_request: Box::default(),
            },
            ConversationStreamEvent::TurnTerminal { receipt: observed },
        ],
        completed_receipt("turn-returned", Vec::new()),
    );

    assert_eq!(
        result.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::StreamFailed
    );
    assert!(
        result
            .notices
            .iter()
            .any(|notice| notice.contains("did not match the producer")),
        "notices: {:?}",
        result.notices
    );
}

#[test]
fn scripted_worker_rejects_terminal_receipt_with_mismatched_stream_identity() {
    let receipt = completed_receipt("turn-identity", Vec::new());
    let result = run_scripted_worker(
        vec![
            ConversationStreamEvent::ThreadPrepared {
                thread_id: "thread-other".to_string(),
                title: "Prepared slot".to_string(),
                cwd: "/tmp/workspace/.akra-pool/slot-1".to_string(),
                runtime_envelope: Box::default(),
            },
            ConversationStreamEvent::TurnStarted {
                turn_id: "turn-other".to_string(),
                runtime_request: Box::default(),
            },
            ConversationStreamEvent::TurnTerminal { receipt },
        ],
        WorkerExit::Ok,
    );

    assert_eq!(
        result.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::StreamFailed
    );
    assert!(
        result
            .notices
            .iter()
            .any(|notice| notice.contains("did not match prepared/started identity")),
        "notices: {:?}",
        result.notices
    );
}

#[test]
fn retrying_event_does_not_stop_before_the_terminal_receipt() {
    let receipt = completed_receipt("turn-after-retry", Vec::new());
    let result = run_scripted_worker(
        vec![
            ConversationStreamEvent::ThreadPrepared {
                thread_id: receipt.thread_id.clone(),
                title: "Prepared slot".to_string(),
                cwd: "/tmp/workspace/.akra-pool/slot-1".to_string(),
                runtime_envelope: Box::default(),
            },
            ConversationStreamEvent::TurnStarted {
                turn_id: receipt.turn_id.clone(),
                runtime_request: Box::default(),
            },
            ConversationStreamEvent::TurnRetrying {
                thread_id: receipt.thread_id.clone(),
                turn_id: receipt.turn_id.clone(),
                error: ConversationTurnError::new(
                    "temporary stream disconnect",
                    None::<&str>,
                    None,
                ),
            },
            ConversationStreamEvent::TurnTerminal {
                receipt: receipt.clone(),
            },
        ],
        WorkerExit::Ok,
    );

    assert!(
        result
            .notices
            .iter()
            .all(|notice| !notice.contains("without a terminal receipt")),
        "notices: {:?}",
        result.notices
    );
}

#[test]
fn a_dispatched_worker_starts_no_turn_after_its_epoch_closed() {
    // K3-5 review: a worker spawned before the kernel stopped must not start a slot turn.
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let turn_service = ParallelModeTurnService::new(test_parallel_service(authority.clone()))
            .with_automation_guard(
                crate::application::service::parallel_mode::automation_guard::ParallelModeAutomationGuard::default(),
            );
    let result = run_parallel_dispatch_worker(
        worker_request_with_secret_bodies(),
        Arc::new(ScriptedParallelAgentWorkerPort::new(
            vec![scripted_thread_prepared()],
            WorkerExit::Panic,
        )),
        turn_service,
        test_planning_services(authority),
    );

    assert_eq!(
        result.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::LaunchFailed
    );
    assert!(
        result
            .notices
            .iter()
            .any(|notice| notice.contains("epoch closed before worker launch")),
        "the worker port must not run: {:?}",
        result.notices
    );
}

#[test]
fn a_late_worker_does_not_release_a_slot_that_a_new_epoch_leased_again() {
    // K3-5 review: the worker's lease is gone and a new generation leased the same slot.
    let workspace = TempGitWorkspace::new("parallel-late-worker-lease-fence");
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    test_planning_services(authority.clone())
        .workspace
        .initialize_simple_workspace(workspace.path())
        .expect("planning authority should initialize");
    run_git(Path::new(workspace.path()), &["add", "."]);
    run_git(
        Path::new(workspace.path()),
        &["commit", "-qm", "initialize planning authority"],
    );
    run_git(
        Path::new(workspace.path()),
        &["push", "-q", "origin", "prerelease"],
    );
    let parallel_service = test_parallel_service(authority.clone());
    parallel_service
        .reset_pool_on_parallel_initial_setup_report(workspace.path())
        .expect("parallel pool should initialize");
    let late_lease = parallel_service
        .acquire_slot_lease(
            workspace.path(),
            ParallelModeSlotLeaseRequest::from_task_identity("task-a", "Task A"),
        )
        .expect("the late worker's slot should lease");
    parallel_service
        .release_workspace_slot_lease_after_failed_start_for_lease(&late_lease)
        .expect("the first generation should release")
        .expect("the first generation should exist");
    let current_lease = parallel_service
        .acquire_slot_lease(
            workspace.path(),
            ParallelModeSlotLeaseRequest::from_task_identity("task-b", "Task B"),
        )
        .expect("a new epoch leases the same slot again");
    assert_eq!(late_lease.slot_id, current_lease.slot_id);
    let mut request = worker_request_with_secret_bodies();
    request.planning_workspace_directory = workspace.path().to_string();
    request.worktree_directory = late_lease.worktree_path.clone();
    request.expected_lease = late_lease;
    let turn_service = ParallelModeTurnService::new(parallel_service).with_automation_guard(
            crate::application::service::parallel_mode::automation_guard::ParallelModeAutomationGuard::default(),
        );

    let result = run_parallel_dispatch_worker(
        request,
        Arc::new(ScriptedParallelAgentWorkerPort::new(
            vec![scripted_thread_prepared()],
            WorkerExit::Panic,
        )),
        turn_service,
        test_planning_services(authority),
    );

    assert_eq!(
        result.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::LaunchFailed
    );
    let projection = SqlitePlanningAuthorityAdapter::load_runtime_projections(workspace.path())
        .expect("the runtime projection should load");
    assert_eq!(
        projection.slot_leases.get(&current_lease.slot_id),
        Some(&current_lease),
        "the late worker must not release the new generation"
    );
}

#[test]
fn scripted_worker_run_skips_official_completion_without_running_slot_lease() {
    let result = run_scripted_worker(
        vec![
            ConversationStreamEvent::ThreadPrepared {
                thread_id: "thread-scripted".to_string(),
                title: "Prepared slot".to_string(),
                cwd: "/tmp/workspace/.akra-pool/slot-1".to_string(),
                runtime_envelope: Box::default(),
            },
            ConversationStreamEvent::TurnStarted {
                turn_id: "turn-lease-missing".to_string(),
                runtime_request: Box::default(),
            },
            ConversationStreamEvent::AgentMessageCompleted {
                item_id: "item-final".to_string(),
                phase: Some("final_answer".to_string()),
                text: "done".to_string(),
            },
            ConversationStreamEvent::TurnTerminal {
                receipt: completed_receipt("turn-lease-missing", Vec::new()),
            },
        ],
        WorkerExit::Ok,
    );

    assert_eq!(
        result.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::StreamFailed
    );
    assert!(
        result
            .notices
            .iter()
            .any(|notice| notice.contains("host-owned parallel worker commit failed")),
        "notices: {:?}",
        result.notices
    );
}

#[test]
fn scripted_worker_run_reports_no_running_slot_for_git_workspace_without_lease() {
    let workspace = TempGitWorkspace::new("parallel-no-running-slot");
    let mut request = worker_request_with_secret_bodies();
    request.planning_workspace_directory = workspace.path().to_string();
    request.worktree_directory = workspace.path().to_string();
    request.expected_lease.worktree_path = workspace.path().to_string();

    let result = run_scripted_worker_with_request(
        request,
        vec![
            ConversationStreamEvent::ThreadPrepared {
                thread_id: "thread-scripted".to_string(),
                title: "Prepared slot".to_string(),
                cwd: workspace.path().to_string(),
                runtime_envelope: Box::default(),
            },
            ConversationStreamEvent::TurnStarted {
                turn_id: "turn-no-lease".to_string(),
                runtime_request: Box::default(),
            },
            ConversationStreamEvent::TurnTerminal {
                receipt: completed_receipt("turn-no-lease", Vec::new()),
            },
        ],
        WorkerExit::Ok,
    );

    assert_eq!(
        result.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::StreamFailed
    );
    assert!(
        result
            .notices
            .iter()
            .any(|notice| notice.contains("host-owned parallel worker commit failed")),
        "notices: {:?}",
        result.notices
    );
}

#[test]
fn scripted_worker_run_traces_stream_event_shapes_when_logging_is_enabled() {
    let result = with_test_event_logging(|| {
        run_scripted_worker(
            vec![
                ConversationStreamEvent::ThreadPrepared {
                    thread_id: "thread-prepared".to_string(),
                    title: "Prepared slot".to_string(),
                    cwd: "/tmp/workspace/.akra-pool/slot-1".to_string(),
                    runtime_envelope: Box::default(),
                },
                ConversationStreamEvent::TurnStarted {
                    turn_id: "turn-started".to_string(),
                    runtime_request: Box::default(),
                },
                ConversationStreamEvent::AgentMessageCompleted {
                    item_id: "item-final".to_string(),
                    phase: Some("final_answer".to_string()),
                    text: "final stream reply".to_string(),
                },
                ConversationStreamEvent::Failed {
                    message: "stream terminal failure".to_string(),
                },
            ],
            WorkerExit::Ok,
        )
    });

    assert_eq!(
        result.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::StreamFailed
    );

    emit_parallel_worker_stream_event(
        &worker_request_with_secret_bodies(),
        &ConversationStreamEvent::StatusUpdated {
            text: "status events are intentionally not traced here".to_string(),
        },
    );
}

#[test]
fn dispatch_pool_reports_plan_build_error_before_worker_launch() {
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let service = test_parallel_service(authority.clone());
    let planning = test_planning_services(authority);
    let projection = planning
        .runtime
        .load_runtime_projection_or_invalid("/tmp/akra-not-a-git-repository");
    let (event_sender, _event_receiver) = mpsc::channel();

    let outcome = with_test_event_logging(|| {
        dispatch_parallel_queue_pool(
            &service,
            ParallelModeDispatchExecutionContext {
                workspace_directory: "/tmp/akra-not-a-git-repository",
                planning_projection: &projection,
                worker_port: Arc::new(ScriptedParallelAgentWorkerPort::new(
                    Vec::new(),
                    WorkerExit::Ok,
                )),
                turn_service: ParallelModeTurnService::new(service.clone()),
                planning,
                event_sender,
                trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
                epoch_id: 99,
            },
        )
    });

    let blocked_reason = outcome
        .blocked_reason
        .as_deref()
        .expect("an invalid workspace must block before worker launch");
    assert!(!blocked_reason.is_empty());
    assert!(
        outcome.launched_task_ids.is_empty(),
        "plan-build failure must not launch a worker"
    );
}

#[test]
fn scripted_worker_port_error_after_terminal_blocks_official_completion() {
    let result = with_test_event_logging(|| {
        run_scripted_worker(
            vec![
                scripted_thread_prepared(),
                ConversationStreamEvent::TurnStarted {
                    turn_id: "turn-completed-before-port-error".to_string(),
                    runtime_request: Box::default(),
                },
                ConversationStreamEvent::AgentMessageCompleted {
                    item_id: "item-final".to_string(),
                    phase: Some("final_answer".to_string()),
                    text: "done before port error".to_string(),
                },
                ConversationStreamEvent::TurnTerminal {
                    receipt: completed_receipt(
                        "turn-completed-before-port-error",
                        vec![".akra/planning/result.md".to_string()],
                    ),
                },
            ],
            WorkerExit::Err,
        )
    });

    assert_eq!(
        result.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::StreamFailed
    );
    assert!(
        result
            .notices
            .iter()
            .any(|notice| notice.contains("returned an error")),
        "notices: {:?}",
        result.notices
    );
    assert!(
        result
            .notices
            .iter()
            .all(|notice| !notice.contains("host-owned parallel worker commit failed")),
        "notices: {:?}",
        result.notices
    );
}

#[test]
fn sync_worker_event_updates_reply_completion_and_failure_state() {
    let turn_service = test_turn_service();
    let request = worker_request_with_secret_bodies();
    let mut stream_state = ParallelDispatchWorkerStreamState::default();
    let mut runtime_envelope =
        crate::domain::conversation_runtime_envelope::ConversationRuntimeEnvelope::unobserved();
    runtime_envelope.applied.model =
        crate::domain::conversation_runtime_envelope::ConversationRuntimeObservedValue::Observed(
            "parallel-applied".to_string(),
        );

    sync_parallel_dispatch_worker_event(
        &turn_service,
        &request,
        &ConversationStreamEvent::ThreadPrepared {
            thread_id: "thread-scripted".to_string(),
            title: "Parallel worker".to_string(),
            cwd: request.expected_lease.worktree_path.clone(),
            runtime_envelope: Box::new(runtime_envelope),
        },
        &mut stream_state,
    );
    sync_parallel_dispatch_worker_event(
            &turn_service,
            &request,
            &ConversationStreamEvent::TurnStarted {
                turn_id: "turn-1".to_string(),
                runtime_request: Box::new(
                    crate::domain::conversation_runtime_envelope::ConversationRuntimeConfigurationRequest {
                        model: crate::domain::conversation_runtime_envelope::ConversationRuntimeRequestedValue::Value(
                            "parallel-requested".to_string(),
                        ),
                        ..Default::default()
                    },
                ),
            },
            &mut stream_state,
        );

    assert!(
        sync_parallel_dispatch_worker_event(
            &turn_service,
            &request,
            &ConversationStreamEvent::AgentMessageCompleted {
                item_id: "blank".to_string(),
                phase: None,
                text: "   ".to_string(),
            },
            &mut stream_state,
        )
        .is_empty()
    );
    assert_eq!(stream_state.latest_main_reply, None);

    sync_parallel_dispatch_worker_event(
        &turn_service,
        &request,
        &ConversationStreamEvent::AgentMessageCompleted {
            item_id: "final".to_string(),
            phase: Some("final_answer".to_string()),
            text: "  final reply  ".to_string(),
        },
        &mut stream_state,
    );
    assert_eq!(
        stream_state.latest_main_reply.as_deref(),
        Some("final reply")
    );

    sync_parallel_dispatch_worker_event(
        &turn_service,
        &request,
        &ConversationStreamEvent::TurnTerminal {
            receipt: completed_receipt("turn-1", vec!["docs/plan/result-output.md".to_string()]),
        },
        &mut stream_state,
    );
    let turn_completed = stream_state
        .turn_completed
        .as_ref()
        .expect("turn completed should be captured");
    assert_eq!(turn_completed.receipt.turn_id, "turn-1");
    let runtime_envelope = stream_state
        .runtime_projection
        .runtime_envelope
        .as_ref()
        .expect("parallel stream state should retain runtime envelope");
    assert_eq!(
        runtime_envelope.applied.model,
        crate::domain::conversation_runtime_envelope::ConversationRuntimeObservedValue::Observed(
            "parallel-applied".to_string()
        )
    );
    assert_eq!(
        runtime_envelope
            .turn_request
            .as_ref()
            .and_then(|request| request.model.as_value())
            .map(String::as_str),
        Some("parallel-requested")
    );
    assert_eq!(
        turn_completed
            .receipt
            .observations
            .changed_planning_file_paths,
        vec!["docs/plan/result-output.md".to_string()]
    );

    let mut failed_before_start = ParallelDispatchWorkerStreamState::default();
    sync_parallel_dispatch_worker_event(
        &turn_service,
        &request,
        &ConversationStreamEvent::Failed {
            message: "startup failed".to_string(),
        },
        &mut failed_before_start,
    );
    assert!(failed_before_start.saw_failed_event);
    assert!(failed_before_start.saw_failed_before_turn_started);

    let mut failed_after_start = ParallelDispatchWorkerStreamState::default();
    sync_parallel_dispatch_worker_event(
        &turn_service,
        &request,
        &ConversationStreamEvent::ThreadPrepared {
            thread_id: "thread-scripted".to_string(),
            title: "Parallel worker".to_string(),
            cwd: request.expected_lease.worktree_path.clone(),
            runtime_envelope: Box::default(),
        },
        &mut failed_after_start,
    );
    sync_parallel_dispatch_worker_event(
        &turn_service,
        &request,
        &ConversationStreamEvent::TurnStarted {
            turn_id: "turn-2".to_string(),
            runtime_request: Box::default(),
        },
        &mut failed_after_start,
    );
    sync_parallel_dispatch_worker_event(
        &turn_service,
        &request,
        &ConversationStreamEvent::Failed {
            message: "runtime failed".to_string(),
        },
        &mut failed_after_start,
    );
    assert!(failed_after_start.saw_turn_started);
    assert!(failed_after_start.saw_failed_event);
    assert!(!failed_after_start.saw_failed_before_turn_started);
}

#[test]
fn sync_worker_event_rejects_applied_cwd_outside_the_leased_worktree() {
    let turn_service = test_turn_service();
    let request = worker_request_with_secret_bodies();
    let mut stream_state = ParallelDispatchWorkerStreamState::default();

    let notices = sync_parallel_dispatch_worker_event(
        &turn_service,
        &request,
        &ConversationStreamEvent::ThreadPrepared {
            thread_id: "thread-wrong-cwd".to_string(),
            title: "Wrong workspace".to_string(),
            cwd: "/tmp/not-the-leased-worktree".to_string(),
            runtime_envelope: Box::default(),
        },
        &mut stream_state,
    );

    assert!(stream_state.saw_failed_event);
    assert!(stream_state.saw_failed_before_turn_started);
    assert!(stream_state.prepared_thread_id.is_none());
    assert!(stream_state.runtime_projection.runtime_envelope.is_none());
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains("applied cwd did not match"))
    );
}
