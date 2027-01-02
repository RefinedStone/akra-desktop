use super::*;
use crate::adapter::outbound::db::sqlite_project_context_store::SqliteProjectContextStore;
use crate::application::port::outbound::akra_work_store_port::WatchRecord;
use crate::domain::akra_work::repository::{BaseBranch, GithubRepositoryId};
use crate::domain::akra_work::speech::ProjectKey;
use crate::domain::akra_work::watch::*;
use crate::domain::project_context::{Project, SourceKind};
use std::sync::mpsc::channel;

fn project(id: &str) -> Project {
    Project {
        id: id.into(),
        name: id.into(),
        aliases: Vec::new(),
        places: Vec::new(),
        locked: false,
        generation: 0,
    }
}

fn key(project: &Project) -> ProjectKey {
    ProjectKey {
        id: project.id.clone(),
        generation: project.generation,
    }
}

fn candidate(store: &SqliteAkraWorkStore, id: &str, project: &Project) -> (Work, WatchRecord) {
    let mut work = Work {
        id: id.into(),
        ..new_work("feature")
    };
    store.save(&mut work, WorkChange::default()).unwrap();
    let watch = Watch::new(
        WatchTarget {
            project: key(project),
            repository_id: GithubRepositoryId("fixture-repo".into()),
            branch: BaseBranch("dev".into()),
            goal_id: work.id.clone(),
            revision: work.revision,
        },
        AdoptedCheck {
            id: "fixture-check".into(),
            method_version: "v1".into(),
            passed_commit: "fixture-commit".into(),
            passed_evidence: "fixture-evidence".into(),
            passed_at: 1,
            decision: DecisionVersion {
                id: "fixture-decision".into(),
                version: 1,
            },
            sources: vec![AdoptedSource {
                project: key(project),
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
        work_id: work.id.clone(),
        version: 1,
        adoption_version: None,
        path: "settings.json".into(),
        pointer: "/enabled".into(),
        expected: serde_json::json!(true),
        watch,
        last_commit: "fixture-commit".into(),
        checked_at: 1,
        follow_up: None,
        dot: Some("fixture-dot".into()),
        repairs_left: 1,
        deadline: i64::MAX,
        failed: false,
        ci: None,
    };
    (work, row)
}

fn seed(store: &SqliteAkraWorkStore, id: &str, project: &Project) -> (Work, WatchRecord) {
    let (work, row) = candidate(store, id, project);
    store.set_watch(&work, 0, Some(&row), false).unwrap();
    (work, row)
}

#[test]
fn a_writer_that_read_before_forget_is_erased_on_replay_and_the_reverse_order_is_stale() {
    let home = Home::new();
    let work_dir = home.0.join("work");
    let context_reader = Arc::new(SqliteProjectContextStore::new(&home.0));
    let context_writer = SqliteProjectContextStore::new(&home.0);
    let forgotten = project("forgotten");
    let unrelated = project("unrelated");
    context_writer
        .add_projects(&[forgotten.clone(), unrelated.clone()])
        .unwrap();
    let writer = SqliteAkraWorkStore::open_with_context(&work_dir, context_reader.clone()).unwrap();
    // This connection exposes committed rows without running replay; only used
    // by tests to prove that the interleaved write actually happened.
    let raw = SqliteAkraWorkStore::open(&work_dir).unwrap();
    let (work, row) = candidate(&writer, "late-watch", &forgotten);
    let (_, kept) = seed(&writer, "kept-watch", &unrelated);

    std::thread::scope(|scope| {
        let (read_marker, marker_read) = channel();
        let (forget_committed, resume_writer) = channel();
        let (writer, work, row, context) = (&writer, &work, &row, &context_reader);
        let handle = scope.spawn(move || {
            writer.write(|tx| {
                // Same transactional save helper and marker read as set_watch,
                // with a test-only barrier between the two.
                let markers = context.forgotten()?;
                assert!(markers.is_empty());
                read_marker.send(()).unwrap();
                resume_writer.recv().unwrap();
                many::set_watch_in(tx, work, 0, Some(row), false, &markers)
            })
        });
        marker_read.recv().unwrap();
        let marker = context_writer
            .forget(&forgotten.id, forgotten.generation, &[])
            .unwrap();
        assert_eq!(marker.generation, forgotten.generation + 1);
        forget_committed.send(()).unwrap();
        handle.join().unwrap().unwrap();
    });

    assert_eq!(raw.watches().unwrap(), [kept.clone(), row.clone()]);
    SqliteAkraWorkStore::reconcile_existing(&work_dir, context_reader).unwrap();
    assert_eq!(raw.watches().unwrap(), [kept.clone()]);
    // Reverse order uses the real public writer: committed tombstone before
    // marker read must reject an attempted version-zero recreation.
    assert!(matches!(
        writer.set_watch(&work, 0, Some(&row), false),
        Err(AkraWorkStoreError::Stale)
    ));
    assert_eq!(raw.watches().unwrap(), [kept]);
}

#[test]
fn a_fault_during_reinsertion_rolls_back_all_deletions_and_retry_erases_only_matches() {
    let home = Home::new();
    let work_dir = home.0.join("work");
    let context = Arc::new(SqliteProjectContextStore::new(&home.0));
    let forgotten = project("forgotten");
    let unrelated = project("unrelated");
    context
        .add_projects(&[forgotten.clone(), unrelated.clone()])
        .unwrap();
    let store = SqliteAkraWorkStore::open_with_context(&work_dir, context.clone()).unwrap();
    let raw = SqliteAkraWorkStore::open(&work_dir).unwrap();
    seed(&store, "forgot-one", &forgotten);
    seed(&store, "forgot-two", &forgotten);
    let (_, kept) = seed(&store, "kept-watch", &unrelated);
    let before = raw.watches().unwrap();
    assert_eq!(before.len(), 3);
    context
        .forget(&forgotten.id, forgotten.generation, &[])
        .unwrap();

    let failed = store.write(|tx| {
        // A TEMP trigger is created *after* transact's ordinary schema check.
        // It raises an error during reinsertion of the unrelated row, after
        // both matching deletes and the rewrite's DELETE have executed.
        tx.execute_batch(
            "CREATE TEMP TRIGGER fail_reinsertion BEFORE INSERT ON main.work_watch
            BEGIN SELECT RAISE(ABORT, 'fixture rewrite reinsertion failure'); END",
        )?;
        let error = store.purge_forgotten_watches(tx, false).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("fixture rewrite reinsertion failure")
        );
        let remaining: i64 =
            tx.query_row("SELECT COUNT(*) FROM work_watch", [], |row| row.get(0))?;
        let retained: i64 =
            tx.query_row("SELECT COUNT(*) FROM kept_watch", [], |row| row.get(0))?;
        assert_eq!(
            (remaining, retained),
            (0, 1),
            "real deletions and staging preceded the fault"
        );
        Err::<(), _>(error)
    });
    assert!(matches!(failed, Err(AkraWorkStoreError::Storage(_))));
    // A different connection reads the committed state: rollback has restored
    // all rows, including unrelated bytes, not merely reported a failure.
    assert_eq!(raw.watches().unwrap(), before);
    // Temporary trigger/table rolled back as well. Real replay can finish
    // using the still durable context tombstone without a second forget.
    SqliteAkraWorkStore::reconcile_existing(&work_dir, context).unwrap();
    assert_eq!(raw.watches().unwrap(), [kept]);
}
