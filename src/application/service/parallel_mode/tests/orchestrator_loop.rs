use super::*;
use crate::adapter::outbound::filesystem::{
    FilesystemParallelAgentProfileRepositoryAdapter, FilesystemPlanningWorkspaceAdapter,
};
use crate::application::port::conversation_stream::ConversationStreamEvent;
use crate::application::port::outbound::parallel_agent_worker_port::{
    ParallelAgentWorkerPort, ParallelAgentWorkerStreamRequest,
};
use crate::application::port::outbound::parallel_mode_runtime_event_log_port::{
    ParallelModeRuntimeEventLogPort, ParallelModeRuntimeEventLogRequest,
};
use crate::application::port::outbound::planning_authority_port::{
    PlanningAuthorityDistributorQueueRecord, PlanningAuthorityOfficialRefreshClaimStatus,
    PlanningAuthorityOfficialRefreshRecoveryStatus, PlanningAuthorityPort,
    PlanningAuthorityRuntimeProjectionSnapshot, PlanningWorkerContinuationRequest,
    PlanningWorkerQuestionIdentity,
};
use crate::application::port::outbound::planning_worker_port::{
    NoopPlanningWorkerPort, PlanningWorkerPort, PlanningWorkerRequest, PlanningWorkerResponse,
    test_planning_worker_runtime_envelope,
};
use crate::application::service::parallel_agent_profile::ParallelAgentProfileService;
use crate::application::service::parallel_mode::automation_guard::ParallelModeAutomationGuard;
use crate::application::service::parallel_mode::orchestrator_loop::test_support::worker_request_with_secret_bodies;
use crate::application::service::parallel_mode::orchestrator_loop::{
    ParallelDispatchWorkerRequest, run_parallel_dispatch_worker,
};
use crate::application::service::parallel_mode::turn::ParallelModeTurnService;
use crate::application::service::parallel_mode::{
    ParallelModeDispatchOrchestratorTickRequest, ParallelModeOrchestratorLoopEvent,
};
use crate::application::service::planning::{PlanningServices, PlanningTaskIntakeRequest};
use crate::diagnostics::trace_event_log::AKRA_EVENT_TARGET;
use crate::domain::parallel_agent_profile::{ParallelAgentProfile, ParallelAgentProfileConfig};
use crate::domain::parallel_mode::{
    ParallelModeAgentSessionDetailSnapshot, ParallelModeAutomationTrigger,
    ParallelModeControlPlaneWorkerEventKind, ParallelModeDispatchCommandSnapshot,
    ParallelModeDispatchCommandState, ParallelModePoolResetReport, ParallelModeRuntimeEvent,
    ParallelModeRuntimeEventsSnapshot, ParallelModeSlotLeaseRequest, ParallelModeSlotLeaseSnapshot,
    ParallelModeTaskDispatchBlockSnapshot,
};
use crate::domain::planning::{PlanningAuthorityLocation, PlanningAuthorityShadowStoreInspection};
use crate::domain::turn_terminal::{
    ConversationTurnApplicationDelivery, ConversationTurnApplicationDeliveryFailure,
    ConversationTurnTerminalReceipt,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Condvar, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::prelude::*;

mod handed_work;

// The completion tests exercise a real Git worktree delivery path.  It is
// intentionally asynchronous and can legitimately spend more than five
// seconds in host Git on a loaded development filesystem; keep the bound
// finite while leaving enough room for that reviewed integration work.
const WORKER_FINALIZATION_TIMEOUT: Duration = Duration::from_secs(20);
// Failure guard only: launch waits return as soon as the fake worker signals entry.
const WORKER_LAUNCH_TIMEOUT: Duration = Duration::from_secs(20);

fn with_akra_event_trace<T>(body: impl FnOnce() -> T) -> T {
    let subscriber = tracing_subscriber::registry()
        .with(EnvFilter::new(format!("{AKRA_EVENT_TARGET}=debug")))
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::sink));
    tracing::subscriber::with_default(subscriber, body)
}

#[derive(Debug, Default)]
struct CountingParallelAgentWorkerPort {
    launch_count: AtomicUsize,
    launch_signal: (Mutex<()>, Condvar),
}

impl CountingParallelAgentWorkerPort {
    fn launch_count(&self) -> usize {
        self.launch_count.load(Ordering::SeqCst)
    }

    fn wait_for_launches(&self, count: usize) -> bool {
        let (gate, notification) = &self.launch_signal;
        let locked = gate
            .lock()
            .expect("worker launch mutex should not be poisoned");
        let (_guard, _result) = notification
            .wait_timeout_while(locked, WORKER_LAUNCH_TIMEOUT, |_| {
                self.launch_count() < count
            })
            .expect("worker launch notification should not be poisoned");
        self.launch_count() >= count
    }
}

impl ParallelAgentWorkerPort for CountingParallelAgentWorkerPort {
    fn run_isolated_new_thread_stream(
        &self,
        _request: ParallelAgentWorkerStreamRequest<'_>,
        event_sender: crate::application::port::conversation_stream::ConversationStreamSender,
    ) -> anyhow::Result<ConversationTurnTerminalReceipt> {
        // Update under the same mutex that guards the wait predicate to
        // prevent a lost notification between check and Condvar sleep.
        {
            let _guard = self
                .launch_signal
                .0
                .lock()
                .expect("worker launch mutex should not be poisoned");
            self.launch_count.fetch_add(1, Ordering::SeqCst);
            self.launch_signal.1.notify_all();
        }
        let _ = event_sender.send(ConversationStreamEvent::Failed {
            message: "test worker stops after launch".to_string(),
        });
        Err(anyhow::anyhow!("test worker stops after launch"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CapturedParallelWorkerLaunch {
    cwd: String,
    service_name: String,
    prompt: String,
}

#[derive(Debug)]
struct HoldingParallelAgentWorkerPort {
    launch_count: AtomicUsize,
    launches: Mutex<Vec<CapturedParallelWorkerLaunch>>,
    launch_signal: Condvar,
    release_rx: Mutex<mpsc::Receiver<()>>,
}

impl HoldingParallelAgentWorkerPort {
    fn new(release_rx: mpsc::Receiver<()>) -> Self {
        Self {
            launch_count: AtomicUsize::new(0),
            launches: Mutex::new(Vec::new()),
            launch_signal: Condvar::new(),
            release_rx: Mutex::new(release_rx),
        }
    }

    fn launch_count(&self) -> usize {
        self.launch_count.load(Ordering::SeqCst)
    }

    fn launches(&self) -> Vec<CapturedParallelWorkerLaunch> {
        self.launches
            .lock()
            .expect("captured launches mutex should not be poisoned")
            .clone()
    }

    fn wait_for_captured_launch(&self) -> bool {
        let locked = self
            .launches
            .lock()
            .expect("captured launches mutex should not be poisoned");
        let (launches, _result) = self
            .launch_signal
            .wait_timeout_while(locked, WORKER_LAUNCH_TIMEOUT, |entries| entries.is_empty())
            .expect("captured launch notification should not be poisoned");
        !launches.is_empty()
    }
}

impl ParallelAgentWorkerPort for HoldingParallelAgentWorkerPort {
    fn run_isolated_new_thread_stream(
        &self,
        request: ParallelAgentWorkerStreamRequest<'_>,
        _event_sender: crate::application::port::conversation_stream::ConversationStreamSender,
    ) -> anyhow::Result<ConversationTurnTerminalReceipt> {
        {
            let mut launches = self
                .launches
                .lock()
                .expect("captured launches mutex should not be poisoned");
            launches.push(CapturedParallelWorkerLaunch {
                cwd: request.cwd.to_string(),
                service_name: request.service_name.to_string(),
                prompt: request.prompt.to_string(),
            });
            self.launch_count.fetch_add(1, Ordering::SeqCst);
            self.launch_signal.notify_all();
        }
        let _ = self
            .release_rx
            .lock()
            .expect("release receiver mutex should not be poisoned")
            .recv_timeout(Duration::from_secs(5));
        Err(anyhow::anyhow!("holding test worker was released"))
    }
}

#[derive(Debug, Default)]
struct CompletingParallelAgentWorkerPort {
    launch_count: AtomicUsize,
}

impl CompletingParallelAgentWorkerPort {
    fn launch_count(&self) -> usize {
        self.launch_count.load(Ordering::SeqCst)
    }
}

impl ParallelAgentWorkerPort for CompletingParallelAgentWorkerPort {
    fn run_isolated_new_thread_stream(
        &self,
        request: ParallelAgentWorkerStreamRequest<'_>,
        event_sender: crate::application::port::conversation_stream::ConversationStreamSender,
    ) -> anyhow::Result<ConversationTurnTerminalReceipt> {
        let launch_index = self.launch_count.fetch_add(1, Ordering::SeqCst);
        let result_file = format!("worker-result-{launch_index}.txt");
        std::fs::write(
            std::path::Path::new(request.cwd).join(&result_file),
            "completed worker result\n",
        )?;
        run_git(std::path::Path::new(request.cwd), &["add", &result_file]);
        run_git(
            std::path::Path::new(request.cwd),
            &["commit", "-qm", "complete parallel worker result"],
        );
        event_sender.send(ConversationStreamEvent::ThreadPrepared {
            thread_id: "worker-thread-1".to_string(),
            title: "Completed parallel worker".to_string(),
            cwd: request.cwd.to_string(),
            runtime_envelope: Box::default(),
        })?;
        event_sender.send(ConversationStreamEvent::TurnStarted {
            turn_id: "worker-turn-1".to_string(),
            runtime_request: Box::default(),
        })?;
        event_sender.send(ConversationStreamEvent::AgentMessageCompleted {
            item_id: "item-final".to_string(),
            phase: Some("final_answer".to_string()),
            text: "parallel worker finished cleanly".to_string(),
        })?;
        let receipt = ConversationTurnTerminalReceipt::completed(
            "worker-thread-1",
            "worker-turn-1",
            Vec::new(),
        )
        .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed);
        event_sender.send(ConversationStreamEvent::TurnTerminal {
            receipt: receipt.clone(),
        })?;
        Ok(receipt)
    }
}

#[derive(Debug, Default)]
struct MissingTerminalUnconfirmedParallelAgentWorkerPort;

impl ParallelAgentWorkerPort for MissingTerminalUnconfirmedParallelAgentWorkerPort {
    fn run_isolated_new_thread_stream(
        &self,
        request: ParallelAgentWorkerStreamRequest<'_>,
        event_sender: crate::application::port::conversation_stream::ConversationStreamSender,
    ) -> anyhow::Result<ConversationTurnTerminalReceipt> {
        event_sender.send(ConversationStreamEvent::ThreadPrepared {
            thread_id: "worker-thread-unconfirmed".to_string(),
            title: "Unconfirmed parallel worker".to_string(),
            cwd: request.cwd.to_string(),
            runtime_envelope: Box::default(),
        })?;
        event_sender.send(ConversationStreamEvent::TurnStarted {
            turn_id: "worker-turn-unconfirmed".to_string(),
            runtime_request: Box::default(),
        })?;
        Ok(ConversationTurnTerminalReceipt::completed(
            "worker-thread-unconfirmed",
            "worker-turn-unconfirmed",
            Vec::new(),
        )
        .with_application_delivery(ConversationTurnApplicationDelivery::Unconfirmed(
            ConversationTurnApplicationDeliveryFailure::Disconnected,
        )))
    }
}

struct FailingPlanningWorkerPort;

impl PlanningWorkerPort for FailingPlanningWorkerPort {
    fn run_planning_session(
        &self,
        _request: PlanningWorkerRequest,
    ) -> anyhow::Result<PlanningWorkerResponse> {
        Err(anyhow::anyhow!("official refresh worker failed"))
    }
}

struct FaultyPlanningAuthorityAdapter {
    inner: Arc<SqlitePlanningAuthorityAdapter>,
    queued_continuations: Mutex<Vec<PlanningWorkerContinuationRequest>>,
    fail_enqueue: AtomicUsize,
    fail_claim: AtomicUsize,
    fail_update: AtomicUsize,
    fail_commit_ready_upsert: AtomicUsize,
    fail_next_runtime_projection_load: AtomicUsize,
    fault_after_commit_ready_upsert: AtomicUsize,
    fail_distributor_queue_upsert: AtomicUsize,
    fail_slot_lease_upsert_after: AtomicUsize,
    fail_next_slot_lease_upsert: AtomicUsize,
    slot_lease_upsert_calls: AtomicUsize,
}

impl FaultyPlanningAuthorityAdapter {
    const DISABLED: usize = usize::MAX;

    fn new(inner: Arc<SqlitePlanningAuthorityAdapter>) -> Self {
        Self {
            inner,
            queued_continuations: Mutex::new(Vec::new()),
            fail_enqueue: AtomicUsize::new(0),
            fail_claim: AtomicUsize::new(0),
            fail_update: AtomicUsize::new(0),
            fail_commit_ready_upsert: AtomicUsize::new(0),
            fail_next_runtime_projection_load: AtomicUsize::new(0),
            fault_after_commit_ready_upsert: AtomicUsize::new(0),
            fail_distributor_queue_upsert: AtomicUsize::new(0),
            fail_slot_lease_upsert_after: AtomicUsize::new(Self::DISABLED),
            fail_next_slot_lease_upsert: AtomicUsize::new(0),
            slot_lease_upsert_calls: AtomicUsize::new(0),
        }
    }

    fn fail_enqueue(&self) {
        self.fail_enqueue.store(1, Ordering::SeqCst);
    }

    fn fail_claim(&self) {
        self.fail_claim.store(1, Ordering::SeqCst);
    }

    fn fail_update(&self) {
        self.fail_update.store(1, Ordering::SeqCst);
    }

    fn fail_commit_ready_upsert(&self) {
        self.fail_commit_ready_upsert.store(1, Ordering::SeqCst);
    }

    fn fault_after_commit_ready_upsert(&self) {
        self.fault_after_commit_ready_upsert
            .store(1, Ordering::SeqCst);
    }

    fn fail_distributor_queue_upsert(&self) {
        self.fail_distributor_queue_upsert
            .store(1, Ordering::SeqCst);
    }

    fn fail_slot_lease_upsert_after(&self, successful_writes: usize) {
        self.fail_slot_lease_upsert_after
            .store(successful_writes, Ordering::SeqCst);
        self.slot_lease_upsert_calls.store(0, Ordering::SeqCst);
    }
}

impl ParallelModeRuntimeEventLogPort for FaultyPlanningAuthorityAdapter {
    fn load_runtime_event_log(
        &self,
        workspace_dir: &str,
        request: ParallelModeRuntimeEventLogRequest,
    ) -> anyhow::Result<ParallelModeRuntimeEventsSnapshot> {
        self.inner.load_runtime_event_log(workspace_dir, request)
    }
}

use crate::application::port::outbound::planning_work_order_repository_port::{
    PlanningWorkPermitDecision, PlanningWorkPermitStage,
};

/// Dispatch reads the agent profiles, so the service needs the repository that production gives it.
fn dispatching_service(
    planning_authority: Arc<dyn PlanningAuthorityPort>,
    github_automation: Arc<dyn GithubAutomationPort>,
    parallel_runtime: Arc<dyn ParallelModeRuntimePort>,
) -> ParallelModeService {
    ParallelModeService::new(planning_authority, github_automation, parallel_runtime)
        .with_parallel_agent_profile_service(
            crate::test_utils::kernel_services::workspace_agent_profiles(),
        )
}

impl PlanningAuthorityPort for FaultyPlanningAuthorityAdapter {
    fn queued_worker_continuations(
        &self,
        _workspace_dir: &str,
    ) -> anyhow::Result<Vec<PlanningWorkerContinuationRequest>> {
        Ok(self.queued_continuations.lock().unwrap().clone())
    }

    fn compare_and_swap_runtime_distributor_queue_record(
        &self,
        workspace_dir: &str,
        expected: &PlanningAuthorityDistributorQueueRecord,
        replacement: &PlanningAuthorityDistributorQueueRecord,
    ) -> anyhow::Result<bool> {
        PlanningAuthorityPort::compare_and_swap_runtime_distributor_queue_record(
            self.inner.as_ref(),
            workspace_dir,
            expected,
            replacement,
        )
    }

    fn check_work_order_permit_for_task(
        &self,
        workspace_dir: &str,
        task_id: &str,
        stage: PlanningWorkPermitStage,
        source_sha: Option<&str>,
    ) -> anyhow::Result<PlanningWorkPermitDecision> {
        PlanningAuthorityPort::check_work_order_permit_for_task(
            self.inner.as_ref(),
            workspace_dir,
            task_id,
            stage,
            source_sha,
        )
    }

    fn resolve_authority_location(
        &self,
        workspace_dir: &str,
    ) -> anyhow::Result<PlanningAuthorityLocation> {
        self.inner.resolve_authority_location(workspace_dir)
    }

    fn inspect_shadow_store(
        &self,
        workspace_dir: &str,
    ) -> anyhow::Result<PlanningAuthorityShadowStoreInspection> {
        self.inner.inspect_shadow_store(workspace_dir)
    }

    fn reserve_next_official_refresh_order(&self, workspace_dir: &str) -> anyhow::Result<u64> {
        self.inner
            .reserve_next_official_refresh_order(workspace_dir)
    }

    fn acquire_official_refresh_claim(
        &self,
        workspace_dir: &str,
        refresh_order: u64,
        owner_token: &str,
    ) -> anyhow::Result<PlanningAuthorityOfficialRefreshClaimStatus> {
        self.inner
            .acquire_official_refresh_claim(workspace_dir, refresh_order, owner_token)
    }

    fn release_official_refresh_claim(
        &self,
        workspace_dir: &str,
        refresh_order: u64,
        owner_token: &str,
    ) -> anyhow::Result<()> {
        self.inner
            .release_official_refresh_claim(workspace_dir, refresh_order, owner_token)
    }

    fn cancel_official_refresh_claim(
        &self,
        workspace_dir: &str,
        refresh_order: u64,
        owner_token: &str,
    ) -> anyhow::Result<()> {
        self.inner
            .cancel_official_refresh_claim(workspace_dir, refresh_order, owner_token)
    }

    fn abandon_next_official_refresh_order(
        &self,
        workspace_dir: &str,
        reason: &str,
    ) -> anyhow::Result<PlanningAuthorityOfficialRefreshRecoveryStatus> {
        self.inner
            .abandon_next_official_refresh_order(workspace_dir, reason)
    }

    fn try_acquire_distributor_queue_claim(
        &self,
        workspace_dir: &str,
        queue_item_id: &str,
        owner_token: &str,
    ) -> anyhow::Result<bool> {
        self.inner
            .try_acquire_distributor_queue_claim(workspace_dir, queue_item_id, owner_token)
    }

    fn renew_distributor_queue_claim(
        &self,
        workspace_dir: &str,
        queue_item_id: &str,
        owner_token: &str,
    ) -> anyhow::Result<bool> {
        self.inner
            .renew_distributor_queue_claim(workspace_dir, queue_item_id, owner_token)
    }

    fn release_distributor_queue_claim(
        &self,
        workspace_dir: &str,
        queue_item_id: &str,
        owner_token: &str,
    ) -> anyhow::Result<()> {
        self.inner
            .release_distributor_queue_claim(workspace_dir, queue_item_id, owner_token)
    }

    fn load_runtime_projections(
        &self,
        workspace_dir: &str,
    ) -> anyhow::Result<PlanningAuthorityRuntimeProjectionSnapshot> {
        if self
            .fail_next_runtime_projection_load
            .swap(0, Ordering::SeqCst)
            > 0
        {
            return Err(anyhow::anyhow!(
                "scripted one-shot runtime projection load failure"
            ));
        }
        self.inner.load_runtime_projections(workspace_dir)
    }

    fn enqueue_runtime_dispatch_command(
        &self,
        workspace_dir: &str,
        command: &ParallelModeDispatchCommandSnapshot,
    ) -> anyhow::Result<bool> {
        if self.fail_enqueue.swap(0, Ordering::SeqCst) > 0 {
            return Err(anyhow::anyhow!("scripted dispatch enqueue failure"));
        }
        self.inner
            .enqueue_runtime_dispatch_command(workspace_dir, command)
    }

    fn try_claim_next_runtime_dispatch_command(
        &self,
        workspace_dir: &str,
        owner_token: &str,
    ) -> anyhow::Result<Option<ParallelModeDispatchCommandSnapshot>> {
        if self.fail_claim.swap(0, Ordering::SeqCst) > 0 {
            return Err(anyhow::anyhow!("scripted dispatch claim failure"));
        }
        self.inner
            .try_claim_next_runtime_dispatch_command(workspace_dir, owner_token)
    }

    fn update_runtime_dispatch_command(
        &self,
        workspace_dir: &str,
        command: &ParallelModeDispatchCommandSnapshot,
    ) -> anyhow::Result<()> {
        if self.fail_update.swap(0, Ordering::SeqCst) > 0 {
            return Err(anyhow::anyhow!("scripted dispatch update failure"));
        }
        self.inner
            .update_runtime_dispatch_command(workspace_dir, command)
    }

    fn cancel_runtime_dispatch_commands(
        &self,
        workspace_dir: &str,
        reason: &str,
    ) -> anyhow::Result<usize> {
        self.inner
            .cancel_runtime_dispatch_commands(workspace_dir, reason)
    }

    fn clear_parallel_runtime_projections(
        &self,
        workspace_dir: &str,
        reason: &str,
    ) -> anyhow::Result<()> {
        self.inner
            .clear_parallel_runtime_projections(workspace_dir, reason)
    }

    fn clear_parallel_runtime_projections_for_tasks(
        &self,
        workspace_dir: &str,
        task_ids: &[String],
        reason: &str,
    ) -> anyhow::Result<()> {
        self.inner
            .clear_parallel_runtime_projections_for_tasks(workspace_dir, task_ids, reason)
    }

    fn apply_parallel_pool_reset_report(
        &self,
        workspace_dir: &str,
        report: &ParallelModePoolResetReport,
    ) -> anyhow::Result<()> {
        self.inner
            .apply_parallel_pool_reset_report(workspace_dir, report)
    }

    fn upsert_runtime_slot_lease(
        &self,
        workspace_dir: &str,
        lease: &ParallelModeSlotLeaseSnapshot,
    ) -> anyhow::Result<()> {
        let call_index = self.slot_lease_upsert_calls.fetch_add(1, Ordering::SeqCst);
        if call_index >= self.fail_slot_lease_upsert_after.load(Ordering::SeqCst)
            || self.fail_next_slot_lease_upsert.swap(0, Ordering::SeqCst) == 1
        {
            return Err(anyhow::anyhow!(
                "scripted slot lease upsert failure for {}",
                lease.slot_id
            ));
        }
        self.inner.upsert_runtime_slot_lease(workspace_dir, lease)
    }

    fn remove_runtime_slot_lease(&self, workspace_dir: &str, slot_id: &str) -> anyhow::Result<()> {
        self.inner.remove_runtime_slot_lease(workspace_dir, slot_id)
    }

    fn remove_runtime_slot_lease_if_matches(
        &self,
        workspace_dir: &str,
        expected: &ParallelModeSlotLeaseSnapshot,
    ) -> anyhow::Result<bool> {
        self.inner
            .remove_runtime_slot_lease_if_matches(workspace_dir, expected)
    }

    fn replace_runtime_slot_lease_if_matches(
        &self,
        workspace_dir: &str,
        expected_current: &ParallelModeSlotLeaseSnapshot,
        replacement: &ParallelModeSlotLeaseSnapshot,
    ) -> anyhow::Result<bool> {
        self.inner.replace_runtime_slot_lease_if_matches(
            workspace_dir,
            expected_current,
            replacement,
        )
    }

    fn upsert_runtime_session_detail(
        &self,
        workspace_dir: &str,
        detail: &ParallelModeAgentSessionDetailSnapshot,
    ) -> anyhow::Result<()> {
        if detail.state_label == "commit_ready"
            && self.fail_commit_ready_upsert.swap(0, Ordering::SeqCst) > 0
        {
            return Err(anyhow::anyhow!(
                "scripted commit-ready session detail upsert failure"
            ));
        }
        self.inner
            .upsert_runtime_session_detail(workspace_dir, detail)?;
        if detail.state_label == "commit_ready"
            && self
                .fault_after_commit_ready_upsert
                .swap(0, Ordering::SeqCst)
                > 0
        {
            let mirror_path = agent_session_detail_record_path(
                std::path::Path::new(&detail.worktree_path)
                    .parent()
                    .expect("slot worktree should be rooted in the pool"),
                &detail.session_key,
            );
            if mirror_path.is_file() {
                std::fs::remove_file(&mirror_path)
                    .expect("pre-commit-ready session detail mirror should be removable");
            }
            std::fs::create_dir_all(
                mirror_path
                    .parent()
                    .expect("session detail mirror should have a parent"),
            )
            .expect("session detail mirror parent should exist");
            std::fs::create_dir(&mirror_path)
                .expect("directory collision should reject the commit-ready mirror write");
            self.fail_next_runtime_projection_load
                .store(1, Ordering::SeqCst);
        }
        Ok(())
    }

    fn upsert_runtime_task_dispatch_block(
        &self,
        workspace_dir: &str,
        block: &ParallelModeTaskDispatchBlockSnapshot,
    ) -> anyhow::Result<()> {
        self.inner
            .upsert_runtime_task_dispatch_block(workspace_dir, block)
    }

    fn upsert_runtime_distributor_queue_record(
        &self,
        workspace_dir: &str,
        record: &PlanningAuthorityDistributorQueueRecord,
    ) -> anyhow::Result<()> {
        if self.fail_distributor_queue_upsert.swap(0, Ordering::SeqCst) > 0 {
            return Err(anyhow::anyhow!("scripted distributor queue upsert failure"));
        }
        self.inner
            .upsert_runtime_distributor_queue_record(workspace_dir, record)
    }
}

struct RepairRequestPlanningWorkerPort;

impl PlanningWorkerPort for RepairRequestPlanningWorkerPort {
    fn run_planning_session(
        &self,
        request: PlanningWorkerRequest,
    ) -> anyhow::Result<PlanningWorkerResponse> {
        Ok(PlanningWorkerResponse {
            operation: request.operation,
            thread_id: Some("repair-worker-thread".to_string()),
            turn_id: Some("repair-worker-turn".to_string()),
            runtime_envelope: Some(test_planning_worker_runtime_envelope()),
            final_agent_message: Some(
                r#"```json
{"planning_task_commands":{"version":1,"commands":[{"create_task":{"title":"Missing op"}}]}}
```"#
                    .to_string(),
            ),
            changed_planning_file_paths: Vec::new(),
        })
    }
}

fn bootstrap_planning_workspace(planning: &PlanningServices, workspace_dir: &str) {
    let stage_result = planning
        .workspace
        .stage_simple_mode_draft(workspace_dir)
        .expect("planning workspace should stage");
    let promote_result = planning
        .workspace
        .promote_staged_draft(workspace_dir, &stage_result.draft_name)
        .expect("planning workspace should promote");
    assert!(promote_result.promoted_file_count > 0);
}

fn commit_ready_queue_task_with_prompt(
    planning: &PlanningServices,
    workspace_dir: &str,
    raw_prompt: &str,
) {
    let proposal = planning
        .runtime
        .prepare_task_intake(PlanningTaskIntakeRequest {
            workspace_directory: workspace_dir.to_string(),
            raw_prompt: raw_prompt.to_string(),
            legacy_source_turn_id: None,
            provenance: Default::default(),
            requested_direction_id: None,
            observed_planning_revision: None,
        })
        .expect("task intake should prepare");
    planning
        .runtime
        .commit_task_intake(&proposal)
        .expect("task intake should commit");
}

fn commit_ready_queue_task(planning: &PlanningServices, workspace_dir: &str) {
    commit_ready_queue_task_with_prompt(
        planning,
        workspace_dir,
        "Only one loop should claim this dispatch task",
    );
}

fn commit_ready_queue_tasks(planning: &PlanningServices, workspace_dir: &str, count: usize) {
    for index in 1..=count {
        commit_ready_queue_task_with_prompt(
            planning,
            workspace_dir,
            &format!("Dispatch continuation task {index}"),
        );
    }
}

fn build_test_planning_services(
    authority: Arc<SqlitePlanningAuthorityAdapter>,
) -> PlanningServices {
    build_test_planning_services_with_worker(authority, Arc::new(NoopPlanningWorkerPort))
}

fn build_test_planning_services_with_worker(
    authority: Arc<SqlitePlanningAuthorityAdapter>,
    worker: Arc<dyn PlanningWorkerPort>,
) -> PlanningServices {
    PlanningServices::from_ports(
        Arc::new(FilesystemPlanningWorkspaceAdapter::new()),
        authority.clone(),
        authority,
        worker,
    )
}

fn seed_stale_running_dispatch_command(
    authority: &SqlitePlanningAuthorityAdapter,
    workspace_dir: &str,
    epoch_id: u64,
) {
    let command = ParallelModeDispatchCommandSnapshot::dispatch_ready_queue(
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
        Some(format!("stale-head-{epoch_id}")),
        Some(epoch_id),
        "2026-05-12T00:00:00Z",
    );
    authority
        .enqueue_runtime_dispatch_command(workspace_dir, &command)
        .expect("stale dispatch command should enqueue");
    let mut running = authority
        .try_claim_next_runtime_dispatch_command(workspace_dir, "owner-stale")
        .expect("stale dispatch command should claim")
        .expect("stale dispatch command should exist");
    running.updated_at = "2020-05-12T00:00:00+00:00".to_string();
    authority
        .update_runtime_dispatch_command(workspace_dir, &running)
        .expect("stale running dispatch command should persist");
}

#[test]
fn enqueue_dispatch_commands_for_trigger_maps_public_entrypoint_to_durable_command() {
    let repo = TempGitRepo::new("orchestrator-trigger-entrypoint");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);

    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);

    assert_eq!(
        service
            .enqueue_dispatch_commands_for_trigger(
                &workspace_dir,
                ParallelModeAutomationTrigger::MainTurnPostEvaluation,
                &planning_projection,
                Some(21),
            )
            .expect("trigger entrypoint should enqueue"),
        1
    );

    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(projections.dispatch_commands.len(), 1);
    assert_eq!(
        projections.dispatch_commands[0].trigger,
        ParallelModeAutomationTrigger::MainTurnPostEvaluation
    );
}

#[test]
fn dispatch_tick_reports_no_pending_durable_command_without_mutating_queue() {
    let repo = TempGitRepo::new("orchestrator-no-pending-command");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);

    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 22,
            enqueue_trigger: None,
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(
        result.outcome.blocked_reason.as_deref(),
        Some("no pending durable dispatch command")
    );
    assert_eq!(worker_port.launch_count(), 0);
    assert!(
        event_receiver
            .recv_timeout(Duration::from_millis(50))
            .is_err()
    );
    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert!(projections.dispatch_commands.is_empty());
}

#[test]
fn pending_continuation_wakes_without_creating_an_ordinary_dispatch_command() {
    let repo = TempGitRepo::new("orchestrator-answer-wake");
    let workspace = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace);
    let port = Arc::new(FaultyPlanningAuthorityAdapter::new(authority.clone()));
    let service = dispatching_service(
        port.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    assert!(
        service
            .pending_dispatch_wake(&workspace, 224)
            .unwrap()
            .is_none()
    );
    port.queued_continuations
        .lock()
        .unwrap()
        .push(PlanningWorkerContinuationRequest {
            authorization_epoch: 7,
            command_id: "answer-a".into(),
            work_order_id: "order-a".into(),
            message: "Synthetic shared answer".into(),
            question: PlanningWorkerQuestionIdentity {
                question_id: "question-a".into(),
                task_id: "task-a".into(),
                session_key: "waiting-session".into(),
                thread_id: "waiting-thread".into(),
                slot_id: "slot-1".into(),
                worktree_path: "/fixture/slot-1".into(),
                branch_name: "akra-agent/task-a".into(),
                lease_generation: "a".repeat(64),
                awaiting_task_updated_at: "2026-11-21T00:00:00Z".into(),
            },
        });
    let wake = service
        .pending_dispatch_wake(&workspace, 224)
        .unwrap()
        .unwrap();
    assert_eq!(wake.workspace_directory, workspace);
    assert_eq!(wake.epoch_id, 224);
    assert!(
        wake.enqueue_trigger.is_none(),
        "a continuation must not enqueue a new task"
    );
    assert!(
        authority
            .load_runtime_projections(&workspace)
            .unwrap()
            .dispatch_commands
            .is_empty()
    );
    assert_eq!(
        port.queued_continuations.lock().unwrap().len(),
        1,
        "polling does not claim or resend an answer"
    );
    port.queued_continuations.lock().unwrap().clear();
    assert!(
        service
            .pending_dispatch_wake(&workspace, 224)
            .unwrap()
            .is_none()
    );
}

#[test]
fn pending_dispatch_wake_uses_durable_command_trigger_and_epoch() {
    let repo = TempGitRepo::new("orchestrator-stale-running-wake");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    let command = ParallelModeDispatchCommandSnapshot::dispatch_ready_queue(
        ParallelModeAutomationTrigger::ParallelOfficialCompletion,
        Some("stale-head-224".to_string()),
        Some(224),
        "2026-05-12T00:00:00Z",
    );
    authority
        .enqueue_runtime_dispatch_command(&workspace_dir, &command)
        .expect("durable dispatch command should enqueue");

    let wake = service
        .pending_dispatch_wake(&workspace_dir, 224)
        .expect("durable dispatch command should be inspectable")
        .expect("durable dispatch command should trigger a wake");
    assert_eq!(wake.workspace_directory, workspace_dir);
    assert_eq!(
        wake.trigger,
        ParallelModeAutomationTrigger::ParallelOfficialCompletion
    );
    assert_eq!(wake.epoch_id, 224);
}
#[test]
fn pending_dispatch_wake_skips_stale_epoch_command_and_surfaces_current_one() {
    let repo = TempGitRepo::new("orchestrator-stale-epoch-wake");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    authority
        .enqueue_runtime_dispatch_command(
            &workspace_dir,
            &ParallelModeDispatchCommandSnapshot::dispatch_ready_queue(
                ParallelModeAutomationTrigger::ParallelOfficialCompletion,
                Some("stale-head-77".to_string()),
                Some(77),
                "2026-05-12T00:00:00Z",
            ),
        )
        .expect("stale durable dispatch command should enqueue");
    authority
        .enqueue_runtime_dispatch_command(
            &workspace_dir,
            &ParallelModeDispatchCommandSnapshot::dispatch_ready_queue(
                ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
                Some("current-head-224".to_string()),
                Some(224),
                "2026-05-12T00:00:01Z",
            ),
        )
        .expect("current durable dispatch command should enqueue");

    let wake = service
        .pending_dispatch_wake(&workspace_dir, 224)
        .expect("durable dispatch commands should be inspectable")
        .expect("current durable dispatch command should trigger a wake");
    assert_eq!(
        wake.trigger,
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch
    );
    assert_eq!(wake.epoch_id, 224);
    assert_eq!(wake.enqueue_trigger, None);

    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(projections.dispatch_commands.len(), 2);
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Pending
    );
    assert_eq!(
        projections.dispatch_commands[1].state,
        ParallelModeDispatchCommandState::Pending
    );
}

#[test]
fn pending_dispatch_wake_returns_recovery_wake_for_stale_epoch_only_command() {
    let repo = TempGitRepo::new("orchestrator-stale-epoch-recovery-wake");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    authority
        .enqueue_runtime_dispatch_command(
            &workspace_dir,
            &ParallelModeDispatchCommandSnapshot::dispatch_ready_queue(
                ParallelModeAutomationTrigger::ParallelOfficialCompletion,
                Some("stale-head-77-only".to_string()),
                Some(77),
                "2026-05-12T00:00:00Z",
            ),
        )
        .expect("stale durable dispatch command should enqueue");

    let wake = service
        .pending_dispatch_wake(&workspace_dir, 224)
        .expect("stale durable dispatch command should be inspectable")
        .expect("stale durable dispatch command should trigger a recovery wake");
    assert_eq!(
        wake.trigger,
        ParallelModeAutomationTrigger::ParallelOfficialCompletion
    );
    assert_eq!(wake.epoch_id, 224);
    assert_eq!(
        wake.enqueue_trigger,
        Some(ParallelModeAutomationTrigger::ParallelOfficialCompletion)
    );
}

#[test]
fn pending_dispatch_wake_returns_recovery_wake_for_fresh_running_command() {
    let repo = TempGitRepo::new("orchestrator-fresh-running-recovery-wake");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(224),
        )
        .expect("fresh running seed should enqueue");
    let _running = authority
        .try_claim_next_runtime_dispatch_command(&workspace_dir, "owner-fresh")
        .expect("fresh running command should claim")
        .expect("fresh running command should exist");

    let wake = service
        .pending_dispatch_wake(&workspace_dir, 224)
        .expect("fresh running command should be inspectable")
        .expect("fresh running command should trigger a recovery wake");
    assert_eq!(
        wake.trigger,
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch
    );
    assert_eq!(wake.epoch_id, 224);
    assert_eq!(
        wake.enqueue_trigger,
        Some(ParallelModeAutomationTrigger::TaskIntakeAfterEpoch)
    );
}

#[test]
fn pending_dispatch_wake_skips_fresh_running_command_with_matching_lease() {
    let repo = TempGitRepo::new("orchestrator-fresh-running-recovery-wake-with-lease");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    let queue_head = planning_projection
        .queue_head()
        .expect("queue head should exist for lease-backed recovery wake");
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(224),
        )
        .expect("fresh running seed should enqueue");
    let _running = authority
        .try_claim_next_runtime_dispatch_command(&workspace_dir, "owner-fresh")
        .expect("fresh running command should claim")
        .expect("fresh running command should exist");
    authority
        .upsert_runtime_slot_lease(
            &workspace_dir,
            &ParallelModeSlotLeaseSnapshot::new(
                "slot-1",
                queue_head.task_id.clone(),
                queue_head.task_title.clone(),
                "agent-1",
                "akra-agent/slot-1/test",
                format!("{workspace_dir}/slot-1"),
                crate::domain::parallel_mode::ParallelModeSlotLeaseState::Leased,
                "2026-05-12T00:00:00Z",
                None,
            ),
        )
        .expect("matching slot lease should persist");

    let wake = service
        .pending_dispatch_wake(&workspace_dir, 224)
        .expect("fresh running command should be inspectable");
    assert!(wake.is_none());
}

#[test]
fn dispatch_tick_blocks_before_claim_when_readiness_fails() {
    crate::test_utils::install_test_runtime_roots();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock should be monotonic")
        .as_nanos();
    let workspace_path = std::env::temp_dir().join(format!(
        "parallel-mode-orchestrator-readiness-blocked-{unique}"
    ));
    fs::create_dir_all(&workspace_path).expect("non-git workspace should be created");
    let workspace_dir = workspace_path.display().to_string();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());

    let service = Arc::new(dispatching_service(
        authority,
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir,
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 23,
            enqueue_trigger: Some(ParallelModeAutomationTrigger::TaskIntakeAfterEpoch),
            planning,
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert!(!result.readiness_snapshot.allows_parallel_mode());
    assert!(
        result
            .outcome
            .blocked_reason
            .as_deref()
            .expect("readiness failure should block")
            .starts_with("readiness:")
    );
    assert_eq!(worker_port.launch_count(), 0);
    assert!(
        event_receiver
            .recv_timeout(Duration::from_millis(50))
            .is_err()
    );
    fs::remove_dir_all(workspace_path).expect("non-git workspace should be removed");
}

#[test]
fn dispatch_tick_reports_enqueue_and_claim_failures_without_launching_workers() {
    let repo = TempGitRepo::new("orchestrator-command-failures");
    let workspace_dir = repo.workspace_dir();
    let inner_authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let authority = Arc::new(FaultyPlanningAuthorityAdapter::new(inner_authority.clone()));
    let planning = build_test_planning_services(inner_authority);
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);

    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());

    authority.fail_enqueue();
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let enqueue_result = with_akra_event_trace(|| {
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 231,
            enqueue_trigger: Some(ParallelModeAutomationTrigger::TaskIntakeAfterEpoch),
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        })
    });
    assert!(
        enqueue_result
            .outcome
            .blocked_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("dispatch command enqueue failed"))
    );
    assert!(
        event_receiver
            .recv_timeout(Duration::from_millis(50))
            .is_err()
    );

    authority.fail_claim();
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let claim_result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir,
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 232,
            enqueue_trigger: None,
            planning,
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });
    assert!(
        claim_result
            .outcome
            .blocked_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("dispatch command claim failed"))
    );
    assert!(
        event_receiver
            .recv_timeout(Duration::from_millis(50))
            .is_err()
    );
    assert_eq!(worker_port.launch_count(), 0);
}

#[test]
fn dispatch_tick_enqueue_trigger_replaces_stale_epoch_duplicate_command_id() {
    let repo = TempGitRepo::new("orchestrator-stale-epoch-duplicate-enqueue");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(77),
        )
        .expect("stale epoch seed should enqueue");

    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, _event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 224,
            enqueue_trigger: Some(ParallelModeAutomationTrigger::TaskIntakeAfterEpoch),
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(
        result.outcome.trigger,
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch
    );
    assert_eq!(result.outcome.epoch_id, 224);
    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    assert!(
        worker_port.wait_for_launches(1),
        "worker did not enter its launch method before the bounded event wait"
    );
    assert_eq!(worker_port.launch_count(), 1);

    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(projections.dispatch_commands.len(), 1);
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Completed
    );
    assert_eq!(projections.dispatch_commands[0].epoch_id, Some(224));
    assert_eq!(
        projections.dispatch_commands[0].trigger,
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch
    );
}
#[test]
fn dispatch_tick_enqueue_trigger_requeues_after_stale_running_duplicate_command_id() {
    let repo = TempGitRepo::new("orchestrator-stale-running-duplicate-enqueue");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(77),
        )
        .expect("stale running seed should enqueue");
    let mut running = authority
        .try_claim_next_runtime_dispatch_command(&workspace_dir, "owner-stale")
        .expect("stale running command should claim")
        .expect("stale running command should exist");
    running.updated_at = "2020-05-12T00:00:00+00:00".to_string();
    authority
        .update_runtime_dispatch_command(&workspace_dir, &running)
        .expect("stale running command should persist");

    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, _event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 224,
            enqueue_trigger: Some(ParallelModeAutomationTrigger::TaskIntakeAfterEpoch),
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(
        result.outcome.trigger,
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch
    );
    assert_eq!(result.outcome.epoch_id, 224);
    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    assert!(
        worker_port.wait_for_launches(1),
        "worker did not enter its launch method before the bounded event wait"
    );
    assert_eq!(worker_port.launch_count(), 1);

    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(projections.dispatch_commands.len(), 1);
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Completed
    );
    assert_eq!(projections.dispatch_commands[0].epoch_id, Some(224));
    assert_eq!(
        projections.dispatch_commands[0].trigger,
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch
    );
}
#[test]
fn dispatch_tick_enqueue_trigger_claims_and_runs_new_command() {
    let repo = TempGitRepo::new("orchestrator-enqueue-trigger");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);

    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, _event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 24,
            enqueue_trigger: Some(ParallelModeAutomationTrigger::TaskIntakeAfterEpoch),
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    assert!(
        worker_port.wait_for_launches(1),
        "worker did not enter its launch method before the bounded event wait"
    );
    assert_eq!(worker_port.launch_count(), 1);

    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(projections.dispatch_commands.len(), 1);
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Completed
    );
}

#[test]
fn dispatch_tick_reclaims_stale_running_dispatch_command_after_restart() {
    let repo = TempGitRepo::new("orchestrator-stale-running-claim");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    seed_stale_running_dispatch_command(authority.as_ref(), &workspace_dir, 224);

    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, _event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 224,
            enqueue_trigger: None,
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    assert!(
        worker_port.wait_for_launches(1),
        "worker did not enter its launch method before the bounded event wait"
    );
    assert_eq!(worker_port.launch_count(), 1);
    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(projections.dispatch_commands.len(), 1);
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Completed
    );
}

#[test]
fn dispatch_tick_recovers_fresh_running_command_without_waiting_for_timeout() {
    let repo = TempGitRepo::new("orchestrator-fresh-running-recovery");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(224),
        )
        .expect("fresh running seed should enqueue");
    let _running = authority
        .try_claim_next_runtime_dispatch_command(&workspace_dir, "owner-fresh")
        .expect("fresh running command should claim")
        .expect("fresh running command should exist");

    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, _event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 224,
            enqueue_trigger: Some(ParallelModeAutomationTrigger::TaskIntakeAfterEpoch),
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(
        result.outcome.trigger,
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch
    );
    assert_eq!(result.outcome.epoch_id, 224);
    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    assert!(
        worker_port.wait_for_launches(1),
        "worker did not enter its launch method before the bounded event wait"
    );
    assert_eq!(worker_port.launch_count(), 1);
    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(projections.dispatch_commands.len(), 1);
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Completed
    );
}

#[test]
fn dispatch_tick_does_not_recover_fresh_running_command_with_matching_lease() {
    let repo = TempGitRepo::new("orchestrator-fresh-running-recovery-with-lease");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    let queue_head = planning_projection
        .queue_head()
        .expect("queue head should exist for lease-backed recovery tick");
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(224),
        )
        .expect("fresh running seed should enqueue");
    let _running = authority
        .try_claim_next_runtime_dispatch_command(&workspace_dir, "owner-fresh")
        .expect("fresh running command should claim")
        .expect("fresh running command should exist");
    authority
        .upsert_runtime_slot_lease(
            &workspace_dir,
            &ParallelModeSlotLeaseSnapshot::new(
                "slot-1",
                queue_head.task_id.clone(),
                queue_head.task_title.clone(),
                "agent-1",
                "akra-agent/slot-1/test",
                format!("{workspace_dir}/slot-1"),
                crate::domain::parallel_mode::ParallelModeSlotLeaseState::Leased,
                "2026-05-12T00:00:00Z",
                None,
            ),
        )
        .expect("matching slot lease should persist");

    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, _event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 224,
            enqueue_trigger: Some(ParallelModeAutomationTrigger::TaskIntakeAfterEpoch),
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(
        result.outcome.trigger,
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch
    );
    assert_eq!(result.outcome.epoch_id, 224);
    assert!(result.outcome.launched_task_ids.is_empty());
    assert_eq!(worker_port.launch_count(), 0);
    assert_eq!(
        result.outcome.blocked_reason.as_deref(),
        Some("no pending durable dispatch command")
    );
    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(projections.dispatch_commands.len(), 1);
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Running
    );
}

#[test]
fn dispatch_tick_uses_durable_command_epoch_for_recovered_execution() {
    let repo = TempGitRepo::new("orchestrator-durable-command-epoch");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    let command = ParallelModeDispatchCommandSnapshot::dispatch_ready_queue(
        ParallelModeAutomationTrigger::ParallelOfficialCompletion,
        Some("queue-head-durable-epoch".to_string()),
        Some(224),
        "2026-05-12T00:00:00Z",
    );
    authority
        .enqueue_runtime_dispatch_command(&workspace_dir, &command)
        .expect("durable dispatch command should enqueue");

    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, _event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 224,
            enqueue_trigger: None,
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(
        result.outcome.trigger,
        ParallelModeAutomationTrigger::ParallelOfficialCompletion
    );
    assert_eq!(result.outcome.epoch_id, 224);
    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    assert!(
        worker_port.wait_for_launches(1),
        "worker did not enter its launch method before the bounded event wait"
    );
    assert_eq!(worker_port.launch_count(), 1);
    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(projections.dispatch_commands.len(), 1);
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Completed
    );
}

#[test]
fn dispatch_tick_skips_stale_epoch_command_and_launches_current_one() {
    let repo = TempGitRepo::new("orchestrator-stale-epoch-claim");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    authority
        .enqueue_runtime_dispatch_command(
            &workspace_dir,
            &ParallelModeDispatchCommandSnapshot::dispatch_ready_queue(
                ParallelModeAutomationTrigger::ParallelOfficialCompletion,
                Some("stale-head-77".to_string()),
                Some(77),
                "2026-05-12T00:00:00Z",
            ),
        )
        .expect("stale durable dispatch command should enqueue");
    authority
        .enqueue_runtime_dispatch_command(
            &workspace_dir,
            &ParallelModeDispatchCommandSnapshot::dispatch_ready_queue(
                ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
                Some("current-head-224".to_string()),
                Some(224),
                "2026-05-12T00:00:01Z",
            ),
        )
        .expect("current durable dispatch command should enqueue");

    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, _event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 224,
            enqueue_trigger: None,
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(
        result.outcome.trigger,
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch
    );
    assert_eq!(result.outcome.epoch_id, 224);
    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    assert!(
        worker_port.wait_for_launches(1),
        "worker did not enter its launch method before the bounded event wait"
    );
    assert_eq!(worker_port.launch_count(), 1);

    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(projections.dispatch_commands.len(), 2);
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Canceled
    );
    assert_eq!(
        projections.dispatch_commands[1].state,
        ParallelModeDispatchCommandState::Completed
    );
}

#[test]
fn dispatch_orchestrator_logs_update_failures_after_successful_launch() {
    let repo = TempGitRepo::new("orchestrator-command-update-failure");
    let workspace_dir = repo.workspace_dir();
    let inner_authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let authority = Arc::new(FaultyPlanningAuthorityAdapter::new(inner_authority.clone()));
    let planning = build_test_planning_services(inner_authority);
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);

    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(233),
        )
        .expect("dispatch command should enqueue before update failure");

    let service = Arc::new(service);
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, _event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    authority.fail_update();
    let result = with_akra_event_trace(|| {
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir,
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 233,
            enqueue_trigger: None,
            planning,
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        })
    });

    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    assert!(
        worker_port.wait_for_launches(1),
        "worker did not enter its launch method before the bounded event wait"
    );
    assert_eq!(worker_port.launch_count(), 1);
}

#[test]
fn dispatch_uses_task_identity_lease_when_agent_profiles_are_disabled() {
    let repo = TempGitRepo::new("orchestrator-disabled-agent-profiles");
    let workspace_dir = repo.workspace_dir();
    let profile_service = ParallelAgentProfileService::new(Arc::new(
        FilesystemParallelAgentProfileRepositoryAdapter::new(),
    ));
    profile_service
        .save_config(
            &workspace_dir,
            &ParallelAgentProfileConfig {
                profiles: vec![ParallelAgentProfile {
                    engine: Default::default(),
                    agent_id: "disabled-agent".to_string(),
                    display_name: "Disabled".to_string(),
                    role: "Disabled".to_string(),
                    persona_prompt: "This profile must not be selected.".to_string(),
                    avatar_class: "Runner".to_string(),
                    capabilities: Vec::new(),
                    enabled: false,
                }],
            },
        )
        .expect("disabled agent profile config should be written");
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    let queue_head = planning_projection
        .queue_head()
        .expect("ready task should become queue head");
    let fallback_lease_request = ParallelModeSlotLeaseRequest::from_task_identity(
        &queue_head.task_id,
        &queue_head.task_title,
    );

    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    )
    .with_parallel_agent_profile_service(profile_service);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(25),
        )
        .expect("dispatch command should enqueue");

    let service = Arc::new(service);
    let (release_tx, release_rx) = mpsc::channel();
    let worker_port = Arc::new(HoldingParallelAgentWorkerPort::new(release_rx));
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result = with_akra_event_trace(|| {
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 25,
            enqueue_trigger: None,
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        })
    });

    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    assert!(
        worker_port.wait_for_captured_launch(),
        "worker launch was not captured before the bounded event wait"
    );
    assert_eq!(worker_port.launch_count(), 1);
    let launch = worker_port
        .launches()
        .into_iter()
        .next()
        .expect("worker launch should be captured");
    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    let lease = projections
        .slot_leases
        .values()
        .find(|lease| lease.worktree_path == launch.cwd)
        .expect("captured worker cwd should map to a held slot lease");
    assert_eq!(lease.agent_id, fallback_lease_request.agent_id);
    assert_ne!(lease.agent_id, "disabled-agent");
    assert_eq!(launch.service_name, "akra-parallel-worker");

    release_tx
        .send(())
        .expect("holding worker should be releasable");
    let worker_event = match event_receiver
        .recv_timeout(WORKER_FINALIZATION_TIMEOUT)
        .expect("released holding worker should report terminal event")
    {
        ParallelModeOrchestratorLoopEvent::WorkerEvent(event) => event,
        ParallelModeOrchestratorLoopEvent::ConversationRuntimeNotice(notice) => {
            panic!("unexpected runtime notice: {notice}")
        }
    };
    assert_eq!(
        worker_event.kind,
        ParallelModeControlPlaneWorkerEventKind::LaunchFailed
    );
}

#[test]
fn a_task_that_gets_no_slot_leaves_its_agent_profile_to_the_next_task() {
    let repo = TempGitRepo::new("orchestrator-free-agent-profile");
    let workspace_dir = repo.workspace_dir();
    let profile_service = ParallelAgentProfileService::new(Arc::new(
        FilesystemParallelAgentProfileRepositoryAdapter::new(),
    ));
    profile_service
        .save_config(
            &workspace_dir,
            &ParallelAgentProfileConfig {
                profiles: vec![ParallelAgentProfile {
                    engine: Default::default(),
                    agent_id: "only-agent".to_string(),
                    display_name: "Only".to_string(),
                    role: "Only".to_string(),
                    persona_prompt: "Work as the only agent.".to_string(),
                    avatar_class: "Runner".to_string(),
                    capabilities: Vec::new(),
                    enabled: true,
                }],
            },
        )
        .expect("agent profile config should be written");
    let authority = Arc::new(FaultyPlanningAuthorityAdapter::new(Arc::new(
        SqlitePlanningAuthorityAdapter::new(),
    )));
    let planning = build_test_planning_services(authority.inner.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_tasks(&planning, &workspace_dir, 2);
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    let service = Arc::new(
        dispatching_service(
            authority.clone(),
            Arc::new(FakeGithubAutomationPort::ready()),
            Arc::new(GitParallelModeRuntimeAdapter::new()),
        )
        .with_parallel_agent_profile_service(profile_service),
    );
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(26),
        )
        .expect("dispatch command should enqueue");
    authority
        .fail_next_slot_lease_upsert
        .store(1, Ordering::SeqCst);

    let (release_tx, release_rx) = mpsc::channel();
    let worker_port = Arc::new(HoldingParallelAgentWorkerPort::new(release_rx));
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 26,
            enqueue_trigger: None,
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    assert!(worker_port.wait_for_captured_launch());
    let launch = worker_port.launches().remove(0);
    // 맡긴 일이 아닌 작업자의 대화는 지금처럼 모은다.
    assert!(
        !launch
            .prompt
            .contains(crate::domain::handed_work::HANDED_WORK_MARK)
    );
    let projections = authority
        .inner
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    let lease = projections
        .slot_leases
        .values()
        .find(|lease| lease.worktree_path == launch.cwd)
        .expect("captured worker cwd should map to a held slot lease");
    assert_eq!(lease.agent_id, "only-agent");
    release_tx
        .send(())
        .expect("holding worker should be releasable");
    event_receiver
        .recv_timeout(WORKER_FINALIZATION_TIMEOUT)
        .expect("released holding worker should report terminal event");
}

#[test]
fn dispatch_hands_the_leased_task_document_manifest_to_the_worker() {
    use crate::adapter::outbound::db::planning_repository_identity::PlanningRepositoryIdentityAdapter;
    use crate::adapter::outbound::db::sqlite_work_context_store::SqliteWorkContextStore;
    use crate::application::port::inbound::work_context_port::{
        AttachContextRequest, ContextScope, ContextScopeRequest, WorkContextPort,
    };
    use crate::application::port::outbound::external_resource_version_port::ExternalResourceVersionPort;
    use crate::application::port::outbound::planning_authority_port::PlanningAuthorityDocumentCommit;
    use crate::application::port::outbound::repository_identity_port::RepositoryIdentityPort;
    use crate::application::port::outbound::thread_transcript_port::{
        ThreadTextPage, ThreadTranscriptPort,
    };
    use crate::application::port::outbound::work_context_store_port::WorkContextStorePort;
    use crate::application::service::work_context::WorkContextService;
    use crate::domain::planning::{
        DirectionCatalogDocument, DirectionDefinition, DirectionState, PLANNING_FORMAT_VERSION,
        QueueIdleConfig,
    };
    use crate::domain::work_context::{ContextPreference, ExternalResourceRef};

    struct UnusedTranscript;
    impl ThreadTranscriptPort for UnusedTranscript {
        fn text_after(&self, _: &str, _: Option<&str>) -> anyhow::Result<ThreadTextPage> {
            panic!("worker handoff must use the ledger without reading a thread")
        }
    }

    struct FixedVersion;
    impl ExternalResourceVersionPort for FixedVersion {
        fn kind(&self) -> &'static str {
            "github"
        }

        fn current_version(&self, _: &ExternalResourceRef) -> anyhow::Result<String> {
            Ok("fixture-v1".into())
        }
    }

    let repo = TempGitRepo::new("orchestrator-task-context");
    let workspace = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    authority
        .commit_planning_authority_documents(
            &workspace,
            PlanningAuthorityDocumentCommit {
                observed_planning_revision: None,
                directions: &DirectionCatalogDocument {
                    version: PLANNING_FORMAT_VERSION,
                    queue_idle: QueueIdleConfig::default(),
                    directions: vec![DirectionDefinition {
                        id: "context-handoff".into(),
                        title: "Context handoff".into(),
                        summary: "Deliver the selected task document manifest.".into(),
                        success_criteria: vec!["The worker receives the task manifest.".into()],
                        scope_hints: Vec::new(),
                        detail_doc_path: String::new(),
                        state: DirectionState::Active,
                    }],
                },
                task_authority: &TaskAuthorityDocument {
                    version: PLANNING_FORMAT_VERSION,
                    tasks: Vec::new(),
                },
                queue_projection: &PriorityQueueProjection {
                    next_task: None,
                    active_tasks: Vec::new(),
                    proposed_tasks: Vec::new(),
                    skipped_tasks: Vec::new(),
                },
                result_output_markdown: Some("# Result Output\n\nRecord the task result.\n"),
                active_document_mutations: &[],
                retired_task_ids: &[],
                authority_mutation_owner_token: None,
            },
        )
        .unwrap();
    let planning = PlanningServices::from_ports(
        Arc::new(FilesystemPlanningWorkspaceAdapter::with_repo_scoped_store(
            authority.clone(),
        )),
        authority.clone(),
        authority.clone(),
        Arc::new(NoopPlanningWorkerPort),
    )
    .with_work_order_repository(authority.clone());
    // intake 는 첫 문장만 제목으로 쓴다.
    commit_ready_queue_task_with_prompt(
        &planning,
        &workspace,
        "Update the retry code. Keep the old API and set the retry limit to 5",
    );
    let projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace);
    let task_id = projection.queue_head().unwrap().task_id.clone();

    let ledger = Arc::new(SqliteWorkContextStore::at(repo.root.join("context.sqlite")));
    let identity = Arc::new(PlanningRepositoryIdentityAdapter);
    let context = Arc::new(
        WorkContextService::new(Arc::new(UnusedTranscript), ledger.clone())
            .with_repository_identity(identity.clone())
            .with_version_providers(vec![Arc::new(FixedVersion)]),
    );
    let task_scope = ContextScope::Task {
        task_id: task_id.clone(),
    };
    let selected = "https://github.com/example/fixture/issues/11?fixture=private-origin";
    let excluded = "https://github.com/example/fixture/issues/12";
    let repository_only = "https://github.com/example/fixture/issues/13";
    for (scope, url) in [
        (task_scope.clone(), selected),
        (task_scope, excluded),
        (ContextScope::Repository, repository_only),
    ] {
        context
            .attach_scope_resource(&AttachContextRequest {
                scope: ContextScopeRequest {
                    cwd: workspace.clone(),
                    scope,
                },
                url: url.into(),
                source: "user".into(),
            })
            .unwrap();
    }
    context
        .set_repository_preference(&workspace, excluded, ContextPreference::Exclude)
        .unwrap();

    let service = dispatching_service(
        authority,
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    )
    .with_work_context(Some(context));
    let (release_tx, release_rx) = mpsc::channel();
    let worker = Arc::new(HoldingParallelAgentWorkerPort::new(release_rx));
    let (event_sender, event_receiver) = mpsc::channel();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 3412,
            enqueue_trigger: Some(ParallelModeAutomationTrigger::TaskIntakeAfterEpoch),
            planning,
            turn_service: ParallelModeTurnService::new(service.clone()),
            worker_port: worker.clone(),
            event_sender,
        });
    assert_eq!(result.outcome.launched_task_ids, vec![task_id.clone()]);
    assert!(worker.wait_for_captured_launch());
    let launches = worker.launches();
    release_tx.send(()).unwrap();
    event_receiver
        .recv_timeout(WORKER_FINALIZATION_TIMEOUT)
        .unwrap();

    assert!(
        launches[0].prompt.contains(
            "[description]\nUser prompt:\n\nUpdate the retry code. Keep the old API and set the retry limit to 5"
        ),
        "{}",
        launches[0].prompt
    );
    let (_, manifest) = launches[0]
        .prompt
        .split_once("Task document manifest (observed ledger metadata):\n")
        .unwrap();
    let manifest: serde_json::Value = serde_json::from_str(manifest).unwrap();
    assert_eq!(manifest["taskId"], task_id);
    let repository = identity.repository_identity(&workspace).unwrap();
    let manifest_id = manifest["manifestId"].as_str().unwrap();
    let stored = ledger
        .load_manifest(&repository, manifest_id)
        .unwrap()
        .unwrap();
    let selected_entries: Vec<_> = stored
        .entries
        .iter()
        .filter(|entry| entry.selected)
        .collect();
    assert_eq!(selected_entries.len(), 1);
    assert!(selected_entries[0].key.ends_with("#11"));
    assert_eq!(
        selected_entries[0].observed_version.as_deref(),
        Some("fixture-v1")
    );
    assert_eq!(
        manifest["entries"],
        serde_json::to_value(selected_entries).unwrap()
    );
    assert!(!launches[0].prompt.contains("private-origin"));
}

pub(super) fn unstarted_worker_request(
    workspace: &str,
    lease: &ParallelModeSlotLeaseSnapshot,
) -> ParallelDispatchWorkerRequest {
    let mut request = worker_request_with_secret_bodies();
    request.planning_workspace_directory = workspace.to_string();
    request.worktree_directory = lease.worktree_path.clone();
    request.handoff_task.task_id = lease.task_id.clone();
    request.expected_lease = lease.clone();
    request
}

#[test]
fn an_operator_stop_before_the_turn_frees_the_slot_and_does_not_block_the_task() {
    let repo = TempGitRepo::new("operator-stop-before-turn");
    let workspace = repo.workspace_dir();
    let service = test_parallel_mode_service();
    let lease = service
        .acquire_slot_lease(
            &workspace,
            sample_lease_request("task-1", "Task One", "agent-1", "task-one"),
        )
        .unwrap();
    let worker = Arc::new(CountingParallelAgentWorkerPort::default());

    // 새 guard 에는 열린 epoch 가 없다. 배분한 뒤 사용자가 병렬 모드를 끈 상태와 같다.
    let result = run_parallel_dispatch_worker(
        unstarted_worker_request(&workspace, &lease),
        worker.clone(),
        ParallelModeTurnService::new(service)
            .with_automation_guard(ParallelModeAutomationGuard::default()),
        build_test_planning_services(Arc::new(SqlitePlanningAuthorityAdapter::new())),
    );

    assert_eq!(worker.launch_count(), 0);
    let projection = SqlitePlanningAuthorityAdapter::load_runtime_projections(&workspace).unwrap();
    assert!(
        !projection.slot_leases.contains_key(&lease.slot_id),
        "{:?}",
        result.notices
    );
    assert!(projection.task_dispatch_blocks.is_empty());
}

#[test]
fn dispatch_orchestrator_reports_slot_lease_persistence_failures() {
    let repo = TempGitRepo::new("orchestrator-slot-lease-fails");
    let workspace_dir = repo.workspace_dir();
    let inner_authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let authority = Arc::new(FaultyPlanningAuthorityAdapter::new(inner_authority.clone()));
    let planning = build_test_planning_services(inner_authority);
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);

    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(234),
        )
        .expect("dispatch command should enqueue");

    let service = Arc::new(service);
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    authority.fail_slot_lease_upsert_after(0);
    let blocked = with_akra_event_trace(|| {
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 234,
            enqueue_trigger: None,
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        })
    });

    assert!(blocked.outcome.launched_task_ids.is_empty());
    assert!(
        blocked
            .outcome
            .blocked_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("worker launch blocked"))
    );
    assert!(
        event_receiver
            .recv_timeout(Duration::from_millis(50))
            .is_err()
    );
    assert_eq!(worker_port.launch_count(), 0);
}

#[test]
fn dispatch_orchestrator_keeps_partial_launch_when_later_slot_lease_fails() {
    let repo = TempGitRepo::new("orchestrator-partial-slot-lease-failure");
    let workspace_dir = repo.workspace_dir();
    let inner_authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let authority = Arc::new(FaultyPlanningAuthorityAdapter::new(inner_authority.clone()));
    let planning = build_test_planning_services(inner_authority);
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_tasks(&planning, &workspace_dir, 2);

    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(235),
        )
        .expect("dispatch command should enqueue");

    let service = Arc::new(service);
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, _event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    authority.fail_slot_lease_upsert_after(1);
    let partial = with_akra_event_trace(|| {
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir,
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 235,
            enqueue_trigger: None,
            planning,
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        })
    });

    assert_eq!(partial.outcome.launched_task_ids.len(), 1);
    assert!(partial.outcome.status_copy_input.contains("blocked:"));
    assert!(
        worker_port.wait_for_launches(1),
        "worker did not enter its launch method before the bounded event wait"
    );
    assert_eq!(worker_port.launch_count(), 1);
}

#[test]
fn dispatch_orchestrator_loop_claims_one_durable_command_across_two_ticks() {
    let repo = TempGitRepo::new("orchestrator-loop-claim-once");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);

    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    assert!(planning_projection.has_actionable_queue_head());
    assert_eq!(
        service
            .enqueue_dispatch_commands_for_event(
                &workspace_dir,
                ParallelModeRuntimeEvent::TaskIntakeCommitted,
                &planning_projection,
                Some(1),
            )
            .expect("dispatch command should enqueue"),
        1
    );

    let service = Arc::new(service);
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let barrier = Arc::new(Barrier::new(3));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let service = service.clone();
        let planning = planning.clone();
        let worker_port = worker_port.clone();
        let workspace_dir = workspace_dir.clone();
        let barrier = barrier.clone();
        handles.push(thread::spawn(move || {
            let (event_sender, _event_receiver) =
                mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
            barrier.wait();
            service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
                workspace_directory: workspace_dir,
                trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
                epoch_id: 1,
                enqueue_trigger: None,
                planning,
                worker_port,
                turn_service: ParallelModeTurnService::new((*service).clone()),
                event_sender,
            })
        }));
    }
    barrier.wait();
    let results = handles
        .into_iter()
        .map(|handle| handle.join().expect("loop tick should not panic"))
        .collect::<Vec<_>>();

    assert_eq!(
        results
            .iter()
            .map(|result| result.outcome.launched_task_ids.len())
            .sum::<usize>(),
        1
    );
    assert!(
        worker_port.wait_for_launches(1),
        "worker did not enter its launch method before the bounded event wait"
    );
    assert_eq!(worker_port.launch_count(), 1);

    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(projections.dispatch_commands.len(), 1);
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Completed
    );
}

#[test]
fn slot_capacity_available_event_dispatches_next_ready_task_when_only_one_slot_is_idle() {
    let repo = TempGitRepo::new("orchestrator-capacity-continuation");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_tasks(&planning, &workspace_dir, DEFAULT_POOL_SIZE + 1);

    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    service
        .acquire_slot_lease(
            &workspace_dir,
            sample_lease_request(
                "already-running-1",
                "Already Running 1",
                "agent-already-running-1",
                "already-running-1",
            ),
        )
        .expect("first occupied slot should be leased");
    service
        .acquire_slot_lease(
            &workspace_dir,
            sample_lease_request(
                "already-running-2",
                "Already Running 2",
                "agent-already-running-2",
                "already-running-2",
            ),
        )
        .expect("second occupied slot should be leased");

    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    assert!(planning_projection.has_actionable_queue_head());
    assert_eq!(
        service
            .enqueue_dispatch_commands_for_event(
                &workspace_dir,
                ParallelModeRuntimeEvent::SlotCapacityAvailable,
                &planning_projection,
                Some(9),
            )
            .expect("capacity event should enqueue dispatch command"),
        1
    );

    let service = Arc::new(service);
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, _event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 9,
            enqueue_trigger: None,
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(result.outcome.idle_slot_count, 1);
    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    assert!(
        worker_port.wait_for_launches(1),
        "worker did not enter its launch method before the bounded event wait"
    );
    assert_eq!(worker_port.launch_count(), 1);

    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(projections.dispatch_commands.len(), 1);
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Completed
    );
}

#[test]
fn dispatch_orchestrator_marks_durable_command_blocked_when_all_slots_are_busy() {
    let repo = TempGitRepo::new("orchestrator-no-idle-slot");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);

    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    for slot_number in 1..=DEFAULT_POOL_SIZE {
        service
            .acquire_slot_lease(
                &workspace_dir,
                sample_lease_request(
                    &format!("busy-task-{slot_number}"),
                    &format!("Busy Task {slot_number}"),
                    &format!("busy-agent-{slot_number}"),
                    &format!("busy-task-{slot_number}"),
                ),
            )
            .expect("busy slot should be leased");
    }
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(12),
        )
        .expect("dispatch command should enqueue");

    let service = Arc::new(service);
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result = with_akra_event_trace(|| {
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 12,
            enqueue_trigger: None,
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        })
    });

    assert_eq!(result.outcome.idle_slot_count, 0);
    assert!(result.outcome.launched_task_ids.is_empty());
    assert_eq!(
        result.outcome.blocked_reason.as_deref(),
        Some("no idle slot is available for auto dispatch")
    );
    assert!(
        event_receiver
            .recv_timeout(Duration::from_millis(50))
            .is_err()
    );
    assert_eq!(worker_port.launch_count(), 0);

    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Blocked
    );
    assert!(
        projections.dispatch_commands[0]
            .status_detail
            .as_deref()
            .expect("blocked command should keep status detail")
            .contains("no idle slot is available")
    );
}

#[test]
fn dispatch_orchestrator_marks_stale_command_blocked_when_queue_has_no_candidates() {
    let repo = TempGitRepo::new("orchestrator-no-candidate");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    let command = ParallelModeDispatchCommandSnapshot::dispatch_ready_queue(
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
        Some("stale-head-signature".to_string()),
        Some(13),
        "2026-05-12T00:00:00Z",
    );
    authority
        .enqueue_runtime_dispatch_command(&workspace_dir, &command)
        .expect("stale durable command should persist");

    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 13,
            enqueue_trigger: None,
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert!(result.outcome.launched_task_ids.is_empty());
    assert_eq!(
        result.outcome.blocked_reason.as_deref(),
        Some("no actionable queue task to auto dispatch")
    );
    assert!(
        event_receiver
            .recv_timeout(Duration::from_millis(50))
            .is_err()
    );
    assert_eq!(worker_port.launch_count(), 0);

    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Blocked
    );
}

#[test]
fn dispatch_orchestrator_reports_excluded_leased_task_when_idle_slots_remain() {
    let repo = TempGitRepo::new("orchestrator-excluded-leased-task");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    let queue_head = planning_projection
        .queue_head()
        .expect("ready task should become queue head");

    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    service
        .acquire_slot_lease(
            &workspace_dir,
            ParallelModeSlotLeaseRequest::from_task_identity_with_agent_id(
                &queue_head.task_id,
                &queue_head.task_title,
                "agent-existing",
            ),
        )
        .expect("same queue task should already be leased");
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(15),
        )
        .expect("dispatch command should enqueue");

    let service = Arc::new(service);
    let worker_port = Arc::new(CountingParallelAgentWorkerPort::default());
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result = with_akra_event_trace(|| {
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 15,
            enqueue_trigger: None,
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        })
    });

    assert!(result.outcome.launched_task_ids.is_empty());
    assert!(
        result
            .outcome
            .blocked_reason
            .as_deref()
            .is_some_and(|reason| reason
                .contains("no undispatched queue task available for auto dispatch / excluded:"))
    );
    assert_eq!(worker_port.launch_count(), 0);
    assert!(
        event_receiver
            .recv_timeout(Duration::from_millis(50))
            .is_err()
    );

    let projections = authority
        .load_runtime_projections(&workspace_dir)
        .expect("runtime projections should load");
    assert_eq!(
        projections.dispatch_commands[0].state,
        ParallelModeDispatchCommandState::Blocked
    );
    assert!(
        projections.dispatch_commands[0]
            .status_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("excluded:"))
    );
}

fn run_completed_worker_with_finalize_fault(
    repo_name: &str,
    epoch_id: u64,
    configure_fault: impl FnOnce(&FaultyPlanningAuthorityAdapter),
) -> (ParallelModeControlPlaneWorkerEventKind, Vec<String>) {
    let repo = TempGitRepo::new(repo_name);
    let workspace_dir = repo.workspace_dir();
    let inner_authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let authority = Arc::new(FaultyPlanningAuthorityAdapter::new(inner_authority.clone()));
    let planning = build_test_planning_services(inner_authority);
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);

    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(epoch_id),
        )
        .expect("dispatch command should enqueue");
    configure_fault(authority.as_ref());

    let worker_port = Arc::new(CompletingParallelAgentWorkerPort::default());
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir,
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id,
            enqueue_trigger: None,
            planning,
            worker_port,
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    let worker_event = match event_receiver
        .recv_timeout(WORKER_FINALIZATION_TIMEOUT)
        .expect("worker finalization event should arrive")
    {
        ParallelModeOrchestratorLoopEvent::WorkerEvent(event) => event,
        ParallelModeOrchestratorLoopEvent::ConversationRuntimeNotice(notice) => {
            panic!("unexpected runtime notice: {notice}")
        }
    };
    (worker_event.kind, worker_event.notices)
}

#[test]
fn completed_worker_stream_does_not_complete_when_commit_ready_persistence_fails() {
    let (kind, notices) = run_completed_worker_with_finalize_fault(
        "orchestrator-commit-ready-persistence-failed",
        237,
        FaultyPlanningAuthorityAdapter::fail_commit_ready_upsert,
    );

    assert_eq!(kind, ParallelModeControlPlaneWorkerEventKind::StreamFailed);
    assert!(
        notices.iter().any(|notice| {
            notice.contains("scripted commit-ready session detail upsert failure")
        })
    );
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains("stage: commit_ready_persistence"))
    );
}

#[test]
fn commit_ready_authority_commit_survives_mirror_and_follow_up_projection_failures() {
    let repo = TempGitRepo::new("commit-ready-authority-proof-with-broken-mirror");
    let workspace_dir = repo.workspace_dir();
    let inner_authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let authority = Arc::new(FaultyPlanningAuthorityAdapter::new(inner_authority));
    let service = dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    );
    let lease = service
        .acquire_slot_lease(
            &workspace_dir,
            sample_lease_request("task-1", "Task One", "agent-1", "task-one"),
        )
        .expect("slot lease should be acquired");
    service
        .mark_workspace_slot_running(&lease.worktree_path)
        .expect("slot should transition to running");
    authority.fault_after_commit_ready_upsert();

    let outcome = service
        .mark_workspace_commit_ready(
            &lease.worktree_path,
            "official refresh committed before mirror projection",
        )
        .expect("authority commit should make commit-ready durable")
        .expect("running lease should transition to commit-ready");

    assert!(outcome.notices.iter().any(|notice| {
        notice.contains("commit-ready authority proof was persisted")
            && notice.contains("runtime mirror could not be updated")
    }));
    let read_error = authority
        .load_runtime_projections(&workspace_dir)
        .expect_err("the scripted post-commit projection read should remain unused");
    assert!(
        read_error
            .to_string()
            .contains("scripted one-shot runtime projection load failure")
    );
    let projection = authority
        .load_runtime_projections(&workspace_dir)
        .expect("authority projection should recover after the one-shot failure");
    let detail = projection
        .session_details
        .iter()
        .find(|detail| detail.session_key == lease.session_key())
        .expect("authority should retain the committed session detail");
    assert_eq!(detail.state_label, "commit_ready");
    assert_eq!(detail.completion_state_label, "commit_ready");
    assert_eq!(
        detail.authority_refresh_outcome,
        "official refresh committed before mirror projection"
    );
}

#[test]
fn completed_worker_stream_does_not_complete_when_distributor_enqueue_fails() {
    let (kind, notices) = run_completed_worker_with_finalize_fault(
        "orchestrator-distributor-enqueue-failed",
        238,
        FaultyPlanningAuthorityAdapter::fail_distributor_queue_upsert,
    );

    assert_eq!(kind, ParallelModeControlPlaneWorkerEventKind::StreamFailed);
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains("scripted distributor queue upsert failure"))
    );
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains("stage: distributor_enqueue"))
    );
    assert!(
        notices
            .iter()
            .any(|notice| { notice.contains("durable commit-ready result remains available") })
    );
}

#[test]
fn missing_terminal_event_preserves_unconfirmed_producer_receipt_reason() {
    let repo = TempGitRepo::new("orchestrator-missing-terminal-unconfirmed");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);

    let service = Arc::new(dispatching_service(
        authority,
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(239),
        )
        .expect("dispatch command should enqueue");

    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir,
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 239,
            enqueue_trigger: None,
            planning,
            worker_port: Arc::new(MissingTerminalUnconfirmedParallelAgentWorkerPort),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    let worker_event = match event_receiver
        .recv_timeout(WORKER_FINALIZATION_TIMEOUT)
        .expect("worker failure event should arrive")
    {
        ParallelModeOrchestratorLoopEvent::WorkerEvent(event) => event,
        ParallelModeOrchestratorLoopEvent::ConversationRuntimeNotice(notice) => {
            panic!("unexpected runtime notice: {notice}")
        }
    };
    assert_eq!(
        worker_event.kind,
        ParallelModeControlPlaneWorkerEventKind::StreamFailed
    );
    assert!(worker_event.notices.iter().any(|notice| {
        notice.contains(
            "recovery pending: upstream completed; application delivery unconfirmed (disconnected)",
        )
    }));
    assert!(
        worker_event
            .notices
            .iter()
            .any(|notice| notice.contains("Unconfirmed(Disconnected)"))
    );
}

#[test]
fn completed_worker_stream_records_official_completion_and_sends_worker_event() {
    let repo = TempGitRepo::new("orchestrator-worker-completed");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services(authority.clone());
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);

    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(14),
        )
        .expect("dispatch command should enqueue");

    let worker_port = Arc::new(CompletingParallelAgentWorkerPort::default());
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 14,
            enqueue_trigger: None,
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    let worker_event = match event_receiver
        .recv_timeout(WORKER_FINALIZATION_TIMEOUT)
        .expect("worker completion event should arrive")
    {
        ParallelModeOrchestratorLoopEvent::WorkerEvent(event) => event,
        ParallelModeOrchestratorLoopEvent::ConversationRuntimeNotice(notice) => {
            panic!("unexpected runtime notice: {notice}")
        }
    };
    assert_eq!(
        worker_event.kind,
        ParallelModeControlPlaneWorkerEventKind::Completed
    );
    assert_eq!(worker_event.epoch_id, 14);
    assert_eq!(worker_port.launch_count(), 1);
    assert!(
        worker_event
            .notices
            .iter()
            .any(|notice| notice.contains("commit-ready result entered the distributor queue"))
    );
}

#[test]
fn completed_worker_stream_reports_failed_official_completion_refresh() {
    let repo = TempGitRepo::new("orchestrator-official-refresh-failed");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services_with_worker(
        authority.clone(),
        Arc::new(FailingPlanningWorkerPort),
    );
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);

    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(16),
        )
        .expect("dispatch command should enqueue");

    let worker_port = Arc::new(CompletingParallelAgentWorkerPort::default());
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result = with_akra_event_trace(|| {
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir.clone(),
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 16,
            enqueue_trigger: None,
            planning: planning.clone(),
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        })
    });

    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    let worker_event = match event_receiver
        .recv_timeout(WORKER_FINALIZATION_TIMEOUT)
        .expect("worker failure event should arrive")
    {
        ParallelModeOrchestratorLoopEvent::WorkerEvent(event) => event,
        ParallelModeOrchestratorLoopEvent::ConversationRuntimeNotice(notice) => {
            panic!("unexpected runtime notice: {notice}")
        }
    };
    assert_eq!(
        worker_event.kind,
        ParallelModeControlPlaneWorkerEventKind::StreamFailed
    );
    assert_eq!(worker_event.epoch_id, 16);
    assert_eq!(worker_port.launch_count(), 1);
    assert!(
        worker_event
            .notices
            .iter()
            .any(|notice| notice.contains("parallel official completion refresh failed")),
        "notices: {:?}",
        worker_event.notices
    );
}

#[test]
fn completed_worker_stream_reports_repair_request_as_stream_failure() {
    let repo = TempGitRepo::new("orchestrator-official-refresh-repair-request");
    let workspace_dir = repo.workspace_dir();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = build_test_planning_services_with_worker(
        authority.clone(),
        Arc::new(RepairRequestPlanningWorkerPort),
    );
    bootstrap_planning_workspace(&planning, &workspace_dir);
    commit_ready_queue_task(&planning, &workspace_dir);

    let service = Arc::new(dispatching_service(
        authority.clone(),
        Arc::new(FakeGithubAutomationPort::ready()),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ));
    let planning_projection = planning
        .runtime
        .load_runtime_projection_or_invalid(&workspace_dir);
    service
        .enqueue_dispatch_commands_for_event(
            &workspace_dir,
            ParallelModeRuntimeEvent::TaskIntakeCommitted,
            &planning_projection,
            Some(236),
        )
        .expect("dispatch command should enqueue");

    let worker_port = Arc::new(CompletingParallelAgentWorkerPort::default());
    let (event_sender, event_receiver) = mpsc::channel::<ParallelModeOrchestratorLoopEvent>();
    let result =
        service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
            workspace_directory: workspace_dir,
            trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            epoch_id: 236,
            enqueue_trigger: None,
            planning,
            worker_port: worker_port.clone(),
            turn_service: ParallelModeTurnService::new((*service).clone()),
            event_sender,
        });

    assert_eq!(result.outcome.launched_task_ids.len(), 1);
    let worker_event = match event_receiver
        .recv_timeout(WORKER_FINALIZATION_TIMEOUT)
        .expect("worker repair event should arrive")
    {
        ParallelModeOrchestratorLoopEvent::WorkerEvent(event) => event,
        ParallelModeOrchestratorLoopEvent::ConversationRuntimeNotice(notice) => {
            panic!("unexpected runtime notice: {notice}")
        }
    };
    assert_eq!(
        worker_event.kind,
        ParallelModeControlPlaneWorkerEventKind::StreamFailed
    );
    assert_eq!(worker_event.epoch_id, 236);
    assert!(
        worker_event
            .notices
            .iter()
            .any(|notice| notice.contains("parallel official completion refresh blocked")),
        "notices: {:?}",
        worker_event.notices
    );
}
