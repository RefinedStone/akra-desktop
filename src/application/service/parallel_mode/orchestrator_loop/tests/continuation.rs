use super::*;
use crate::application::port::outbound::parallel_agent_worker_port::{
    ParallelAgentWorkerResumeRequest, ParallelAgentWorkerStartAuthorization,
};
use crate::application::port::outbound::planning_authority_port::{
    PlanningAuthorityPort, PlanningWorkerContinuationClaim, PlanningWorkerContinuationClaimOutcome,
    PlanningWorkerContinuationDelivery, PlanningWorkerContinuationRejection,
    PlanningWorkerContinuationRequest, PlanningWorkerQuestionIdentity,
};
use crate::application::port::outbound::planning_task_repository_port::{
    PlanningDirectionAuthorityCommit, PlanningTaskAuthorityCommit, PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_work_order_repository_port::{
    PlanningWorkPermit, PlanningWorkPermitBasis, PlanningWorkPermitStage,
};
use crate::domain::parallel_mode::ParallelModeSlotLeaseSnapshot;
use crate::domain::planning::{
    DirectionCatalogDocument, DirectionDefinition, DirectionState, OriginSessionKind,
    PriorityQueueService, QueueIdleConfig, QueueIdlePolicy, TaskActor, TaskAuthorityDocument,
    TaskDefinition, TaskMutationProvenance, TaskStatus,
};
use std::sync::atomic::{AtomicUsize, Ordering};

struct AwaitingUserWorker {
    authority: Arc<SqlitePlanningAuthorityAdapter>,
    workspace: String,
    inner: ScriptedParallelAgentWorkerPort,
    archive_calls: Arc<AtomicUsize>,
}

impl ParallelAgentWorkerPort for AwaitingUserWorker {
    fn run_isolated_new_thread_stream(
        &self,
        request: ParallelAgentWorkerStreamRequest<'_>,
        sender: crate::application::port::conversation_stream::ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        let snapshot = self
            .authority
            .load_task_authority_snapshot(&self.workspace)?
            .unwrap();
        let mut tasks = snapshot.task_authority.clone();
        tasks.tasks[0].status = TaskStatus::AwaitingUser;
        tasks.tasks[0].updated_at = chrono::Utc::now().to_rfc3339();
        let directions = self
            .authority
            .load_direction_authority_snapshot(&self.workspace)?
            .unwrap();
        let queue = PriorityQueueService::new().build_projection(&directions.directions, &tasks)?;
        self.authority.commit_task_authority_snapshot(
            &self.workspace,
            PlanningTaskAuthorityCommit {
                observed_planning_revision: Some(snapshot.planning_revision),
                task_authority: &tasks,
                queue_projection: &queue,
            },
        )?;
        self.inner.run_isolated_new_thread_stream(request, sender)
    }
    fn archive_completed_isolated_thread(&self, _cwd: &str, _thread_id: &str) -> Result<()> {
        self.archive_calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

struct WaitingWorker {
    workspace: TempGitWorkspace,
    authority: Arc<SqlitePlanningAuthorityAdapter>,
    parallel: ParallelModeService,
    lease: ParallelModeSlotLeaseSnapshot,
    outcome: ParallelDispatchWorkerRunResult,
    archive_calls: Arc<AtomicUsize>,
}

/// Runs one worker turn that ends with a question to the user.
fn waiting_worker(name: &str) -> WaitingWorker {
    let workspace = TempGitWorkspace::new(name);
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = test_planning_services(authority.clone());
    planning
        .workspace
        .initialize_simple_workspace(workspace.path())
        .unwrap();
    let directions = DirectionCatalogDocument {
        version: 1,
        queue_idle: QueueIdleConfig {
            policy: QueueIdlePolicy::Stop,
            prompt_path: String::new(),
        },
        directions: vec![DirectionDefinition {
            id: "direction-a".into(),
            title: "Test".into(),
            summary: "Test".into(),
            success_criteria: vec!["wait for the user".into()],
            scope_hints: vec![],
            detail_doc_path: String::new(),
            state: DirectionState::Active,
        }],
    };
    authority
        .commit_direction_authority_snapshot(
            workspace.path(),
            PlanningDirectionAuthorityCommit {
                observed_planning_revision: None,
                directions: &directions,
                authority_mutation_owner_token: None,
            },
        )
        .unwrap();
    let tasks = TaskAuthorityDocument {
        version: 1,
        tasks: vec![TaskDefinition {
            acceptance: Vec::new(),
            acceptance_revision: 0,
            id: "task-a".into(),
            direction_id: "direction-a".into(),
            direction_relation_note: "fixture".into(),
            title: "Waiting task".into(),
            description: "Synthetic question".into(),
            status: TaskStatus::InProgress,
            base_priority: 50,
            dynamic_priority_delta: 0,
            priority_reason: String::new(),
            depends_on: vec![],
            blocked_by: vec![],
            created_by: TaskActor::System,
            last_updated_by: TaskActor::System,
            source_turn_id: None,
            provenance: TaskMutationProvenance::new(OriginSessionKind::System),
            updated_at: "2026-11-21T00:00:00Z".into(),
        }],
    };
    let queue = PriorityQueueService::new()
        .build_projection(&directions, &tasks)
        .unwrap();
    authority
        .commit_task_authority_snapshot(
            workspace.path(),
            PlanningTaskAuthorityCommit {
                observed_planning_revision: None,
                task_authority: &tasks,
                queue_projection: &queue,
            },
        )
        .unwrap();
    run_git(Path::new(workspace.path()), &["add", "."]);
    run_git(
        Path::new(workspace.path()),
        &["commit", "-qm", "initialize waiting fixture"],
    );
    run_git(
        Path::new(workspace.path()),
        &["push", "-q", "origin", "prerelease"],
    );
    let parallel = test_parallel_service(authority.clone());
    parallel
        .reset_pool_on_parallel_initial_setup_report(workspace.path())
        .unwrap();
    let lease = parallel
        .acquire_slot_lease(
            workspace.path(),
            ParallelModeSlotLeaseRequest::from_task_identity("task-a", "Waiting task"),
        )
        .unwrap();
    fs::write(
        Path::new(&lease.worktree_path).join("waiting-proof.txt"),
        "keep this user-visible work\n",
    )
    .unwrap();
    let archive_calls = Arc::new(AtomicUsize::new(0));
    let worker = Arc::new(AwaitingUserWorker {
        authority: authority.clone(),
        workspace: workspace.path().into(),
        archive_calls: archive_calls.clone(),
        inner: ScriptedParallelAgentWorkerPort::new(
            vec![
                ConversationStreamEvent::ThreadPrepared {
                    thread_id: "thread-scripted".into(),
                    title: "Waiting task".into(),
                    cwd: lease.worktree_path.clone(),
                    runtime_envelope: Box::default(),
                },
                ConversationStreamEvent::TurnStarted {
                    turn_id: "turn-awaiting".into(),
                    runtime_request: Box::default(),
                },
                ConversationStreamEvent::TurnTerminal {
                    receipt: completed_receipt("turn-awaiting", vec![]),
                },
            ],
            WorkerExit::Ok,
        ),
    });
    let mut request = worker_request_with_secret_bodies();
    request.planning_workspace_directory = workspace.path().into();
    request.worktree_directory = lease.worktree_path.clone();
    request.expected_lease = lease.clone();
    let outcome = run_parallel_dispatch_worker(
        request,
        worker,
        ParallelModeTurnService::new(parallel.clone()),
        planning,
    );
    WaitingWorker {
        workspace,
        authority,
        parallel,
        lease,
        outcome,
        archive_calls,
    }
}

#[test]
fn awaiting_user_terminal_preserves_thread_lease_and_blocks_official_completion_and_delivery() {
    let WaitingWorker {
        workspace,
        authority,
        parallel,
        lease,
        outcome,
        archive_calls,
    } = waiting_worker("parallel-awaiting-user-terminal");
    assert_eq!(
        outcome.worker_event_kind,
        ParallelModeControlPlaneWorkerEventKind::Completed,
        "waiting is a retained session, not a completion failure: {:?}",
        outcome.notices
    );
    assert_eq!(archive_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        authority
            .load_task_authority_snapshot(workspace.path())
            .unwrap()
            .unwrap()
            .task_authority
            .tasks[0]
            .status,
        TaskStatus::AwaitingUser
    );
    let projection = authority
        .load_runtime_projections(workspace.path())
        .unwrap();
    let retained = projection.slot_leases.get(&lease.slot_id).unwrap();
    assert!(retained.same_generation_as(&lease));
    assert_eq!(retained.state, ParallelModeSlotLeaseState::Running);
    let detail = projection
        .session_details
        .iter()
        .find(|detail| detail.session_key == lease.session_key())
        .unwrap();
    assert_eq!(detail.thread_id.as_deref(), Some("thread-scripted"));
    assert_eq!(detail.completion_state_label, "awaiting_user");
    assert!(projection.distributor_queue_records.is_empty());
    assert!(
        parallel
            .mark_workspace_commit_ready_for_lease(retained, "must not complete")
            .unwrap()
            .is_none()
    );
    assert!(
        parallel
            .enqueue_workspace_commit_ready_result_for_lease(retained)
            .unwrap()
            .is_none()
    );
    assert!(
        parallel
            .mark_workspace_official_completion_failed_for_lease(
                retained,
                "late completion failure"
            )
            .unwrap()
            .is_none()
    );
    assert!(
        parallel
            .mark_slot_cleanup_pending(workspace.path(), &lease.slot_id, &lease.agent_id)
            .is_err()
    );
    assert!(
        !authority
            .work_order_cleanup_allowed_for_task(workspace.path(), "task-a")
            .unwrap()
    );
    assert!(
        authority
            .worker_worktree_requires_preservation(workspace.path(), &lease.worktree_path)
            .unwrap()
    );
    assert_eq!(
        fs::read_to_string(Path::new(&lease.worktree_path).join("waiting-proof.txt")).unwrap(),
        "keep this user-visible work\n"
    );
}

/// Fails to resume the thread, before or after the last check in front of the turn.
struct FailingResumeWorker {
    asks_for_the_turn: bool,
}

impl ParallelAgentWorkerPort for FailingResumeWorker {
    fn run_isolated_new_thread_stream(
        &self,
        _request: ParallelAgentWorkerStreamRequest<'_>,
        _sender: crate::application::port::conversation_stream::ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        unreachable!("an answer resumes the existing thread")
    }

    fn run_isolated_resumed_thread_stream(
        &self,
        _request: ParallelAgentWorkerResumeRequest<'_>,
        _sender: crate::application::port::conversation_stream::ConversationStreamSender,
        start: &dyn ParallelAgentWorkerStartAuthorization,
    ) -> Result<ConversationTurnTerminalReceipt> {
        if self.asks_for_the_turn {
            let _guard = start.acquire()?;
            return Err(anyhow!("the connection closed after turn/start"));
        }
        Err(anyhow!("the app-server did not start"))
    }
}

/// Answers the question that waits on `lease`.
fn claim_answer(
    waiting: &WaitingWorker,
    lease: &ParallelModeSlotLeaseSnapshot,
    answer: &str,
) -> PlanningWorkerContinuationClaim {
    let workspace = waiting.workspace.path();
    let task = waiting
        .authority
        .load_task_authority_snapshot(workspace)
        .unwrap()
        .unwrap()
        .task_authority
        .tasks
        .remove(0);
    let basis = PlanningWorkPermitBasis {
        delivery_review: None,
        authorization_epoch: 0,
        policy_version: "policy-v1".into(),
        field_hash: "fixture-field-hash".into(),
        gate_revision: 1,
        source_sha: waiting
            .lease
            .delivery_target
            .as_ref()
            .unwrap()
            .integration_base_commit_sha
            .clone(),
    };
    let permit = PlanningWorkPermit {
        work_order_id: "order-a".into(),
        stage: PlanningWorkPermitStage::Dispatch,
        basis: basis.clone(),
        requires_human_review: false,
    };
    let location = waiting
        .authority
        .resolve_authority_location(workspace)
        .unwrap();
    let store = rusqlite::Connection::open(location.authority_store_path).unwrap();
    store
        .execute(
            "INSERT OR IGNORE INTO planning_work_orders(work_order_id,origin,permits_json)
             VALUES('order-a','fixture',?1)",
            [serde_json::to_string(&[permit]).unwrap()],
        )
        .unwrap();
    store
        .execute(
            "INSERT OR IGNORE INTO planning_work_order_tasks(task_id,work_order_id,ordinal)
             VALUES('task-a','order-a',0)",
            [],
        )
        .unwrap();
    store
        .execute(
            "INSERT OR IGNORE INTO planning_work_order_permit_basis(work_order_id,basis_json)
             VALUES('order-a',?1)",
            [serde_json::to_string(&basis).unwrap()],
        )
        .unwrap();
    let request = PlanningWorkerContinuationRequest {
        authorization_epoch: 0,
        command_id: answer.into(),
        work_order_id: "order-a".into(),
        message: "Approved answer text".into(),
        question: PlanningWorkerQuestionIdentity {
            question_id: format!("question-of-{answer}"),
            task_id: "task-a".into(),
            session_key: lease.session_key(),
            thread_id: "thread-scripted".into(),
            slot_id: lease.slot_id.clone(),
            worktree_path: lease.worktree_path.clone(),
            branch_name: lease.branch_name.clone(),
            lease_generation: lease.lease_generation.clone().unwrap(),
            awaiting_task_updated_at: task.updated_at,
        },
    };
    let receipt = waiting
        .authority
        .enqueue_worker_continuation(workspace, &request)
        .unwrap();
    assert_eq!(receipt.delivery, PlanningWorkerContinuationDelivery::Queued);
    // Each claim needs a new generation.
    let generation = answer[answer.len() - 1..].repeat(64);
    let outcome = waiting
        .authority
        .claim_worker_continuation(workspace, answer, &generation, None)
        .unwrap();
    let PlanningWorkerContinuationClaimOutcome::Claimed(claim) = outcome else {
        panic!("the answer should be claimed: {outcome:?}");
    };
    *claim
}

fn resume_with(
    waiting: &WaitingWorker,
    lease: &ParallelModeSlotLeaseSnapshot,
    answer: &str,
    worker: FailingResumeWorker,
) -> ParallelDispatchWorkerRunResult {
    let claim = claim_answer(waiting, lease, answer);
    let mut request = worker_request_with_secret_bodies();
    request.planning_workspace_directory = waiting.workspace.path().into();
    request.worktree_directory = claim.lease.worktree_path.clone();
    request.expected_lease = claim.lease.clone();
    request.continuation = Some(Box::new(claim));
    run_parallel_dispatch_worker(
        request,
        Arc::new(worker),
        ParallelModeTurnService::new(waiting.parallel.clone()),
        test_planning_services(waiting.authority.clone()),
    )
}

fn delivery(waiting: &WaitingWorker, answer: &str) -> PlanningWorkerContinuationDelivery {
    waiting
        .authority
        .worker_continuation_receipt(waiting.workspace.path(), "order-a", answer)
        .unwrap()
        .unwrap()
        .delivery
}

#[test]
fn an_answer_whose_worker_did_not_start_is_asked_again() {
    let waiting = waiting_worker("parallel-answer-not-started");
    let outcome = resume_with(
        &waiting,
        &waiting.lease,
        "answer-a",
        FailingResumeWorker {
            asks_for_the_turn: false,
        },
    );
    assert_eq!(
        delivery(&waiting, "answer-a"),
        PlanningWorkerContinuationDelivery::RejectedBeforeStart {
            reason: PlanningWorkerContinuationRejection::NotStarted
        },
        "{:?}",
        outcome.notices
    );
    let projection = waiting
        .authority
        .load_runtime_projections(waiting.workspace.path())
        .unwrap();
    let lease = projection.slot_leases.get(&waiting.lease.slot_id).unwrap();
    let detail = projection
        .session_details
        .iter()
        .find(|detail| detail.session_key == lease.session_key())
        .unwrap();
    assert_eq!(detail.completion_state_label, "awaiting_user");
    assert!(!lease.same_generation_as(&waiting.lease));

    // The new question takes a new answer, and that answer reaches the turn request.
    let outcome = resume_with(
        &waiting,
        lease,
        "answer-b",
        FailingResumeWorker {
            asks_for_the_turn: true,
        },
    );
    assert_eq!(
        delivery(&waiting, "answer-b"),
        PlanningWorkerContinuationDelivery::Unknown,
        "{:?}",
        outcome.notices
    );
}

#[test]
fn an_answer_that_may_have_started_a_turn_stays_unknown() {
    let waiting = waiting_worker("parallel-answer-maybe-started");
    let outcome = resume_with(
        &waiting,
        &waiting.lease,
        "answer-a",
        FailingResumeWorker {
            asks_for_the_turn: true,
        },
    );
    assert_eq!(
        delivery(&waiting, "answer-a"),
        PlanningWorkerContinuationDelivery::Unknown,
        "{:?}",
        outcome.notices
    );
}
