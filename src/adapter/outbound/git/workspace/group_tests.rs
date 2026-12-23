use super::*;
use crate::application::port::outbound::git_history_port::GitHistoryPort;
use crate::application::port::outbound::git_workspace_port::GitWorkspacePort;
use crate::domain::git_operation::cherry_pick::PickPrediction;

#[test]
fn realign_group_replays_once_on_the_new_base_and_undo_restores_all_refs() {
    let dir = temp_repository("group-realign");
    let cwd = dir.to_str().unwrap();
    let start = commit_file(&dir, "base", "original", "original");
    git(&dir, &["switch", "-c", "feature"]);
    let pick = commit_file(&dir, "mine", "keep", "my commit");
    git(&dir, &["switch", "main"]);
    let base = commit_file(&dir, "base", "rewritten", "new base");
    git(&dir, &["switch", "feature"]);
    let before = git_text(&dir, &["show-ref"]);
    let e = engine();
    let op = GitOperation::Realign {
        base: base.clone(),
        commits: vec![pick.clone(), start],
        publish: None,
    };
    let p = e.plan(cwd, op.clone()).unwrap();
    assert_eq!(p.before.unwrap().commit, pick);
    assert_eq!(p.after.unwrap().commit, base);
    assert_eq!(p.picks[0].prediction, PickPrediction::AlreadyApplied);
    assert_eq!(p.picks[1].prediction, PickPrediction::Clean);
    assert_eq!(git_text(&dir, &["show-ref"]), before);
    let expected = p.expectation;
    let GitOperationOutcome::Done { record } =
        e.execute(cwd, op.clone(), expected.clone()).unwrap()
    else {
        panic!("expected local success")
    };
    assert_eq!(git_text(&dir, &["rev-parse", "HEAD^"]), base);
    assert_eq!(std::fs::read_to_string(dir.join("mine")).unwrap(), "keep");
    assert_eq!(
        std::fs::read_to_string(dir.join("base")).unwrap(),
        "rewritten"
    );
    assert!(matches!(
        e.execute(cwd, op, expected).unwrap(),
        GitOperationOutcome::Stale { .. }
    ));
    assert!(matches!(
        e.undo(cwd, &record.op_id).unwrap(),
        GitOperationOutcome::Done { .. }
    ));
    assert_eq!(git_text(&dir, &["show-ref"]), before);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn interactive_rebase_applies_the_reviewed_order_and_preserves_the_original_tip() {
    let dir = temp_repository("ordered-rebase");
    let cwd = dir.to_str().unwrap();
    commit_file(&dir, "base", "original", "original");
    git(&dir, &["switch", "-c", "feature"]);
    let first = commit_file(&dir, "first", "one", "first patch");
    let second = commit_file(&dir, "second", "two", "second patch");
    git(&dir, &["switch", "main"]);
    let base = commit_file(&dir, "base", "updated", "new base");
    git(&dir, &["switch", "feature"]);
    let engine = engine();
    let operation = GitOperation::Rebase {
        base: base.clone(),
        commits: vec![second.clone(), first.clone()],
    };
    let plan = engine.plan(cwd, operation.clone()).unwrap();
    assert!(plan.blockers.is_empty());
    assert_eq!(plan.picks[0].commit, second);
    assert_eq!(plan.picks[1].commit, first);
    assert_eq!(git_text(&dir, &["rev-parse", "HEAD"]), second);

    let GitOperationOutcome::Done { record } =
        engine.execute(cwd, operation, plan.expectation).unwrap()
    else {
        panic!("expected the reviewed rebase to finish");
    };
    assert_eq!(git_text(&dir, &["rev-parse", "HEAD~2"]), base);
    assert_eq!(
        git_text(&dir, &["log", "-2", "--format=%s"]),
        "first patch\nsecond patch"
    );
    assert_eq!(
        git_text(&dir, &["rev-parse", record.backup_ref.as_deref().unwrap()]),
        second
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn graph_merge_recovers_conflict_after_reopening_the_journal() {
    use crate::adapter::outbound::filesystem::git_operation_journal::GitOperationJournalAdapter;
    use crate::domain::git_operation::{GitOperationStatus, cherry_pick::PickAction};

    for (name, action) in [
        ("continue", PickAction::Continue),
        ("abort", PickAction::Abort),
    ] {
        let dir = temp_repository(&format!("graph-merge-{name}"));
        let cwd = dir.to_str().unwrap();
        commit_file(&dir, "shared", "original\n", "common base");
        git(&dir, &["switch", "-c", "feature"]);
        let source = commit_file(&dir, "shared", "feature\n", "feature side");
        git(&dir, &["switch", "main"]);
        let before = commit_file(&dir, "shared", "main\n", "main side");
        let open_engine = || {
            let runtime = dir.join(".git");
            GitOperationService::new(
                Arc::new(GitHistoryAdapter),
                Arc::new(GitWorkspaceAdapter),
                Arc::new(GitOperationJournalAdapter::new(
                    move |_| Ok(runtime.clone()),
                )),
                Arc::new(|| (1_795_000_000, 1)),
                Arc::default(),
            )
        };
        let operation = GitOperation::Merge {
            source: source.clone(),
        };
        let engine = open_engine();
        let plan = engine.plan(cwd, operation.clone()).unwrap();
        assert!(plan.blockers.is_empty());
        assert_eq!(
            plan.picks[0].prediction,
            PickPrediction::Conflict {
                paths: vec!["shared".into()]
            }
        );
        assert_eq!(git_text(&dir, &["rev-parse", "HEAD"]), before);

        let GitOperationOutcome::Paused { record } =
            engine.execute(cwd, operation, plan.expectation).unwrap()
        else {
            panic!("merge conflict must preserve its journal for recovery");
        };
        drop(engine);
        assert_eq!(git_text(&dir, &["rev-parse", "MERGE_HEAD"]), source);
        assert_eq!(
            git_text(&dir, &["rev-parse", record.backup_ref.as_deref().unwrap()]),
            before
        );
        if action == PickAction::Continue {
            std::fs::write(dir.join("shared"), "resolved\n").unwrap();
            git(&dir, &["add", "shared"]);
        }
        let GitOperationOutcome::Done { record: recovered } = open_engine()
            .resolve_pick(cwd, &record.op_id, action)
            .unwrap()
        else {
            panic!("merge recovery must match the preserved operation");
        };
        if action == PickAction::Continue {
            assert_eq!(recovered.status, GitOperationStatus::Done);
            assert_eq!(
                git_text(&dir, &["show", "-s", "--format=%P"]),
                format!("{before} {source}")
            );
        } else {
            assert_eq!(recovered.status, GitOperationStatus::Aborted);
            assert_eq!(git_text(&dir, &["rev-parse", "HEAD"]), before);
        }
        assert_eq!(git_text(&dir, &["status", "--porcelain"]), "");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn graph_stash_refuses_stale_edits_and_restores_only_the_tracked_snapshot() {
    let dir = temp_repository("graph-stash");
    let cwd = dir.to_str().unwrap();
    commit_file(&dir, "one", "first base\n", "first base");
    let head = commit_file(&dir, "two", "second base\n", "second base");
    std::fs::write(dir.join("one"), "staged edit\n").unwrap();
    git(&dir, &["add", "one"]);
    std::fs::write(dir.join("two"), "unstaged edit\n").unwrap();
    std::fs::write(dir.join("untracked"), "keep outside the stash\n").unwrap();
    let engine = engine();
    let save = GitOperation::StashSave;
    let preview = engine.plan(cwd, save.clone()).unwrap();
    assert!(preview.blockers.is_empty());
    std::fs::write(dir.join("two"), "later edit\n").unwrap();
    assert!(matches!(
        engine
            .execute(cwd, save.clone(), preview.expectation)
            .unwrap(),
        GitOperationOutcome::Stale { .. }
    ));
    let saved = run_operation(&engine, cwd, save);
    assert_eq!(saved.after.commit, head);
    assert!(!saved.can_undo());
    assert_eq!(git_text(&dir, &["status", "--porcelain"]), "?? untracked");

    let refs = GitHistoryAdapter.read_refs(cwd).unwrap().unwrap();
    let source = refs
        .refs
        .iter()
        .find(|reference| reference.kind == crate::domain::git_graph::GitGraphRefKind::Stash)
        .unwrap()
        .target
        .clone();
    assert!(
        GitHistoryAdapter
            .read_commits(cwd, true, 0, 20)
            .unwrap()
            .iter()
            .any(|commit| commit.id == source)
    );
    let filter = crate::domain::git_graph::filter::GraphFilter {
        message: "akra-stash".into(),
        hide: true,
        ..Default::default()
    };
    assert_eq!(
        GitHistoryAdapter
            .filtered_page(cwd, &filter, &refs, 0..20)
            .unwrap()[0]
            .id,
        source
    );
    let restored = run_operation(
        &engine,
        cwd,
        GitOperation::StashApply {
            source: source.clone(),
        },
    );
    assert_eq!(restored.after.commit, head);
    assert_eq!(git_text(&dir, &["rev-parse", "refs/stash"]), source);
    assert_eq!(git_text(&dir, &["diff", "--cached", "--name-only"]), "one");
    assert_eq!(git_text(&dir, &["diff", "--name-only"]), "two");
    assert_eq!(
        std::fs::read_to_string(dir.join("two")).unwrap().trim_end(),
        "later edit"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("untracked")).unwrap(),
        "keep outside the stash\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn graph_operations_preserve_colliding_ignored_files() {
    for operation in [
        "merge",
        "rebase-base",
        "rebase-pick",
        "stash-apply",
        "stash-save",
    ] {
        let dir = temp_repository(&format!("graph-ignore-{operation}"));
        let cwd = dir.to_str().unwrap();
        let file = "scratch-note.txt";
        let source = match operation {
            "stash-apply" => {
                git(&dir, &["commit", "--allow-empty", "-qm", "base"]);
                std::fs::write(dir.join(file), "candidate").unwrap();
                git(&dir, &["add", file]);
                git(&dir, &["stash", "push", "-qm", "fixture"]);
                git_text(&dir, &["rev-parse", "refs/stash"])
            }
            "stash-save" => {
                let base = commit_file(&dir, file, "candidate", "base");
                git(&dir, &["rm", "--cached", file]);
                base
            }
            _ => {
                git(&dir, &["commit", "--allow-empty", "-qm", "base"]);
                git(&dir, &["switch", "-qc", "candidate"]);
                let source = commit_file(&dir, file, "candidate", "candidate");
                git(&dir, &["switch", "-q", "main"]);
                source
            }
        };
        let before = git_text(&dir, &["rev-parse", "HEAD"]);
        let stash_before = git_text(&dir, &["rev-parse", "--quiet", "--verify", "refs/stash"]);
        std::fs::write(dir.join(".git/info/exclude"), format!("{file}\n")).unwrap();
        std::fs::write(dir.join(file), "preserve me").unwrap();
        let workspace = GitWorkspaceAdapter;
        let result = match operation {
            "merge" => workspace.merge(cwd, &source, "merge-ignore"),
            "rebase-base" => workspace.reset_for_group(cwd, &source, "rebase-base-ignore"),
            "rebase-pick" => workspace.pick_one(cwd, &source, "rebase-pick-ignore"),
            "stash-apply" => workspace.apply_stash(cwd, &source, "stash-apply-ignore"),
            "stash-save" => workspace.save_stash(cwd, "stash-save-ignore"),
            _ => unreachable!(),
        };
        assert!(result.is_err(), "{operation} unexpectedly succeeded");
        assert_eq!(
            std::fs::read_to_string(dir.join(file)).unwrap(),
            "preserve me"
        );
        assert_eq!(git_text(&dir, &["rev-parse", "HEAD"]), before);
        assert_eq!(
            git_text(&dir, &["rev-parse", "--quiet", "--verify", "refs/stash"]),
            stash_before
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
