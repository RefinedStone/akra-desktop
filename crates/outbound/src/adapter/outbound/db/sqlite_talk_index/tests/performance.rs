//! Opt-in synthetic measurement; no timing threshold or user data.
use super::before::{Before, folder, questions, records};
use super::*;
use crate::application::port::outbound::talk_index_port::{
    TalkVectorPort, TalkVectors, TalkWindow,
};
use std::time::{Duration, Instant};

#[test]
#[ignore = "synthetic 1k/10k corpus measurement; run explicitly with --ignored --nocapture"]
fn scoped_fts_search_cost() {
    for size in [1_000, 10_000] {
        let home = Home::new();
        let index = home.open();
        let records: Vec<_> = (0..size)
            .map(|id| {
                let mut record = talk(
                    "synthetic",
                    &format!("item-{id:05}"),
                    &format!(
                        "결제 checkout 배송 기록 {id} {}",
                        "일반 설명과 설계 근거를 보존한다 ".repeat(20)
                    ),
                );
                record.source_id = "synthetic-source".into();
                record
            })
            .collect();
        let started = Instant::now();
        index.put(&records, &checkpoint(&records[0])).unwrap();
        let put_ms = started.elapsed().as_millis();
        let mut samples = Vec::new();
        for _ in 0..5 {
            let started = Instant::now();
            let found = find(&index, &["synthetic"], "결제 checkout");
            samples.push(started.elapsed().as_millis());
            assert_eq!(found.len(), 10);
        }
        println!(
            "synthetic_docs={size} chars_per_doc={} put_ms={put_ms} search_ms={samples:?}",
            records[0].text.chars().count()
        );
    }
}

/// The calls of one question, as in `project_context/find.rs`: weights, words, more words, and the words of the found
/// projects only.
fn ask(
    allowed: &[String],
    weigh: impl FnOnce(),
    mut find: impl FnMut(&[String], usize) -> Vec<String>,
) -> Duration {
    let started = Instant::now();
    weigh();
    find(allowed, 10);
    let found: BTreeSet<_> = find(allowed, 80).into_iter().collect();
    let candidates: Vec<_> = found.into_iter().take(2).collect();
    find(&candidates, 10);
    started.elapsed()
}

#[test]
#[ignore = "synthetic 44,890 lines measurement; run explicitly with --release --ignored --nocapture"]
fn a_question_to_forty_thousand_lines_cost() {
    const FOLDERS: usize = 101;
    let home = Home::new();
    let index = home.open();
    let records = records(384, 44_890, FOLDERS);
    for talk in &records {
        index.put(talk, &checkpoint(&talk[0])).unwrap();
    }
    let lengths = records.iter().flatten().map(|it| it.text.chars().count());
    println!(
        "lines={} chars={}",
        lengths.clone().count(),
        lengths.sum::<usize>()
    );
    let allowed: Vec<_> = (0..FOLDERS).filter(|at| *at != 7).map(folder).collect();
    let questions = &questions(FOLDERS)[..24];

    let now = |allowed: &[String], terms: &[String]| {
        let weigh = || drop(index.weigh(allowed, terms).unwrap());
        ask(allowed, weigh, |scope, limit| {
            let request = TalkSearch {
                allowed_projects: scope.to_vec(),
                terms: terms.to_vec(),
                meaning: None,
                talks: None,
                limit,
                excerpt_chars: 400,
            };
            let found = index.find(&request).unwrap().into_iter();
            found.map(|it| it.excerpt.project_id).collect()
        })
    };
    // One index was kept. The narrower scope took the place of the whole one, so each question read both again.
    let read = |scope: &[String]| {
        let read = |tx: &Transaction<'_>| Before::read(tx, scope);
        index.transact(TransactionBehavior::Deferred, read).unwrap()
    };
    let before = |allowed: &[String], terms: &[String]| {
        let started = Instant::now();
        let whole = read(allowed);
        let reading = started.elapsed();
        let weigh = || drop(whole.weigh(terms).unwrap());
        reading
            + ask(allowed, weigh, |scope, limit| {
                let narrow = (scope.len() < allowed.len()).then(|| read(scope));
                let index = narrow.as_ref().unwrap_or(&whole);
                let found = index.find(terms, limit).unwrap().into_iter();
                found.map(|(address, _)| address.0.clone()).collect()
            })
    };
    let report = |label: &str, mut times: Vec<Duration>| {
        times.sort_unstable();
        let (median, slowest) = (times[times.len() / 2], times[times.len() - 1]);
        println!("{label}: median {median:?}, slowest {slowest:?}");
    };
    // Most of the words are locked here, but the terms in the file are still those of every project.
    let one = [records[0][0].project_id.clone()];
    let lines = records
        .iter()
        .flatten()
        .filter(|it| it.project_id == one[0]);
    println!("one project has {} lines", lines.count());
    // Both ways take turns, so that a busy computer slows both.
    for (label, allowed) in [("all but one", &allowed[..]), ("one project", &one)] {
        let (mut old, mut warm, mut written) = (Vec::new(), Vec::new(), Vec::new());
        now(allowed, &questions[23]);
        for terms in questions {
            old.push(before(allowed, terms));
            warm.push(now(allowed, terms));
        }
        for terms in questions {
            let line = &records[0][..1];
            index.put(line, &checkpoint(&line[0])).unwrap();
            written.push(now(allowed, terms));
        }
        report(&format!("{label}: before"), old);
        report(&format!("{label}: now"), warm);
        report(&format!("{label}: now, each after a write"), written);
    }
}

#[test]
#[ignore = "synthetic 44,890 lines measurement; run explicitly with --release --ignored --nocapture"]
fn forgetting_cost() {
    let home = Home::new();
    let index = home.open();
    for talk in records(384, 44_890, 101) {
        index.put(&talk, &checkpoint(&talk[0])).unwrap();
    }
    loop {
        let talks = index.without_vectors(1_000).unwrap();
        if talks.is_empty() {
            break;
        }
        let vectors = talks.into_iter().map(|talk| TalkVectors {
            windows: (0..talk.text.chars().count().max(1))
                .step_by(400)
                .map(|start| TalkWindow {
                    start,
                    vector: (0..384).map(|_| rand::random::<f32>() - 0.5).collect(),
                })
                .collect(),
            talk,
        });
        index.put_vectors(&vectors.collect::<Vec<_>>()).unwrap();
    }
    for project in 0..4 {
        let size = std::fs::metadata(home.file()).unwrap().len();
        let marker = ForgottenProject {
            project_id: folder(project),
            generation: 1,
            source_ids: vec![],
        };
        let started = Instant::now();
        index.forget(&marker).unwrap();
        println!("bytes={size} forget={:?}", started.elapsed());
    }
}

#[test]
#[ignore = "synthetic 504-talk measurement; run explicitly with --ignored --nocapture"]
fn checkpoint_read_cost() {
    let home = Home::new();
    let index = home.open();
    let talks: Vec<_> = (0..504)
        .map(|at| talk("synthetic", &format!("item-{at:03}"), "결제"))
        .collect();
    for talk in &talks {
        put(&index, talk);
    }
    for _ in 0..3 {
        let started = Instant::now();
        for talk in &talks {
            let read = index.checkpoint(talk.provider, &talk.source_id).unwrap();
            assert!(read.is_some());
        }
        let each = started.elapsed();
        let started = Instant::now();
        assert_eq!(index.checkpoints().unwrap().len(), talks.len());
        println!(
            "talks={} each={each:?} all={:?}",
            talks.len(),
            started.elapsed()
        );
    }
}
