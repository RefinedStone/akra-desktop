use super::{PlanningExecutionSnapshot, PlanningReconciliationService};
use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::outbound::planning_task_repository_port::{
    PlanningAuthoritySnapshotCommit, PlanningDirectionAuthorityCommit,
    PlanningDirectionAuthoritySnapshot, PlanningTaskAuthorityCommit,
    PlanningTaskAuthorityCommitResult, PlanningTaskAuthoritySnapshot, PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_workspace_port::{
    PlanningWorkspaceLoadRecord, PlanningWorkspacePort,
};
use crate::application::service::planning::runtime::validation::PlanningValidationService;
use crate::domain::planning::{
    PLANNING_FORMAT_VERSION, PriorityQueueProjection, TaskAuthorityDocument,
};
use anyhow::{Result, anyhow};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

struct FailingSnapshotTaskRepository;

impl PlanningTaskRepositoryPort for FailingSnapshotTaskRepository {
    fn load_direction_authority_snapshot(
        &self,
        _workspace_dir: &str,
    ) -> Result<Option<PlanningDirectionAuthoritySnapshot>> {
        unreachable!("execution snapshot should not load direction authority")
    }

    fn commit_direction_authority_snapshot(
        &self,
        _workspace_dir: &str,
        _commit: PlanningDirectionAuthorityCommit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult> {
        unreachable!("execution snapshot should not commit direction authority")
    }

    fn clear_direction_authority_snapshot(&self, _workspace_dir: &str) -> Result<()> {
        unreachable!("execution snapshot should not clear direction authority")
    }

    fn load_task_authority_snapshot(
        &self,
        _workspace_dir: &str,
    ) -> Result<Option<PlanningTaskAuthoritySnapshot>> {
        Err(anyhow!("task authority is temporarily unavailable"))
    }

    fn commit_task_authority_snapshot(
        &self,
        _workspace_dir: &str,
        _commit: PlanningTaskAuthorityCommit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult> {
        unreachable!("execution snapshot should not commit task authority")
    }

    fn commit_planning_authority_snapshot(
        &self,
        _workspace_dir: &str,
        _commit: PlanningAuthoritySnapshotCommit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult> {
        unreachable!("execution snapshot should not commit planning authority")
    }

    fn clear_task_authority_snapshot(&self, _workspace_dir: &str) -> Result<()> {
        unreachable!("execution snapshot should not clear task authority")
    }
}

struct RevisionedTaskRepository {
    revision: Arc<AtomicI64>,
    reads: std::sync::atomic::AtomicUsize,
    before_second_read: Option<Box<dyn Fn() + Send + Sync>>,
}

impl PlanningTaskRepositoryPort for RevisionedTaskRepository {
    fn load_direction_authority_snapshot(
        &self,
        _workspace_dir: &str,
    ) -> Result<Option<PlanningDirectionAuthoritySnapshot>> {
        unreachable!("execution snapshot should not load direction authority")
    }

    fn commit_direction_authority_snapshot(
        &self,
        _workspace_dir: &str,
        _commit: PlanningDirectionAuthorityCommit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult> {
        unreachable!("execution snapshot should not commit direction authority")
    }

    fn clear_direction_authority_snapshot(&self, _workspace_dir: &str) -> Result<()> {
        unreachable!("execution snapshot should not clear direction authority")
    }

    fn load_task_authority_snapshot(
        &self,
        _workspace_dir: &str,
    ) -> Result<Option<PlanningTaskAuthoritySnapshot>> {
        if self.reads.fetch_add(1, Ordering::SeqCst) == 1
            && let Some(before_read) = &self.before_second_read
        {
            before_read();
        }
        Ok(Some(PlanningTaskAuthoritySnapshot {
            planning_revision: self.revision.load(Ordering::SeqCst),
            task_authority: TaskAuthorityDocument {
                version: PLANNING_FORMAT_VERSION,
                tasks: vec![],
            },
            queue_projection: PriorityQueueProjection {
                next_task: None,
                active_tasks: vec![],
                proposed_tasks: vec![],
                skipped_tasks: vec![],
            },
        }))
    }

    fn commit_task_authority_snapshot(
        &self,
        _workspace_dir: &str,
        _commit: PlanningTaskAuthorityCommit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult> {
        unreachable!("execution snapshot should not commit task authority")
    }

    fn commit_planning_authority_snapshot(
        &self,
        _workspace_dir: &str,
        _commit: PlanningAuthoritySnapshotCommit<'_>,
    ) -> Result<PlanningTaskAuthorityCommitResult> {
        unreachable!("execution snapshot should not commit planning authority")
    }

    fn clear_task_authority_snapshot(&self, _workspace_dir: &str) -> Result<()> {
        unreachable!("execution snapshot should not clear task authority")
    }
}

/*
 * 이 파일은 복구 워커가 생성한 planning_task_commands 주변의 방어 계약을 고정한다.
 * 현재 운영 경로는 보호 파일을 복원하는 수준에 머물러 있지만, 테스트는 이후 DB 권한
 * 후보를 직접 조정하게 될 때도 지켜야 하는 조건을 먼저 문서화한다. 거절된 후보는
 * 이미 승인된 DB 작업을 지우거나, 완료된 상태를 되돌리거나, 이전 ready handoff를
 * 그대로 반복하면서 진행된 것처럼 보이면 안 된다.
 */

/*
 * 복구 프롬프트는 전체 권한 문서 교체가 아니라 planning_task_commands payload를 요구해야 한다.
 * 이렇게 해야 복구 워커가 일반 작업 도구와 같은 mutation 계약 안에 머물며, 예전 파일 기반
 * task-ledger/queue-snapshot 표현이 생성 프롬프트에 다시 들어오지 않는다.
 */

#[test]
fn execution_snapshot_fails_closed_when_task_authority_read_fails() {
    let workspace = std::env::temp_dir().join(format!(
        "akra-snapshot-task-read-failure-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time should follow epoch")
            .as_nanos()
    ));
    std::fs::create_dir_all(&workspace).expect("snapshot workspace should create");
    let workspace_dir = workspace.to_string_lossy().to_string();
    let workspace_port = Arc::new(FilesystemPlanningWorkspaceAdapter::new());
    workspace_port
        .commit_planning_workspace_files(
            &workspace_dir,
            &PlanningWorkspaceLoadRecord {
                result_output_markdown: Some("# Protected result".to_string()),
            },
        )
        .expect("protected file should seed");
    let service = PlanningReconciliationService::with_task_repository(
        workspace_port.clone(),
        PlanningValidationService::new(),
        crate::domain::planning::PriorityQueueService::new(),
        Arc::new(FailingSnapshotTaskRepository),
    );

    let error = service
        .load_execution_snapshot(&workspace_dir)
        .expect_err("an unverifiable revision cannot authorize a future restore");
    assert!(error.to_string().contains("temporarily unavailable"));
    let outcome = service
        .reconcile_after_turn(
            &workspace_dir,
            "turn-with-unavailable-authority",
            &[crate::domain::planning::RESULT_OUTPUT_FILE_PATH.to_owned()],
            &PlanningExecutionSnapshot::default(),
        )
        .unwrap();
    assert!(
        outcome
            .auto_follow_block_reason
            .unwrap()
            .contains("could not verify")
    );
    assert!(outcome.restored_protected_files.is_empty());
    assert_eq!(
        workspace_port
            .load_planning_workspace_files(&workspace_dir)
            .unwrap()
            .result_output_markdown
            .as_deref(),
        Some("# Protected result"),
    );
    std::fs::remove_dir_all(workspace).expect("snapshot workspace should clean up");
}

fn revisioned_reconciliation_fixture(
    prefix: &str,
) -> (
    std::path::PathBuf,
    Arc<FilesystemPlanningWorkspaceAdapter>,
    PlanningReconciliationService,
    Arc<AtomicI64>,
) {
    let workspace = std::env::temp_dir().join(format!(
        "akra-reconciliation-{prefix}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&workspace).unwrap();
    let files = Arc::new(FilesystemPlanningWorkspaceAdapter::new());
    let revision = Arc::new(AtomicI64::new(41));
    let service = PlanningReconciliationService::with_task_repository(
        files.clone(),
        PlanningValidationService::new(),
        crate::domain::planning::PriorityQueueService::new(),
        Arc::new(RevisionedTaskRepository {
            revision: revision.clone(),
            reads: std::sync::atomic::AtomicUsize::new(0),
            before_second_read: None,
        }),
    );
    (workspace, files, service, revision)
}

#[test]
fn accepted_revision_advancing_during_turn_preserves_operator_document() {
    let (workspace, files, service, revision) =
        revisioned_reconciliation_fixture("accepted-revision-advanced");
    let workspace_dir = workspace.to_string_lossy();
    files
        .commit_planning_workspace_files(
            &workspace_dir,
            &PlanningWorkspaceLoadRecord {
                result_output_markdown: Some("# Snapshot A".into()),
            },
        )
        .unwrap();
    let snapshot = service.load_execution_snapshot(&workspace_dir).unwrap();
    assert_eq!(snapshot.planning_revision, Some(41));

    // An operator accepts B while the worker still holds captured snapshot A.
    revision.store(42, Ordering::SeqCst);
    files
        .commit_planning_workspace_files(
            &workspace_dir,
            &PlanningWorkspaceLoadRecord {
                result_output_markdown: Some("# Operator accepted B".into()),
            },
        )
        .unwrap();
    let result = service
        .reconcile_after_turn(
            &workspace_dir,
            "turn-from-snapshot-A",
            &[crate::domain::planning::RESULT_OUTPUT_FILE_PATH.to_string()],
            &snapshot,
        )
        .unwrap();

    assert!(
        result
            .auto_follow_block_reason
            .as_deref()
            .unwrap()
            .contains("accepted planning revision change")
    );
    assert!(result.restored_protected_files.is_empty());
    assert_eq!(
        files
            .load_planning_workspace_files(&workspace_dir)
            .unwrap()
            .result_output_markdown
            .as_deref(),
        Some("# Operator accepted B")
    );
    std::fs::remove_dir_all(workspace).unwrap();
}

#[test]
fn legacy_revision_bound_restore_fails_closed_without_atomic_authority_guard() {
    let (workspace, files, service, _revision) =
        revisioned_reconciliation_fixture("unchanged-accepted-revision");
    let workspace_dir = workspace.to_string_lossy();
    files
        .commit_planning_workspace_files(
            &workspace_dir,
            &PlanningWorkspaceLoadRecord {
                result_output_markdown: Some("# Snapshot A".into()),
            },
        )
        .unwrap();
    let snapshot = service.load_execution_snapshot(&workspace_dir).unwrap();
    files
        .commit_planning_workspace_files(
            &workspace_dir,
            &PlanningWorkspaceLoadRecord {
                result_output_markdown: Some("# Accidental worker candidate".into()),
            },
        )
        .unwrap();

    let result = service
        .reconcile_after_turn(
            &workspace_dir,
            "turn-with-accidental-candidate",
            &[crate::domain::planning::RESULT_OUTPUT_FILE_PATH.to_string()],
            &snapshot,
        )
        .unwrap();
    assert!(result.restored_protected_files.is_empty());
    assert!(result.auto_follow_block_reason.is_some());
    assert_eq!(
        files
            .load_planning_workspace_files(&workspace_dir)
            .unwrap()
            .result_output_markdown
            .as_deref(),
        Some("# Accidental worker candidate")
    );
    std::fs::remove_dir_all(workspace).unwrap();
}

#[cfg(not(windows))]
#[test]
fn legacy_execution_capture_retries_when_operator_commits_between_body_and_revision() {
    let (workspace, files, _, revision) = revisioned_reconciliation_fixture("mixed-capture");
    let workspace_dir = workspace.to_string_lossy().to_string();
    files
        .commit_planning_workspace_files(
            &workspace_dir,
            &PlanningWorkspaceLoadRecord {
                result_output_markdown: Some("Accepted A".into()),
            },
        )
        .unwrap();
    let changed_files = files.clone();
    let changed_revision = revision.clone();
    let changed_workspace = workspace_dir.clone();
    let service = PlanningReconciliationService::with_task_repository(
        files.clone(),
        PlanningValidationService::new(),
        crate::domain::planning::PriorityQueueService::new(),
        Arc::new(RevisionedTaskRepository {
            revision,
            reads: std::sync::atomic::AtomicUsize::new(0),
            before_second_read: Some(Box::new(move || {
                changed_files
                    .commit_planning_workspace_files(
                        &changed_workspace,
                        &PlanningWorkspaceLoadRecord {
                            result_output_markdown: Some("Accepted B".into()),
                        },
                    )
                    .unwrap();
                changed_revision.store(42, Ordering::SeqCst);
            })),
        }),
    );
    let snapshot = service.load_execution_snapshot(&workspace_dir).unwrap();
    assert_eq!(
        snapshot.result_output_markdown.as_deref(),
        Some("Accepted B")
    );
    assert_eq!(snapshot.planning_revision, Some(42));
    let result = service
        .reconcile_after_turn(
            &workspace_dir,
            "mixed-capture-turn",
            &[crate::domain::planning::RESULT_OUTPUT_FILE_PATH.to_owned()],
            &snapshot,
        )
        .unwrap();
    assert!(result.restored_protected_files.is_empty());
    assert_eq!(
        files
            .load_planning_workspace_files(&workspace_dir)
            .unwrap()
            .result_output_markdown,
        Some("Accepted B".into())
    );
    std::fs::remove_dir_all(workspace).unwrap();
}
