use super::*;
mod fake;
use fake::*;
use std::sync::atomic::Ordering;

#[test]
fn off_does_not_discover_until_list_and_never_reads_or_writes() {
    let (s, f) = fixture(false);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    assert_eq!(s.step().unwrap(), CollectionStep::Waiting);
    assert_eq!(f.data.lock().unwrap().lists, 0);
    let listed = s.list_projects(asked(false)).unwrap();
    assert_eq!(listed[0].talks, 1);
    let d = f.data.lock().unwrap();
    assert!(d.reads.is_empty());
    assert_eq!(d.writes, 0);
    assert!(d.projects.is_empty());
}

#[test]
fn three_hundred_talks_pause_at_a_turn_and_resume_recent_first() {
    let (s, f) = fixture(true);
    for i in 0..300 {
        add_talk(
            &f,
            TalkProvider::Codex,
            &format!("t{i}"),
            "/fixture/garden",
            i,
        );
    }
    assert_eq!(s.step().unwrap(), CollectionStep::Read);
    f.idle.store(false, Ordering::SeqCst);
    for _ in 0..3 {
        assert_eq!(s.step().unwrap(), CollectionStep::Waiting);
    }
    {
        let d = f.data.lock().unwrap();
        assert_eq!(d.reads.len(), 1);
        assert_eq!(d.reads[0].0, "codex:t299");
        assert_eq!(d.status.progress.total_talks, 300);
        assert_eq!(d.status.progress.read_talks, 1);
    }
    f.idle.store(true, Ordering::SeqCst);
    finish(&s);
    // 색인은 여는 때마다 파일의 신원을 확인한다. 목록 하나에 한 번이고 대화의 수와 관계없다.
    let before = f.data.lock().unwrap().index_reads;
    assert_eq!(s.list_projects(asked(true)).unwrap()[0].talks, 300);
    let d = f.data.lock().unwrap();
    assert_eq!(d.index_reads, before + 1);
    assert_eq!(d.indexed.len(), 300);
    assert!(
        d.indexed
            .values()
            .all(|it| it.said_at == Some(fake::SAID) && it.seen_at != fake::SAID)
    );
    assert_eq!(d.reads.len(), 300);
    assert_eq!(
        d.status.progress,
        ReadProgress {
            state: ReadState::Done,
            read_talks: 300,
            total_talks: 300,
            failed_talks: 0
        }
    );
}

#[test]
fn opaque_page_cursor_survives_shutdown_and_restart_without_duplicates() {
    let (s, f) = fixture(true);
    add_talk(
        &f,
        TalkProvider::Codex,
        "raw:source/id",
        "/fixture/garden",
        1,
    );
    f.data.lock().unwrap().pages.insert(
        "codex:raw:source/id".into(),
        vec![
            page("a", "opaque/a:1", true),
            page("b", "opaque/b:2", false),
        ],
    );
    s.step().unwrap();
    s.shutdown().unwrap();
    assert_eq!(s.step().unwrap(), CollectionStep::Waiting);
    let restarted = collector(&f);
    finish(&restarted);
    let d = f.data.lock().unwrap();
    assert_eq!(d.indexed.len(), 2);
    assert_eq!(d.reads[1].1.as_deref(), Some("opaque/a:1"));
    assert_eq!(
        d.checkpoints["codex:raw:source/id"].cursor.as_deref(),
        Some("opaque/b:2")
    );
}

#[test]
fn one_failed_source_does_not_block_others_and_only_failed_is_retried() {
    let (s, f) = fixture(true);
    for (id, updated) in [("broken", 2), ("good", 1)] {
        add_talk(&f, TalkProvider::Codex, id, "/fixture/garden", updated);
    }
    f.data.lock().unwrap().errors.insert("codex:broken".into());
    finish(&s);
    {
        let d = f.data.lock().unwrap();
        assert_eq!(d.status.progress.read_talks, 1);
        assert_eq!(d.status.progress.failed_talks, 1);
        assert_eq!(d.reads.len(), 2);
    }
    f.data.lock().unwrap().errors.clear();
    s.reading(ReadingChange::Set(true)).unwrap();
    finish(&s);
    let d = f.data.lock().unwrap();
    assert_eq!(d.reads.len(), 3);
    assert_eq!(d.reads[2].0, "codex:broken");
    assert_eq!(d.status.progress.failed_talks, 0);
    assert_eq!(d.status.progress.read_talks, 2);
}

#[test]
fn done_is_event_driven_and_turn_end_reads_only_that_talks_tail() {
    let (s, f) = fixture(true);
    for id in ["one", "two"] {
        add_talk(&f, TalkProvider::Codex, id, "/fixture/garden", 1);
    }
    finish(&s);
    let lists = f.data.lock().unwrap().lists;
    for _ in 0..3 {
        assert_eq!(s.step().unwrap(), CollectionStep::Done);
    }
    assert_eq!(f.data.lock().unwrap().lists, lists);
    f.data
        .lock()
        .unwrap()
        .pages
        .get_mut("codex:one")
        .unwrap()
        .push(page("second", "opaque:cursor/2", false));
    s.turn_finished(TalkProvider::Codex, "one").unwrap();
    finish(&s);
    let d = f.data.lock().unwrap();
    assert_eq!(d.reads.len(), 3);
    assert_eq!(
        d.reads[2],
        ("codex:one".into(), Some("opaque:cursor/1".into()))
    );
    assert_eq!(d.indexed.len(), 3);
}

#[test]
fn stopped_survives_enable_restart_and_new_talks_but_list_updates_total() {
    let (s, f) = fixture(true);
    s.reading(ReadingChange::Set(false)).unwrap();
    add_talk(&f, TalkProvider::Codex, "new", "/fixture/garden", 1);
    s.turn_finished(TalkProvider::Codex, "new").unwrap();
    f.data.lock().unwrap().status.enabled = false;
    f.data.lock().unwrap().status.enabled = true;
    let restarted = collector(&f);
    restarted.list_projects(asked(true)).unwrap();
    assert_eq!(restarted.step().unwrap(), CollectionStep::Waiting);
    {
        let d = f.data.lock().unwrap();
        assert!(d.reads.is_empty());
        assert_eq!(d.status.progress.state, ReadState::Stopped);
        assert_eq!(d.status.progress.total_talks, 1);
    }
    restarted.reading(ReadingChange::Set(true)).unwrap();
    finish(&restarted);
}

#[test]
fn stop_shutdown_and_off_discard_late_pages_without_advancing_cursor() {
    for action in 0..3 {
        let (s, f) = fixture(true);
        add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
        let weak = Arc::downgrade(&s);
        let fake = f.clone();
        *f.on_read.lock().unwrap() = Some(Arc::new(move || {
            let s = weak.upgrade().unwrap();
            match action {
                0 => {
                    s.reading(ReadingChange::Set(false)).unwrap();
                }
                1 => {
                    s.shutdown().unwrap();
                }
                _ => {
                    fake.data.lock().unwrap().status.enabled = false;
                }
            }
        }));
        assert_eq!(s.step().unwrap(), CollectionStep::Waiting);
        let d = f.data.lock().unwrap();
        assert!(d.indexed.is_empty());
        assert!(d.checkpoints["codex:one"].cursor.is_none());
    }
}

#[test]
fn forget_during_read_discards_late_page_and_survives_empty_index_restart() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    let fake = f.clone();
    *f.on_read.lock().unwrap() = Some(Arc::new(move || {
        let mut d = fake.data.lock().unwrap();
        d.projects.clear();
        d.forgotten.push(ForgottenProject {
            project_id: "garden".into(),
            generation: 1,
            source_ids: vec!["codex:one".into()],
        });
    }));
    assert_eq!(s.step().unwrap(), CollectionStep::Continue);
    *f.on_read.lock().unwrap() = None;
    {
        let mut d = f.data.lock().unwrap();
        assert!(d.indexed.is_empty());
        d.checkpoints.clear();
        d.found[0].project.id = "changed-id".into();
    }
    let restarted = collector(&f);
    assert!(restarted.list_projects(asked(true)).unwrap().is_empty());
    finish(&restarted);
    assert_eq!(f.data.lock().unwrap().reads.len(), 1);
}

#[test]
fn forgotten_provider_qualified_keys_do_not_hide_another_provider() {
    let (s, f) = fixture(true);
    f.data.lock().unwrap().status.claude_talks = true;
    for p in [TalkProvider::Codex, TalkProvider::Claude] {
        add_talk(&f, p, "same:opaque/id", "/fixture/garden", 1);
    }
    f.data.lock().unwrap().forgotten.push(ForgottenProject {
        project_id: "old-project".into(),
        generation: 1,
        source_ids: vec!["codex:same:opaque/id".into()],
    });
    assert_eq!(
        s.source_ids(&project("garden", "/fixture/garden")).unwrap(),
        ["claude:same:opaque/id"]
    );
    let status = f.data.lock().unwrap().status;
    let list = s.list_projects(status).unwrap();
    assert_eq!(list[0].talks, 1);
    finish(&s);
    assert_eq!(f.data.lock().unwrap().reads[0].0, "claude:same:opaque/id");
}

#[test]
fn ledger_id_name_aliases_and_lock_win_after_repository_id_appears() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    {
        let mut d = f.data.lock().unwrap();
        let mut saved = project("original", "/fixture/garden");
        saved.name = "사람이 정한 이름".into();
        saved.aliases = vec!["별칭".into()];
        saved.locked = true;
        d.projects.push(saved);
        d.found[0].project.places = vec![ProjectPlace::Repository {
            repository_id: "new-repository".into(),
            workspace: "/fixture/garden".into(),
        }];
    }
    let list = s.list_projects(asked(true)).unwrap();
    assert_eq!(list[0].project.id, "original");
    assert_eq!(list[0].project.name, "사람이 정한 이름");
    assert_eq!(list[0].project.aliases, ["별칭"]);
    assert!(list[0].project.locked);
    finish(&s);
    let d = f.data.lock().unwrap();
    assert!(d.adds.is_empty());
    assert_eq!(d.indexed.values().next().unwrap().project_id, "original");
    // The ledger learns the identity, so that the project is found in another folder.
    assert_eq!(d.projects[0].places[1..], d.found[0].project.places);
}

#[test]
fn another_repository_in_the_folder_of_a_known_one_is_not_learned() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    let repository = |id: &str| ProjectPlace::Repository {
        repository_id: id.into(),
        workspace: "/fixture/garden".into(),
    };
    let mut saved = project("original", "/fixture/garden");
    saved.places = vec![repository("first")];
    {
        let mut d = f.data.lock().unwrap();
        d.projects.push(saved.clone());
        d.found[0].project.places = vec![repository("second")];
    }
    finish(&s);
    assert_eq!(f.data.lock().unwrap().projects, [saved]);
}

#[test]
fn a_new_assignment_is_inserted_before_listing_and_a_racing_lock_is_preserved() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    let fake = f.clone();
    *f.on_add.lock().unwrap() = Some(Arc::new(move || {
        let mut p = project("garden", "/fixture/garden");
        p.locked = true;
        fake.data.lock().unwrap().projects = vec![p];
    }));
    assert!(s.list_projects(asked(true)).unwrap()[0].project.locked);
    assert!(f.data.lock().unwrap().projects[0].locked);
    *f.on_add.lock().unwrap() = None;
    finish(&s);
    assert!(f.data.lock().unwrap().projects[0].locked);
}

#[test]
fn assigned_talks_keep_their_project_but_are_included_as_repository_hints() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "assigned", "/fixture/gone", 2);
    add_talk(&f, TalkProvider::Codex, "unassigned", "/fixture/garden", 1);
    {
        let mut d = f.data.lock().unwrap();
        d.projects.push(project("fixed", "/fixture/old"));
        d.checkpoints.insert(
            "codex:assigned".into(),
            TalkCheckpoint {
                project_id: "fixed".into(),
                generation: 0,
                provider: TalkProvider::Codex,
                source_id: "assigned".into(),
                cursor: Some("original-position".into()),
                complete: true,
            },
        );
        d.found[0].folders.push("/fixture/gone".into());
        d.pages.get_mut("codex:assigned").unwrap()[0].position = Some("original-position".into());
    }
    let list = s.list_projects(asked(true)).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(f.data.lock().unwrap().places_input.len(), 2);
    finish(&s);
    let d = f.data.lock().unwrap();
    assert_eq!(d.checkpoints["codex:assigned"].project_id, "fixed");
    assert_eq!(
        d.checkpoints["codex:assigned"].cursor.as_deref(),
        Some("original-position")
    );
    assert_eq!(d.reads.len(), 2);
    assert_eq!(
        d.reads[0],
        ("codex:assigned".into(), Some("original-position".into()))
    );
    assert_eq!(d.reads[1].0, "codex:unassigned");
    assert!(
        !d.indexed
            .keys()
            .any(|(source, _)| source == "codex:assigned")
    );
}

/// 저장소를 통째로 복사하면 식별자는 하나이고 옛 id 는 경로마다 있다.
#[test]
fn a_removed_worktree_is_not_collected_when_any_id_of_its_repositories_was_forgotten() {
    for (marker, reversed) in [
        ("old-1", false),
        ("old-2", false),
        ("copy", true),
        ("old-2", true),
    ] {
        let (s, f) = fixture(true);
        for id in ["garden", "copy", "left"] {
            add_talk(&f, TalkProvider::Codex, id, &format!("/fixture/{id}"), 1);
        }
        {
            let mut d = f.data.lock().unwrap();
            d.found[0].old_ids = ["old-1", "old-2"].map(String::from).into();
            for id in ["copy", "left"] {
                let mut found = d.found[0].clone();
                let path = format!("/fixture/{id}");
                (found.project, found.folders) = (project(id, &path), vec![path]);
                found.old_ids.clear();
                d.found.push(found);
            }
            d.found[2].candidates = Some(["garden", "copy"].map(String::from).into());
            if reversed {
                d.found.reverse();
            }
        }
        let locked = |id: &str| {
            let mut rows = s.list_projects(asked(false)).unwrap().into_iter();
            rows.find(|row| row.project.id == id)
                .map(|row| (row.project.locked, row.repository_unclear))
        };
        assert_eq!(locked("left"), Some((true, true)));
        assert_eq!(locked("copy"), Some((false, false)));
        f.data.lock().unwrap().forgotten.push(ForgottenProject {
            project_id: marker.into(),
            generation: 1,
            source_ids: Vec::new(),
        });
        assert_eq!(locked("left"), None, "{marker} {reversed}");
    }
}

#[test]
fn rejected_project_is_omitted_without_blocking_valid_projects() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "bad", "/fixture/bad", 2);
    add_talk(&f, TalkProvider::Codex, "good", "/fixture/garden", 1);
    {
        let mut d = f.data.lock().unwrap();
        d.found.push(
            crate::application::port::outbound::project_places_port::FoundProject {
                project: project("bad", "/fixture/bad"),
                folders: vec!["/fixture/bad".into()],
                old_ids: Vec::new(),
                candidates: None,
                is_doubtful: false,
            },
        );
        d.reject.insert("bad".into());
    }
    let list = s.list_projects(asked(true)).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].project.id, "garden");
    finish(&s);
    assert_eq!(f.data.lock().unwrap().reads.len(), 1);
}

#[test]
fn secret_shaped_metadata_is_omitted_even_in_off_preview() {
    let (s, f) = fixture(false);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    f.data.lock().unwrap().found[0].project.name = format!("ghp_{}", "a".repeat(36));
    assert!(s.list_projects(asked(false)).unwrap().is_empty());
    assert_eq!(f.data.lock().unwrap().writes, 0);
    // Nor when it tells which folders are left out because a person forgot them.
    let project_id = f.data.lock().unwrap().found[0].project.id.clone();
    f.data.lock().unwrap().forgotten.push(ForgottenProject {
        project_id,
        generation: 1,
        source_ids: Vec::new(),
    });
    for (name, folders) in [(None, 0), (Some("garden"), 1)] {
        if let Some(name) = name {
            f.data.lock().unwrap().found[0].project.name = name.into();
        }
        assert!(s.list_projects(asked(false)).unwrap().is_empty());
        assert_eq!(s.forgotten_folders().unwrap().len(), folders);
    }
}

#[test]
fn only_user_and_agent_fragments_cross_the_index_boundary() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    {
        let mut d = f.data.lock().unwrap();
        let p = &mut d.pages.get_mut("codex:one").unwrap()[0];
        p.fragments = ["user", "agent", "tool", "system", "reasoning", "summary"]
            .iter()
            .map(|source| {
                crate::application::port::outbound::thread_transcript_port::ThreadTextFragment {
                    item_id: (*source).into(),
                    source: (*source).into(),
                    text: "지어낸 말".into(),
                    said_at: None,
                }
            })
            .collect();
    }
    finish(&s);
    let d = f.data.lock().unwrap();
    assert_eq!(d.indexed.len(), 2);
    assert!(
        d.indexed
            .contains_key(&("codex:one".into(), "agent".into()))
    );
}

#[test]
fn clearing_index_stays_stopped_then_rebuilds_from_beginning() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    finish(&s);
    s.reading(ReadingChange::Set(false)).unwrap();
    f.clear(None).unwrap();
    let progress = s.reading(ReadingChange::IndexCleared(None)).unwrap();
    assert_eq!(progress.state, ReadState::Stopped);
    assert_eq!(progress.read_talks, 0);
    assert_eq!(s.step().unwrap(), CollectionStep::Waiting);
    s.reading(ReadingChange::Set(true)).unwrap();
    finish(&s);
    assert_eq!(f.data.lock().unwrap().reads[1].1, None);
}

#[test]
fn a_page_that_makes_no_progress_is_failed_instead_of_spinning() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    f.data.lock().unwrap().pages.insert(
        "codex:one".into(),
        vec![TalkPage {
            more: true,
            ..Default::default()
        }],
    );
    finish(&s);
    let d = f.data.lock().unwrap();
    assert_eq!(d.reads.len(), 1);
    assert_eq!(d.status.progress.failed_talks, 1);
}

#[test]
fn concurrent_steps_do_not_overlap_and_stop_does_not_wait_for_a_reader() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    let entered = Arc::new(std::sync::Barrier::new(2));
    let release = Arc::new(std::sync::Barrier::new(2));
    let entered_read = entered.clone();
    let release_read = release.clone();
    *f.on_read.lock().unwrap() = Some(Arc::new(move || {
        entered_read.wait();
        release_read.wait();
    }));
    let worker = s.clone();
    let handle = std::thread::spawn(move || worker.step().unwrap());
    entered.wait();
    assert_eq!(s.step().unwrap(), CollectionStep::Waiting);
    // This would deadlock if the source read held the state/control lock.
    s.reading(ReadingChange::Set(false)).unwrap();
    assert_eq!(s.list_projects(asked(true)).unwrap()[0].talks, 1);
    release.wait();
    assert_eq!(handle.join().unwrap(), CollectionStep::Waiting);
    assert!(f.data.lock().unwrap().indexed.is_empty());
}

#[test]
fn a_turn_finishing_during_an_older_page_is_not_lost() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    let weak = Arc::downgrade(&s);
    let fake = f.clone();
    *f.on_read.lock().unwrap() = Some(Arc::new(move || {
        *fake.on_read.lock().unwrap() = None;
        fake.data
            .lock()
            .unwrap()
            .pages
            .get_mut("codex:one")
            .unwrap()
            .push(page("later", "later-position", false));
        weak.upgrade()
            .unwrap()
            .turn_finished(TalkProvider::Codex, "one")
            .unwrap();
    }));
    finish(&s);
    let d = f.data.lock().unwrap();
    assert_eq!(d.indexed.len(), 2);
    assert_eq!(d.reads.len(), 2);
    assert_eq!(d.reads[1].1.as_deref(), Some("opaque:cursor/1"));
}

#[test]
fn a_new_talk_after_done_starts_reading_without_reopening_completed_talks() {
    let (s, f) = fixture(true);
    f.data.lock().unwrap().status.claude_talks = true;
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    finish(&s);
    add_talk(&f, TalkProvider::Claude, "new", "/fixture/garden", 2);
    s.turn_finished(TalkProvider::Claude, "new").unwrap();
    finish(&s);
    let d = f.data.lock().unwrap();
    assert_eq!(d.reads.len(), 2);
    assert_eq!(d.reads[1].0, "claude:new");
    assert_eq!(d.status.progress.read_talks, 2);
}

#[test]
fn retry_keeps_the_failure_count_until_the_talk_is_opened() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    f.data.lock().unwrap().errors.insert("codex:one".into());
    finish(&s);
    f.data.lock().unwrap().errors.clear();
    let fake = f.clone();
    *f.on_read.lock().unwrap() = Some(Arc::new(move || {
        assert_eq!(fake.data.lock().unwrap().status.progress.failed_talks, 1);
    }));
    s.reading(ReadingChange::Set(true)).unwrap();
    finish(&s);
    assert_eq!(f.data.lock().unwrap().status.progress.failed_talks, 0);
}

#[test]
fn m7_public_entry_can_preview_enable_with_lock_collect_and_forget() {
    use super::super::pieces::{ContextInputs, ProjectContextService};
    use crate::application::port::inbound::project_context_port::{
        ConfigureRequest, ForgetRequest, ProjectContextPort,
    };
    let (s, f) = fixture(false);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    let listing = s.clone();
    let reading = s.clone();
    let sources = s.clone();
    let m7 = ProjectContextService::new(
        f.clone(),
        f.clone(),
        Default::default(),
        ContextInputs {
            now_ms: Box::new(|| 1_800_000_000_000),
            source: Box::new(|_, _, _| Ok(None)),
            source_ids: Box::new(move |project| sources.source_ids(project)),
            reading: Box::new(move |change| reading.reading(change)),
            meaning: Box::new(|_| Ok(None)),
            list_projects: Box::new(move |enabled| listing.list_projects(enabled)),
        },
    );
    assert_eq!(m7.list().unwrap().projects[0].talks, 1);
    assert_eq!(f.data.lock().unwrap().writes, 0);
    s.with_configuration_change(|| {
        m7.configure(ConfigureRequest {
            enabled: true,
            locked_projects: vec!["garden".into()],
        })
    })
    .unwrap();
    finish(&s);
    assert!(m7.list().unwrap().projects[0].project.locked);
    let forgotten = m7
        .forget(ForgetRequest {
            project_id: "garden".into(),
            expected_generation: 0,
        })
        .unwrap();
    assert_eq!(forgotten.source_ids, ["codex:one"]);
    assert!(m7.list().unwrap().projects.is_empty());
}

#[test]
fn restart_does_not_retry_done_failures_until_reading_is_requested() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "bad", "/fixture/garden", 1);
    f.data.lock().unwrap().errors.insert("codex:bad".into());
    finish(&s);
    let restarted = collector(&f);
    restarted.list_projects(asked(true)).unwrap();
    assert_eq!(restarted.step().unwrap(), CollectionStep::Done);
    assert_eq!(f.data.lock().unwrap().reads.len(), 1);
    assert_eq!(f.data.lock().unwrap().status.progress.failed_talks, 1);
    f.data.lock().unwrap().errors.clear();
    restarted.reading(ReadingChange::Set(true)).unwrap();
    finish(&restarted);
    assert_eq!(f.data.lock().unwrap().reads.len(), 2);
}

#[test]
fn clearing_one_project_keeps_other_projects_failed_counts() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "good", "/fixture/garden", 2);
    add_talk(&f, TalkProvider::Codex, "bad", "/fixture/other", 1);
    {
        let mut d = f.data.lock().unwrap();
        d.found.push(
            crate::application::port::outbound::project_places_port::FoundProject {
                project: project("other", "/fixture/other"),
                folders: vec!["/fixture/other".into()],
                old_ids: Vec::new(),
                candidates: None,
                is_doubtful: false,
            },
        );
        d.errors.insert("codex:bad".into());
    }
    finish(&s);
    s.reading(ReadingChange::Set(false)).unwrap();
    f.clear(Some("garden")).unwrap();
    let progress = s
        .reading(ReadingChange::IndexCleared(Some("garden".into())))
        .unwrap();
    assert_eq!(progress.read_talks, 0);
    assert_eq!(progress.failed_talks, 1);
    assert_eq!(progress.state, ReadState::Stopped);
}

#[test]
fn listing_a_new_talk_after_restart_does_not_retry_old_failures() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "bad", "/fixture/garden", 2);
    add_talk(&f, TalkProvider::Codex, "good", "/fixture/garden", 1);
    f.data.lock().unwrap().errors.insert("codex:bad".into());
    finish(&s);
    let restarted = collector(&f);
    add_talk(&f, TalkProvider::Codex, "new", "/fixture/garden", 3);
    restarted.list_projects(asked(true)).unwrap();
    finish(&restarted);
    let d = f.data.lock().unwrap();
    assert_eq!(
        d.reads.iter().filter(|(id, _)| id == "codex:bad").count(),
        1
    );
    assert_eq!(d.status.progress.failed_talks, 1);
    assert_eq!(d.status.progress.read_talks, 2);
}

#[test]
fn restart_catches_up_completed_tails_changed_while_stopped_or_off() {
    for off in [false, true] {
        let (s, f) = fixture(true);
        add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
        finish(&s);
        s.reading(ReadingChange::Set(false)).unwrap();
        if off {
            f.data.lock().unwrap().status.enabled = false;
        }
        f.data
            .lock()
            .unwrap()
            .pages
            .get_mut("codex:one")
            .unwrap()
            .push(page("new", "new-tail", false));
        let before = f.data.lock().unwrap().writes;
        s.turn_finished(TalkProvider::Codex, "one").unwrap();
        s.shutdown().unwrap();
        assert_eq!(f.data.lock().unwrap().writes, before);
        let restarted = collector(&f);
        assert_eq!(restarted.step().unwrap(), CollectionStep::Waiting);
        f.data.lock().unwrap().status.enabled = true;
        restarted.reading(ReadingChange::Set(true)).unwrap();
        finish(&restarted);
        let d = f.data.lock().unwrap();
        assert_eq!(d.indexed.len(), 2);
        assert_eq!(d.reads[1].1.as_deref(), Some("opaque:cursor/1"));
        assert_eq!(d.reads.len(), 2);
    }
}

#[test]
fn configuration_interrupt_rejects_a_page_crossing_off_on() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    let fake = f.clone();
    let weak = Arc::downgrade(&s);
    *f.on_read.lock().unwrap() = Some(Arc::new(move || {
        let s = weak.upgrade().unwrap();
        let before = fake.data.lock().unwrap().writes;
        s.interrupt().unwrap();
        fake.data.lock().unwrap().status.enabled = false;
        s.interrupt().unwrap();
        fake.data.lock().unwrap().status.enabled = true;
        assert_eq!(fake.data.lock().unwrap().writes, before);
    }));
    assert_eq!(s.step().unwrap(), CollectionStep::Waiting);
    assert!(f.data.lock().unwrap().indexed.is_empty());
    *f.on_read.lock().unwrap() = None;
    finish(&s);
    assert_eq!(f.data.lock().unwrap().indexed.len(), 1);
}

#[test]
fn an_older_read_failure_cannot_suppress_a_new_turn_completion() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    f.data.lock().unwrap().errors.insert("codex:one".into());
    let weak = Arc::downgrade(&s);
    let fake = f.clone();
    *f.on_read.lock().unwrap() = Some(Arc::new(move || {
        *fake.on_read.lock().unwrap() = None;
        weak.upgrade()
            .unwrap()
            .turn_finished(TalkProvider::Codex, "one")
            .unwrap();
    }));
    assert_eq!(s.step().unwrap(), CollectionStep::Failed);
    f.data.lock().unwrap().errors.clear();
    finish(&s);
    let d = f.data.lock().unwrap();
    assert_eq!(d.reads.len(), 2);
    assert_eq!(d.indexed.len(), 1);
    assert_eq!(d.status.progress.failed_talks, 0);
}

mod claude;
mod lifecycle;

/// 잠근 저장소의 사본일 수 있는 폴더 `copy` 이다 (#4723). 식별자는 잊은 것만 알린다. 지운 worktree `left` 의 주소는 `copy` 와 같다.
#[test]
fn a_repository_with_a_doubtful_identity_is_locked_until_a_person_unlocks_it() {
    // 장부에 있으면 그 잠금, 잊은 것, 두 폴더의 잠금이다.
    let cases = [
        (None, "", Some(true)),
        (Some(false), "", Some(false)),
        (Some(true), "", Some(true)),
        (None, "copy", None),
        (Some(false), "claimed", None),
        (Some(true), "claimed", None),
        // 잊은 대화가 그 폴더에 있다.
        (None, "codex:before", None),
    ];
    for (saved, forgotten, expected) in cases {
        let (s, f) = fixture(true);
        for (id, folder) in [("one", "copy"), ("before", "copy"), ("two", "left")] {
            add_talk(
                &f,
                TalkProvider::Codex,
                id,
                &format!("/fixture/{folder}"),
                1,
            );
        }
        {
            let mut d = f.data.lock().unwrap();
            let found = |id: &str| FoundProject {
                project: project(id, &format!("/fixture/{id}")),
                folders: vec![format!("/fixture/{id}")],
                ..d.found[0].clone()
            };
            let (mut copy, mut left) = (found("copy"), found("left"));
            (copy.is_doubtful, copy.old_ids) = (true, vec!["claimed".into()]);
            left.candidates = Some(["copy".to_owned()].into());
            let known = |locked| Project {
                locked,
                ..copy.project.clone()
            };
            d.projects.extend(saved.map(known));
            d.found = vec![left, copy];
            d.forgotten.push(ForgottenProject {
                project_id: forgotten.into(),
                generation: 1,
                source_ids: vec![forgotten.into()],
            });
        }
        let rows = s.list_projects(asked(true)).unwrap();
        let rows = rows
            .iter()
            .map(|it| (&*it.project.id, it.project.locked, it.repository_unclear));
        let expected = expected.map(|locked| ("copy", locked, true));
        let kept = saved
            .filter(|_| expected.is_none())
            .map(|locked| ("copy", locked, false));
        assert_eq!(
            rows.collect::<Vec<_>>(),
            Vec::from_iter(expected.or(kept)),
            "{saved:?} {forgotten}"
        );
        assert!(s.inventory(None).unwrap().entries.len() == if expected.is_some() { 3 } else { 0 });
    }
}

/// 잊은 저장소의 폴더 `garden` 에서 더 말했다 (#4727). 꺼져 있으면 적지 않는다. 이미 다른 프로젝트에 모은 대화는 그대로 둔다.
#[test]
fn a_talk_in_a_forgotten_folder_is_kept_in_the_marker() {
    for enabled in [false, true] {
        let (s, f) = fixture(enabled);
        for id in ["before", "later", "assigned"] {
            add_talk(&f, TalkProvider::Codex, id, "/fixture/garden", 1);
        }
        {
            let mut d = f.data.lock().unwrap();
            let garden = d.found[0].project.id.clone();
            d.forgotten.push(ForgottenProject {
                project_id: garden,
                generation: 1,
                source_ids: vec!["codex:before".into()],
            });
            d.projects.push(project("other", "/fixture/other"));
            let assigned = TalkCheckpoint {
                provider: TalkProvider::Codex,
                source_id: "assigned".into(),
                project_id: "other".into(),
                generation: 0,
                cursor: None,
                complete: true,
            };
            d.checkpoints.insert("codex:assigned".into(), assigned);
        }
        for _ in 0..2 {
            let rows = s.list_projects(asked(enabled)).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!((&*rows[0].project.id, rows[0].talks), ("other", 1));
        }
        let expected: &[&str] = if enabled {
            &["codex:before", "codex:later"]
        } else {
            &["codex:before"]
        };
        assert_eq!(f.data.lock().unwrap().forgotten[0].source_ids, expected);
    }
}
