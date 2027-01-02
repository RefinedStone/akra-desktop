use super::*;
use crate::application::port::outbound::akra_work_project_port::RepositoryIssue;
use crate::domain::akra_work::WorkRepository;

fn project(id: &str, root: &str) -> Project {
    Project {
        id: id.into(),
        name: id.into(),
        aliases: vec![],
        places: vec![ProjectPlace::Repository {
            repository_id: id.into(),
            workspace: root.into(),
        }],
        locked: false,
        generation: 1,
    }
}

fn entry(project: &Project, root: &str, at: i64) -> Entry {
    Entry {
        repo: format!("owner/{}", project.id),
        root: root.into(),
        branch: "dev".into(),
        sha: "1234".into(),
        at,
        places: project.places.clone(),
        complete_index: true,
        stages: vec![],
    }
}

#[test]
fn old_generation_moved_project_and_locked_checkout_are_not_evidence() {
    let a = project("a", "C:/dev/a");
    let b = project("b", "C:/dev/b");
    let cached = BTreeMap::from([
        (key(&a), entry(&a, "C:/dev/a", 10)),
        (key(&b), entry(&b, "C:/dev/b", 10)),
    ]);
    let mut locked = a.clone();
    locked.locked = true;
    let mut moved = a.clone();
    moved.places = project("replacement", "C:/dev/a").places;
    let mut next = a.clone();
    next.generation += 1;
    for catalogue in [
        vec![locked, b.clone()],
        vec![moved, b.clone()],
        vec![next, b.clone()],
        vec![b.clone()],
    ] {
        let mut entries = cached.clone();
        retain_authorized(
            &mut entries,
            &selected_projects(&catalogue, None, None),
            &catalogue,
            None,
        );
        assert_eq!(entries.keys().cloned().collect::<Vec<_>>(), vec![key(&b)]);
    }
}

#[test]
fn ambiguous_workspace_including_locked_alias_is_not_a_selection() {
    let a = project("a", "C:/dev/a");
    let mut b = project("b", r"C:\dev\a");
    b.locked = true;
    let catalogue = vec![a.clone(), b];
    let mut entries = BTreeMap::from([(key(&a), entry(&a, "C:/dev/a", 10))]);
    let selected = selected_projects(&catalogue, None, Some("C:/dev/a"));
    assert_eq!(selected.len(), 2);
    retain_authorized(&mut entries, &selected, &catalogue, Some("C:/dev/a"));
    assert!(entries.is_empty());
}

#[test]
fn locked_alias_on_another_registered_path_does_not_borrow_evidence() {
    let a = project("a", "C:/dev/a");
    let mut alias = project("b", "C:/dev/alias");
    alias.locked = true;
    alias.places = vec![ProjectPlace::Repository {
        repository_id: "a".into(),
        workspace: "C:/dev/alias".into(),
    }];
    let catalogue = vec![a.clone(), alias];
    let mut entries = BTreeMap::from([(key(&a), entry(&a, "C:/dev/a", 10))]);
    retain_authorized(
        &mut entries,
        &selected_projects(&catalogue, Some("a"), None),
        &catalogue,
        None,
    );
    assert!(entries.is_empty());
}

#[test]
fn global_question_needs_prepared_coverage_but_explicit_project_does_not() {
    let a = project("a", "C:/dev/a");
    let b = project("b", "C:/dev/b");
    let catalogue = vec![a.clone(), b.clone()];
    let mut entries = BTreeMap::from([(key(&a), entry(&a, "C:/dev/a", 10))]);
    assert!(!complete_scope(
        &selected_projects(&catalogue, None, None),
        &entries,
        11
    ));
    assert!(complete_scope(
        &selected_projects(&catalogue, Some("a"), None),
        &entries,
        11
    ));
    entries.insert(key(&b), entry(&b, "C:/dev/b", 10));
    assert!(complete_scope(
        &selected_projects(&catalogue, None, None),
        &entries,
        11
    ));
    assert!(!complete_scope(
        &selected_projects(&catalogue, None, None),
        &entries,
        WEEK + 10
    ));
    assert!(!complete_scope(
        &selected_projects(&catalogue, None, None),
        &entries,
        9
    ));
    entries.get_mut(&key(&b)).unwrap().complete_index = false;
    assert!(!complete_scope(
        &selected_projects(&catalogue, None, None),
        &entries,
        11
    ));
}

#[test]
fn catalogue_change_during_lookup_is_detected_even_without_lock_change() {
    let a = project("a", "C:/dev/a");
    let mut moved = a.clone();
    moved.places = project("a", "C:/dev/other").places;
    assert!(!same_scope(&[&a], &[&moved]));
    assert!(same_scope(&[&a], &[&a]));
    assert!(!same_scope(&[&a], &[]));
}

struct Local(Option<(String, String, String)>);
impl AkraWorkProjectPort for Local {
    fn lock_changes(&self) -> u64 {
        0
    }
    fn local(&self, _: &ProjectKey) -> Result<(String, String, String), RepositoryIssue> {
        self.0.clone().ok_or(RepositoryIssue::Changed)
    }
    fn resolve(
        &self,
        _: &ProjectKey,
        _: Option<&WorkRepository>,
    ) -> Result<(String, WorkRepository), RepositoryIssue> {
        panic!("progress must never resolve a remote repository")
    }
}

#[test]
fn old_checkout_identity_cannot_be_used_as_historical_evidence() {
    let p = project("a", "C:/dev/a");
    let e = entry(&p, "C:/dev/a", 10);
    assert!(same_checkout(
        &Local(Some(("owner/a".into(), r"C:\dev\a".into(), "dev".into()))),
        &key(&p),
        &e
    ));
    for changed in [
        None,
        Some(("owner/other".into(), e.root.clone(), e.branch.clone())),
        Some((e.repo.clone(), "C:/dev/other".into(), e.branch.clone())),
        Some((e.repo.clone(), e.root.clone(), "main".into())),
    ] {
        assert!(!same_checkout(&Local(changed), &key(&p), &e));
    }
    let mut work_repo = WorkRepository {
        id: "repo-id".into(),
        workspace: e.root.clone().into(),
        base_branch: e.branch.clone().into(),
    };
    assert!(work_checkout(&e, &work_repo, "owner/a"));
    assert!(!work_checkout(&e, &work_repo, "owner/old"));
    work_repo.base_branch = "main".into();
    assert!(!work_checkout(&e, &work_repo, "owner/a"));
}

#[test]
fn freshness_is_bounded_and_clock_rollback_does_not_make_evidence_current() {
    assert!(fresh(0, 0));
    assert!(fresh(WEEK - 1, 0));
    assert!(!fresh(WEEK, 0));
    assert!(!fresh(0, 1));
    assert!(!fresh(i64::MAX, i64::MIN));
}

struct ScopePorts {
    unavailable: Option<String>,
    changed: Option<String>,
    reads: std::sync::Mutex<Vec<String>>,
}
impl AkraWorkProjectPort for ScopePorts {
    fn lock_changes(&self) -> u64 {
        0
    }
    fn local(&self, key: &ProjectKey) -> Result<(String, String, String), RepositoryIssue> {
        if self.unavailable.as_ref() == Some(&key.id) {
            return Err(RepositoryIssue::ReadFailed);
        }
        Ok((
            format!("owner/{}", key.id),
            format!("C:/dev/{}", key.id),
            "dev".into(),
        ))
    }
    fn resolve(
        &self,
        _: &ProjectKey,
        _: Option<&WorkRepository>,
    ) -> Result<(String, WorkRepository), RepositoryIssue> {
        panic!("no remote lookup allowed")
    }
}
impl AkraWorkCodePort for ScopePorts {
    fn paths(&self, _: &WorkRepository) -> Result<Vec<String>> {
        panic!("no repository scan")
    }
    fn read(
        &self,
        _: &WorkRepository,
        _: &[String],
    ) -> Result<Vec<crate::application::port::outbound::akra_work_code_port::CodeFile>> {
        panic!("no arbitrary document read")
    }
    fn read_at(
        &self,
        root: &str,
        revision: &str,
        path: &str,
    ) -> Result<Option<crate::application::port::outbound::akra_work_code_port::PinnedFile>> {
        use crate::application::port::outbound::akra_work_code_port::PinnedFile;
        assert_eq!(revision, "origin/dev");
        assert_eq!(path, INDEX);
        self.reads.lock().unwrap().push(root.into());
        let name = root.rsplit('/').next().unwrap();
        let sha = if self.changed.as_deref() == Some(name) {
            "5678"
        } else {
            "1234"
        };
        Ok(Some(PinnedFile {
            commit: sha.into(),
            text: String::new(),
        }))
    }
}

#[test]
fn singleton_stage_does_not_use_stale_or_unreadable_nonmatching_project() {
    let a = project("a", "C:/dev/a");
    let b = project("b", "C:/dev/b");
    let catalogue = vec![a.clone(), b.clone()];
    let entries = BTreeMap::from([
        (key(&a), entry(&a, "C:/dev/a", 10)),
        (key(&b), entry(&b, "C:/dev/b", 10)),
    ]);
    let keys = entries.keys().cloned().collect();
    let selected = selected_projects(&catalogue, None, None);
    for (unavailable, changed, expected) in [
        (None, None, true),
        (None, Some("b".to_owned()), false),
        (Some("b".to_owned()), None, false),
    ] {
        let ports = ScopePorts {
            unavailable,
            changed,
            reads: Default::default(),
        };
        let verified = verify_scope(&ports, Some(&ports), &entries, &keys, 11);
        assert_eq!(verified[&key(&a)], Verification::Current);
        assert_eq!(current_scope(&selected, &verified), expected);
        assert!(ports.reads.lock().unwrap().iter().any(|r| r == "C:/dev/a"));
    }
}

#[test]
fn local_progress_rows_are_bounded_and_exclude_stopped_locked_and_old_generations() {
    use crate::domain::akra_work::{Budget, Work, WorkStage};
    let a = project("a", "C:/dev/a");
    let mut locked = project("b", "C:/dev/b");
    locked.locked = true;
    let known = vec![a.clone(), locked.clone()];
    let mut entries = BTreeMap::from([
        (key(&a), entry(&a, "C:/dev/a", 10)),
        (key(&locked), entry(&locked, "C:/dev/b", 10)),
    ]);
    retain_authorized(
        &mut entries,
        &selected_projects(&known, None, None),
        &known,
        None,
    );
    let work = |id: String, p: &Project, stage: WorkStage| Work {
        id,
        version: 1,
        revision: 1,
        project: format!("owner/{}", p.id),
        project_id: Some(key(p)),
        repository: Some(WorkRepository {
            id: "R_1".into(),
            workspace: format!("C:/dev/{}", p.id).into(),
            base_branch: "dev".into(),
        }),
        goal: "private goal".into(),
        check: None,
        stage,
        decisions: vec![],
        chunks: vec![],
        questions: vec![],
        sheet: vec![],
        budget: Budget {
            sends_left: 0,
            until: 100,
        },
    };
    let mut works: Vec<_> = (0..9)
        .map(|i| work(format!("work-{i}"), &a, WorkStage::Doing))
        .collect();
    let mut old = a.clone();
    old.generation -= 1;
    works.push(work("old".into(), &old, WorkStage::Doing));
    works.push(work("locked".into(), &locked, WorkStage::Doing));
    works.push(work("stopped".into(), &a, WorkStage::Stopped));
    let local = Local(Some(("owner/a".into(), "C:/dev/a".into(), "dev".into())));
    let mut reads = 0;
    let found = ledger::collect(
        &works,
        &entries,
        &local,
        &Query::Progress,
        |w, _, _, _, _| {
            reads += 1;
            w.id.clone()
        },
    );
    assert_eq!(
        found.rows,
        ["work-8", "work-7", "work-6", "work-5", "work-4", "work-3"]
    );
    assert_eq!(reads, 6);
    assert_eq!(found.omitted, 3);
    assert!(!found.unverified);
    assert_eq!(found.projects, [key(&a)].into_iter().collect());
    let no_decisions = ledger::collect(
        &works,
        &entries,
        &local,
        &Query::Decisions,
        |_, _, _, _, _| panic!("no pending person question"),
    );
    assert!(no_decisions.rows.is_empty());
    assert_eq!(no_decisions.omitted, 0);
}

struct BoundedLocal {
    calls: std::sync::atomic::AtomicUsize,
    available: bool,
}
impl AkraWorkProjectPort for BoundedLocal {
    fn lock_changes(&self) -> u64 {
        0
    }
    fn local(&self, key: &ProjectKey) -> Result<(String, String, String), RepositoryIssue> {
        let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        assert!(n < 6, "seventh checkout probe must not run");
        if !self.available {
            return Err(RepositoryIssue::Changed);
        }
        Ok((
            format!("owner/{}", key.id),
            format!("C:/dev/{}", key.id),
            "dev".into(),
        ))
    }
    fn resolve(
        &self,
        _: &ProjectKey,
        _: Option<&WorkRepository>,
    ) -> Result<(String, WorkRepository), RepositoryIssue> {
        panic!("progress must not resolve a remote repository")
    }
}

#[test]
fn seventh_distinct_project_does_not_delay_the_six_prepared_rows() {
    use crate::domain::akra_work::{Budget, Work, WorkStage};
    let mut entries = BTreeMap::new();
    let mut works = Vec::new();
    for i in 0..9 {
        let id = format!("p{i}");
        let root = format!("C:/dev/{id}");
        let p = project(&id, &root);
        entries.insert(key(&p), entry(&p, &root, 10));
        works.push(Work {
            id: id.clone(),
            version: 1,
            revision: 1,
            project: format!("owner/{id}"),
            project_id: Some(key(&p)),
            repository: Some(WorkRepository {
                id: "R_1".into(),
                workspace: root.into(),
                base_branch: "dev".into(),
            }),
            goal: "private".into(),
            check: None,
            stage: WorkStage::Doing,
            decisions: vec![],
            chunks: vec![],
            questions: vec![],
            sheet: vec![],
            budget: Budget {
                sends_left: 1,
                until: 100,
            },
        });
    }
    let local = BoundedLocal {
        calls: 0.into(),
        available: true,
    };
    let found = ledger::collect(
        &works,
        &entries,
        &local,
        &Query::Progress,
        |w, _, _, _, _| w.id.clone(),
    );
    assert_eq!(found.rows, ["p8", "p7", "p6", "p5", "p4", "p3"]);
    assert_eq!(local.calls.load(std::sync::atomic::Ordering::SeqCst), 6);
    assert_eq!(
        found.omitted, 0,
        "unprobed projects must not contribute a supposedly exact count"
    );
    assert!(found.unverified);
    let text = ledger::summary(&found.rows, found.omitted, found.unverified, 1000).unwrap();
    assert!(!text.contains("3건") && text.contains("개수를 확인하지 않았습니다"));

    // Even if the first six local probes fail and no detail row is built,
    // the checkout probe budget itself is exhausted and the seventh must
    // not be tried. No unknown project is counted or disclosed as current.
    let failed = BoundedLocal {
        calls: 0.into(),
        available: false,
    };
    let found = ledger::collect(
        &works,
        &entries,
        &failed,
        &Query::Progress,
        |_, _, _, _, _| panic!("failed checkout cannot furnish a detail row"),
    );
    assert_eq!(failed.calls.load(std::sync::atomic::Ordering::SeqCst), 6);
    assert!(found.rows.is_empty() && found.unverified);
    assert_eq!(found.omitted, 0);
    assert!(found.projects.is_empty());
    assert!(
        ledger::summary(&found.rows, found.omitted, found.unverified, 1000)
            .unwrap()
            .contains("개수를 확인하지 않았습니다")
    );
}
