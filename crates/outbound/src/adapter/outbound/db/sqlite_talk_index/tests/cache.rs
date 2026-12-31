use super::*;

#[test]
fn cache_changes_scope_and_local_writes_drop_old_corpus() {
    let home = Home::new();
    let index = home.open();
    put(&index, &talk("orchard", "one", "결제"));
    put(&index, &talk("harbor", "two", "배송"));
    assert_eq!(find(&index, &["orchard"], "결제 배송").len(), 1);
    assert!(index.corpus.lock().unwrap().is_some());
    let result = find(&index, &["harbor"], "결제 배송");
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].excerpt.project_id, "harbor");
    assert!(find(&index, &[], "결제 배송").is_empty());
    assert!(index.corpus.lock().unwrap().is_none());
    put(&index, &talk("harbor", "three", "배송"));
    assert!(index.corpus.lock().unwrap().is_none());
    assert_eq!(find(&index, &["harbor"], "배송").len(), 2);
    index.clear(Some("harbor")).unwrap();
    assert!(index.corpus.lock().unwrap().is_none());
    assert!(find(&index, &["harbor"], "배송").is_empty());
    index
        .forget(&ForgottenProject {
            project_id: "orchard".into(),
            generation: 1,
            source_ids: vec![],
        })
        .unwrap();
    assert!(index.corpus.lock().unwrap().is_none());
}

/// One question asks for every allowed project and then only for the found ones. Reading the corpus again each time was
/// almost all of the time of a search.
#[test]
fn a_narrower_scope_does_not_read_the_corpus_again_and_only_the_last_terms_stay() {
    let home = Home::new();
    let index = home.open();
    put(&index, &talk("orchard", "one", "결제"));
    put(&index, &talk("harbor", "two", "결제 배송"));
    let terms = |index: &SqliteTalkIndex| {
        let corpus = index.corpus.lock().unwrap();
        let corpus = corpus.as_ref().unwrap();
        // The second list has other words and is narrower, but the first corpus answers it.
        assert_eq!(corpus.allowed.len(), 2);
        corpus.terms.keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(find(&index, &["orchard", "harbor"], "결제").len(), 2);
    assert_eq!(terms(&index), ["결제"]);
    assert_eq!(find(&index, &["harbor"], "결제").len(), 1);
    assert_eq!(find(&index, &["harbor"], "배송").len(), 1);
    assert_eq!(terms(&index), ["배송"]);
    // A wider list is another corpus.
    index.clear(None).unwrap();
    put(&index, &talk("orchard", "one", "결제"));
    assert_eq!(find(&index, &["orchard"], "결제").len(), 1);
    assert_eq!(find(&index, &["orchard", "harbor"], "결제").len(), 1);
    assert_eq!(terms(&index), ["결제"]);
}

#[test]
fn cached_corpus_observes_other_connection_put_clear_and_forget() {
    let home = Home::new();
    let reader = home.open();
    let writer = home.open();
    put(&writer, &talk("orchard", "one", "결제"));
    assert_eq!(find(&reader, &["orchard"], "결제").len(), 1);
    put(&writer, &talk("orchard", "two", "결제"));
    assert_eq!(find(&reader, &["orchard"], "결제").len(), 2);
    writer.clear(Some("orchard")).unwrap();
    assert!(find(&reader, &["orchard"], "결제").is_empty());
    put(&writer, &talk("orchard", "three", "결제"));
    assert_eq!(find(&reader, &["orchard"], "결제").len(), 1);
    writer
        .forget(&ForgottenProject {
            project_id: "orchard".into(),
            generation: 1,
            source_ids: vec![],
        })
        .unwrap();
    assert!(find(&reader, &["orchard"], "결제").is_empty());
}

#[test]
fn cache_scope_is_a_set_and_forget_racing_with_find_cannot_restore_results() {
    let home = Home::new();
    let reader = std::sync::Arc::new(home.open());
    let writer = home.open();
    put(&writer, &talk("orchard", "one", "결제"));
    put(&writer, &talk("harbor", "two", "배송"));
    let before = find(
        reader.as_ref(),
        &["orchard", "harbor", "orchard"],
        "결제 배송",
    );
    assert_eq!(
        find(reader.as_ref(), &["harbor", "orchard"], "결제 배송"),
        before
    );
    assert_eq!(
        reader
            .corpus
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .allowed
            .len(),
        2
    );
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let other_reader = reader.clone();
    let other_barrier = barrier.clone();
    let pending = std::thread::spawn(move || {
        other_barrier.wait();
        find(other_reader.as_ref(), &["orchard", "harbor"], "결제 배송")
    });
    barrier.wait();
    writer
        .forget(&ForgottenProject {
            project_id: "orchard".into(),
            generation: 1,
            source_ids: vec![],
        })
        .unwrap();
    pending.join().unwrap();
    // Before the forget commits, either snapshot is valid. After completion only harbor remains.
    for _ in 0..5 {
        let after = find(reader.as_ref(), &["orchard", "harbor"], "결제 배송");
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].excerpt.project_id, "harbor");
    }
}

#[test]
fn rebuilt_index_replays_forget_without_deleting_fresh_equal_generation_sources() {
    let home = Home::new();
    {
        let index = home.open();
        put(&index, &talk("orchard", "old", "결제"));
        index
            .forget(&ForgottenProject {
                project_id: "orchard".into(),
                generation: 1,
                source_ids: vec!["codex:source-old".into()],
            })
            .unwrap();
    }
    std::fs::remove_file(home.file()).unwrap();
    let rebuilt = home.open();
    let mut fresh = talk("orchard", "fresh", "배송");
    fresh.generation = 1;
    put(&rebuilt, &fresh);
    let mut old_reassociated = talk("elsewhere", "old", "결제");
    old_reassociated.generation = 1;
    put(&rebuilt, &old_reassociated);
    // Authority replay can arrive after a fresh source's current-generation page.
    rebuilt
        .forget(&ForgottenProject {
            project_id: "orchard".into(),
            generation: 1,
            source_ids: vec!["codex:source-old".into()],
        })
        .unwrap();
    assert_eq!(find(&rebuilt, &["orchard"], "배송").len(), 1);
    assert!(find(&rebuilt, &["elsewhere"], "결제").is_empty());
    assert_eq!(
        rebuilt
            .checkpoint(fresh.provider, &fresh.source_id)
            .unwrap(),
        Some(checkpoint(&fresh))
    );
}

#[test]
fn pinned_reader_snapshot_precedes_writer_commit_then_cache_observes_clear() {
    use std::sync::mpsc::channel;
    use std::time::Duration;
    let home = Home::new();
    let reader = home.open();
    let writer = home.open();
    put(&writer, &talk("orchard", "one", "결제"));
    assert_eq!(find(&reader, &["orchard"], "결제").len(), 1);
    let (start, wait_start) = channel();
    let (staged, wait_staged) = channel();
    let pending = std::thread::spawn(move || {
        wait_start.recv().unwrap();
        writer
            .transact(TransactionBehavior::Immediate, |tx| {
                clear_rows(tx, None)?;
                staged.send(()).unwrap();
                // COMMIT cannot finish while reader's old snapshot holds its shared lock.
                Ok(())
            })
            .unwrap();
    });
    reader
        .transact(TransactionBehavior::Deferred, |tx| {
            start.send(()).unwrap();
            wait_staged.recv_timeout(Duration::from_secs(5)).unwrap();
            let cache = reader.corpus.lock().unwrap();
            let allowed = BTreeSet::from(["orchard".to_owned()]);
            let scoped = cache.as_ref().unwrap().only(&allowed);
            let request = query(&["orchard"], "결제");
            let shares = shares(&request.terms);
            assert_eq!(search(tx, &scoped, &request, &shares)?.len(), 1);
            Ok(())
        })
        .unwrap();
    pending.join().unwrap();
    // All post-commit checks use the real port, which must invalidate the old corpus.
    for _ in 0..5 {
        assert!(find(&reader, &["orchard"], "결제").is_empty());
    }
}
