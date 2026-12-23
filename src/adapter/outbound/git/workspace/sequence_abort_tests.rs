use super::*;
use crate::adapter::outbound::filesystem::git_operation_journal::GitOperationJournalAdapter;
use crate::domain::git_operation::GitOperationStatus;
use anyhow::{Result, bail};
use std::sync::atomic::AtomicBool;

struct InterruptAbort {
    journal: GitOperationJournalAdapter,
    armed: AtomicBool,
}

impl GitOperationJournalPort for InterruptAbort {
    fn append(&self, cwd: &str, record: &GitOperationRecord) -> Result<()> {
        if record.status == GitOperationStatus::Aborted && self.armed.swap(false, Ordering::SeqCst)
        {
            bail!("interrupted before writing Aborted");
        }
        self.journal.append(cwd, record)
    }

    fn load(&self, cwd: &str) -> Result<Vec<GitOperationRecord>> {
        self.journal.load(cwd)
    }
}

#[derive(Clone, Copy, Debug)]
enum AfterInterruption {
    Unchanged,
    UserMovedHead,
    UserEditedFiles,
}

#[test]
fn abort_after_reset_recovers_without_replaying_git_writes() {
    for state in [
        AfterInterruption::Unchanged,
        AfterInterruption::UserMovedHead,
        AfterInterruption::UserEditedFiles,
    ] {
        assert_abort_retry(state);
    }
}

fn assert_abort_retry(state: AfterInterruption) {
    let directory = temp_repository(&format!("pick-abort-write-gap-{state:?}"));
    let cwd = directory.to_str().unwrap();
    commit_file(&directory, "a", "base", "base");
    git(&directory, &["switch", "-c", "topic"]);
    let clean = commit_file(&directory, "b", "first", "clean");
    let conflict = commit_file(&directory, "a", "topic", "conflict");
    git(&directory, &["switch", "main"]);
    let before = commit_file(&directory, "a", "main", "diverged");
    let initial = git_text(&directory, &["show-ref"]);
    let runtime = directory.with_extension("journal");
    std::fs::create_dir_all(&runtime).unwrap();
    let boot = |armed| {
        let path = runtime.clone();
        GitOperationService::new(
            Arc::new(GitHistoryAdapter),
            Arc::new(GitWorkspaceAdapter),
            Arc::new(InterruptAbort {
                journal: GitOperationJournalAdapter::new(move |_| Ok(path.clone())),
                armed: AtomicBool::new(armed),
            }),
            Arc::new(|| (1795000001, 11)),
            Arc::default(),
        )
    };
    let first = boot(true);
    let operation = GitOperation::CherryPick {
        commits: vec![clean, conflict],
    };
    let plan = first.plan(cwd, operation.clone()).unwrap();
    let GitOperationOutcome::Paused { record } =
        first.execute(cwd, operation, plan.expectation).unwrap()
    else {
        panic!("expected the second pick to conflict");
    };
    assert_ne!(record.after.commit, before);
    let err = first
        .resolve_pick(cwd, &record.op_id, PickAction::Abort)
        .unwrap_err();
    assert_eq!(err.to_string(), "interrupted before writing Aborted");
    drop(first);

    assert_eq!(git_text(&directory, &["rev-parse", "HEAD"]), before);
    let recovery_action = match state {
        AfterInterruption::Unchanged => PickAction::Continue,
        AfterInterruption::UserMovedHead => {
            git(&directory, &["reset", "--keep", &record.after.commit]);
            PickAction::Abort
        }
        AfterInterruption::UserEditedFiles => {
            std::fs::write(directory.join("a"), "user edit").unwrap();
            git(&directory, &["add", "a"]);
            PickAction::Abort
        }
    };
    let refs_before_retry = git_text(&directory, &["show-ref"]);
    let reflog = git_text(&directory, &["reflog", "show", "HEAD"]);
    let status = git_text(&directory, &["status", "--porcelain"]);
    let restored = boot(false);
    let refused = restored
        .resolve_pick(cwd, &record.op_id, recovery_action)
        .unwrap();
    assert!(
        matches!(&refused, GitOperationOutcome::Refused { .. }),
        "{state:?}: {refused:?}"
    );
    if matches!(state, AfterInterruption::Unchanged) {
        let outcome = restored
            .resolve_pick(cwd, &record.op_id, PickAction::Abort)
            .unwrap();
        assert!(
            matches!(&outcome, GitOperationOutcome::Done { record } if record.status == GitOperationStatus::Aborted),
            "abort did not recover for HEAD {before}: {outcome:?}"
        );
    }
    let refs_after_retry = git_text(&directory, &["show-ref"]);
    let reflog_after_retry = git_text(&directory, &["reflog", "show", "HEAD"]);
    let status_after_retry = git_text(&directory, &["status", "--porcelain"]);
    let file_after_retry = std::fs::read_to_string(directory.join("a")).unwrap();
    std::fs::remove_dir_all(runtime).unwrap();
    std::fs::remove_dir_all(directory).unwrap();
    match state {
        AfterInterruption::Unchanged => assert_eq!(refs_after_retry, initial),
        AfterInterruption::UserMovedHead | AfterInterruption::UserEditedFiles => {
            assert_eq!(refs_after_retry, refs_before_retry);
        }
    }
    assert_eq!(status_after_retry, status);
    assert_eq!(reflog_after_retry, reflog);
    if matches!(state, AfterInterruption::UserEditedFiles) {
        assert_eq!(file_after_retry, "user edit");
    }
}
