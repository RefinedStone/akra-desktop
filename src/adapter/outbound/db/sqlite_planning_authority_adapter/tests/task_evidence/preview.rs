use crate::adapter::outbound::db::sqlite_planning_authority_adapter::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::db::sqlite_planning_authority_adapter::test_support::task_evidence::*;
use crate::application::port::inbound::task_evidence_query_port::{
    PreviewKind, PreviewTarget, TaskEvidenceQueryPort,
};
use crate::application::port::outbound::task_evidence_repository_port::TaskEvidenceRepositoryPort;
use crate::domain::planning::evidence::TaskEvidenceError;

const TOKEN: &str = "ghp_0123456789abcdefghijklmnop";

fn record(f: &Fixture, id: &str, text: &str) -> (PreviewTarget, std::path::PathBuf) {
    let attempt = f.prepare(id);
    let files = crate::composition::task_evidence::artifacts();
    let path = files.prepare_artifact(&f.workspace, &attempt).unwrap();
    std::fs::write(&path, text).unwrap();
    let mut commit = f.record_commit(&attempt);
    commit.status = crate::domain::planning::evidence::TaskEvidenceStatus::Fail;
    commit.artifact = files
        .observe_and_seal(&f.workspace, &attempt, &commit.recorded_tree)
        .unwrap();
    let receipt = f
        .adapter
        .record_evidence(&f.workspace, &commit)
        .unwrap()
        .value;
    let location =
        SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(&f.workspace)
            .unwrap();
    let sealed = std::path::Path::new(&location.runtime_dir)
        .join("evidence/sealed")
        .join(&attempt.attempt_id)
        .join("artifact");
    let target = PreviewTarget {
        kind: PreviewKind::Worker,
        task_id: attempt.scope.task_id.clone(),
        criterion_id: attempt.criterion_id.clone(),
        scope_id: attempt.scope.scope_id.clone(),
        revision: attempt.scope.acceptance_revision,
        event_id: receipt.event_id,
        sha256: commit.artifact.sha256,
    };
    (target, sealed)
}

/// D4 (#3748): a log read stays inside one failed attempt of one repository, and a missing
/// log is never a success or a reason to run again.
#[test]
fn a_failed_attempt_never_shows_another_attempt_or_repository() {
    let f = Fixture::new("log-scope");
    let service = crate::composition::task_evidence::build(&f.workspace);
    let (first, _) = record(&f, "attempt-1", "first attempt output");
    let (mut second, sealed) = record(
        &f,
        "attempt-2",
        &format!("second attempt output\nAuthorization: Bearer {TOKEN}"),
    );
    let body = service.sanitized_preview(&second).unwrap();
    assert!(body.contains("second attempt output"));
    assert!(!body.contains("first attempt output"));
    assert!(!body.contains(TOKEN));

    // The event of one attempt cannot open the bytes of the other one.
    let own = std::mem::replace(&mut second.sha256, first.sha256.clone());
    let error = service.sanitized_preview(&second).unwrap_err();
    assert_eq!(reason(error), TaskEvidenceError::Stale);
    second.sha256 = own;

    // The same identity in another repository opens nothing.
    let other = Fixture::new("log-scope-other");
    let elsewhere = crate::composition::task_evidence::build(&other.workspace);
    assert!(elsewhere.sanitized_preview(&second).is_err());

    // A deleted log is a read failure. The recorded failure and the attempts stay as they were.
    let before = f.snapshot();
    std::fs::remove_file(sealed).unwrap();
    let error = service.sanitized_preview(&second).unwrap_err();
    assert_eq!(reason(error), TaskEvidenceError::Unavailable);
    let after = f.snapshot();
    assert_eq!(after.evidence_revision, before.evidence_revision);
    assert_eq!(after.tasks[0].evidence, before.tasks[0].evidence);
}

#[test]
fn preview_masks_only_matching_sealed_bytes_and_rejects_a_changed_identity() {
    let f = Fixture::new("sealed-preview");
    let attempt = f.prepare("preview-1");
    let files = crate::composition::task_evidence::artifacts();
    let path = files.prepare_artifact(&f.workspace, &attempt).unwrap();
    let token = "ghp_0123456789abcdefghijklmnop";
    std::fs::write(
        &path,
        format!("Step completed\nAuthorization: Bearer {token}"),
    )
    .unwrap();
    let mut commit = f.record_commit(&attempt);
    commit.artifact = files
        .observe_and_seal(&f.workspace, &attempt, &commit.recorded_tree)
        .unwrap();
    let receipt = f
        .adapter
        .record_evidence(&f.workspace, &commit)
        .unwrap()
        .value;
    let target = PreviewTarget {
        kind: PreviewKind::Worker,
        task_id: attempt.scope.task_id.clone(),
        criterion_id: attempt.criterion_id.clone(),
        scope_id: attempt.scope.scope_id.clone(),
        revision: attempt.scope.acceptance_revision,
        event_id: receipt.event_id.clone(),
        sha256: commit.artifact.sha256.clone(),
    };
    let service = crate::composition::task_evidence::build(&f.workspace);
    let body = service.sanitized_preview(&target).unwrap();
    assert!(body.contains("Step completed"));
    assert!(!body.contains(token));
    assert!(
        !serde_json::to_string(&f.adapter.pending_events(&f.workspace, 1).unwrap())
            .unwrap()
            .contains(token)
    );
    let location =
        SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(&f.workspace)
            .unwrap();
    let sealed = std::path::Path::new(&location.runtime_dir)
        .join("evidence/sealed")
        .join(&attempt.attempt_id)
        .join("artifact");
    std::fs::write(sealed, format!("different-secret-{token}")).unwrap();
    assert_eq!(
        service.sanitized_preview(&target).unwrap_err().to_string(),
        TaskEvidenceError::Unavailable.to_string()
    );
}
