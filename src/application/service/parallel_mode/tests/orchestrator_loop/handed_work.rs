//! 맡긴 일이 실제 장부, 실제 Git 과 실제 배정으로 도는 길이다 (plan 65 C5, #4450). GitHub 와 봇만 가짜이다.
use super::*;
use crate::application::port::inbound::stored_command_port::StoredCommandRejection;
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::port::outbound::project_context_store_port::ProjectContextStorePort;
use crate::application::service::handed_work::HandedWorkService;
use crate::domain::handed_work::{
    HANDED_WORK_MARK, HandedWorkFailure, HandedWorkRequest, HandedWorkState, HandedWorkTerms,
};
use crate::domain::kernel_spec::ReasonCode;
use crate::domain::planning::{TaskAcceptanceChannel, TaskAcceptanceCriterion};

mod locks;
mod pull_title;
mod slot;

const ATTEMPT: &str = "attempt-1";
const EPOCH: u64 = 4450;

struct Kernel {
    repo: TempGitRepo,
    workspace: String,
    github: FakeGithubAutomationPort,
    /// 맡긴 일의 글을 쓴 봇이 본 프로젝트와, 그 잠금의 장부이다.
    seen: Vec<String>,
    granted: Vec<String>,
    locks: Option<Arc<dyn ProjectContextStorePort>>,
}

impl Kernel {
    fn new(prefix: &str) -> Self {
        crate::test_utils::install_test_runtime_roots();
        let repo = TempGitRepo::new(prefix);
        let workspace = repo.workspace_dir();
        bootstrap_planning_workspace(&planning(), &workspace);
        Self {
            repo,
            workspace,
            // 이 저장소는 승인 없이 합치는 배달도 허락한다. 그래도 맡긴 일의 PR 은 열린 채로 남아야 한다.
            github: FakeGithubAutomationPort::ready(),
            seen: Vec::new(),
            granted: Vec::new(),
            locks: None,
        }
    }

    /// 부를 때마다 새로 만든다. 그래서 아래 시험은 모두 다시 시작한 kernel 이 장부만 읽는 것과 같다.
    fn work(&self) -> HandedWorkService {
        crate::composition::handed_work::build()
    }

    fn hand_over(&self, attempt_id: &str, start: Option<&str>) -> anyhow::Result<String> {
        self.work().hand_over(
            &self.workspace,
            &HandedWorkRequest {
                attempt_id: attempt_id.into(),
                title: "Add the export button".into(),
                task: "Write the button that saves the list as CSV.".into(),
                terms: HandedWorkTerms {
                    base_branch: POOL_BASELINE_BRANCH.into(),
                    start_commit_sha: start.map(Into::into),
                    seen_projects: self.seen.clone(),
                    granted_projects: self.granted.clone(),
                },
            },
        )
    }

    fn look(&self) -> HandedWorkState {
        self.work().look(&self.workspace, ATTEMPT).unwrap()
    }

    fn service(&self) -> ParallelModeService {
        test_parallel_mode_service_with_autonomous_github(Arc::new(self.github.clone()))
            .with_parallel_agent_profile_service(
                crate::test_utils::kernel_services::workspace_agent_profiles(),
            )
            .with_project_context(self.locks.clone())
    }

    /// 저장된 배정 명령 하나로 풀을 한 번 깨운다.
    fn dispatch(
        &self,
        worker_port: Arc<dyn ParallelAgentWorkerPort>,
    ) -> (
        Vec<String>,
        mpsc::Receiver<ParallelModeOrchestratorLoopEvent>,
    ) {
        let service = Arc::new(self.service());
        let (event_sender, events) = mpsc::channel();
        let result =
            service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
                workspace_directory: self.workspace.clone(),
                trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
                epoch_id: EPOCH,
                enqueue_trigger: None,
                planning: planning(),
                worker_port,
                turn_service: ParallelModeTurnService::new((*service).clone()),
                event_sender,
            });
        (result.outcome.launched_task_ids, events)
    }

    /// 맡긴 쪽이 다시 보내 풀을 깨워도 봇이 시작하지 않는다.
    fn assert_never_runs_again(&self) {
        self.hand_over(ATTEMPT, None).unwrap();
        let worker = Arc::new(CountingParallelAgentWorkerPort::default());
        let (launched, _events) = self.dispatch(worker.clone());
        assert_eq!(launched, Vec::<String>::new());
        assert_eq!(worker.launch_count(), 0);
    }

    fn runtime(&self) -> PlanningAuthorityRuntimeProjectionSnapshot {
        PlanningAuthorityPort::load_runtime_projections(
            &SqlitePlanningAuthorityAdapter::new(),
            &self.workspace,
        )
        .unwrap()
    }

    fn head(&self, folder: &str) -> String {
        run_command("git", ["-C", folder, "rev-parse", "HEAD"], None).unwrap()
    }

    fn remote_integration_head(&self) -> String {
        let branch = format!("refs/heads/{POOL_BASELINE_BRANCH}");
        run_command(
            "git",
            [
                "-C",
                &self.workspace,
                "ls-remote",
                DEFAULT_PUSH_REMOTE_NAME,
                &branch,
            ],
            None,
        )
        .unwrap()
    }
}

/// 맡긴 일은 계획 작업자를 부르지 않는다 (#4713). 부르면 끝난 일이 실패로 적힌다.
fn planning() -> PlanningServices {
    build_test_planning_services_with_worker(
        Arc::new(SqlitePlanningAuthorityAdapter::new()),
        Arc::new(FailingPlanningWorkerPort),
    )
}

fn task_status(workspace: &str, task_id: &str) -> TaskStatus {
    let tasks = SqlitePlanningAuthorityAdapter::new()
        .load_task_authority_snapshot(workspace)
        .unwrap()
        .unwrap()
        .task_authority
        .tasks;
    let mut found = tasks.into_iter().filter(|task| task.id == task_id);
    found.next().unwrap().status
}

fn finished(events: &mpsc::Receiver<ParallelModeOrchestratorLoopEvent>) {
    events
        .recv_timeout(WORKER_FINALIZATION_TIMEOUT)
        .expect("the worker should finish");
}

const fn failed(reason: HandedWorkFailure) -> HandedWorkState {
    HandedWorkState::Failed { reason }
}

#[test]
fn an_attempt_handed_over_twice_is_one_task_and_one_run() {
    let kernel = Kernel::new("handed-twice");
    assert_eq!(kernel.look(), HandedWorkState::NotKnown);

    let task_id = kernel.hand_over(ATTEMPT, None).unwrap();
    assert_eq!(kernel.look(), HandedWorkState::Waiting);
    // 답을 잃은 쪽은 같은 id 로 다시 보낸다. 다른 조건이 와도 처음 받은 일이 그대로이다.
    assert_eq!(
        kernel.hand_over(ATTEMPT, Some(&"f".repeat(40))).unwrap(),
        task_id
    );
    assert_eq!(kernel.look(), HandedWorkState::Waiting);

    let (release, held) = mpsc::channel();
    let worker = Arc::new(HoldingParallelAgentWorkerPort::new(held));
    let (launched, events) = kernel.dispatch(worker.clone());
    assert_eq!(launched, std::slice::from_ref(&task_id));
    assert!(worker.wait_for_captured_launch());
    let launch = worker.launches().remove(0);
    // 대화를 모으는 쪽은 첫 글의 맨 앞만 보고 이 대화를 뺀다 (#4703).
    assert!(launch.prompt.starts_with(HANDED_WORK_MARK));
    assert!(
        launch.prompt.contains("saves the list as CSV"),
        "{}",
        launch.prompt
    );
    assert_eq!(
        kernel.head(&launch.cwd),
        kernel.head(&kernel.workspace),
        "without a start commit the work starts at the integration branch"
    );
    assert_ne!(current_branch(Path::new(&launch.cwd)), POOL_BASELINE_BRANCH);
    assert_eq!(kernel.look(), HandedWorkState::Running);

    // 도는 동안 다시 보내도 봇은 하나이다.
    assert_eq!(kernel.hand_over(ATTEMPT, None).unwrap(), task_id);
    let (again, _events) = kernel.dispatch(worker.clone());
    assert_eq!(again, Vec::<String>::new());
    assert_eq!(worker.launch_count(), 1);
    release.send(()).unwrap();
    finished(&events);
}

#[test]
fn a_start_commit_is_where_the_new_branch_starts() {
    let kernel = Kernel::new("handed-start");
    let root = &kernel.repo.repo_root;
    run_git(root, &["checkout", "-qb", "dot/partial"]);
    kernel
        .repo
        .commit_file_in_slot(root, "partial.txt", "partial\n", "Partial work");
    run_git(
        root,
        &["push", "-q", DEFAULT_PUSH_REMOTE_NAME, "dot/partial"],
    );
    let start = kernel.head(&kernel.workspace);
    run_git(root, &["checkout", "-q", POOL_BASELINE_BRANCH]);

    kernel.hand_over(ATTEMPT, Some(&start)).unwrap();
    let (release, held) = mpsc::channel();
    let worker = Arc::new(HoldingParallelAgentWorkerPort::new(held));
    let (launched, events) = kernel.dispatch(worker.clone());

    assert_eq!(launched.len(), 1);
    assert!(worker.wait_for_captured_launch());
    let cwd = worker.launches().remove(0).cwd;
    assert_eq!(kernel.head(&cwd), start);
    assert!(
        !["dot/partial", POOL_BASELINE_BRANCH].contains(&current_branch(Path::new(&cwd)).as_str())
    );
    release.send(()).unwrap();
    finished(&events);
}

#[test]
fn a_start_commit_that_cannot_be_fetched_ends_the_attempt() {
    let kernel = Kernel::new("handed-start-missing");
    kernel.hand_over(ATTEMPT, Some(&"f".repeat(40))).unwrap();
    let worker = Arc::new(CountingParallelAgentWorkerPort::default());

    let (launched, _events) = kernel.dispatch(worker.clone());

    assert_eq!(launched, Vec::<String>::new());
    assert_eq!(worker.launch_count(), 0);
    assert_eq!(
        kernel.look(),
        failed(HandedWorkFailure::StartCommitUnavailable)
    );
    assert!(kernel.runtime().slot_leases.is_empty());
    kernel.assert_never_runs_again();

    // 다시 시키는 길은 새 시도이다.
    kernel.hand_over("attempt-2", None).unwrap();
    assert_eq!(kernel.dispatch(worker).0.len(), 1);
}

#[test]
fn finished_work_leaves_a_new_pull_request_open() {
    let kernel = Kernel::new("handed-pull");
    let before = kernel.remote_integration_head();
    kernel.hand_over(ATTEMPT, None).unwrap();

    let (launched, events) =
        kernel.dispatch(Arc::new(CompletingParallelAgentWorkerPort::default()));
    assert_eq!(launched.len(), 1);
    finished(&events);
    assert_eq!(
        task_status(&kernel.workspace, &launched[0]),
        TaskStatus::Done
    );
    kernel
        .service()
        .process_distributor_queue(&kernel.workspace)
        .unwrap();

    let runtime = kernel.runtime();
    let delivery = &runtime.distributor_queue_records[0];
    let pull = HandedWorkState::Pull {
        number: kernel.github.ensured_pull_request.number,
        head_sha: delivery.source_commit_sha.clone(),
    };
    assert_eq!(kernel.look(), pull, "{delivery:#?}");
    assert_eq!(
        kernel.github.base_branch.lock().unwrap().as_deref(),
        Some(POOL_BASELINE_BRANCH)
    );
    assert!(
        delivery.integration_note.contains("permit_missing"),
        "{}",
        delivery.integration_note
    );
    let operations = kernel.github.operations.lock().unwrap().clone();
    assert!(
        !operations
            .iter()
            .any(|operation| operation.starts_with("push-integration:")),
        "{operations:?}"
    );
    assert_eq!(kernel.remote_integration_head(), before);

    // 병렬 모드를 다시 켜면 배달의 줄이 지워질 수 있다. 그 뒤에도 답은 같고 봇은 다시 돌지 않는다.
    SqlitePlanningAuthorityAdapter::new()
        .clear_parallel_runtime_projections(&kernel.workspace, "handed work test")
        .unwrap();
    assert_eq!(kernel.look(), pull);
    kernel.assert_never_runs_again();
}

/// 사람이 필수 기준을 더했으면 kernel 은 끝났다고 적지 않는다. 검사가 실패한 실행도 완료까지 오기 때문이다 (#4713).
#[test]
fn work_with_an_essential_criterion_is_not_called_done() {
    let kernel = Kernel::new("handed-criterion");
    let task_id = kernel.hand_over(ATTEMPT, None).unwrap();
    let store = SqlitePlanningAuthorityAdapter::new();
    let stored = store.load_task_authority_snapshot(&kernel.workspace);
    let mut stored = stored.unwrap().unwrap();
    for task in &mut stored.task_authority.tasks {
        task.acceptance_revision += 1;
        task.acceptance = vec![TaskAcceptanceCriterion {
            id: "seen".into(),
            scenario: "A person sees the button.".into(),
            channel: TaskAcceptanceChannel::Screen,
            essential: true,
            verification_recipe: None,
        }];
    }
    let commit = PlanningTaskAuthorityCommit {
        observed_planning_revision: Some(stored.planning_revision),
        task_authority: &stored.task_authority,
        queue_projection: &stored.queue_projection,
    };
    store
        .commit_task_authority_snapshot(&kernel.workspace, commit)
        .unwrap();

    let (launched, events) =
        kernel.dispatch(Arc::new(CompletingParallelAgentWorkerPort::default()));
    assert_eq!(launched, std::slice::from_ref(&task_id));
    finished(&events);

    assert_eq!(kernel.runtime().distributor_queue_records.len(), 1);
    assert!(!task_status(&kernel.workspace, &task_id).is_terminal());
    kernel.assert_never_runs_again();
}

#[test]
fn a_blocked_delivery_is_a_failure_only_when_the_kernel_stops_trying() {
    let kernel = Kernel::new("handed-blocked");
    *kernel.github.ensure_error.lock().unwrap() = Some("GitHub did not answer".into());
    kernel.hand_over(ATTEMPT, None).unwrap();
    let (_launched, events) =
        kernel.dispatch(Arc::new(CompletingParallelAgentWorkerPort::default()));
    finished(&events);
    kernel
        .service()
        .process_distributor_queue(&kernel.workspace)
        .unwrap();

    // 처음 막힌 배달은 다시 시도할 시각이 아직 없다. 그래도 kernel 이 다시 시도하므로 끝이 아니다.
    let first = kernel.runtime().distributor_queue_records.remove(0);
    assert_eq!(first.queue_state, ParallelModeQueueItemState::Blocked);
    assert_eq!(first.retry_not_before, None);
    assert_eq!(kernel.look(), HandedWorkState::Running, "{first:#?}");

    let store = SqlitePlanningAuthorityAdapter::new();
    let record = |change: &dyn Fn(&mut PlanningAuthorityDistributorQueueRecord)| {
        let mut record = first.clone();
        change(&mut record);
        PlanningAuthorityPort::upsert_runtime_distributor_queue_record(
            &store,
            &kernel.workspace,
            &record,
        )
        .unwrap();
    };
    let blocked = failed(HandedWorkFailure::DeliveryBlocked);
    record(&|record| record.integration_note = "the source branch moved".into());
    assert_eq!(kernel.look(), blocked);
    record(&|record| {
        record.retry_attempts = 8;
        record.retry_not_before = Some("2026-01-01T00:00:00Z".into());
    });
    assert_eq!(kernel.look(), blocked);

    store
        .clear_parallel_runtime_projections(&kernel.workspace, "handed work test")
        .unwrap();
    assert_eq!(kernel.look(), blocked);
    kernel.assert_never_runs_again();
}

#[test]
fn a_worker_that_does_not_start_is_not_tried_again() {
    let kernel = Kernel::new("handed-startup");
    kernel.hand_over(ATTEMPT, None).unwrap();

    let (launched, events) = kernel.dispatch(Arc::new(CountingParallelAgentWorkerPort::default()));
    assert_eq!(launched.len(), 1);
    finished(&events);

    assert!(!task_status(&kernel.workspace, &launched[0]).is_terminal());
    assert_eq!(kernel.look(), failed(HandedWorkFailure::StartupFailed));
    SqlitePlanningAuthorityAdapter::new()
        .clear_parallel_runtime_projections(&kernel.workspace, "handed work test")
        .unwrap();
    assert_eq!(kernel.look(), failed(HandedWorkFailure::StartupFailed));
    kernel.assert_never_runs_again();
}

#[test]
fn a_run_that_lost_its_kernel_is_a_failure_and_not_a_new_run() {
    let kernel = Kernel::new("handed-interrupted");
    kernel.hand_over(ATTEMPT, None).unwrap();
    let (release, held) = mpsc::channel();
    let worker = Arc::new(HoldingParallelAgentWorkerPort::new(held));
    let (_launched, events) = kernel.dispatch(worker.clone());
    assert!(worker.wait_for_captured_launch());

    // 새 kernel 은 주인이 죽은 실행의 slot 을 보관하고 놓는다.
    let store = SqlitePlanningAuthorityAdapter::new();
    for slot_id in kernel.runtime().slot_leases.into_keys() {
        PlanningAuthorityPort::remove_runtime_slot_lease(&store, &kernel.workspace, &slot_id)
            .unwrap();
    }

    assert_eq!(kernel.look(), failed(HandedWorkFailure::RunInterrupted));
    kernel.assert_never_runs_again();
    release.send(()).unwrap();
    finished(&events);
}

#[test]
fn work_for_another_base_branch_is_refused_before_it_is_stored() {
    let kernel = Kernel::new("handed-base");
    run_git(
        &kernel.repo.repo_root,
        &["config", "akra.parallelIntegrationBranch", "release"],
    );

    let error = kernel.hand_over(ATTEMPT, None).unwrap_err();

    let refusal = error.downcast_ref::<StoredCommandRejection>().unwrap();
    assert_eq!(refusal.reason, ReasonCode::BaseBranchMismatch);
    assert!(refusal.message.contains("release"), "{}", refusal.message);
    assert_eq!(kernel.look(), HandedWorkState::NotKnown);
}

#[test]
fn a_base_branch_that_changes_before_the_start_ends_the_attempt() {
    let kernel = Kernel::new("handed-base-changed");
    let task_id = kernel.hand_over(ATTEMPT, None).unwrap();
    let root = &kernel.repo.repo_root;
    run_git(root, &["branch", "release"]);
    run_git(root, &["push", "-q", DEFAULT_PUSH_REMOTE_NAME, "release"]);
    run_git(
        root,
        &["config", "akra.parallelIntegrationBranch", "release"],
    );

    // 이미 받은 시도는 바뀐 설정으로 거절하지 않는다. 시작하지 않은 것으로 보이기 때문이다.
    assert_eq!(kernel.hand_over(ATTEMPT, None).unwrap(), task_id);
    let worker = Arc::new(CountingParallelAgentWorkerPort::default());
    let (launched, _events) = kernel.dispatch(worker.clone());

    assert_eq!(launched, Vec::<String>::new());
    assert_eq!(worker.launch_count(), 0);
    assert_eq!(kernel.look(), failed(HandedWorkFailure::BaseBranchChanged));
}

#[test]
fn a_task_that_a_person_cancelled_or_removed_is_closed() {
    for status in [Some(TaskStatus::Cancelled), None] {
        let kernel = Kernel::new("handed-closed");
        let task_id = kernel.hand_over(ATTEMPT, None).unwrap();
        let store = SqlitePlanningAuthorityAdapter::new();
        let stored =
            PlanningTaskRepositoryPort::load_task_authority_snapshot(&store, &kernel.workspace)
                .unwrap()
                .unwrap();
        let mut tasks = stored.task_authority;
        match status {
            Some(status) => {
                tasks
                    .tasks
                    .iter_mut()
                    .find(|task| task.id == task_id)
                    .unwrap()
                    .status = status;
            }
            None => tasks.tasks.retain(|task| task.id != task_id),
        }
        PlanningTaskRepositoryPort::commit_task_authority_snapshot(
            &store,
            &kernel.workspace,
            PlanningTaskAuthorityCommit {
                observed_planning_revision: Some(stored.planning_revision),
                task_authority: &tasks,
                queue_projection: &PriorityQueueProjection {
                    next_task: None,
                    active_tasks: Vec::new(),
                    proposed_tasks: Vec::new(),
                    skipped_tasks: Vec::new(),
                },
            },
        )
        .unwrap();

        assert_eq!(
            kernel.look(),
            failed(HandedWorkFailure::TaskClosed),
            "{status:?}"
        );
    }
}

#[test]
fn implementation_settings_refusal_leaves_handed_work_waiting_and_redispatchable() {
    use crate::application::port::conversation_stream::ConversationStreamSender;
    use crate::application::port::outbound::akra_work_store_port::EngineSettingsPort;
    use crate::application::port::outbound::parallel_agent_worker_port::{
        ParallelAgentWorkerStartAuthorization, WorkerStartDeferred,
    };
    use crate::domain::akra_work::engine::EngineSettings;

    // 0 = explicitly off, 1 = transient unreadable store, 2 = enabled.
    struct Settings(AtomicUsize);
    impl EngineSettingsPort for Settings {
        fn load(&self) -> EngineSettings {
            self.try_load().unwrap_or_default()
        }
        fn try_load(&self) -> anyhow::Result<EngineSettings> {
            match self.0.load(Ordering::SeqCst) {
                0 => Ok(EngineSettings {
                    on: Vec::new(),
                    ..EngineSettings::default()
                }),
                1 => anyhow::bail!("synthetic temporary settings failure"),
                _ => Ok(EngineSettings::default()),
            }
        }
        fn save(&self, _: &EngineSettings) -> anyhow::Result<()> {
            anyhow::bail!("test changes settings explicitly")
        }
    }
    struct RefusedWorker;
    impl ParallelAgentWorkerPort for RefusedWorker {
        fn run_authorized_isolated_new_thread_stream(
            &self,
            request: ParallelAgentWorkerStreamRequest<'_>,
            event_sender: ConversationStreamSender,
            authorization: &dyn ParallelAgentWorkerStartAuthorization,
        ) -> anyhow::Result<ConversationTurnTerminalReceipt> {
            event_sender.send(ConversationStreamEvent::ThreadPrepared {
                thread_id: "deferred-thread".into(),
                title: "Prepared without execution".into(),
                cwd: request.cwd.into(),
                runtime_envelope: Box::default(),
            })?;
            let error = authorization
                .implementation_model()
                .expect_err("settings must defer");
            assert!(error.is::<WorkerStartDeferred>());
            Err(error)
        }
        fn run_isolated_new_thread_stream(
            &self,
            _: ParallelAgentWorkerStreamRequest<'_>,
            _: ConversationStreamSender,
        ) -> anyhow::Result<ConversationTurnTerminalReceipt> {
            panic!("unapproved worker must never be called")
        }
    }

    let kernel = Kernel::new("handed-settings-deferred");
    let task = kernel.hand_over(ATTEMPT, None).unwrap();
    let settings = Arc::new(Settings(AtomicUsize::new(0)));
    let service = kernel.service().with_engine_settings(settings.clone());
    let dispatch = |worker_port: Arc<dyn ParallelAgentWorkerPort>| {
        let (event_sender, events) = mpsc::channel();
        let result =
            service.run_dispatch_orchestrator_tick(ParallelModeDispatchOrchestratorTickRequest {
                workspace_directory: kernel.workspace.clone(),
                trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
                epoch_id: EPOCH,
                enqueue_trigger: None,
                planning: planning(),
                worker_port,
                turn_service: ParallelModeTurnService::new(service.clone()),
                event_sender,
            });
        (result.outcome.launched_task_ids, events)
    };
    for mode in [0, 1] {
        settings.0.store(mode, Ordering::SeqCst);
        let (launched, events) = dispatch(Arc::new(RefusedWorker));
        assert_eq!(launched, std::slice::from_ref(&task));
        finished(&events);
        assert_eq!(
            kernel.look(),
            HandedWorkState::Waiting,
            "settings mode {mode}"
        );
        assert!(kernel.runtime().slot_leases.is_empty());
        assert!(kernel.runtime().task_dispatch_blocks.is_empty());
    }

    settings.0.store(2, Ordering::SeqCst);
    let (release, held) = mpsc::channel();
    let worker = Arc::new(HoldingParallelAgentWorkerPort::new(held));
    let (launched, events) = dispatch(worker.clone());
    assert_eq!(launched, std::slice::from_ref(&task));
    assert!(worker.wait_for_captured_launch());
    assert_eq!(kernel.look(), HandedWorkState::Running);
    release.send(()).unwrap();
    finished(&events);
}
