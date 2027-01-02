use super::*;

#[test]
fn same_instance_configuration_cycle_catches_up_without_a_turn_event() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    finish(&s);
    s.with_configuration_change(|| {
        f.configure(false, &[], false).map_err(storage)?;
        Ok(())
    })
    .unwrap();
    let before = f.data.lock().unwrap().writes;
    f.data
        .lock()
        .unwrap()
        .pages
        .get_mut("codex:one")
        .unwrap()
        .push(page("new", "next", false));
    assert_eq!(s.step().unwrap(), CollectionStep::Waiting);
    assert_eq!(f.data.lock().unwrap().writes, before);
    s.with_configuration_change(|| {
        f.configure(true, &[], false).map_err(storage)?;
        Ok(())
    })
    .unwrap();
    finish(&s);
    let d = f.data.lock().unwrap();
    assert_eq!(d.indexed.len(), 2);
    assert_eq!(d.reads.len(), 2);
    assert_eq!(d.reads[1].1.as_deref(), Some("opaque:cursor/1"));
}

#[test]
fn configuration_callback_blocks_collection_but_can_reenter_metadata_preview() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    s.with_configuration_change(|| {
        assert_eq!(s.step()?, CollectionStep::Waiting);
        assert_eq!(s.list_projects(asked(true))?[0].talks, 1);
        assert!(f.data.lock().unwrap().adds.is_empty());
        f.configure(false, &[], false).map_err(storage)?;
        assert_eq!(s.step()?, CollectionStep::Waiting);
        Ok(())
    })
    .unwrap();
    assert!(f.data.lock().unwrap().reads.is_empty());
    let denied = s.with_configuration_change(|| Err::<(), _>(ProjectContextError::Stale));
    assert_eq!(denied, Err(ProjectContextError::Stale));
    s.with_configuration_change(|| {
        f.configure(true, &[], false).map_err(storage)?;
        Ok(())
    })
    .unwrap();
    finish(&s);
}

#[test]
fn metadata_discovery_that_crosses_shutdown_does_not_publish_projects() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    let weak = Arc::downgrade(&s);
    let fake = f.clone();
    *f.on_list.lock().unwrap() = Some(Arc::new(move || {
        *fake.on_list.lock().unwrap() = None;
        weak.upgrade().unwrap().shutdown().unwrap();
    }));
    assert_eq!(s.step().unwrap(), CollectionStep::Waiting);
    let d = f.data.lock().unwrap();
    assert!(d.adds.is_empty());
    assert_eq!(d.writes, 0);
}

/// 접속이 끝난 목록은 Gateway 가 끝나는 동안에도 돌거나 시작한다. 그때 장부에 아무것도 적지 않는다.
#[test]
fn a_list_that_crosses_or_follows_shutdown_writes_nothing() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    let weak = Arc::downgrade(&s);
    let fake = f.clone();
    *f.on_list.lock().unwrap() = Some(Arc::new(move || {
        *fake.on_list.lock().unwrap() = None;
        weak.upgrade().unwrap().shutdown().unwrap();
    }));
    let asked = f.data.lock().unwrap().status;
    assert_eq!(
        s.list_projects(asked).unwrap_err(),
        ProjectContextError::Stale
    );
    assert_eq!(s.list_projects(asked).unwrap().len(), 1);
    let d = f.data.lock().unwrap();
    assert_eq!((d.listed.len(), d.adds.len(), d.writes), (2, 0, 0));
}

#[test]
fn metadata_discovery_that_crosses_off_does_not_publish_projects() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    let weak = Arc::downgrade(&s);
    let fake = f.clone();
    *f.on_list.lock().unwrap() = Some(Arc::new(move || {
        *fake.on_list.lock().unwrap() = None;
        weak.upgrade()
            .unwrap()
            .with_configuration_change(|| {
                fake.configure(false, &[], false).map_err(storage)?;
                Ok(())
            })
            .unwrap();
    }));
    assert_eq!(s.step().unwrap(), CollectionStep::Waiting);
    let d = f.data.lock().unwrap();
    assert!(d.adds.is_empty());
    assert_eq!(d.writes, 1); // only the person's OFF configure
}

#[test]
fn resume_metadata_does_not_hold_the_control_lock() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "one", "/fixture/garden", 1);
    let entered = Arc::new(std::sync::Barrier::new(2));
    let release = Arc::new(std::sync::Barrier::new(2));
    let a = entered.clone();
    let b = release.clone();
    let fake = f.clone();
    *f.on_list.lock().unwrap() = Some(Arc::new(move || {
        *fake.on_list.lock().unwrap() = None;
        a.wait();
        b.wait();
    }));
    let worker = s.clone();
    let handle = std::thread::spawn(move || worker.reading(ReadingChange::Set(true)));
    entered.wait();
    // Neither needs to wait for the blocked source metadata lookup.
    s.turn_finished(TalkProvider::Codex, "one").unwrap();
    s.shutdown().unwrap();
    release.wait();
    assert_eq!(handle.join().unwrap(), Err(ProjectContextError::Stale));
    let d = f.data.lock().unwrap();
    assert_eq!(d.writes, 0);
    assert!(d.reads.is_empty());
}

#[test]
fn a_new_source_event_during_metadata_refresh_requests_another_step_not_done() {
    let (s, f) = fixture(true);
    finish(&s);
    let fake = f.clone();
    let weak = Arc::downgrade(&s);
    *f.on_list.lock().unwrap() = Some(Arc::new(move || {
        *fake.on_list.lock().unwrap() = None;
        add_talk(&fake, TalkProvider::Codex, "new", "/fixture/garden", 2);
        weak.upgrade()
            .unwrap()
            .turn_finished(TalkProvider::Codex, "new")
            .unwrap();
    }));
    s.interrupt().unwrap();
    assert_eq!(s.step().unwrap(), CollectionStep::Continue);
    finish(&s);
    assert_eq!(f.data.lock().unwrap().indexed.len(), 1);
}

#[test]
fn interrupted_retry_with_ambiguous_checkpoints_requires_explicit_retry() {
    let (s, f) = fixture(true);
    add_talk(&f, TalkProvider::Codex, "bad", "/fixture/garden", 2);
    add_talk(&f, TalkProvider::Codex, "good", "/fixture/garden", 1);
    f.data.lock().unwrap().errors.insert("codex:bad".into());
    finish(&s);
    let first_restart = collector(&f);
    let weak = Arc::downgrade(&first_restart);
    let fake = f.clone();
    *f.on_read.lock().unwrap() = Some(Arc::new(move || {
        *fake.on_read.lock().unwrap() = None;
        weak.upgrade().unwrap().shutdown().unwrap();
    }));
    assert_eq!(first_restart.step().unwrap(), CollectionStep::Waiting);
    let reads_before = f.data.lock().unwrap().reads.len();
    let second_restart = collector(&f);
    finish(&second_restart);
    assert_eq!(f.data.lock().unwrap().reads.len(), reads_before);
    // No incomplete cursor is reported as read. The unchanged port cannot identify
    // which incomplete cursor was failed versus interrupted, so both await retry.
    assert_eq!(f.data.lock().unwrap().status.progress.failed_talks, 2);
    f.data.lock().unwrap().errors.clear();
    second_restart.reading(ReadingChange::Set(true)).unwrap();
    finish(&second_restart);
    assert_eq!(f.data.lock().unwrap().status.progress.read_talks, 2);
    assert_eq!(f.data.lock().unwrap().status.progress.failed_talks, 0);
}

/// 목록을 기다리는 동안 껐거나, 껐다가 다시 켰다 (#4727). 동의를 거두는 것도 같은 길이다. 늦은 목록은 잊은 표식에 적지 않는다.
#[test]
fn a_list_that_crosses_off_does_not_write_in_a_forget_marker() {
    for (is_on_again, lists) in [(false, false), (false, true), (true, false), (true, true)] {
        let (s, f) = fixture(true);
        add_talk(&f, TalkProvider::Codex, "later", "/fixture/garden", 1);
        {
            let mut d = f.data.lock().unwrap();
            let project_id = d.found[0].project.id.clone();
            d.forgotten.push(ForgottenProject {
                project_id,
                generation: 1,
                source_ids: Vec::new(),
            });
        }
        let weak = Arc::downgrade(&s);
        let fake = f.clone();
        *f.on_list.lock().unwrap() = Some(Arc::new(move || {
            *fake.on_list.lock().unwrap() = None;
            for enabled in [false, true].into_iter().take(1 + usize::from(is_on_again)) {
                let change = || {
                    fake.configure(enabled, &[], false).map_err(storage)?;
                    Ok(())
                };
                let service = weak.upgrade().unwrap();
                service.with_configuration_change(change).unwrap();
            }
        }));
        if lists {
            let refused = s.list_projects(asked(true)).unwrap_err();
            assert_eq!(refused, ProjectContextError::Stale);
        } else {
            assert_eq!(s.step().unwrap(), CollectionStep::Waiting);
        }
        assert!(f.data.lock().unwrap().forgotten[0].source_ids.is_empty());
    }
}
