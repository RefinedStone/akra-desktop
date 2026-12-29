//! 맡긴 일의 PR 이 열리면 slot 이 돌아온다 (#4450). 배달한 것이 원격에 있다고 증명하지 못하면 그대로 둔다.
use super::*;
use std::fs;

const NEXT: &str = "attempt-2";

/// 남은 자리가 하나인 풀에서 맡긴 일의 PR 이 열렸고, 다음 일이 기다린다. 다른 두 자리는 보통 작업이 쓴다.
fn open_pull(prefix: &str) -> (Kernel, ParallelModeSlotLeaseSnapshot) {
    let kernel = Kernel::new(prefix);
    let service = kernel.service();
    for index in 1..DEFAULT_POOL_SIZE {
        let name = format!("ordinary-{index}");
        let lease = service
            .acquire_slot_lease(
                &kernel.workspace,
                sample_lease_request(&name, &name, &name, &name),
            )
            .unwrap();
        service
            .mark_workspace_slot_running(&lease.worktree_path)
            .unwrap();
    }
    kernel.hand_over(ATTEMPT, None).unwrap();
    let (launched, events) =
        kernel.dispatch(Arc::new(CompletingParallelAgentWorkerPort::default()));
    assert_eq!(launched.len(), 1);
    finished(&events);
    let lease = kernel.handed_lease().unwrap();
    kernel.remote_head(kernel.commit_of(&lease.branch_name));
    kernel.tick();
    assert!(matches!(kernel.look(), HandedWorkState::Pull { .. }));
    kernel.hand_over(NEXT, None).unwrap();
    (kernel, lease)
}

impl Kernel {
    fn tick(&self) {
        self.service()
            .process_distributor_queue(&self.workspace)
            .unwrap();
    }

    fn handed_lease(&self) -> Option<ParallelModeSlotLeaseSnapshot> {
        self.runtime()
            .slot_leases
            .into_values()
            .find(|lease| !lease.task_id.starts_with("ordinary-"))
    }

    fn remote_head(&self, sha: Option<String>) {
        *self.github.inspect_head_commit_sha.lock().unwrap() = sha;
    }

    fn retry_signature(&self) -> Option<String> {
        self.service()
            .pending_distributor_retry_signature(&self.workspace)
            .unwrap()
    }

    fn commit_of(&self, branch: &str) -> Option<String> {
        let reference = format!("refs/heads/{branch}");
        run_command(
            "git",
            [
                "-C",
                &self.workspace,
                "rev-parse",
                "--verify",
                "-q",
                &reference,
            ],
            None,
        )
    }

    /// tick 이 끝난 kernel 이 스스로 하는 배정이다. 시작한 작업의 수를 답한다.
    fn dispatch_free_slot(&self) -> usize {
        self.service()
            .enqueue_dispatch_commands_for_event(
                &self.workspace,
                ParallelModeRuntimeEvent::SlotCapacityAvailable,
                &planning()
                    .runtime
                    .load_runtime_projection_or_invalid(&self.workspace),
                Some(EPOCH),
            )
            .unwrap();
        let (launched, events) =
            self.dispatch(Arc::new(CountingParallelAgentWorkerPort::default()));
        if !launched.is_empty() {
            finished(&events);
        }
        launched.len()
    }

    /// slot 도 다음 일도 그대로이다.
    fn assert_next_work_waits(&self, lease: &ParallelModeSlotLeaseSnapshot, why: &str) {
        self.tick();
        assert_eq!(self.handed_lease().as_ref(), Some(lease), "{why}");
        assert_eq!(self.dispatch_free_slot(), 0, "{why}");
        assert_eq!(
            self.work().look(&self.workspace, NEXT).unwrap(),
            HandedWorkState::Waiting,
            "{why}"
        );
    }
}

#[test]
fn the_next_work_starts_while_the_pull_request_is_still_open() {
    let (kernel, lease) = open_pull("handed-slot-open");
    let pull = kernel.look();
    let before = kernel.remote_integration_head();
    let signature = kernel.retry_signature().unwrap_or_default();
    assert!(signature.starts_with("delivered-slot|"), "{signature}");
    kernel.github.operations.lock().unwrap().clear();

    kernel.tick();

    assert_eq!(kernel.handed_lease(), None);
    assert_eq!(kernel.retry_signature(), None);
    // 이 PR 은 승인되었고 검사도 통과했다. 그래도 kernel 은 읽기만 하고 합치지 않는다.
    assert_eq!(*kernel.github.operations.lock().unwrap(), ["inspect-pr:77"]);
    assert_eq!(kernel.remote_integration_head(), before);
    // 합쳐지지 않은 커밋은 로컬 브랜치에도 남는다.
    let head = kernel.commit_of(&lease.branch_name);
    assert!(
        matches!(&pull, HandedWorkState::Pull { head_sha, .. } if Some(head_sha) == head.as_ref()),
        "{pull:?} {head:?}"
    );

    assert_eq!(kernel.dispatch_free_slot(), 1);
    assert_eq!(kernel.look(), pull);
    SqlitePlanningAuthorityAdapter::new()
        .clear_parallel_runtime_projections(&kernel.workspace, "handed slot test")
        .unwrap();
    assert_eq!(kernel.look(), pull);
}

#[test]
fn a_delivery_that_is_not_proven_keeps_the_slot() {
    let (kernel, lease) = open_pull("handed-slot-unproven");
    let head = kernel.commit_of(&lease.branch_name);
    kernel.remote_head(None);
    kernel.assert_next_work_waits(&lease, "the head is not known");
    kernel.remote_head(Some("f".repeat(40)));
    kernel.assert_next_work_waits(&lease, "the head is another commit");
    kernel.remote_head(head);
    *kernel.github.inspect_error.lock().unwrap() = Some("GitHub did not answer".into());
    kernel.assert_next_work_waits(&lease, "the pull request cannot be read");
    *kernel.github.inspect_error.lock().unwrap() = None;

    let unsaved = Path::new(&lease.worktree_path).join("unsaved.txt");
    fs::write(&unsaved, "not in a commit\n").unwrap();
    kernel.assert_next_work_waits(&lease, "a change is not in a commit");
    assert_eq!(fs::read_to_string(&unsaved).unwrap(), "not in a commit\n");
    assert!(matches!(kernel.look(), HandedWorkState::Pull { .. }));

    fs::remove_file(&unsaved).unwrap();
    kernel.tick();
    assert_eq!(kernel.handed_lease(), None);
}

#[test]
fn a_return_that_stopped_before_the_lease_was_removed_is_finished() {
    let (kernel, lease) = open_pull("handed-slot-interrupted");
    let head = kernel.commit_of(&lease.branch_name);
    run_git(
        Path::new(&lease.worktree_path),
        &["checkout", "-q", "--detach", POOL_BASELINE_BRANCH],
    );

    kernel.tick();

    assert_eq!(kernel.handed_lease(), None);
    assert_eq!(kernel.commit_of(&lease.branch_name), head);
}

#[test]
fn a_slot_that_other_work_took_while_the_pull_request_was_read_is_not_touched() {
    let (kernel, lease) = open_pull("handed-slot-taken");
    let slot = Path::new(&lease.worktree_path).to_path_buf();
    let state = {
        let slot = slot.clone();
        move || {
            [
                ["symbolic-ref", "HEAD"],
                ["rev-parse", "HEAD"],
                ["ls-files", "--stage"],
                ["status", "--porcelain"],
            ]
            .map(|[command, option]| {
                let slot = slot.to_str().unwrap();
                run_command("git", ["-C", slot, command, option], None).expect("git answers")
            })
        }
    };
    let taken = Arc::new(Mutex::new(None));
    let (github, workspace) = (kernel.github.clone(), kernel.workspace.clone());
    let (hook_slot, hook_state, hook_taken) = (slot.clone(), state.clone(), taken.clone());
    // 가짜 GitHub 은 읽은 기록이 하나일 때 이 갈고리를 부른다.
    *github.operations.lock().unwrap() = vec!["inspect-pr:77".into()];
    kernel.github.set_boundary_hook(
        FakeGithubAutomationBoundary::IntegrationPushReadiness,
        move || {
            let other = test_parallel_mode_service_with_autonomous_github(Arc::new(github.clone()));
            other.process_distributor_queue(&workspace).unwrap();
            let late = "ordinary-late";
            let lease = other
                .acquire_slot_lease(&workspace, sample_lease_request(late, late, late, late))
                .unwrap();
            assert_eq!(Path::new(&lease.worktree_path), hook_slot);
            fs::write(hook_slot.join("late.txt"), "staged by the new work\n").unwrap();
            run_git(&hook_slot, &["add", "late.txt"]);
            *hook_taken.lock().unwrap() = Some((lease, hook_state()));
        },
    );

    let _ = kernel
        .service()
        .process_distributor_queue(&kernel.workspace);

    let (new_lease, before) = taken.lock().unwrap().take().expect("the slot was taken");
    assert_eq!(state(), before);
    assert_eq!(
        fs::read_to_string(slot.join("late.txt")).unwrap(),
        "staged by the new work\n"
    );
    assert_eq!(
        kernel.runtime().slot_leases.get(&lease.slot_id),
        Some(&new_lease)
    );
    assert!(matches!(kernel.look(), HandedWorkState::Pull { .. }));
}
