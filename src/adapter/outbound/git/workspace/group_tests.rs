use super::*;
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
