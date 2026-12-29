use super::*;

fn head(repo: &Path, reference: &str) -> String {
    run_command(
        "git",
        ["-C", repo.to_str().unwrap(), "rev-parse", reference],
        None,
    )
    .expect("fixture reference should resolve")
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
