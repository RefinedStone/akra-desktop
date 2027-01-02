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
    found(&f, "memo");
    (s, f)
}

fn found(fake: &Fake, id: &str) {
    let path = format!("/fixture/{id}");
    let project = crate::application::port::outbound::project_places_port::FoundProject {
        project: project(id, &path),
        folders: vec![path],
        old_ids: Vec::new(),
        candidates: None,
        is_doubtful: false,
    };
    fake.data.lock().unwrap().found.push(project);
}

/// 끝까지 읽은 Claude 의 대화에 말이 붙었다.
fn grew(fake: &Fake, id: &str, seconds: i64) {
    let mut d = fake.data.lock().unwrap();
    let talk = d.talks.iter_mut().find(|(_, talk)| talk.id == id);
    talk.unwrap().1.updated_at += seconds;
    let pages = d.pages.get_mut(&format!("claude:{id}")).unwrap();
    pages.push(page("added", "opaque:cursor/2", false));
}

fn has_added(fake: &Fake, id: &str) -> bool {
    let key = (format!("claude:{id}"), "added".into());
    fake.data.lock().unwrap().indexed.contains_key(&key)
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
fn a_project_that_locks_itself_is_told_once_and_only_when_it_was_added() {
    for (forgets, locks) in [(false, 1), (true, 0)] {
        let (s, f) = two_projects(true);
        consent(&f, true);
        if forgets {
            // 목록을 만드는 동안 사람이 잊었다. 넣지 않으므로 잠긴 것도 없다.
            let fake = f.clone();
            let forget: Hook = Arc::new(move || {
                ProjectContextStorePort::forget(&*fake, "memo", 1, &[]).unwrap();
            });
            *f.on_add.lock().unwrap() = Some(forget);
        }
        listed(&s, status(&f)).unwrap();
        finish(&s);
        assert_eq!(f.data.lock().unwrap().locks, locks);
    }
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

/// "잠근 채로 더합니다" 는 동의한 순간의 프로젝트만의 약속이 아니다.
#[test]
fn a_claude_only_project_that_appears_after_the_consent_is_locked_too() {
    for by_the_screen in [false, true] {
        let (s, f) = two_projects(true);
        consent(&f, true);
        finish(&s);
        add_talk(&f, TalkProvider::Claude, "four", "/fixture/pool", 4);
        add_talk(&f, TalkProvider::Codex, "five", "/fixture/lake", 5);
        found(&f, "pool");
        found(&f, "lake");
        if by_the_screen {
            listed(&s, status(&f)).unwrap();
        } else {
            s.turn_finished(TalkProvider::Codex, "five").unwrap();
        }
        finish(&s);
        let rows = listed(&s, status(&f)).unwrap();
        assert!(rows.contains(&row("pool", true, 1)), "{rows:?}");
        assert!(rows.contains(&row("lake", false, 1)), "{rows:?}");
        // 사람이 푼 잠금은 다시 걸지 않는다.
        let mut d = f.data.lock().unwrap();
        d.projects.iter_mut().for_each(|p| p.locked = false);
        drop(d);
        finish(&s);
        assert!(listed(&s, status(&f)).unwrap().iter().all(|row| !row.1));
    }
}

/// Codex 의 목록은 오래 걸릴 수 있다. 그 사이에 거둔 동의로 기록 파일을 새로 열지 않는다.
#[test]
fn a_consent_taken_back_while_codex_is_listed_opens_no_record() {
    let (s, f) = two_projects(true);
    consent(&f, true);
    let person = Arc::downgrade(&f);
    *f.on_list.lock().unwrap() = Some(Arc::new(move || {
        consent(&person.upgrade().unwrap(), false);
    }));
    s.step().unwrap();
    consent(&f, true);
    s.source_ids(&project("garden", "/fixture/garden")).unwrap();
    let d = f.data.lock().unwrap();
    assert_eq!(d.listed, [TalkProvider::Codex, TalkProvider::Codex]);
}

#[test]
fn words_added_while_the_claude_list_failed_are_read_when_it_returns() {
    let (s, f) = two_projects(true);
    consent(&f, true);
    finish(&s);
    f.data.lock().unwrap().errors.insert("claude:".into());
    listed(&s, status(&f)).unwrap();
    finish(&s);
    grew(&f, "two", 10);
    f.data.lock().unwrap().errors.clear();
    listed(&s, status(&f)).unwrap();
    finish(&s);
    assert!(has_added(&f, "two"));

    // 다시 시작한 뒤의 첫 목록이 실패해도 같다.
    f.data.lock().unwrap().errors.insert("claude:".into());
    let restarted = collector(&f);
    finish(&restarted);
    grew(&f, "three", 10);
    f.data.lock().unwrap().errors.clear();
    listed(&restarted, status(&f)).unwrap();
    finish(&restarted);
    assert!(has_added(&f, "three"));
}

/// 목록의 시각은 초이다. 읽은 바로 그 초에 붙은 말은 시각이 같다.
#[test]
fn words_added_in_the_second_of_the_listing_are_read_after_the_next_one() {
    let (s, f) = two_projects(true);
    consent(&f, true);
    let now = 1_800_000_000;
    for (_, talk) in &mut f.data.lock().unwrap().talks {
        talk.updated_at = now;
    }
    finish(&s);
    grew(&f, "two", 0);
    f.passed.store(5, Ordering::SeqCst);
    listed(&s, status(&f)).unwrap();
    finish(&s);
    assert!(has_added(&f, "two"));
    // 그 초가 지난 뒤에 본 것은 다시 묻지 않는다.
    let reads = f.data.lock().unwrap().reads.len();
    listed(&s, status(&f)).unwrap();
    finish(&s);
    assert_eq!(f.data.lock().unwrap().reads.len(), reads);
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
        let kept = [row("garden", false, 1), row("memo", true, 1)];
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
    grew(&f, "two", 10);
    assert_eq!(s.step().unwrap(), CollectionStep::Done);
    assert_eq!(f.data.lock().unwrap().reads.len(), reads);
    // 화면이 목록을 물었거나 Codex 의 턴이 끝났다.
    listed(&s, status(&f)).unwrap();
    finish(&s);
    let d = f.data.lock().unwrap();
    let cursor = Some("opaque:cursor/1".into());
    assert_eq!(d.reads[reads..], [("claude:two".into(), cursor)]);
    drop(d);
    assert!(has_added(&f, "two"));
}

/// 물은 뒤의 살피기이다. 동의한 동안에는 Claude 의 대화도 찾는다. 막 거둔 동의로는 기록을 열지 않는다.
#[test]
fn looking_again_after_a_question_follows_the_consent_of_the_moment() {
    let (s, f) = two_projects(true);
    consent(&f, true);
    s.look_again().unwrap();
    let known = |id: &str| {
        let projects = &f.data.lock().unwrap().projects;
        projects.iter().find(|it| it.id == id).map(|it| it.locked)
    };
    assert_eq!((known("garden"), known("memo")), (Some(false), Some(true)));

    f.data.lock().unwrap().listed.clear();
    f.data.lock().unwrap().taken_back = true;
    s.look_again().unwrap();
    assert_eq!(f.data.lock().unwrap().listed, [TalkProvider::Codex]);
}

#[test]
fn looking_again_reads_nothing_while_the_context_is_off() {
    let (s, f) = two_projects(false);
    s.look_again().unwrap();
    assert_eq!(f.data.lock().unwrap().lists, 0);
}

/// 턴이 시작하면 읽던 쪽만 버린다. 잊기는 도는 목록으로 지울 대화를 찾으므로, 동의가 그대로이면 목록은 이어진다.
#[test]
fn a_withdrawal_stops_the_claude_list_that_runs_and_a_turn_does_not() {
    for withdrawn in [false, true] {
        let (s, f) = two_projects(true);
        consent(&f, true);
        let (collector, person) = (Arc::downgrade(&s), Arc::downgrade(&f));
        *f.on_list.lock().unwrap() = Some(Arc::new(move || {
            let fake = person.upgrade().unwrap();
            let listed = fake.data.lock().unwrap().listed.last().copied();
            if listed == Some(TalkProvider::Claude) {
                collector.upgrade().unwrap().interrupt().unwrap();
                consent(&fake, !withdrawn);
            }
        }));
        let ids = s.source_ids(&project("garden", "/fixture/garden")).unwrap();
        let all = ["claude:two", "codex:one"];
        assert_eq!(ids, all[usize::from(withdrawn)..]);
    }
}
