use super::*;
use rand::{Rng, SeedableRng, rngs::StdRng};

fn contract() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../../../../../../../tests/fixtures/project_context_contract_v1.json"
    ))
    .unwrap()
}

#[test]
fn m1_qualified_source_identity_blocks_unindexed_and_reassociated_source() {
    let home = Home::new();
    let index = home.open();
    let value = contract();
    let mut record: IndexedTalk = serde_json::from_value(value["indexedTalk"].clone()).unwrap();
    let forgotten: ForgottenProject =
        serde_json::from_value(value["methods"]["forget"]["result"].clone()).unwrap();
    // Replay the authoritative marker into an empty (or rebuilt) derived index.
    index.forget(&forgotten).unwrap();
    record.generation = forgotten.generation;
    assert!(matches!(
        index.put(std::slice::from_ref(&record), &checkpoint(&record)),
        Err(StoreError::Stale)
    ));
    record.project_id = "reassociated".into();
    assert!(matches!(
        index.put(std::slice::from_ref(&record), &checkpoint(&record)),
        Err(StoreError::Stale)
    ));
    record.provider = TalkProvider::Claude;
    put(&index, &record);
    assert_eq!(
        index.source_ids("reassociated").unwrap(),
        vec!["claude:thread-example"]
    );
}

#[test]
fn forgetting_one_provider_does_not_poison_same_raw_source_in_another_provider() {
    let home = Home::new();
    let index = home.open();
    let codex = talk("orchard", "same", "결제");
    let mut claude = codex.clone();
    claude.project_id = "harbor".into();
    claude.provider = TalkProvider::Claude;
    put(&index, &codex);
    put(&index, &claude);
    assert_eq!(
        index.source_ids("orchard").unwrap(),
        vec!["codex:source-same"]
    );
    index
        .forget(&ForgottenProject {
            project_id: "orchard".into(),
            generation: 1,
            source_ids: vec![],
        })
        .unwrap();
    // The implicit IDs collected by forget must also be provider-qualified.
    put(&index, &claude);
    assert_eq!(find(&index, &["harbor"], "결제").len(), 1);
    let mut old = codex;
    old.project_id = "reassociated".into();
    old.generation = 1;
    assert!(matches!(
        index.put(std::slice::from_ref(&old), &checkpoint(&old)),
        Err(StoreError::Stale)
    ));
}

/// The first four letters of the words of these talks, if the file still has them.
fn beginnings_left<'a>(home: &Home, talks: &'a [IndexedTalk]) -> BTreeSet<&'a str> {
    let bytes = std::fs::read(home.file()).unwrap();
    let kept: BTreeSet<_> = bytes.windows(4).collect();
    let words = talks.iter().flat_map(|talk| talk.text.split(' '));
    let beginnings = words.map(|word| &word[..4]);
    beginnings
        .filter(|it| kept.contains(it.as_bytes()))
        .collect()
}

/// SQLite can keep a part of a deleted text: the border between two pages of the word list, and the empty part of a
/// page that was divided. Each step looks at a new state of the word list.
#[test]
fn no_part_of_a_forgotten_word_stays_in_the_file() {
    let home = Home::new();
    let index = home.open();
    let mut dice = StdRng::seed_from_u64(7);
    // The words of every project begin alike, so they are next to each other in the word list. The mark follows.
    let mut talks = |project: &str, mark: &str, turn: usize| -> Vec<_> {
        let letters = |dice: &mut StdRng, count| -> String {
            (0..count).map(|_| dice.gen_range('b'..='p')).collect()
        };
        let mut word = || {
            let begin = letters(&mut dice, 2);
            begin + mark + &letters(&mut dice, 5)
        };
        let line = |at| {
            let words: Vec<_> = (0..12).map(|_| word()).collect();
            let mut talk = talk(project, &format!("{turn}-{at}"), &words.join(" "));
            talk.source_id = format!("source-{project}-{turn}");
            talk
        };
        (0..10).map(line).collect()
    };
    for project in 0..5 {
        let (name, mark) = (format!("orchard-{project}"), format!("x{project}"));
        let mut forgotten = Vec::new();
        for turn in 0..8 {
            for (name, mark) in [("harbor", "qq"), (&name, &mark)] {
                let read = talks(name, mark, project * 10 + turn);
                index.put(&read, &checkpoint(&read[0])).unwrap();
                forgotten.extend(read.into_iter().filter(|it| it.project_id != "harbor"));
            }
        }
        // These were read again after they became longer.
        for talk in forgotten.iter_mut().step_by(3) {
            talk.text = format!("{0} {0}", talk.text);
            index
                .put(std::slice::from_ref(talk), &checkpoint(talk))
                .unwrap();
        }
        assert!(!beginnings_left(&home, &forgotten).is_empty());
        let marker = ForgottenProject {
            project_id: name,
            generation: 1,
            source_ids: vec![],
        };
        index.forget(&marker).unwrap();
        let left = beginnings_left(&home, &forgotten);
        assert!(left.is_empty(), "{project}: {left:?}");
    }
}

/// The program can stop after the talks are gone and before the file is written again.
#[test]
fn a_forget_that_stopped_is_finished_and_keeps_new_talks() {
    let home = Home::new();
    let index = home.open();
    put(&index, &talk("orchard", "old", "결제"));
    let forgotten = ForgottenProject {
        project_id: "orchard".into(),
        generation: 1,
        source_ids: vec![],
    };
    index.forget(&forgotten).unwrap();
    let finished = |tx: &Transaction<'_>| -> Result<Option<u64>> {
        let marker = "SELECT forgotten_generation FROM generations";
        Ok(tx.query_row(marker, [], |row| row.get(0))?)
    };
    let stop = |tx: &Transaction<'_>| -> Result<()> {
        tx.execute("UPDATE generations SET forgotten_generation=NULL", [])?;
        Ok(())
    };
    index
        .transact(TransactionBehavior::Immediate, stop)
        .unwrap();
    let mut fresh = talk("orchard", "fresh", "배송");
    fresh.generation = 1;
    put(&index, &fresh);
    index.forget(&forgotten).unwrap();
    assert_eq!(find(&index, &["orchard"], "배송").len(), 1);
    let read = index.transact(TransactionBehavior::Deferred, finished);
    assert_eq!(read.unwrap(), Some(1));
}
