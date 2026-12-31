//! Claude Code 의 대화이다. 사람이 동의했을 때만 목록과 글을 읽는다.
use super::*;

fn consent(fake: &Fake, claude_talks: bool) {
    fake.data.lock().unwrap().status.claude_talks = claude_talks;
}

fn status(fake: &Fake) -> ContextStatus {
    fake.data.lock().unwrap().status
}

/// `garden` 은 둘 다에서, `memo` 는 Claude Code 에서만 썼다.
fn two_projects(enabled: bool) -> (Arc<ProjectContextCollectService>, Arc<Fake>) {
    let (s, f) = fixture(enabled);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    add_talk(&f, TalkProvider::Claude, "two", "/fixture/garden", 2);
    add_talk(&f, TalkProvider::Claude, "three", "/fixture/memo", 3);
    f.data.lock().unwrap().found.push(
        crate::application::port::outbound::project_places_port::FoundProject {
            project: project("memo", "/fixture/memo"),
            folders: vec!["/fixture/memo".into()],
        },
    );
    (s, f)
}

/// 프로젝트의 id, 잠금, 대화 수이다.
fn listed(
    s: &ProjectContextCollectService,
    asked: ContextStatus,
) -> ContextResult<Vec<(String, bool, u64)>> {
    let rows = s.list_projects(asked)?.into_iter();
    let mut rows: Vec<_> = rows
        .map(|row| (row.project.id, row.project.locked, row.talks))
        .collect();
    rows.sort();
    Ok(rows)
}

fn row(id: &str, locked: bool, talks: u64) -> (String, bool, u64) {
    (id.into(), locked, talks)
}

#[test]
fn without_consent_the_records_are_not_even_listed() {
    let (s, f) = two_projects(true);
    assert_eq!(listed(&s, status(&f)).unwrap(), [row("garden", false, 1)]);
    finish(&s);
    s.source_ids(&project("garden", "/fixture/garden")).unwrap();
    let d = f.data.lock().unwrap();
    assert!(!d.listed.contains(&TalkProvider::Claude) && d.listed.len() >= 3);
    assert_eq!(d.reads, [("codex:one".into(), None)]);
    assert_eq!(d.status.progress.total_talks, 1);
}

#[test]
fn before_turning_on_the_claude_projects_can_be_chosen_without_reading_a_word() {
    let (s, f) = two_projects(false);
    let asked = ContextStatus {
        claude_talks: true,
        ..status(&f)
    };
    assert_eq!(
        listed(&s, asked).unwrap(),
        [row("garden", false, 2), row("memo", false, 1)]
    );
    // 고를 것이 빠졌으면 빠졌다고 한다. 묻지 않은 채로 나중에 열린 프로젝트가 들어오지 않는다.
    f.data.lock().unwrap().errors.insert("claude:".into());
    assert!(listed(&s, asked).is_err());
    assert_eq!(listed(&s, status(&f)).unwrap(), [row("garden", false, 1)]);
    let d = f.data.lock().unwrap();
    assert!(d.reads.is_empty() && d.writes == 0);
}

#[test]
fn a_late_consent_locks_only_what_came_from_claude_alone() {
    let (s, f) = two_projects(true);
    finish(&s);
    let asked = ContextStatus {
        claude_talks: true,
        ..status(&f)
    };
    let both = [row("garden", false, 2), row("memo", true, 1)];
    s.with_configuration_change(|| {
        // 잠글 것을 알 수 없으면 동의를 받지 않는다.
        f.data.lock().unwrap().errors.insert("claude:".into());
        assert!(listed(&s, asked).is_err());
        f.data.lock().unwrap().errors.clear();
        assert_eq!(listed(&s, asked).unwrap(), both);
        let projects = s.list_projects(asked)?.into_iter().map(|row| row.project);
        f.add_projects(&projects.collect::<Vec<_>>())
            .map_err(storage)?;
        f.configure(true, &[], true).map_err(storage)
    })
    .unwrap();
    finish(&s);
    assert_eq!(listed(&s, status(&f)).unwrap(), both);
    assert_eq!(status(&f).progress.read_talks, 3);
}

/// Codex 에서도 쓰지만 장부에 아직 없는 프로젝트는 Claude Code 에서만 온 것이 아니다.
#[test]
fn a_late_consent_leaves_a_new_codex_project_open() {
    let (s, f) = two_projects(true);
    let asked = ContextStatus {
        claude_talks: true,
        ..status(&f)
    };
    s.with_configuration_change(|| {
        let rows = listed(&s, asked)?;
        assert_eq!(rows, [row("garden", false, 2), row("memo", true, 1)]);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_failing_claude_changes_neither_codex_reading_nor_its_counts() {
    let (s, f) = two_projects(true);
    consent(&f, true);
    f.data.lock().unwrap().errors.insert("claude:".into());
    finish(&s);
    assert_eq!(listed(&s, status(&f)).unwrap(), [row("garden", false, 1)]);
    let progress = status(&f).progress;
    assert_eq!((progress.read_talks, progress.total_talks), (1, 1));

    // 목록이 돌아오면 이어서 읽는다. 하나를 열지 못해도 나머지는 읽는다.
    f.data.lock().unwrap().errors = BTreeSet::from(["claude:two".into()]);
    listed(&s, status(&f)).unwrap();
    finish(&s);
    let progress = status(&f).progress;
    assert_eq!(
        (
            progress.read_talks,
            progress.failed_talks,
            progress.total_talks
        ),
        (2, 1, 3)
    );
}

/// 장부에는 실패한 수만 남는다. Codex 의 대화를 읽다가 꺼졌으면 Claude 의 실패 때문에 멈추지 않는다.
#[test]
fn a_failed_claude_talk_does_not_hold_the_codex_talk_that_was_being_read() {
    let (s, f) = two_projects(true);
    consent(&f, true);
    f.data.lock().unwrap().errors.insert("claude:two".into());
    finish(&s);
    let long = vec![page("one", "1", true), page("two", "2", false)];
    add_talk(&f, TalkProvider::Codex, "long", "/fixture/garden", 9);
    f.data
        .lock()
        .unwrap()
        .pages
        .insert("codex:long".into(), long);
    s.turn_finished(TalkProvider::Codex, "long").unwrap();
    while !f
        .data
        .lock()
        .unwrap()
        .checkpoints
        .contains_key("codex:long")
    {
        s.step().unwrap();
    }
    assert!(!f.data.lock().unwrap().checkpoints["codex:long"].complete);

    let restarted = collector(&f);
    finish(&restarted);
    let d = f.data.lock().unwrap();
    assert!(d.checkpoints["codex:long"].complete);
    assert_eq!(d.status.progress.failed_talks, 1);
    let tried = d.reads.iter().filter(|(id, _)| id == "claude:two").count();
    assert_eq!(tried, 1);
}

#[test]
fn a_withdrawn_consent_keeps_what_was_read_until_it_is_forgotten() {
    for paused in [false, true] {
        let (s, f) = two_projects(true);
        consent(&f, true);
        finish(&s);
        assert_eq!(status(&f).progress.read_talks, 3);
        if paused {
            s.reading(ReadingChange::Set(false)).unwrap();
        }
        s.with_configuration_change(|| f.configure(true, &[], false).map_err(storage))
            .unwrap();
        f.data.lock().unwrap().listed.clear();
        let kept = [row("garden", false, 1), row("memo", false, 1)];
        assert_eq!(listed(&s, status(&f)).unwrap(), kept);
        // 전체보다 많이 읽었다고 하지 않는다.
        let progress = status(&f).progress;
        assert_eq!((progress.read_talks, progress.total_talks), (1, 1));
        s.step().unwrap();
        assert!(
            !f.data
                .lock()
                .unwrap()
                .listed
                .contains(&TalkProvider::Claude)
        );

        let sources = f.source_ids("memo").unwrap();
        let marker = ProjectContextStorePort::forget(f.as_ref(), "memo", 0, &sources).unwrap();
        TalkIndexPort::forget(f.as_ref(), &marker).unwrap();
        consent(&f, true);
        assert_eq!(listed(&s, status(&f)).unwrap(), [row("garden", false, 2)]);
    }
}

/// Claude Code 는 턴의 끝을 알리지 않는다.
#[test]
fn words_added_to_a_claude_talk_are_read_after_the_next_listing() {
    let (s, f) = two_projects(true);
    consent(&f, true);
    finish(&s);
    let reads = f.data.lock().unwrap().reads.len();
    let restless = |id: &str| {
        let mut d = f.data.lock().unwrap();
        let talk = d.talks.iter_mut().find(|(_, talk)| talk.id == id);
        talk.unwrap().1.updated_at += 10;
        let pages = d.pages.get_mut(&format!("claude:{id}")).unwrap();
        pages.push(page("added", "opaque:cursor/2", false));
    };
    restless("two");
    assert_eq!(s.step().unwrap(), CollectionStep::Done);
    assert_eq!(f.data.lock().unwrap().reads.len(), reads);
    // 화면이 목록을 물었거나 Codex 의 턴이 끝났다.
    listed(&s, status(&f)).unwrap();
    finish(&s);
    let d = f.data.lock().unwrap();
    let cursor = Some("opaque:cursor/1".into());
    assert_eq!(d.reads[reads..], [("claude:two".into(), cursor)]);
    assert!(
        d.indexed
            .contains_key(&("claude:two".into(), "added".into()))
    );
}
