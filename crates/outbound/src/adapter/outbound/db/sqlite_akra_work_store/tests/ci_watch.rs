use super::*;
use crate::application::port::outbound::akra_work_code_port::{CiAttemptCursor, CiRun, CiSnapshot};
use crate::application::port::outbound::akra_work_store_port::{
    CiAttemptWatermark, CiWatch, WatchRecord,
};
use crate::domain::akra_work::{
    repository::{BaseBranch, GithubRepositoryId},
    speech::ProjectKey,
    watch::*,
};
use crate::domain::project_context::SourceKind;

#[test]
fn ci_pending_attempt_is_reopened_and_cannot_be_published_after_revocation() {
    let home = Home::new();
    let store = home.open();
    let mut work = new_work("feature");
    work.id = "fixture-ci-watch".into();
    store.save(&mut work, WorkChange::default()).unwrap();
    let project = ProjectKey {
        id: "fixture-project".into(),
        generation: 0,
    };
    let baseline = CiSnapshot {
        repository_id: "R_fixture".into(),
        head: "a".repeat(40),
        workflow_id: 7,
        path: ".github/workflows/dev.yml".into(),
        definition: "f".repeat(40),
        run: Some(CiRun {
            id: 11,
            attempt: 2,
            suite_id: 20,
            app_id: 15368,
            passed: true,
        }),
        pending: None,
    };
    let target = WatchTarget {
        project: project.clone(),
        repository_id: GithubRepositoryId("R_fixture".into()),
        branch: BaseBranch("dev".into()),
        goal_id: work.id.clone(),
        revision: work.revision,
    };
    let watch = Watch::new(
        target,
        AdoptedCheck {
            id: "github-actions:7".into(),
            method_version: "github-actions-workflow-v1".into(),
            passed_commit: baseline.head.clone(),
            passed_evidence: "fixture".into(),
            passed_at: 1,
            decision: DecisionVersion {
                id: "decision".into(),
                version: 1,
            },
            sources: vec![AdoptedSource {
                project,
                kind: SourceKind::Commit,
                origin_ref: "github-actions:7".into(),
                origin_version: "fixture".into(),
                tracking_ref: "github-actions:7".into(),
            }],
        },
        WatchPolicy {
            read: true,
            recheck: true,
            until: i64::MAX,
            calls: 512,
            ..Default::default()
        },
    )
    .unwrap();
    let mut row = WatchRecord {
        work_id: work.id.clone(),
        version: 1,
        adoption_version: None,
        path: String::new(),
        pointer: String::new(),
        expected: Value::Null,
        watch,
        last_commit: baseline.head.clone(),
        checked_at: 0,
        follow_up: None,
        dot: None,
        repairs_left: 0,
        deadline: 0,
        failed: false,
        merge_refusal: None,
        ci: Some(CiWatch {
            baseline: baseline.clone(),
            current: None,
            decision_digest: "fixture".into(),
            reads_left: 511,
            until: i64::MAX,
            attempts: vec![],
        }),
    };
    // Legacy serde leaves the new fields absent, then an ordinary watch CAS
    // stores the pending identity alongside its read reservation/result.
    let old = serde_json::to_value(&row).unwrap();
    assert!(old["ci"].get("attempts").is_none());
    assert!(old["ci"]["baseline"].get("pending").is_none());
    row = serde_json::from_value(old).unwrap();
    store.set_watch(&work, 0, Some(&row), false).unwrap();
    row.version = 2;
    row.checked_at = 2;
    row.ci.as_mut().unwrap().reads_left -= 1;
    store.set_watch(&work, 1, Some(&row), false).unwrap();
    let cursor = CiAttemptCursor {
        id: 11,
        attempt: 3,
        suite_id: 20,
        app_id: 15368,
    };
    row.version = 3;
    let ci = row.ci.as_mut().unwrap();
    ci.current = Some(CiSnapshot {
        run: None,
        pending: Some(cursor.clone()),
        ..baseline
    });
    ci.attempts.push(CiAttemptWatermark {
        head: "a".repeat(40),
        cursor,
        completed: None,
    });
    store.set_watch(&work, 2, Some(&row), false).unwrap();
    drop(store);

    let reopened = home.open();
    assert_eq!(reopened.watches().unwrap(), vec![row.clone()]);
    let mut reserved = row.clone();
    reserved.version = 4;
    reserved.ci.as_mut().unwrap().current = None;
    reopened
        .set_watch(&work, 3, Some(&reserved), false)
        .unwrap();
    drop(reopened);

    let reopened = home.open();
    assert_eq!(reopened.watches().unwrap(), vec![reserved.clone()]);
    assert_eq!(reserved.ci.as_ref().unwrap().attempts[0].cursor.attempt, 3);
    reopened.set_watch(&work, 4, None, false).unwrap();
    row.version = 5;
    assert!(matches!(
        reopened.set_watch(&work, 4, Some(&row), false),
        Err(AkraWorkStoreError::Stale)
    ));
    assert!(home.open().watches().unwrap().is_empty());
}
