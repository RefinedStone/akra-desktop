use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::domain::git_operation::{GitHeadPosition, GitOperationRecord, GroupDestination};
use crate::domain::git_protection::ProtectedBranchPolicy;

struct Repository {
    preview: Mutex<GitLeasePreview>,
    saved: Mutex<Vec<ProtectedBranchPolicy>>,
    previews: AtomicUsize,
}

impl GitOperatorRepositoryPort for Repository {
    fn read_destination(&self, _: &str, _: &str) -> Result<GitProtectedDestination> {
        Ok(self.preview.lock().unwrap().destination.clone())
    }
    fn save_policy(
        &self,
        _: &str,
        _: &GitProtectedDestination,
        next: &ProtectedBranchPolicy,
    ) -> Result<()> {
        self.saved.lock().unwrap().push(next.clone());
        Ok(())
    }
    fn preview_push(
        &self,
        _: &str,
        destination: GitProtectedDestination,
        branch: &str,
    ) -> Result<GitLeasePreview> {
        self.previews.fetch_add(1, Ordering::SeqCst);
        let mut preview = self.preview.lock().unwrap().clone();
        preview.destination = destination;
        preview.branch = branch.to_owned();
        Ok(preview)
    }
    fn execute_push(&self, _: &str, _: &GitLeasePreview) -> Result<()> {
        panic!("reading a group publication must never publish");
    }
}

struct Journal(Vec<GitOperationRecord>);

impl GitOperationJournalPort for Journal {
    fn append(&self, _: &str, _: &GitOperationRecord) -> Result<()> {
        panic!("reading a group publication must not rewrite the journal");
    }
    fn load(&self, _: &str) -> Result<Vec<GitOperationRecord>> {
        Ok(self.0.clone())
    }
}

fn preview() -> GitLeasePreview {
    GitLeasePreview {
        destination: GitProtectedDestination {
            remote: "origin".into(),
            url: "https://example.invalid/project.git".into(),
            automatic: vec!["main".into(), "prerelease".into()],
            policy: ProtectedBranchPolicy {
                reviewed: true,
                ..Default::default()
            },
        },
        branch: "topic".into(),
        local_branch: "refs/heads/topic".into(),
        local_sha: "c".repeat(40),
        remote_sha: "b".repeat(40),
        lost: "remote changes".into(),
    }
}

fn record() -> GitOperationRecord {
    let preview = preview();
    GitOperationRecord {
        op_id: "group".into(),
        worktree: "/repo".into(),
        operation: GitOperation::Realign {
            publish: Some(GroupDestination {
                url: preview.destination.url,
                branch: preview.branch,
                sha: preview.remote_sha,
            }),
            base: "a".repeat(40),
            commits: vec!["c".repeat(40)],
        },
        before: GitHeadPosition {
            commit: "a".repeat(40),
            branch: Some("topic".into()),
        },
        after: GitHeadPosition {
            commit: preview.local_sha,
            branch: Some("topic".into()),
        },
        backup_ref: Some("refs/akra/backup/topic/group".into()),
        status: GitOperationStatus::Done,
        started_at: 1,
        finished_at: Some(2),
        undo_of: None,
        undone_by: None,
        error: None,
        pick_index: Some(1),
    }
}

fn service(
    record: GitOperationRecord,
    preview: GitLeasePreview,
) -> (GitOperatorService, Arc<Repository>) {
    let repository = Arc::new(Repository {
        preview: Mutex::new(preview),
        saved: Mutex::default(),
        previews: AtomicUsize::new(0),
    });
    (
        GitOperatorService::new(repository.clone(), Arc::new(Journal(vec![record]))),
        repository,
    )
}

#[test]
fn only_a_finished_current_worktree_group_can_offer_publication() {
    let (service, repository) = service(record(), preview());
    assert_eq!(
        service.group_publication("/repo", "group").unwrap(),
        preview()
    );
    assert_eq!(repository.previews.load(Ordering::SeqCst), 1);

    for case in [
        "wrong-id",
        "other-worktree",
        "unfinished",
        "undone",
        "no-publication",
    ] {
        let mut record = record();
        match case {
            "wrong-id" => record.op_id = "other".into(),
            "other-worktree" => record.worktree = "/other".into(),
            "unfinished" => record.status = GitOperationStatus::Paused,
            "undone" => record.undone_by = Some("undo".into()),
            "no-publication" => {
                record.operation = GitOperation::Realign {
                    publish: None,
                    base: "a".repeat(40),
                    commits: vec![],
                }
            }
            _ => unreachable!(),
        }
        let (service, repository) = self::service(record, preview());
        assert!(
            service.group_publication("/repo", "group").is_err(),
            "{case}"
        );
        assert_eq!(repository.previews.load(Ordering::SeqCst), 0, "{case}");
    }
}

#[test]
fn group_publication_binds_branch_local_result_destination_and_original_lease() {
    for case in [
        "branch",
        "record-branch",
        "local-sha",
        "remote-url",
        "remote-sha",
        "already-published",
    ] {
        let mut record = record();
        let mut preview = preview();
        match case {
            "branch" => preview.local_branch = "refs/heads/other".into(),
            "record-branch" => record.after.branch = Some("other".into()),
            "local-sha" => preview.local_sha = "d".repeat(40),
            "remote-url" => preview.destination.url = "https://example.invalid/other.git".into(),
            "remote-sha" => preview.remote_sha = "d".repeat(40),
            "already-published" => preview.remote_sha = preview.local_sha.clone(),
            _ => unreachable!(),
        }
        let (service, _) = service(record, preview);
        assert!(
            service.group_publication("/repo", "group").is_err(),
            "{case}"
        );
    }
}

#[test]
fn policy_blocks_fetch_preview_and_operator_changes_validate_rules() {
    let (service, repository) = service(record(), preview());
    assert!(service.plan("/repo", "origin", "main").is_err());
    assert_eq!(repository.previews.load(Ordering::SeqCst), 0);
    repository
        .preview
        .lock()
        .unwrap()
        .destination
        .policy
        .reviewed = false;
    assert!(service.plan("/repo", "origin", "topic").is_err());
    assert_eq!(repository.previews.load(Ordering::SeqCst), 0);

    let seen = service.destination("/repo", "origin").unwrap();
    service
        .edit("/repo", &seen, GitProtectionChange::Review)
        .unwrap();
    assert!(repository.saved.lock().unwrap().last().unwrap().reviewed);
    service
        .edit("/repo", &seen, GitProtectionChange::Remove("main".into()))
        .unwrap();
    let mut disabled = seen.clone();
    disabled.policy = repository.saved.lock().unwrap().last().unwrap().clone();
    assert_eq!(disabled.policy.disabled_automatic, ["main"]);
    service
        .edit("/repo", &disabled, GitProtectionChange::Add("main".into()))
        .unwrap();
    let saved = repository.saved.lock().unwrap();
    assert!(saved.last().unwrap().disabled_automatic.is_empty());
    assert_eq!(saved.last().unwrap().rules, ["main"]);
    let saved_count = saved.len();
    drop(saved);
    assert!(
        service
            .edit("/repo", &seen, GitProtectionChange::Add("../bad".into()))
            .is_err()
    );
    assert!(
        service
            .edit(
                "/repo",
                &seen,
                GitProtectionChange::Remove("missing".into())
            )
            .is_err()
    );
    assert_eq!(repository.saved.lock().unwrap().len(), saved_count);
}
