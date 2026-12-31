use super::*;
use crate::application::port::outbound::talk_index_port::{
    TalkKey, TalkText, TalkVectorPort, TalkVectors, TalkWindow,
};

const CARD: [f32; 3] = [1.0, 0.0, 0.0];
const SHIP: [f32; 3] = [0.0, 1.0, 0.0];
const NOTHING: [f32; 3] = [0.0, 0.0, 1.0];

/// An invented model. It knows that some different words have the same meaning.
fn vector(text: &str) -> Vec<f32> {
    let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
    let of = |yes, vector: [f32; 3]| vector.map(|it| if yes { it } else { 0.0 });
    let parts = [
        of(has(&["결제", "카드", "지불"]), CARD),
        of(has(&["배송", "택배"]), SHIP),
        NOTHING.map(|it| it * 0.1),
    ];
    (0..3)
        .map(|at| parts.iter().map(|it| it[at]).sum())
        .collect()
}

fn vectors(talk: &TalkText) -> TalkVectors {
    let all: Vec<_> = talk.text.chars().collect();
    let windows = all.chunks(400).enumerate().map(|(at, part)| TalkWindow {
        start: at * 400,
        vector: vector(&part.iter().collect::<String>()),
    });
    TalkVectors {
        windows: windows.collect(),
        talk: talk.clone(),
    }
}

fn fill(index: &SqliteTalkIndex) {
    let talks = index.without_vectors(1_000).unwrap();
    index
        .put_vectors(&talks.iter().map(vectors).collect::<Vec<_>>())
        .unwrap();
    assert!(index.without_vectors(1).unwrap().is_empty());
}

fn ask(index: &SqliteTalkIndex, projects: &[&str], terms: &str, question: &str) -> Vec<TalkMatch> {
    let request = TalkSearch {
        meaning: Some(vector(question)),
        ..query(projects, terms)
    };
    index.find(&request).unwrap()
}

fn items(found: &[TalkMatch]) -> Vec<&str> {
    found.iter().map(|it| it.excerpt.item_id.as_str()).collect()
}

fn count(home: &Home) -> i64 {
    let file = rusqlite::Connection::open(home.file()).unwrap();
    file.query_row("SELECT count(*) FROM talk_vectors", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn other_words_with_the_same_meaning_are_found_and_both_ranks_count() {
    let home = Home::new();
    let index = home.open();
    put(&index, &talk("orchard", "letters", "왜 그랬는지 모른다"));
    put(&index, &talk("orchard", "meaning", "지불은 나중에 한다"));
    put(&index, &talk("orchard", "both", "카드로 하는 까닭: 왜"));
    put(&index, &talk("orchard", "neither", "배송은 배로 한다"));
    fill(&index);
    let by_letters = find(&index, &["orchard"], "그랬는지 까닭");
    let mut by_letters = items(&by_letters);
    by_letters.sort_unstable();
    assert_eq!(by_letters, ["both", "letters"]);

    let found = ask(
        &index,
        &["orchard"],
        "그랬는지 까닭",
        "결제는 왜 카드로 했지",
    );
    assert_eq!(items(&found)[0], "both");
    // The far message has a rank too, but the last one.
    let mut others = items(&found)[1..].to_vec();
    assert_eq!(others.pop(), Some("neither"));
    others.sort_unstable();
    assert_eq!(others, ["letters", "meaning"]);
    let share = |rank: f64| 1.0 / (60.0 + rank);
    let highest = share(1.0) + share(1.0);
    assert!(found[0].score <= highest && found[0].score > share(1.0) + share(4.0));
}

#[test]
fn a_message_that_the_meaning_found_shows_its_nearest_window() {
    let home = Home::new();
    let index = home.open();
    let far = "가나다라 ".repeat(100);
    let text = format!(
        "{}지불은 나중에 한다",
        &far.chars().take(400).collect::<String>()
    );
    put(&index, &talk("orchard", "long", &text));
    fill(&index);
    let found = ask(&index, &["orchard"], "없는말", "카드");
    assert_eq!(found[0].excerpt.text, "지불은 나중에 한다");
    // The letters ranked it as high as the meaning did: the excerpt has the words of the question.
    let found = ask(&index, &["orchard"], "가나다라", "카드");
    assert!(found[0].excerpt.text.starts_with("가나다라"));
}

/// The product has no model yet, or its model did not finish.
#[test]
fn without_a_question_vector_or_enough_vectors_the_letters_alone_answer() {
    let home = Home::new();
    let index = home.open();
    for at in 0..20 {
        let text = format!("결제 설명 {}", "길다 ".repeat(at));
        put(&index, &talk("orchard", &format!("{at:02}"), &text));
    }
    put(&index, &talk("orchard", "meaning", "지불은 나중에 한다"));
    let letters = find(&index, &["orchard"], "결제 설명");
    assert_eq!(ask(&index, &["orchard"], "결제 설명", "카드"), letters);
    let talks = index.without_vectors(18).unwrap();
    index
        .put_vectors(&talks.iter().map(vectors).collect::<Vec<_>>())
        .unwrap();
    assert_eq!(ask(&index, &["orchard"], "결제 설명", "카드"), letters);
    fill(&index);
    assert_ne!(ask(&index, &["orchard"], "결제 설명", "카드"), letters);
    assert_eq!(find(&index, &["orchard"], "결제 설명"), letters);
    // A vector of another model says nothing about these.
    let request = TalkSearch {
        meaning: Some(vec![1.0; 4]),
        ..query(&["orchard"], "결제 설명")
    };
    assert_eq!(index.find(&request).unwrap(), letters);
}

#[test]
fn a_locked_project_changes_neither_the_ranks_nor_the_scores_of_the_meaning() {
    let home = Home::new();
    let index = home.open();
    for (at, text) in ["지불은 나중에 한다", "결제 화면", "배송은 배로 한다"]
        .iter()
        .enumerate()
    {
        put(&index, &talk("orchard", &format!("open-{at}"), text));
    }
    fill(&index);
    let before = ask(&index, &["orchard"], "화면", "카드");
    assert_eq!(before.len(), 3);
    for at in 0..150 {
        let text = "카드 결제 지불 화면";
        put(&index, &talk("locked", &format!("private-{at}"), text));
    }
    // Vectors that are not made yet for a locked project do not turn the meaning off, and made ones do not rank.
    assert_eq!(ask(&index, &["orchard"], "화면", "카드"), before);
    fill(&index);
    assert_eq!(ask(&index, &["orchard"], "화면", "카드"), before);
    // The same words again after a lock: the wider corpus is still in memory.
    let all = ask(&index, &["orchard", "locked"], "화면", "카드");
    assert!(all.iter().all(|it| it.excerpt.project_id == "locked"));
    assert_eq!(ask(&index, &["orchard"], "화면", "카드"), before);
    assert!(ask(&index, &[], "화면", "카드").is_empty());
}

/// The corpus of a wide search stays in memory for the next, narrower one.
#[test]
fn projects_outside_the_scope_do_not_switch_the_meaning_on_or_off() {
    let home = Home::new();
    let index = home.open();
    for at in 0..20 {
        put(&index, &talk("full", &format!("full-{at}"), "배송 지불"));
    }
    fill(&index);
    put(&index, &talk("small", "small", "배송 지불"));
    put(&index, &talk("empty", "empty-0", "배송 지불"));
    for at in 1..20 {
        put(&index, &talk("empty", &format!("empty-{at}"), "배송 지불"));
    }
    let found = |index: &SqliteTalkIndex, projects: &[&str]| {
        let found = ask(index, projects, "배송", "카드");
        (found.len(), found[0].score.to_bits())
    };
    // Each row: the wide search before, and the narrow search after it.
    for (wide, narrow) in [(["full", "empty"], "full"), (["full", "small"], "small")] {
        let fresh = found(&home.open(), &[narrow]);
        let index = home.open();
        found(&index, &wide);
        assert_eq!(
            found(&index, &[narrow]),
            fresh,
            "{narrow} after the meaning"
        );
        // The letters did not read the vectors, and the narrow search reads only its own.
        let index = home.open();
        find(&index, &wide, "배송");
        assert_eq!(
            found(&index, &[narrow]),
            fresh,
            "{narrow} after the letters"
        );
        let corpus = index.corpus.lock().unwrap();
        let read = &corpus.as_ref().unwrap().allowed;
        assert_eq!(read.iter().collect::<Vec<_>>(), [narrow]);
    }
}

/// The wider search asks again inside the talks that it found.
#[test]
fn the_meaning_ranks_and_counts_only_the_given_talks() {
    let home = Home::new();
    let index = home.open();
    put(&index, &talk("orchard", "given", "지불은 나중에 한다"));
    put(&index, &talk("orchard", "other", "지불은 카드로 한다"));
    put(&index, &talk("harbor", "far", "지불은 카드로 한다"));
    fill(&index);
    let among = |talks: &[&str]| {
        let talks = talks.iter().map(|id| TalkKey {
            provider: TalkProvider::Codex,
            source_id: format!("source-{id}"),
        });
        let request = TalkSearch {
            talks: Some(talks.collect()),
            meaning: Some(vector("결제")),
            ..query(&["orchard"], "돈")
        };
        index.find(&request).unwrap()
    };
    assert_eq!(items(&among(&["given", "far"])), ["given"]);
    // Too few messages of the orchard have a vector now, but all of this talk do.
    for at in 0..8 {
        put(&index, &talk("orchard", &format!("new-{at}"), "배송"));
    }
    assert_eq!(items(&among(&["given"])), ["given"]);
    assert!(among(&["given", "new-0"]).is_empty());
}

#[test]
fn a_question_without_a_word_or_without_a_direction_is_not_an_error() {
    let home = Home::new();
    let index = home.open();
    put(&index, &talk("orchard", "pay", "지불은 나중에 한다"));
    put(&index, &talk("orchard", "ship", "배송은 배로 한다"));
    fill(&index);
    // One Korean letter is not a word of the index.
    assert!(find(&index, &["orchard"], "돈").is_empty());
    assert_eq!(
        items(&ask(&index, &["orchard"], "돈", "카드")),
        ["pay", "ship"]
    );
    let letters = find(&index, &["orchard"], "배로");
    assert_eq!(items(&letters), ["ship"]);
    for wrong in [vec![], vec![1.0; 2], vec![0.0; 3], vec![f32::NAN, 1.0, 0.0]] {
        let request = TalkSearch {
            meaning: Some(wrong),
            ..query(&["orchard"], "배로")
        };
        assert_eq!(index.find(&request).unwrap(), letters);
    }
}

/// The vectors come in a mixed order, as after changes of old messages.
#[test]
fn the_file_keeps_no_part_of_a_deleted_vector() {
    let home = Home::new();
    let index = home.open();
    for at in 0..900 {
        let project = ["kept", "gone", "kept"][at % 3];
        put(
            &index,
            &talk(project, &format!("message-{at}"), "결제 카드"),
        );
    }
    let mut talks = index.without_vectors(1_000).unwrap();
    talks.sort_by_key(|it| it.id * 7_919 % 900);
    let window = |start| TalkWindow {
        start,
        vector: (0..384).map(|_| rand::random::<f32>() - 0.5).collect(),
    };
    for some in talks.chunks(16) {
        let vectors = some.iter().map(|talk| TalkVectors {
            talk: talk.clone(),
            windows: vec![window(0), window(400)],
        });
        index.put_vectors(&vectors.collect::<Vec<_>>()).unwrap();
    }
    let parts: Vec<Vec<u8>> = {
        let file = rusqlite::Connection::open(home.file()).unwrap();
        let mut select = file
            .prepare(
                "SELECT substr(vector,101,64) FROM talk_vectors JOIN talks ON talks.id=talk_id
                 WHERE project_id='gone'",
            )
            .unwrap();
        let rows = select.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    assert_eq!(parts.len(), 600);
    let forgotten = ForgottenProject {
        project_id: "gone".into(),
        generation: 1,
        source_ids: vec![],
    };
    index.forget(&forgotten).unwrap();
    drop(index);
    let bytes = std::fs::read(home.file()).unwrap();
    let places: std::collections::HashSet<_> = bytes.windows(64).collect();
    assert!(parts.iter().all(|it| !places.contains(it.as_slice())));
    assert_eq!(count(&home), 1_200);
}

#[test]
fn vectors_that_cannot_be_read_leave_the_letters() {
    let home = Home::new();
    let index = home.open();
    put(&index, &talk("orchard", "pay", "지불은 나중에 한다"));
    put(&index, &talk("orchard", "ship", "배송은 배로 한다"));
    fill(&index);
    let letters = find(&index, &["orchard"], "배로");
    assert_ne!(ask(&index, &["orchard"], "배로", "카드"), letters);
    // The vectors of another model, and then a table of another shape.
    for sql in [
        "UPDATE talk_vectors SET vector=x'0101' WHERE talk_id=1",
        "ALTER TABLE talk_vectors RENAME COLUMN vector TO other",
    ] {
        let file = rusqlite::Connection::open(home.file()).unwrap();
        file.execute_batch(sql).unwrap();
        assert_eq!(ask(&index, &["orchard"], "배로", "카드"), letters, "{sql}");
    }
}

#[test]
fn a_deleted_changed_or_forgotten_message_loses_its_vectors() {
    let home = Home::new();
    let index = home.open();
    for (project, id) in [
        ("orchard", "one"),
        ("orchard", "two"),
        ("harbor", "three"),
        ("cabin", "four"),
    ] {
        put(&index, &talk(project, id, &format!("지불은 {id}")));
    }
    fill(&index);
    assert_eq!(count(&home), 4);
    // The same words keep their vector, and changed words do not.
    put(&index, &talk("orchard", "one", "지불은 one"));
    assert_eq!(count(&home), 4);
    put(&index, &talk("orchard", "one", "배송은 one"));
    assert_eq!(count(&home), 3);
    let left = index.without_vectors(10).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].text, "배송은 one");
    index.clear(Some("harbor")).unwrap();
    assert_eq!(count(&home), 2);
    let forgotten = ForgottenProject {
        project_id: "orchard".into(),
        generation: 1,
        source_ids: vec![],
    };
    index.forget(&forgotten).unwrap();
    assert_eq!(count(&home), 1);
    let found = ask(&index, &["orchard", "harbor", "cabin"], "없는말", "카드");
    assert_eq!(items(&found), ["four"]);
    index.clear(None).unwrap();
    assert_eq!(count(&home), 0);
}

/// A question of the new model must not be compared with a vector of the old one, also after a restart.
#[test]
fn the_vectors_of_another_model_are_deleted_and_the_messages_stay() {
    let home = Home::new();
    let index = home.open();
    index.keep_vectors_of("one").unwrap();
    put(&index, &talk("harbor", "short", "배송은 배로 한다"));
    fill(&index);
    index.keep_vectors_of("one").unwrap();
    assert_eq!(
        items(&ask(&index, &["harbor"], "없는말", "택배")),
        ["short"]
    );
    drop(index);
    let index = home.open();
    index.keep_vectors_of("one").unwrap();
    assert_eq!(count(&home), 1);
    index.keep_vectors_of("two").unwrap();
    assert_eq!((index.count_vectors().unwrap(), count(&home)), ((0, 1), 0));
    assert!(ask(&index, &["harbor"], "없는말", "택배").is_empty());
    fill(&index);
    index.keep_vectors_of("two").unwrap();
    assert_eq!(
        items(&ask(&index, &["harbor"], "없는말", "택배")),
        ["short"]
    );
}

/// The status and the collecting thread both see the old model. The later one must not delete what the first one made.
#[test]
fn a_late_look_at_the_model_does_not_delete_the_new_vectors() {
    let home = Home::new();
    let index = home.open();
    put(&index, &talk("harbor", "short", "배송은 배로 한다"));
    for round in 0..40 {
        let mark = format!("model {round}");
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    start.wait();
                    index.keep_vectors_of(&mark).unwrap();
                });
            }
            start.wait();
            index.keep_vectors_of(&mark).unwrap();
            let talks = index.without_vectors(1).unwrap();
            index.put_vectors(&[vectors(&talks[0])]).unwrap();
        });
        assert_eq!(index.count_vectors().unwrap(), (1, 1), "{mark}");
    }
}

#[test]
fn the_vectors_are_counted_by_message_and_can_all_be_deleted() {
    let home = Home::new();
    let index = home.open();
    assert_eq!(index.count_vectors().unwrap(), (0, 0));
    put(&index, &talk("orchard", "long", &"지불은 ".repeat(200)));
    put(&index, &talk("harbor", "short", "배송은 배로 한다"));
    let newest = index.without_vectors(1).unwrap();
    index.put_vectors(&[vectors(&newest[0])]).unwrap();
    assert_eq!(index.count_vectors().unwrap(), (1, 2));
    fill(&index);
    assert!(count(&home) > 2);
    assert_eq!(index.count_vectors().unwrap(), (2, 2));
    assert_eq!(
        items(&ask(&index, &["harbor"], "없는말", "택배")),
        ["short"]
    );
    index.clear_vectors().unwrap();
    assert_eq!((index.count_vectors().unwrap(), count(&home)), ((0, 2), 0));
    // The question after it does not use the vectors that were in the memory.
    assert!(ask(&index, &["harbor"], "없는말", "택배").is_empty());
}

/// The model reads a message, and the message is forgotten before its vector is written. SQLite can give its id to the
/// next message.
#[test]
fn a_late_vector_does_not_go_to_another_message_with_the_same_id() {
    let home = Home::new();
    let index = home.open();
    put(&index, &talk("orchard", "one", "지불은 나중에 한다"));
    let late: Vec<_> = index
        .without_vectors(1)
        .unwrap()
        .iter()
        .map(vectors)
        .collect();
    index.clear(Some("orchard")).unwrap();
    put(&index, &talk("harbor", "two", "배송은 배로 한다"));
    assert_eq!(index.without_vectors(1).unwrap()[0].id, late[0].talk.id);
    index.put_vectors(&late).unwrap();
    assert_eq!(count(&home), 0);
}

#[test]
fn the_model_never_reads_a_secret() {
    let home = Home::new();
    let index = home.open();
    let secret = "ghp_abcdefghijklmnopqrstuvwxyz012345";
    put(
        &index,
        &talk("orchard", "one", &format!("결제 token={secret} 배송")),
    );
    let talks = index.without_vectors(10).unwrap();
    assert!(talks[0].text.contains("결제") && !talks[0].text.contains(secret));
}

/// These are the statements of the Akra before the vectors. It opens the file because the version is the same, and its
/// deletion and its change also take the vectors away.
#[test]
fn an_older_akra_still_opens_the_file_and_its_deletions_take_the_vectors() {
    let home = Home::new();
    let index = home.open();
    put(&index, &talk("orchard", "one", "지불은 나중에 한다"));
    put(&index, &talk("harbor", "two", "카드로 한다"));
    fill(&index);
    drop(index);
    let old = rusqlite::Connection::open(home.file()).unwrap();
    let version: i64 = old
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 2);
    old.query_row(
        "INSERT INTO talks(project_id,generation,provider,source_id,item_id,text,source_version,seen_at,said_at)
         VALUES ('orchard',0,'codex','source-one','one','바꾼 말',NULL,1,NULL)
         ON CONFLICT(provider,source_id,item_id) DO UPDATE SET text=excluded.text RETURNING id",
        [],
        |row| row.get::<_, i64>(0),
    )
    .unwrap();
    assert_eq!(count(&home), 1);
    old.execute(
        "DELETE FROM talks WHERE 'harbor' IS NULL OR project_id='harbor'",
        [],
    )
    .unwrap();
    assert_eq!(count(&home), 0);
}

/// A file of the Akra before the vectors: the words and the progress stay, and nothing is read again.
#[test]
fn an_older_file_gets_the_place_for_vectors_without_reading_again() {
    let home = Home::new();
    let record = talk("orchard", "one", "결제는 카드로 한다");
    put(&home.open(), &record);
    let file = rusqlite::Connection::open(home.file()).unwrap();
    file.execute_batch(
        "DROP TRIGGER talk_vectors_delete; DROP TRIGGER talk_vectors_change; DROP TABLE talk_vectors;",
    )
    .unwrap();
    drop(file);
    let index = home.open();
    let read = index
        .checkpoint(record.provider, &record.source_id)
        .unwrap();
    assert_eq!(read, Some(checkpoint(&record)));
    assert_eq!(find(&index, &["orchard"], "결제").len(), 1);
    fill(&index);
    assert_eq!(count(&home), 1);
}
