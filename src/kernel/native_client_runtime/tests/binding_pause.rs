use std::sync::atomic::Ordering;

use super::*;
use crate::adapter::outbound::db::SqliteIssueAutomationStoreAdapter;
use crate::application::port::outbound::issue_automation_policy_source_port::IssueAutomationPolicySourcePort;
use crate::application::port::outbound::issue_automation_store_port::IssueAutomationStorePort;
use crate::application::port::outbound::issue_work_execution_port::{
    IssueWorkExecutionPort, IssueWorkExecutionSnapshot, IssueWorkPermitRequest,
};
use crate::application::service::issue_automation_policy::IssueAutomationPolicyService;
use crate::application::service::issue_binding_admission::IssueBindingAdmission;
use crate::application::service::issue_binding_pause::IssueBindingPauseService;
use crate::domain::issue_automation::binding_pause::{
    IssueBindingPauseCompletion, IssueBindingPauseIntent,
};
use crate::domain::issue_automation::coordinator::IssueWorkOrder;
use crate::domain::issue_automation::{IssueAutomationBinding, IssueAutomationBindingId};
use crate::domain::issue_work::{IssueProjectScope, IssueProvider};

struct NoPolicy;
impl IssueAutomationPolicySourcePort for NoPolicy {
    fn load_user_policy_toml(&self) -> anyhow::Result<Option<String>> {
        anyhow::bail!("policy unavailable")
    }
    fn load_project_policy_toml(&self, _: &str) -> anyhow::Result<Option<String>> {
        anyhow::bail!("policy unavailable")
    }
}
struct NoExecution;
impl IssueWorkExecutionPort for NoExecution {
    fn snapshot(&self, _: &str, _: &str) -> anyhow::Result<IssueWorkExecutionSnapshot> {
        panic!("no work in the TUI fixture")
    }
    fn submit(&self, _: &str, _: &IssueWorkOrder) -> anyhow::Result<Vec<String>> {
        panic!("TUI attachment cannot start work")
    }
    fn grant(&self, _: &str, _: &IssueWorkPermitRequest) -> anyhow::Result<()> {
        panic!("TUI attachment cannot grant work")
    }
    fn revoke(&self, _: &str, _: &str) -> anyhow::Result<()> {
        panic!("no work in the TUI fixture")
    }
}
#[derive(Default)]
struct Log(std::sync::Mutex<Vec<RecordedKernelEvent>>);
impl KernelEventLogPort for Log {
    fn append_kernel_events(&self, _: &str, records: &[RecordedKernelEvent]) -> anyhow::Result<()> {
        self.0.lock().unwrap().extend_from_slice(records);
        Ok(())
    }
    fn load_kernel_events(&self, _: &str, kinds: &[&str]) -> anyhow::Result<Vec<KernelEvent>> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|record| kinds.contains(&record.event.kind()))
            .map(|record| record.event.clone())
            .collect())
    }
}

#[test]
fn the_runtime_keeps_a_known_open_binding_until_it_is_dropped_without_an_issue_observer() {
    let root = crate::test_utils::platform_safe_temp_dir()
        .join(format!("pause-tui-{:016x}", rand::random::<u64>()));
    crate::private_directory::ensure_private_directory(&root).unwrap();
    let workspace = root.to_string_lossy().into_owned();
    let runtime_dir = root.join("runtime");
    crate::private_directory::ensure_private_directory(&runtime_dir).unwrap();
    let store_runtime_dir = runtime_dir.clone();
    let store = Arc::new(SqliteIssueAutomationStoreAdapter::new(move |_| {
        Ok(store_runtime_dir.clone())
    }));
    let ids: Vec<_> = ["open", "paused", "pending"]
        .into_iter()
        .map(|id| IssueAutomationBindingId::new(id).unwrap())
        .collect();
    for id in &ids {
        store
            .insert_binding(
                &workspace,
                &IssueAutomationBinding::new(
                    id.clone(),
                    IssueProvider::GitHub,
                    "github.com",
                    format!("R_{id}"),
                    IssueProjectScope {
                        workspace_dir: workspace.clone(),
                    },
                )
                .unwrap(),
            )
            .unwrap();
    }
    for (index, id) in ids.iter().enumerate().skip(1) {
        let intent = IssueBindingPauseIntent {
            command_id: format!("pause-{id}"),
            binding_id: id.clone(),
            paused: true,
            expected_revision: 0,
            resume_basis: None,
        };
        store
            .begin_issue_binding_pause(&workspace, &intent)
            .unwrap();
        if index == 1 {
            store
                .finish_issue_binding_pause(&workspace, &intent, IssueBindingPauseCompletion::Apply)
                .unwrap();
        }
    }
    let admission = Arc::new(IssueBindingAdmission::new());
    let service = Arc::new(IssueBindingPauseService::new(
        workspace.clone(),
        store.clone(),
        IssueAutomationPolicyService::new(Arc::new(NoPolicy)),
        Arc::new(NoExecution),
        admission.clone(),
    ));
    service.recover_before_runtime().unwrap();
    let planning = test_planning_services(Arc::new(FilesystemPlanningWorkspaceAdapter::new()));
    let parallel = ParallelModeControlPlaneComposition::new(
        crate::test_utils::kernel_services::test_parallel_mode_service().with_issue_binding_admission(admission.clone(), store.clone()),
        planning, Arc::new(crate::application::port::outbound::parallel_agent_worker_port::NoopParallelAgentWorkerPort),
    );
    let port = Arc::new(RecordingTurnRuntimePort::default());
    let application = NativeTuiApplicationComposition::from_services(
        StartupService::new(port.clone()),
        SessionService::new(port.clone()),
        ConversationService::new(port.clone()),
        parallel,
    );
    let mut bound = application
        .with_issue_binding_pause(
            service.clone(),
            admission.clone(),
            workspace.clone(),
            Arc::new(Log::default()),
        )
        .bind_client_runtime();
    assert!(bound.client_runtime.issue_observer.is_none());
    assert!(Arc::ptr_eq(
        bound.client_runtime.binding_admission.as_ref().unwrap(),
        &admission
    ));
    let open = admission.capture(&ids[0]).unwrap();
    let active = admission.acquire(&ids[0], open).unwrap();
    assert!(admission.capture(&ids[1]).is_err());
    assert!(admission.capture(&ids[2]).is_err());
    assert!(
        admission
            .capture(&IssueAutomationBindingId::new("unknown").unwrap())
            .is_err()
    );
    assert!(bound.client_runtime.has_remaining_work());
    let _ = bound
        .client_runtime
        .dispatch_client_event(NativeClientEvent::core(CoreInput::Command(
            AppCommand::SetAutoFollowMaxTurns { value: 2 },
        )));
    assert!(port.turns.lock().unwrap().is_empty());
    assert_eq!(
        bound
            .client_runtime
            .snapshot()
            .conversation_runtime
            .auto_follow
            .max_auto_turns,
        2,
        "ordinary input remains available without an issue observer"
    );
    assert!(
        active.validate().is_ok(),
        "ordinary runtime input cannot close another open binding"
    );
    drop(bound);
    assert!(
        active.validate().is_err(),
        "dropping the runtime closes the shared owner even while a guard survives"
    );
    drop(active);
    assert!(service.state(&ids[1]).unwrap().paused);
    drop(service);
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

fn tui_application_for_verification_test() -> NativeTuiApplicationComposition {
    let planning = test_planning_services(Arc::new(FilesystemPlanningWorkspaceAdapter::new()));
    let parallel = ParallelModeControlPlaneComposition::new(
        crate::test_utils::kernel_services::test_parallel_mode_service(),
        planning,
        Arc::new(crate::application::port::outbound::parallel_agent_worker_port::NoopParallelAgentWorkerPort),
    );
    let port = Arc::new(RecordingTurnRuntimePort::default());
    NativeTuiApplicationComposition::from_services(
        StartupService::new(port.clone()),
        SessionService::new(port.clone()),
        ConversationService::new(port),
        parallel,
    )
}

#[test]
fn tui_kernel_owner_binds_host_verification_to_the_parallel_completion_handle() {
    // #2814: the TUI passed an unbound handle, so a completion with a recipe was always held.
    let fixture = crate::application::service::task_verification::test_support::Fixture::new();
    let handle = TaskVerificationHandle::default();
    let parallel_clone = handle.clone();
    let service = fixture.service.clone();
    let bound = tui_application_for_verification_test()
        .with_task_verification(handle, fixture.evidence.clone(), move |_wake| Ok(service))
        .bind_client_runtime();

    assert!(bound.client_runtime.has_feature("task_verification"));
    assert_eq!(fixture.repository.recoveries.load(Ordering::SeqCst), 1);
    let other = crate::application::service::task_verification::test_support::Fixture::new();
    other
        .service
        .initialize_live_owner("2026-11-23T12:00:00Z")
        .unwrap();
    assert!(parallel_clone.attach(&other.service).is_err());
    parallel_clone.attach(&fixture.service).unwrap();
}

#[test]
fn tui_without_a_verification_owner_stays_fail_closed() {
    let fixture = crate::application::service::task_verification::test_support::Fixture::new();
    let handle = TaskVerificationHandle::default();
    let parallel_clone = handle.clone();
    let bound = tui_application_for_verification_test()
        .with_task_verification(handle, fixture.evidence.clone(), |_wake| {
            anyhow::bail!("private owner is unavailable")
        })
        .bind_client_runtime();
    assert!(!bound.client_runtime.has_feature("task_verification"));

    // No owner was bound: a later live owner can still claim the shared handle.
    fixture
        .service
        .initialize_live_owner("2026-11-23T12:00:00Z")
        .unwrap();
    parallel_clone.attach(&fixture.service).unwrap();
}

#[test]
fn tui_verification_completion_publishes_and_acknowledges_its_outbox() {
    let fixture = crate::application::service::task_verification::test_support::Fixture::new();
    let log = Arc::new(crate::kernel::task_evidence_outbox::tests::Log::default());
    let service = fixture.service.clone();
    let mut bound = tui_application_for_verification_test()
        .with_task_verification(
            TaskVerificationHandle::default(),
            fixture.evidence.clone(),
            move |_wake| Ok(service),
        )
        .bind_client_runtime();
    let runtime = &mut bound.client_runtime;
    runtime.attach_kernel_event_log(log.clone(), "/repo");

    let claim = fixture.start();
    fixture.deliver_executed(&claim);
    let finished = fixture.service.next_deadline().unwrap();
    runtime.run_host_cycle(finished, Duration::ZERO, 32);

    assert!(!fixture.service.has_pending());
    assert_eq!(
        log.load_kernel_events("/repo", &["task_verification_finished"])
            .unwrap()
            .len(),
        1,
        "TUI verification completion must reach the kernel event log",
    );
    assert!(fixture.repository.outbox.lock().unwrap().is_empty());
    assert_eq!(
        fixture.repository.acknowledgements.load(Ordering::SeqCst),
        1
    );
    assert_eq!(fixture.spawn_calls.load(Ordering::SeqCst), 1);

    runtime.run_host_cycle(finished + Duration::from_secs(2), Duration::ZERO, 32);
    assert_eq!(
        log.load_kernel_events("/repo", &["task_verification_finished"])
            .unwrap()
            .len(),
        1,
    );
    assert_eq!(
        fixture.repository.acknowledgements.load(Ordering::SeqCst),
        1
    );
}
