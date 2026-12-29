use super::*;

#[test]
fn answer_number_is_the_committed_row_and_stale_or_secret_writes_are_atomic() {
    let home = Home::new();
    let store = home.open();
    let mut work = new_work("deciding");
    store.save(&mut work, WorkChange::default()).unwrap();
    let mut stale = work.clone();
    let first = store.say(&said("앞의 말")).unwrap();
    work.questions.clear();
    let mut speech = said("체험 소개 바로 아래");
    speech.work_id = Some(work.id.clone());
    let number = store.save_and_say(&mut work, &[], &speech).unwrap();
    assert_eq!(number, first + 1);
    assert_eq!(store.said(first).unwrap(), [Said { number, ..speech }]);
    assert!(store.work(&work.id).unwrap().unwrap().questions.is_empty());
    let before = everything(&store);

    assert!(matches!(
        store.save_and_say(&mut stale, &[], &said("늦은 선택")),
        Err(AkraWorkStoreError::Stale)
    ));
    let version = work.version;
    work.goal = "저장되지 않는 변경".into();
    assert!(matches!(
        store.save_and_say(&mut work, &[], &said("password: hunter2hunter2")),
        Err(AkraWorkStoreError::SecretInText)
    ));
    assert_eq!(work.version, version);
    assert_eq!(everything(&store), before);
    drop(store);
    assert_eq!(everything(&home.open()), before);
}

#[test]
fn a_numbered_answer_cannot_write_speech_for_another_work() {
    let home = Home::new();
    let store = home.open();
    let mut work = new_work("deciding");
    store.save(&mut work, WorkChange::default()).unwrap();
    let before = everything(&store);
    let mut speech = said("선택");
    speech.work_id = Some("another-work".into());
    assert!(store.save_and_say(&mut work, &[], &speech).is_err());
    assert_eq!(everything(&store), before);
}

#[test]
fn simultaneous_numbered_answers_on_the_same_version_return_only_the_winners_number() {
    let home = Home::new();
    let store = home.open();
    let mut work = new_work("deciding");
    store.save(&mut work, WorkChange::default()).unwrap();
    let previous = store.say(&said("앞의 말")).unwrap();
    drop(store);

    let start = Barrier::new(2);
    let write = |label: &str| {
        let store = home.open();
        let mut work = store.work("w-1").unwrap().unwrap();
        work.questions.clear();
        work.goal = label.into();
        let speech = said(label);
        start.wait(); // Both writers have read the same durable work version.
        let result = store.save_and_say(&mut work, &[], &speech);
        (work, result)
    };
    let (left, right) = std::thread::scope(|scope| {
        let left = scope.spawn(|| write("왼쪽 선택"));
        let right = scope.spawn(|| write("오른쪽 선택"));
        (left.join().unwrap(), right.join().unwrap())
    });
    let (winner, number, loser) = match (left, right) {
        ((winner, Ok(number)), (loser, Err(AkraWorkStoreError::Stale)))
        | ((loser, Err(AkraWorkStoreError::Stale)), (winner, Ok(number))) => {
            (winner, number, loser)
        }
        results => panic!("one version must commit exactly once: {results:?}"),
    };
    assert_eq!((winner.version, loser.version), (2, 1));
    assert_eq!(number, previous + 1);
    let reopened = home.open();
    assert_eq!(reopened.work("w-1").unwrap(), Some(winner.clone()));
    assert!(winner.questions.is_empty());
    assert_eq!(
        reopened.said(previous).unwrap(),
        [Said {
            number,
            ..said(&winner.goal)
        }]
    );
}
