use super::*;

fn head(repo: &Path, reference: &str) -> String {
    run_command(
        "git",
        ["-C", repo.to_str().unwrap(), "rev-parse", reference],
        None,
    )
    .expect("fixture reference should resolve")
}

/// R -> S is the inherited PR, while R -> B is the independently advanced base.
pub(super) fn diverged_start(repo: &TempGitRepo) -> (String, String, String) {
    diverged_start_with_contents(repo, "inherited\n")
}

pub(super) fn diverged_start_with_contents(
    repo: &TempGitRepo,
    contents: &str,
) -> (String, String, String) {
    let root = &repo.repo_root;
    let common = head(root, POOL_BASELINE_BRANCH);
    run_git(root, &["checkout", "-b", "dot/source", &common]);
    repo.commit_file_in_slot(root, "partial.txt", contents, "Original partial work");
    run_git(root, &["push", "origin", "dot/source"]);
    let start = head(root, "HEAD");
    run_git(root, &["checkout", POOL_BASELINE_BRANCH]);
    repo.commit_file_in_slot(
        root,
        "upstream.txt",
        "advanced integration\n",
        "Advance base",
    );
    run_git(root, &["push", "origin", POOL_BASELINE_BRANCH]);
    let integration = head(root, "HEAD");
    assert_ne!(common, start);
    assert_ne!(common, integration);
    assert_ne!(start, integration);
    (common, start, integration)
}

#[test]
fn start_commit_checkout_drift_never_discards_a_late_commit() {
    let repo = TempGitRepo::new("explicit-start-checkout-drift");
    let (_, start, _) = diverged_start(&repo);
    let service = test_parallel_mode_service();
    let slot = repo.pool_root().join(slot_id(1));
    let error = service
        .acquire_slot_lease_with_test_hook(
            &repo.workspace_dir(),
            sample_lease_request("task-start", "Continue work", "agent-start", "continue")
                .with_start_commit_sha(&start),
            || {
                repo.commit_file_in_slot(
                    &slot,
                    "late.txt",
                    "preserve\n",
                    "Late work during checkout",
                )
            },
        )
        .unwrap_err();
    assert!(
        error.contains("moved away from the exact branch start"),
        "{error}"
    );
    assert_ne!(head(&slot, "HEAD"), start);
    assert!(repo.branch_exists(&current_branch(&slot)));
    assert_eq!(
        fs::read_to_string(slot.join("late.txt")).unwrap(),
        "preserve\n"
    );
    assert!(
        SqlitePlanningAuthorityAdapter::load_runtime_projections(&repo.workspace_dir())
            .unwrap()
            .slot_leases
            .is_empty()
    );
}

fn acquire_explicit(
    service: &ParallelModeService,
    repo: &TempGitRepo,
    start: &str,
) -> ParallelModeSlotLeaseSnapshot {
    service
        .acquire_slot_lease(
            &repo.workspace_dir(),
            sample_lease_request("task-start", "Continue work", "agent-start", "continue")
                .with_start_commit_sha(start),
        )
        .unwrap()
}

#[test]
fn start_commit_unstarted_release_recovers_exact_start_but_preserves_new_work() {
    for change in ["none", "dirty", "ignored", "commit"] {
        let repo = TempGitRepo::new("explicit-start-release");
        let (_, start, integration) = diverged_start(&repo);
        let service = test_parallel_mode_service();
        let lease = acquire_explicit(&service, &repo, &start);
        let slot = Path::new(&lease.worktree_path);
        match change {
            "dirty" => fs::write(slot.join("dirty.txt"), "new work\n").unwrap(),
            "ignored" => fs::write(slot.join("dirty.tmp"), "new work\n").unwrap(),
            "commit" => repo.commit_file_in_slot(slot, "extra.txt", "new work\n", "Late commit"),
            _ => {}
        }
        let tip = head(slot, "HEAD");
        let release = service.release_workspace_slot_lease_after_failed_start(&lease.worktree_path);
        let projection =
            SqlitePlanningAuthorityAdapter::load_runtime_projections(&repo.workspace_dir())
                .unwrap();
        if change == "none" {
            assert_eq!(release.unwrap(), Some(lease.clone()));
            assert!(!projection.slot_leases.contains_key(&lease.slot_id));
            assert!(!repo.branch_exists(&lease.branch_name));
            assert_eq!(head(slot, "HEAD"), integration);
        } else {
            assert!(release.is_err(), "{change}");
            assert_eq!(projection.slot_leases.get(&lease.slot_id), Some(&lease));
            assert!(repo.branch_exists(&lease.branch_name));
            assert_eq!(head(slot, "HEAD"), tip);
            let preserved = match change {
                "dirty" => "dirty.txt",
                "ignored" => "dirty.tmp",
                _ => "extra.txt",
            };
            assert_eq!(
                fs::read_to_string(slot.join(preserved)).unwrap(),
                "new work\n"
            );
        }
        assert_eq!(
            head(&repo.create_bare_origin_remote(), "refs/heads/dot/source"),
            start
        );
    }
}

#[test]
fn start_commit_stale_startup_recovery_uses_persisted_exact_start() {
    for extra_commit in [false, true] {
        let repo = TempGitRepo::new("explicit-start-stale");
        let (_, start, integration) = diverged_start(&repo);
        let service = test_parallel_mode_service();
        let mut lease = acquire_explicit(&service, &repo, &start);
        let slot = Path::new(&lease.worktree_path);
        if extra_commit {
            repo.commit_file_in_slot(slot, "extra.txt", "preserve\n", "Late commit");
        }
        let tip = head(slot, "HEAD");
        lease.owner_process = Some(
            crate::domain::parallel_mode::ParallelModeSlotLeaseOwnerProcess {
                process_id: std::process::id(),
                start_identity: "exited-startup-owner".into(),
            },
        );
        write_slot_lease(
            &SqlitePlanningAuthorityAdapter::new(),
            &test_parallel_runtime(),
            &repo.workspace_dir(),
            &repo.pool_root(),
            &lease,
        )
        .unwrap();
        drop(service);
        let pool = reconcile_pool_board(
            &SqlitePlanningAuthorityAdapter::new(),
            &test_parallel_runtime(),
            &repo.workspace_dir(),
        );
        let projection =
            SqlitePlanningAuthorityAdapter::load_runtime_projections(&repo.workspace_dir())
                .unwrap();
        if extra_commit {
            assert_eq!(pool.leased_slots, 1);
            assert_eq!(projection.slot_leases.get(&lease.slot_id), Some(&lease));
            assert_eq!(head(slot, "HEAD"), tip);
            assert!(repo.branch_exists(&lease.branch_name));
        } else {
            assert_eq!(pool.leased_slots, 0);
            assert!(!projection.slot_leases.contains_key(&lease.slot_id));
            assert_eq!(head(slot, "HEAD"), integration);
            assert!(!repo.branch_exists(&lease.branch_name));
        }
        assert_eq!(
            head(&repo.create_bare_origin_remote(), "refs/heads/dot/source"),
            start
        );
    }
}

#[test]
fn start_commit_worker_cannot_replace_the_inherited_commit_with_another_descendant() {
    let repo = TempGitRepo::new("explicit-start-ancestry");
    let (common, start, _) = diverged_start(&repo);
    let service = test_parallel_mode_service();
    let lease = acquire_explicit(&service, &repo, &start);
    let lease = service
        .mark_workspace_slot_running(&lease.worktree_path)
        .unwrap()
        .unwrap();
    let slot = Path::new(&lease.worktree_path);
    run_git(slot, &["reset", "--hard", &common]);
    repo.commit_file_in_slot(
        slot,
        "other.txt",
        "wrong history\n",
        "Replace inherited work",
    );
    let tip = head(slot, "HEAD");
    let error = service.prepare_workspace_worker_commit(&lease).unwrap_err();
    assert!(
        error.contains("not descended from its explicit start commit"),
        "{error}"
    );
    assert_eq!(head(slot, "HEAD"), tip);
}

#[test]
fn start_commit_uses_new_branch_preserves_source_and_survives_reload() {
    let repo = TempGitRepo::new("explicit-start-commit");
    let baseline = head(&repo.repo_root, POOL_BASELINE_BRANCH);
    let origin = repo.create_bare_origin_remote();
    let publisher = repo.root.join("publisher");
    run_git(
        &repo.root,
        &[
            "clone",
            "--quiet",
            origin.to_str().unwrap(),
            publisher.to_str().unwrap(),
        ],
    );
    run_git(
        &publisher,
        &[
            "checkout",
            "-b",
            "dot/source",
            &format!("origin/{POOL_BASELINE_BRANCH}"),
        ],
    );
    run_git(&publisher, &["config", "user.name", "RefinedStone"]);
    run_git(
        &publisher,
        &["config", "user.email", "chem.en.9273@gmail.com"],
    );
    fs::write(publisher.join("partial.txt"), "first attempt\n").unwrap();
    run_git(&publisher, &["add", "partial.txt"]);
    run_git(&publisher, &["commit", "-qm", "Partial work"]);
    run_git(&publisher, &["push", "--quiet", "origin", "dot/source"]);
    let start = head(&publisher, "HEAD");
    assert!(
        run_command(
            "git",
            ["-C", &repo.workspace_dir(), "cat-file", "-t", &start],
            None
        )
        .is_none()
    );

    let service = test_parallel_mode_service();
    let lease = service
        .acquire_slot_lease(
            &repo.workspace_dir(),
            sample_lease_request("task-start", "Continue work", "agent-start", "continue")
                .with_start_commit_sha(start.to_ascii_uppercase()),
        )
        .expect("exact remote-only commit should start a fresh slot branch");
    drop(service);
    let slot = Path::new(&lease.worktree_path);
    assert_eq!(head(slot, "HEAD"), start);
    assert_ne!(lease.branch_name, "dot/source");
    assert!(lease.branch_name.starts_with("akra-agent/slot-1/"));
    assert_eq!(head(&origin, "refs/heads/dot/source"), start);
    let target = lease.delivery_target.as_ref().unwrap();
    assert_eq!(target.integration_branch, POOL_BASELINE_BRANCH);
    assert_eq!(target.integration_base_commit_sha, baseline);
    assert_eq!(lease.start_commit_sha.as_deref(), Some(start.as_str()));
    assert_eq!(
        lease.frozen_source_base_commit_sha(),
        Some(baseline.as_str())
    );

    // A late push by the old owner must not move this branch or the persisted start.
    fs::write(publisher.join("late.txt"), "late source change\n").unwrap();
    run_git(&publisher, &["add", "late.txt"]);
    run_git(&publisher, &["commit", "-qm", "Late old-owner work"]);
    run_git(&publisher, &["push", "--quiet", "origin", "dot/source"]);
    let source_tip = head(&publisher, "HEAD");
    fs::write(slot.join("continued.txt"), "new owner\n").unwrap();
    run_git(slot, &["add", "continued.txt"]);
    run_git(slot, &["commit", "-qm", "Continue on owned branch"]);
    run_git(slot, &["merge-base", "--is-ancestor", &start, "HEAD"]);
    assert!(!slot.join("late.txt").exists());
    assert_eq!(head(&origin, "refs/heads/dot/source"), source_tip);
    assert_eq!(
        head(&origin, &format!("refs/heads/{POOL_BASELINE_BRANCH}")),
        baseline
    );

    let recovered =
        resolve_workspace_slot_lease(&SqlitePlanningAuthorityAdapter::new(), &lease.worktree_path)
            .expect("fresh authority instance should reload the lease")
            .unwrap();
    assert_eq!(recovered.lease.start_commit_sha, lease.start_commit_sha);
    assert_eq!(
        recovered.lease.source_range_base_commit_sha,
        lease.source_range_base_commit_sha
    );
    assert_eq!(recovered.lease.delivery_target, lease.delivery_target);
    assert_eq!(repo.read_slot_lease(1).start_commit_sha, Some(start));
}

#[test]
fn start_commit_invalid_input_never_allocates_or_falls_back() {
    let repo = TempGitRepo::new("invalid-start-commit");
    let service = test_parallel_mode_service();
    let before = run_command(
        "git",
        [
            "-C",
            &repo.workspace_dir(),
            "worktree",
            "list",
            "--porcelain",
        ],
        None,
    );
    for invalid in [
        "",
        " ",
        "HEAD",
        "origin/dev",
        "abcdef",
        "--upload-pack=bad",
        &"z".repeat(40),
    ] {
        let error = service
            .acquire_slot_lease(
                &repo.workspace_dir(),
                sample_lease_request("task", "Task", "agent", "task")
                    .with_start_commit_sha(invalid),
            )
            .expect_err("invalid explicit start must fail closed");
        assert!(
            error.contains("full 40- or 64-character hexadecimal SHA"),
            "{error}"
        );
        assert!(error.contains("fallback is not allowed"), "{error}");
    }
    assert_eq!(
        run_command(
            "git",
            [
                "-C",
                &repo.workspace_dir(),
                "worktree",
                "list",
                "--porcelain"
            ],
            None
        ),
        before
    );
    assert!(!repo.pool_root().exists());
}

#[test]
fn start_commit_unavailable_or_noncommit_never_allocates_or_falls_back() {
    let repo = TempGitRepo::new("unavailable-start-commit");
    let service = test_parallel_mode_service();
    let tree = head(&repo.repo_root, &format!("{POOL_BASELINE_BRANCH}^{{tree}}"));
    fs::write(
        repo.repo_root.join("local-only.txt"),
        "not in the frozen remote\n",
    )
    .unwrap();
    run_git(&repo.repo_root, &["add", "local-only.txt"]);
    run_git(&repo.repo_root, &["commit", "-qm", "Local-only commit"]);
    let local_only = head(&repo.repo_root, "HEAD");
    let before = run_command(
        "git",
        [
            "-C",
            &repo.workspace_dir(),
            "worktree",
            "list",
            "--porcelain",
        ],
        None,
    );
    for unavailable in ["f".repeat(40), tree, local_only] {
        let error = service
            .acquire_slot_lease(
                &repo.workspace_dir(),
                sample_lease_request("task", "Task", "agent", "task")
                    .with_start_commit_sha(&unavailable),
            )
            .expect_err("unavailable or noncommit start must not use integration base");
        assert!(error.contains(&unavailable), "{error}");
        assert!(error.contains("fallback is not allowed"), "{error}");
    }
    assert_eq!(
        run_command(
            "git",
            [
                "-C",
                &repo.workspace_dir(),
                "worktree",
                "list",
                "--porcelain"
            ],
            None
        ),
        before
    );
    assert!(
        SqlitePlanningAuthorityAdapter::load_runtime_projections(&repo.workspace_dir())
            .unwrap()
            .slot_leases
            .is_empty()
    );
}
