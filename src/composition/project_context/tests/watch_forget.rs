//! Work watches are forgotten through the same durable context authority,
//! without a running work host or V4 poller.
use super::*;
use crate::adapter::outbound::db::sqlite_akra_work_store::SqliteAkraWorkStore;
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, WatchRecord, WorkChange,
};
use crate::domain::akra_work::{Work, speech::ProjectKey, watch::*};

fn key(project: &Project) -> ProjectKey {
    ProjectKey {
        id: project.id.clone(),
        generation: project.generation,
    }
}

fn seed(
    store: &SqliteAkraWorkStore,
    id: &str,
    project: ProjectKey,
    source: ProjectKey,
) -> (Work, WatchRecord) {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/akra_work_contract_v1.json"
    ))
    .unwrap();
    let mut work: Work = serde_json::from_value(
        fixture
            .pointer("/methods/read/results/feature/works/0/work")
            .unwrap()
            .clone(),
    )
    .unwrap();
    work.id = id.into();
    work.version = 0;
    store.save(&mut work, WorkChange::default()).unwrap();
    let watch = Watch::new(
        WatchTarget {
            project,
            repository_id: crate::domain::akra_work::repository::GithubRepositoryId(
                "fixture-repo".into(),
            ),
            branch: crate::domain::akra_work::repository::BaseBranch("dev".into()),
            goal_id: work.id.clone(),
            revision: work.revision,
        },
        AdoptedCheck {
            id: "fixture-check".into(),
            method_version: "v1".into(),
            passed_commit: "fixture-commit".into(),
            passed_evidence: format!("test-watch-{id}-evidence"),
            passed_at: 1,
            decision: DecisionVersion {
                id: "fixture-decision".into(),
                version: 1,
            },
            sources: vec![AdoptedSource {
                project: source,
                kind: SourceKind::File,
                origin_ref: "settings.json".into(),
                origin_version: "fixture-commit".into(),
                tracking_ref: "settings.json".into(),
            }],
        },
        WatchPolicy {
            read: true,
            recheck: true,
            until: i64::MAX,
            calls: 5,
            ..Default::default()
        },
    )
    .unwrap();
    let row = WatchRecord {
        work_id: id.into(),
        version: 1,
        adoption_version: None,
        path: "settings.json".into(),
        pointer: "/enabled".into(),
        expected: serde_json::json!(true),
        watch,
        last_commit: "fixture-commit".into(),
        checked_at: 1,
        follow_up: None,
        dot: None,
        repairs_left: 0,
        deadline: 0,
        failed: false,
        merge_refusal: None,
        ci: None,
    };
    store
        .many()
        .unwrap()
        .set_watch(&work, 0, Some(&row), false)
        .unwrap();
    (work, row)
}

fn ledger(world: &World) -> SqliteAkraWorkStore {
    SqliteAkraWorkStore::open(&super::super::super::akra_work::work_directory(
        &world.home.0,
    ))
    .unwrap()
}

fn ids(store: &SqliteAkraWorkStore) -> Vec<String> {
    store
        .many()
        .unwrap()
        .watches()
        .unwrap()
        .into_iter()
        .map(|row| row.work_id)
        .collect()
}

#[test]
fn forget_erases_old_target_and_source_but_not_lock_or_unrelated_generation_with_v4_off() {
    let mut world = World::new();
    world.turn_on();
    world.collected(3);
    let booking = world.project("sample-booking");
    let memo = world.project("sample-memo");
    let forgotten = key(&booking);
    let future = ProjectKey {
        generation: forgotten.generation + 1,
        ..forgotten.clone()
    };
    let store = ledger(&world);
    let (old, row) = seed(&store, "old-target", forgotten.clone(), forgotten.clone());
    let (before, _) = seed(
        &store,
        "old-prepurged",
        forgotten.clone(),
        forgotten.clone(),
    );
    seed(&store, "old-source", key(&memo), forgotten);
    seed(&store, "future", future.clone(), future);
    seed(&store, "unrelated", key(&memo), key(&memo));

    world
        .context()
        .lock(LockRequest {
            project_id: booking.id.clone(),
            expected_generation: booking.generation,
            locked: true,
        })
        .unwrap();
    assert_eq!(ids(&store).len(), 5, "lock is not erase");
    // A normal watch deletion before the explicit forget replay must clear
    // its old cell bytes as well. The remaining rows are unchanged.
    store
        .many()
        .unwrap()
        .set_watch(&before, 1, None, false)
        .unwrap();
    assert_eq!(ids(&store).len(), 4);
    let bytes = std::fs::read(
        super::super::super::akra_work::work_directory(&world.home.0).join("akra-work.db"),
    )
    .unwrap();
    assert!(
        !bytes
            .windows("test-watch-old-prepurged-evidence".len())
            .any(|window| window == b"test-watch-old-prepurged-evidence")
    );
    world
        .context()
        .forget(ForgetRequest {
            project_id: booking.id,
            expected_generation: booking.generation,
        })
        .unwrap();
    assert_eq!(ids(&store), ["future", "unrelated"]);
    // Simulate a late writer based on a prior observation. Version zero cannot
    // recreate the deleted watch; the tombstone, not the row version, fences it.
    let work_dir = super::super::super::akra_work::work_directory(&world.home.0);
    let guarded = SqliteAkraWorkStore::open_with_context(
        &work_dir,
        Arc::new(SqliteProjectContextStore::new(&world.home.0)),
    )
    .unwrap();
    assert!(matches!(
        guarded
            .many()
            .unwrap()
            .set_watch(&old, 0, Some(&row), false),
        Err(AkraWorkStoreError::Stale)
    ));
    drop(guarded);
    drop(store);
    let bytes = std::fs::read(work_dir.join("akra-work.db")).unwrap();
    let holds = |text: &str| {
        bytes
            .windows(text.len())
            .any(|window| window == text.as_bytes())
    };
    assert!(holds("test-watch-unrelated-evidence"));
    assert!(!holds("test-watch-old-target-evidence"));
    assert!(!holds("test-watch-old-source-evidence"));
    world.restart();
    assert_eq!(ids(&ledger(&world)), ["future", "unrelated"]);
}

#[test]
fn work_schema_failure_after_context_forget_reports_storage_and_replays_with_v4_off() {
    let mut world = World::new();
    world.turn_on();
    world.collected(3);
    let booking = world.project("sample-booking");
    let memo = world.project("sample-memo");
    let store = ledger(&world);
    seed(&store, "to-forget", key(&booking), key(&booking));
    seed(&store, "unrelated", key(&memo), key(&memo));
    drop(store);
    let work_dir = super::super::super::akra_work::work_directory(&world.home.0);
    let database = work_dir.join("akra-work.db");
    // An unexpected schema object makes the work DB refuse access after the
    // context commits. The partial-delete rollback is tested inside the adapter.
    let broken = rusqlite::Connection::open(&database).unwrap();
    broken
        .execute_batch(
            "CREATE TRIGGER deny_watch_delete BEFORE DELETE ON work_watch
        BEGIN SELECT RAISE(ABORT, 'injected failure'); END",
        )
        .unwrap();
    drop(broken);
    let result = world.context().forget(ForgetRequest {
        project_id: booking.id.clone(),
        expected_generation: booking.generation,
    });
    assert!(matches!(result, Err(ProjectContextError::Storage(_))));
    assert!(
        world
            .context()
            .known_for_display()
            .unwrap()
            .iter()
            .all(|p| p.id != booking.id)
    );
    // A production work-store open must fail closed while deletion is blocked.
    assert!(
        SqliteAkraWorkStore::open_with_context(
            &work_dir,
            Arc::new(SqliteProjectContextStore::new(&world.home.0)),
        )
        .is_err()
    );
    let recovered = rusqlite::Connection::open(&database).unwrap();
    recovered
        .execute_batch("DROP TRIGGER deny_watch_delete")
        .unwrap();
    drop(recovered);
    world.restart(); // startup replay, no work host nor V4 polling
    assert_eq!(ids(&ledger(&world)), ["unrelated"]);
}
