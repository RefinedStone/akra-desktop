use super::*;
use crate::application::port::outbound::akra_work_code_port::{CodeFile, LocatedFile, PinnedFile};
use crate::domain::akra_work::{Budget, WorkRepository, speech::ProjectKey};

const NOW: i64 = 1_000_000;

fn work() -> Work {
    Work {
        id: "work".into(),
        version: 4,
        project: "alpha".into(),
        project_id: Some(ProjectKey {
            id: "project".into(),
            generation: 1,
        }),
        repository: Some(WorkRepository {
            id: "R_1".into(),
            workspace: "fixture".into(),
            base_branch: "dev".into(),
        }),
        goal: "feature".into(),
        check: None,
        revision: 3,
        stage: WorkStage::Done,
        decisions: vec![],
        questions: vec![],
        sheet: vec![],
        chunks: vec![],
        budget: Budget {
            sends_left: 9,
            until: NOW + WEEK,
        },
    }
}

struct Code {
    from: String,
    previous_path: String,
    located: Option<(String, String, bool)>,
}
impl AkraWorkCodePort for Code {
    fn paths(&self, _: &WorkRepository) -> Result<Vec<String>> {
        unreachable!()
    }
    fn read(&self, _: &WorkRepository, _: &[String]) -> Result<Vec<CodeFile>> {
        unreachable!()
    }
    fn read_at(&self, _: &str, revision: &str, path: &str) -> Result<Option<PinnedFile>> {
        assert_eq!(path, "prefs.json");
        Ok(Some(PinnedFile {
            commit: revision.into(),
            text: "{\"flag\":true}".into(),
        }))
    }
    fn watch_file(&self, _: &str, previous: &str, path: &str) -> Result<Option<LocatedFile>> {
        assert_eq!(previous, self.from);
        assert_eq!(path, self.previous_path);
        Ok(self.located.as_ref().map(|(sha, path, value)| LocatedFile {
            path: path.clone(),
            file: PinnedFile {
                commit: sha.clone(),
                text: format!("{{\"flag\":{value}}}"),
            },
        }))
    }
}
fn code(from: char, previous_path: &str, next: Option<(char, &str, bool)>) -> Code {
    Code {
        from: from.to_string().repeat(40),
        previous_path: previous_path.into(),
        located: next.map(|(sha, path, value)| (sha.to_string().repeat(40), path.into(), value)),
    }
}
fn row(w: &Work) -> Row {
    track(
        w,
        "prefs.json".into(),
        "/flag".into(),
        &"a".repeat(40),
        "proof",
        NOW,
        &code('a', "prefs.json", None),
    )
    .unwrap()
}
#[test]
fn exact_move_is_healthy_and_stays_notification_only_after_restart() {
    let mut w = work();
    let mut r = row(&w);
    r.repairs_left = 2;
    r.deadline = NOW + WEEK;
    r.dot = Some("authorized".into());
    let access = observe(
        &w,
        &mut r,
        &code('a', "prefs.json", Some(('b', "new.json", true))),
        NOW + 1,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(r.watch.current_state(&access), Some(WatchState::Passed));
    assert!(r.watch.problem().is_none());
    assert_eq!(r.path, "prefs.json");
    assert_eq!(resolved_path(&r), Some("new.json"));
    assert_eq!(r.repairs_left, 0);
    assert!(r.dot.is_none());
    assert!(access.allowed_dots.is_empty());
    let mut r: Row = serde_json::from_value(serde_json::to_value(r).unwrap()).unwrap();
    let access = observe(
        &w,
        &mut r,
        &code('b', "new.json", Some(('c', "new.json", false))),
        NOW + 2,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(
        r.watch.current_state(&access),
        Some(WatchState::ReproducedFailure)
    );
    assert!(has_relocated(&r));
    assert!(reserve(&mut w, &mut r, &access, true).is_err());
    assert!(reserve(&mut w, &mut r, &access, false).is_err());
    assert!(w.chunks.is_empty());
    assert_eq!(w.budget.sends_left, 9);
}

#[test]
fn unproven_move_is_unknown_and_move_back_never_restores_grant() {
    let w = work();
    let mut r = row(&w);
    let ambiguous = observe(
        &w,
        &mut r,
        &code('a', "prefs.json", None),
        NOW + 1,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(r.watch.state(), WatchState::Unknown);
    assert!(ambiguous.current_head.is_none());
    assert_eq!(r.last_commit, "a".repeat(40));
    assert_eq!(resolved_path(&r), None);
    let moved = observe(
        &w,
        &mut r,
        &code('a', "prefs.json", Some(('b', "new.json", true))),
        NOW + 2,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(r.watch.current_state(&moved), Some(WatchState::Passed));
    let lost = observe(
        &w,
        &mut r,
        &code('b', "new.json", None),
        NOW + 3,
        Some("authorized".into()),
    )
    .unwrap();
    assert!(lost.current_head.is_none());
    assert_eq!(resolved_path(&r), Some("new.json"));
    let returned = observe(
        &w,
        &mut r,
        &code('b', "new.json", Some(('c', "prefs.json", true))),
        NOW + 4,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(r.watch.current_state(&returned), Some(WatchState::Passed));
    assert_eq!(resolved_path(&r), Some("prefs.json"));
    assert!(has_relocated(&r));
    assert!(returned.allowed_dots.is_empty());
    assert!(r.dot.is_none());
}

#[test]
fn superseded_decision_invalidates_before_any_source_lookup() {
    let mut w = work();
    let mut r = row(&w);
    r.repairs_left = 2;
    r.dot = Some("authorized".into());
    r.deadline = NOW + WEEK;
    w.revision += 1;
    // The fake rejects any lookup with this impossible prior revision and path.
    let never_read = code('f', "not-the-adopted-path.json", None);
    let access = observe(&w, &mut r, &never_read, NOW + 1, Some("authorized".into())).unwrap();
    assert_eq!(r.watch.state(), WatchState::Replaced);
    assert!(access.current_head.is_none());
    assert!(r.dot.is_none());
    assert_eq!(r.repairs_left, 0);
    let access = observe(&w, &mut r, &never_read, NOW + 2, Some("authorized".into())).unwrap();
    assert!(access.current_head.is_none());
}
