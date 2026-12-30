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
