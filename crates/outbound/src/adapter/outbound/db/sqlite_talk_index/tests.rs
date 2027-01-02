use super::*;
use crate::domain::project_context::TalkSpeaker;
use std::path::PathBuf;

struct Home(PathBuf);
impl Home {
    fn new() -> Self {
        Self(
            crate::test_utils::platform_safe_temp_dir()
                .join(format!("talk-index-{:032x}", rand::random::<u128>())),
        )
    }
    fn open(&self) -> SqliteTalkIndex {
        SqliteTalkIndex::open(&self.0).unwrap()
    }
    fn file(&self) -> PathBuf {
        self.0.join("context/talk-index.sqlite")
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn talk(project: &str, id: &str, text: &str) -> IndexedTalk {
    IndexedTalk {
        project_id: project.into(),
        generation: 0,
        provider: TalkProvider::Codex,
        source_id: format!("source-{id}"),
        item_id: id.into(),
        speaker: TalkSpeaker::User,
        text: text.into(),
        source_version: Some("synthetic-v1".into()),
        seen_at: 100,
        said_at: None,
    }
}
fn checkpoint(talk: &IndexedTalk) -> TalkCheckpoint {
    TalkCheckpoint {
        project_id: talk.project_id.clone(),
        generation: talk.generation,
        provider: talk.provider,
        source_id: talk.source_id.clone(),
        cursor: Some("cursor-1".into()),
        complete: true,
    }
}
fn put(index: &dyn TalkIndexPort, talk: &IndexedTalk) {
    index
        .put(std::slice::from_ref(talk), &checkpoint(talk))
        .unwrap();
}
fn query(projects: &[&str], text: &str) -> TalkSearch {
    TalkSearch {
        allowed_projects: projects.iter().map(|value| (*value).into()).collect(),
        terms: vec![text.into()],
        meaning: None,
        talks: None,
        limit: 10,
        excerpt_chars: 400,
    }
}
fn find(index: &dyn TalkIndexPort, projects: &[&str], text: &str) -> Vec<TalkMatch> {
    index.find(&query(projects, text)).unwrap()
}

#[test]
fn tokenization_keeps_korean_bigrams_and_whole_lowercase_identifiers() {
    let actual: Vec<_> = tokens("결제완료 getGoalPullHistory item_id V2 2027 a 가 !")
        .into_iter()
        .map(|token| token.text)
        .collect();
    assert_eq!(
        actual,
        [
            "결제",
            "제완",
            "완료",
            "getgoalpullhistory",
            "item_id",
            "v2",
            "2027"
        ]
    );
}

#[test]
fn real_port_finds_two_letter_korean_english_numbers_and_mixed_text() {
    let home = Home::new();
    let index = home.open();
    put(
        &index,
        &talk(
            "orchard",
            "one",
            "결제완료 getGoalPullHistory item_id V2 2027",
        ),
    );
    for term in [
        "결제",
        "완료",
        "GETGOALPULLHISTORY",
        "item_id",
        "V2",
        "2027",
        "결제 item_id",
    ] {
        let found = find(&index, &["orchard"], term);
        assert_eq!(found.len(), 1, "{term}");
        assert!(found[0].score.is_finite() && found[0].score > 0.0);
    }
    assert!(find(&index, &["orchard"], "getGoal").is_empty());
    assert!(find(&index, &["orchard"], "item").is_empty());
    assert!(find(&index, &["orchard"], "a 가 !").is_empty());
    assert!(find(&index, &["orchard"], "\" OR NEAR:*").is_empty());
}

/// Fixed, invented records and queries. No real conversations, names or model calls.
/// The top-10 floor is 24/24 for these literal/expanded terms, not a real-world recall claim.
const RETRIEVAL_CASES: [(&str, &str); 24] = [
    (
        "결제 취소는 BillingService에서 승인한다",
        "결제 BillingService",
    ),
    ("배송 지연은 ParcelDelay로 기록한다", "배송 ParcelDelay"),
    ("각인 위치는 EngraveOffset으로 옮긴다", "각인 EngraveOffset"),
    ("환불 요청은 RefundQueue로 모은다", "환불 RefundQueue"),
    ("예약 중복은 SlotGuard로 막는다", "예약 SlotGuard"),
    ("로그 회전은 RotateLog에서 수행한다", "로그 RotateLog"),
    ("검색 결과는 SearchSlice로 자른다", "검색 SearchSlice"),
    ("알림 재시도는 NotifyRetry로 늦춘다", "알림 NotifyRetry"),
    ("권한 확인은 AccessScope가 맡는다", "권한 AccessScope"),
    ("백업 주기는 BackupCycle에 둔다", "백업 BackupCycle"),
    ("연결 해제는 LinkDetach로 처리한다", "연결 LinkDetach"),
    ("동기 상태는 SyncState로 표시한다", "동기 SyncState"),
    ("구독 해지는 PlanCancel로 요청한다", "구독 PlanCancel"),
    ("색상 선택은 ColorChoice로 보존한다", "색상 ColorChoice"),
    ("날짜 경계는 LocalDateEdge로 판단한다", "날짜 LocalDateEdge"),
    ("파일 잠금은 FileLease로 관리한다", "파일 FileLease"),
    ("대화 목록은 TalkCatalog로 읽는다", "대화 TalkCatalog"),
    ("문서 버전은 DocRevision으로 확인한다", "문서 DocRevision"),
    ("점수 계산은 RankMeasure로 수행한다", "점수 RankMeasure"),
    ("실험 묶음은 BatchProbe로 나눈다", "실험 BatchProbe"),
    (
        "payment_attempt_id는 결제 시도마다 달라진다",
        "PAYMENT_ATTEMPT_ID",
    ),
    ("WidgetCache는 503 오류 후 재생성한다", "widgetcache 503"),
    ("재고 부족은 StockShortage와 409로 답한다", "재고 409"),
    (
        "서버 배포 연도는 2027이고 ReleaseWave를 쓴다",
        "2027 ReleaseWave",
    ),
];

#[test]
fn synthetic_24_queries_keep_top_ten_recall_floor() {
    let home = Home::new();
    let index = home.open();
    for (number, (text, _)) in RETRIEVAL_CASES.iter().enumerate() {
        put(
            &index,
            &talk("orchard", &format!("answer-{number:02}"), text),
        );
        // Common Korean matches are not enough: there are >10 distractors per query.
        let common = text.split_whitespace().next().unwrap();
        for distractor in 0..12 {
            put(
                &index,
                &talk(
                    "orchard",
                    &format!("noise-{number}-{distractor}"),
                    &format!("{common} 일반 설명은 별도 항목이다"),
                ),
            );
        }
    }
    let hits = RETRIEVAL_CASES
        .iter()
        .enumerate()
        .filter(|(number, (_, terms))| {
            find(&index, &["orchard"], terms)
                .iter()
                .any(|matched| matched.excerpt.item_id == format!("answer-{number:02}"))
        })
        .count();
    assert_eq!(hits, 24, "synthetic top-10 recall floor: 24/24");
}

/// 낱말 하나가 한 번이다. 두 글자씩 나눈 수나 되풀이한 수만큼 커지지 않는다.
#[test]
fn a_long_or_repeated_word_counts_once_and_a_manner_of_speech_is_light() {
    let shares = shares(&["각인은 어떻게".into(), "각인은 SlotGuard에서".into()]);
    let expected = [
        ("각인", 0.5),
        ("떻게", 0.5),
        ("어떻", 0.5),
        ("에서", 1.0),
        ("인은", 0.5),
        ("slotguard", 1.0),
    ];
    let expected = expected.map(|(term, share)| (term.to_owned(), share));
    assert_eq!(shares, BTreeMap::from(expected));

    let home = Home::new();
    let index = home.open();
    // 한 대화에서 열 번 말한 각인보다, 다섯 대화에서 한 번씩 말한 어떻게가 흔하다.
    let texts = (0..10).map(|at| (0, at, "각인"));
    let texts = texts.chain((0..5).map(|at| (at + 1, 0, "어떻게")));
    for (source, item, text) in texts {
        let mut talk = talk("orchard", &format!("item-{item}"), text);
        talk.source_id = format!("source-{source}");
        put(&index, &talk);
    }
    let terms = ["각인".into(), "앱".into(), "어떻게".into(), "없는말".into()];
    let weights = index.weigh(&["orchard".into()], &terms).unwrap();
    let counts: Vec<_> = weights.iter().map(Vec::len).collect();
    assert_eq!(counts, [1, 0, 2, 2], "{weights:?}");
    assert!(weights[2].iter().all(|it| it.weight < weights[0][0].weight));
    assert!(weights[3].iter().all(|it| !it.in_talks) && weights[0][0].in_talks);
}

#[test]
fn excluded_documents_change_neither_ids_order_snippets_nor_numeric_scores() {
    let home = Home::new();
    let index = home.open();
    put(&index, &talk("allowed-a", "short", "결제 checkout"));
    put(
        &index,
        &talk(
            "allowed-b",
            "long",
            "결제 checkout 설명이 아주 길다 ".repeat(15).as_str(),
        ),
    );
    put(
        &index,
        &talk("allowed-a", "unrelated", "배송 지연 별도 설명"),
    );
    let before = find(&index, &["allowed-a", "allowed-b"], "결제 checkout");
    assert_eq!(before.len(), 2);
    let weigh = || {
        let allowed = ["allowed-a", "allowed-b"].map(String::from);
        index.weigh(&allowed, &["결제 checkout".into()]).unwrap()
    };
    let weights = weigh();
    for number in 0..30 {
        put(
            &index,
            &talk(
                "excluded",
                &format!("private-{number}"),
                &"결제 checkout 결제 checkout 결제 checkout ".repeat(number + 1),
            ),
        );
    }
    assert_eq!(
        find(&index, &["allowed-a", "allowed-b"], "결제 checkout"),
        before
    );
    assert_eq!(weigh(), weights);
    put(
        &index,
        &talk(
            "excluded",
            "private-0",
            &"unrelated vocabulary ".repeat(500),
        ),
    );
    assert_eq!(
        find(&index, &["allowed-a", "allowed-b"], "결제 checkout"),
        before
    );
    index.clear(Some("excluded")).unwrap();
    assert_eq!(
        find(&index, &["allowed-a", "allowed-b"], "결제 checkout"),
        before
    );
}

#[test]
fn empty_final_allow_list_is_deny_all_and_limit_is_after_filtering() {
    let home = Home::new();
    let index = home.open();
    put(
        &index,
        &talk("allowed", "answer", "결제 설명 ".repeat(30).as_str()),
    );
    for number in 0..20 {
        put(
            &index,
            &talk("excluded", &format!("noise-{number}"), "결제"),
        );
    }
    assert!(find(&index, &[], "결제").is_empty());
    assert!(find(&index, &["missing"], "결제").is_empty());
    let mut request = query(&["allowed", "allowed"], "결제");
    request.limit = 1;
    assert_eq!(index.find(&request).unwrap()[0].excerpt.item_id, "answer");
    request.limit = 0;
    assert!(index.find(&request).unwrap().is_empty());
}

#[test]
fn scores_are_finite_higher_is_better_and_rebuild_ties_are_stable_before_limit() {
    let home = Home::new();
    let index = home.open();
    for id in (0..15).rev() {
        put(&index, &talk("orchard", &format!("same-{id:02}"), "결제"));
    }
    let before = find(&index, &["orchard"], "결제");
    assert_eq!(before[0].excerpt.item_id, "same-00");
    assert_eq!(before[9].excerpt.item_id, "same-09");
    drop(index);
    std::fs::remove_file(home.file()).unwrap();
    let rebuilt = home.open();
    for id in 0..15 {
        put(&rebuilt, &talk("orchard", &format!("same-{id:02}"), "결제"));
    }
    assert_eq!(find(&rebuilt, &["orchard"], "결제"), before);
    put(
        &rebuilt,
        &talk(
            "orchard",
            "weak",
            &format!("결제 {}", "unrelated ".repeat(200)),
        ),
    );
    let scored = find(&rebuilt, &["orchard"], "결제");
    assert!(scored.windows(2).all(|pair| pair[0].score >= pair[1].score));
    assert!(
        scored
            .iter()
            .all(|matched| matched.score.is_finite() && matched.score > 0.0)
    );
    assert!(
        !scored
            .iter()
            .any(|matched| matched.excerpt.item_id == "weak")
    );
}

#[test]
fn excerpt_selects_densest_four_hundred_unicode_characters() {
    let home = Home::new();
    let index = home.open();
    let dense = "결제 checkout ".repeat(12);
    let text = format!("결제 {}{dense}{}", "나무🌲".repeat(250), "바다".repeat(250));
    put(&index, &talk("orchard", "answer", &text));
    let found = find(&index, &["orchard"], "결제 checkout");
    assert_eq!(found[0].excerpt.text.chars().count(), 400);
    assert!(found[0].excerpt.text.contains(&dense));
    let mut request = query(&["orchard"], "결제 checkout");
    request.excerpt_chars = 900;
    assert_eq!(
        index.find(&request).unwrap()[0]
            .excerpt
            .text
            .chars()
            .count(),
        400
    );
    request.excerpt_chars = 0;
    assert!(index.find(&request).unwrap()[0].excerpt.text.is_empty());
}

#[test]
fn put_is_idempotent_updates_fts_and_atomically_advances_checkpoint() {
    let home = Home::new();
    let index = home.open();
    let mut record = talk("orchard", "one", "결제");
    put(&index, &record);
    put(&index, &record);
    assert_eq!(find(&index, &["orchard"], "결제").len(), 1);
    record.text = "배송".into();
    record.speaker = TalkSpeaker::Agent;
    let mut next = checkpoint(&record);
    next.cursor = Some("cursor-2".into());
    index.put(std::slice::from_ref(&record), &next).unwrap();
    assert!(find(&index, &["orchard"], "결제").is_empty());
    assert_eq!(find(&index, &["orchard"], "배송").len(), 1);
    assert_eq!(
        index
            .checkpoint(record.provider, &record.source_id)
            .unwrap(),
        Some(next.clone())
    );
    let mut wrong = record.clone();
    wrong.generation += 1;
    record.text = "오염".into();
    let mut failed = next.clone();
    failed.cursor = Some("cursor-3".into());
    assert!(matches!(
        index.put(&[record.clone(), wrong], &failed),
        Err(StoreError::Stale)
    ));
    assert!(find(&index, &["orchard"], "오염").is_empty());
    assert_eq!(find(&index, &["orchard"], "배송").len(), 1);
    assert_eq!(
        index
            .checkpoint(record.provider, &record.source_id)
            .unwrap(),
        Some(next)
    );
}

#[test]
fn same_source_and_item_are_independent_between_providers_but_not_projects() {
    let home = Home::new();
    let index = home.open();
    let codex = talk("orchard", "same", "결제");
    let mut claude = codex.clone();
    claude.provider = TalkProvider::Claude;
    put(&index, &codex);
    put(&index, &claude);
    assert_eq!(find(&index, &["orchard"], "결제").len(), 2);
    let mut reassigned = codex.clone();
    reassigned.project_id = "other".into();
    assert!(matches!(
        index.put(&[reassigned.clone()], &checkpoint(&reassigned)),
        Err(StoreError::Stale)
    ));
}

#[test]
fn forget_survives_restart_and_cache_clear_and_rejects_late_sources() {
    let home = Home::new();
    let record = talk("orchard", "old", "결제");
    {
        let index = home.open();
        put(&index, &record);
        let forgotten = ForgottenProject {
            project_id: "orchard".into(),
            generation: 1,
            source_ids: vec!["codex:never-indexed".into()],
        };
        index.forget(&forgotten).unwrap();
        index.forget(&forgotten).unwrap();
        assert!(find(&index, &["orchard"], "결제").is_empty());
        assert!(index.source_ids("orchard").unwrap().is_empty());
        assert!(
            index
                .checkpoint(record.provider, &record.source_id)
                .unwrap()
                .is_none()
        );
        index.clear(None).unwrap();
    }
    let reopened = home.open();
    assert!(matches!(
        reopened.put(std::slice::from_ref(&record), &checkpoint(&record)),
        Err(StoreError::Stale)
    ));
    for source in [&record.source_id, &"never-indexed".to_string()] {
        let mut reused = talk("different", "reused", "결제");
        reused.generation = 1;
        reused.source_id = source.clone();
        assert!(matches!(
            reopened.put(&[reused.clone()], &checkpoint(&reused)),
            Err(StoreError::Stale)
        ));
    }
    let mut fresh = talk("orchard", "fresh", "배송");
    fresh.generation = 1;
    put(&reopened, &fresh);
    assert!(matches!(
        reopened.forget(&ForgottenProject {
            project_id: "orchard".into(),
            generation: 0,
            source_ids: vec![]
        }),
        Err(StoreError::Stale)
    ));
    assert_eq!(find(&reopened, &["orchard"], "배송").len(), 1);
}

#[test]
fn clear_resets_checkpoints_not_other_projects_or_authoritative_files() {
    let home = Home::new();
    let index = home.open();
    let first = talk("orchard", "first", "결제");
    let second = talk("harbor", "second", "배송");
    put(&index, &first);
    put(&index, &second);
    let sentinel = home.0.join("context/context.sqlite");
    std::fs::write(&sentinel, b"synthetic authoritative marker").unwrap();
    index.clear(Some("orchard")).unwrap();
    assert!(find(&index, &["orchard"], "결제").is_empty());
    assert!(
        index
            .checkpoint(first.provider, &first.source_id)
            .unwrap()
            .is_none()
    );
    assert_eq!(find(&index, &["harbor"], "배송").len(), 1);
    put(&index, &first);
    index.clear(None).unwrap();
    assert!(find(&index, &["orchard", "harbor"], "결제 배송").is_empty());
    assert_eq!(
        std::fs::read(sentinel).unwrap(),
        b"synthetic authoritative marker"
    );
}

#[test]
fn empty_batches_keep_progress_and_source_ids() {
    let home = Home::new();
    let index = home.open();
    let record = talk("orchard", "empty", "");
    let progress = checkpoint(&record);
    index.put(&[], &progress).unwrap();
    assert_eq!(
        index
            .checkpoint(record.provider, &record.source_id)
            .unwrap(),
        Some(progress)
    );
    assert_eq!(
        index.source_ids("orchard").unwrap(),
        vec![source_key(record.provider, &record.source_id)]
    );
}

#[test]
fn secrets_are_removed_before_database_and_metadata_secrets_reject_atomically() {
    let home = Home::new();
    let index = home.open();
    let secret = "ghp_abcdefghijklmnopqrstuvwxyz012345";
    let record = talk(
        "orchard",
        "one",
        &format!("결제 token={secret} Bearer abcdefgh12345678 배송"),
    );
    put(&index, &record);
    let found = find(&index, &["orchard"], "결제 배송");
    assert_eq!(found.len(), 1);
    assert!(!found[0].excerpt.text.contains(secret));
    assert!(find(&index, &["orchard"], secret).is_empty());
    let mut bad = talk("orchard", "two", "환불");
    bad.source_version = Some(secret.into());
    assert!(matches!(
        index.put(&[bad.clone()], &checkpoint(&bad)),
        Err(StoreError::SecretInText)
    ));
    assert!(
        index
            .checkpoint(bad.provider, &bad.source_id)
            .unwrap()
            .is_none()
    );
    for entry in std::fs::read_dir(home.0.join("context")).unwrap() {
        let bytes = std::fs::read(entry.unwrap().path()).unwrap();
        for value in [secret, "abcdefgh12345678"] {
            assert!(
                !bytes
                    .windows(value.len())
                    .any(|window| window == value.as_bytes())
            );
        }
    }
}

#[test]
fn rejected_forget_rolls_back_deleted_rows_and_generation() {
    let home = Home::new();
    let index = home.open();
    let record = talk("orchard", "one", "결제");
    put(&index, &record);
    let rejected = ForgottenProject {
        project_id: record.project_id.clone(),
        generation: 1,
        source_ids: vec![
            "valid-source".into(),
            "ghp_abcdefghijklmnopqrstuvwxyz012345".into(),
        ],
    };
    assert!(matches!(
        index.forget(&rejected),
        Err(StoreError::SecretInText)
    ));
    put(&index, &record);
    assert_eq!(find(&index, &["orchard"], "결제").len(), 1);
}

#[test]
fn independent_connections_share_forget_fence() {
    let home = Home::new();
    let writer = home.open();
    let forgetter = home.open();
    let record = talk("orchard", "one", "결제");
    put(&writer, &record);
    forgetter
        .forget(&ForgottenProject {
            project_id: "orchard".into(),
            generation: 1,
            source_ids: vec![],
        })
        .unwrap();
    assert!(matches!(
        writer.put(std::slice::from_ref(&record), &checkpoint(&record)),
        Err(StoreError::Stale)
    ));
    assert!(find(&writer, &["orchard"], "결제").is_empty());
}

/// 앞의 판이 만든 색인이다. 찾을 수 있는 글과 프로젝트의 배정은 남기고, 때를 채우려고 처음부터 한 번 더 읽는다.
#[test]
fn an_index_without_talk_dates_keeps_its_words_and_is_read_again() {
    let home = Home::new();
    let mut old = talk("orchard", "one", "결제는 카드로 한다");
    put(&home.open(), &old);
    let file = rusqlite::Connection::open(home.file()).unwrap();
    file.execute_batch("ALTER TABLE talks DROP COLUMN said_at; PRAGMA user_version=1;")
        .unwrap();
    drop(file);

    let index = home.open();
    assert_eq!(find(&index, &["orchard"], "결제")[0].excerpt.said_at, None);
    let read = index.checkpoint(old.provider, &old.source_id).unwrap();
    let again = TalkCheckpoint {
        cursor: None,
        ..checkpoint(&old)
    };
    assert_eq!(read, Some(again));
    old.said_at = Some(50);
    put(&index, &old);
    drop(index);
    let found = find(&home.open(), &["orchard"], "결제");
    assert_eq!(found.len(), 1);
    let excerpt = &found[0].excerpt;
    assert_eq!((excerpt.said_at, excerpt.seen_at), (Some(50), 100));
}

/// 같은 점수의 말이 상한보다 많으면 나중에 한 말이 남는다. 때를 모르는 말은 읽은 때로 본다.
#[test]
fn of_equally_good_words_the_latest_ones_are_within_the_limit() {
    let home = Home::new();
    let index = home.open();
    for at in 0..15 {
        let mut said = talk("orchard", &format!("{at:02}"), "결제는 카드로 한다");
        said.said_at = (at != 7).then_some(1_000 + at);
        said.seen_at = if at == 7 { 2_000 } else { 9_000 };
        put(&index, &said);
    }
    let found = find(&index, &["orchard"], "결제");
    let found: Vec<_> = found.iter().map(|it| it.excerpt.item_id.as_str()).collect();
    let latest = ["07", "14", "13", "12", "11", "10", "09", "08", "06", "05"];
    assert_eq!(found, latest);
}

#[test]
fn unknown_schema_version_is_not_repaired_or_rebuilt() {
    let home = Home::new();
    let index = home.open();
    index
        .transact(TransactionBehavior::Immediate, |tx| {
            tx.pragma_update(None, "user_version", 99)?;
            Ok(())
        })
        .unwrap();
    drop(index);
    assert!(SqliteTalkIndex::open(&home.0).is_err());
}

#[test]
fn retrying_applied_forget_does_not_delete_new_generation_talks() {
    let home = Home::new();
    let index = home.open();
    put(&index, &talk("orchard", "old", "결제"));
    let forgotten = ForgottenProject {
        project_id: "orchard".into(),
        generation: 1,
        source_ids: vec![],
    };
    index.forget(&forgotten).unwrap();
    let mut fresh = talk("orchard", "fresh", "배송");
    fresh.generation = 1;
    put(&index, &fresh);
    index.forget(&forgotten).unwrap();
    assert_eq!(find(&index, &["orchard"], "배송").len(), 1);
}

mod performance;

mod before;
mod cache;
mod forgetting;
mod talks;
mod vectors;

#[test]
fn all_checkpoints_are_the_same_as_each_one() {
    let home = Home::new();
    let index = home.open();
    assert!(index.checkpoints().unwrap().is_empty());
    let mut talks = [
        talk("orchard", "one", "결제"),
        talk("orchard", "one", "배송"),
        talk("harbor", "two", "환불"),
    ];
    talks[1].provider = TalkProvider::Claude;
    for talk in &talks {
        put(&index, talk);
    }
    let mut unread = checkpoint(&talk("harbor", "three", ""));
    (unread.cursor, unread.complete) = (None, false);
    index.put(&[], &unread).unwrap();

    let all = index.checkpoints().unwrap();
    assert_eq!(all.len(), 4);
    assert!(all.contains(&unread));
    for talk in &talks {
        assert!(all.contains(&checkpoint(talk)));
    }
    for one in &all {
        let read = index.checkpoint(one.provider, &one.source_id).unwrap();
        assert_eq!(read.as_ref(), Some(one));
    }
}

/// Windows does not let a person delete or replace the file while it is open.
#[cfg(unix)]
#[test]
fn a_deleted_or_replaced_file_is_an_error_and_not_an_empty_or_old_list() {
    for replaced in [false, true] {
        let home = Home::new();
        let index = home.open();
        put(&index, &talk("orchard", "one", "결제"));
        assert_eq!(index.checkpoints().unwrap().len(), 1);
        // The file changes after the first check: what was read is not given.
        let during = index.transact(TransactionBehavior::Deferred, |_| {
            std::fs::remove_file(home.file())?;
            if replaced {
                drop(home.open());
            }
            Ok(())
        });
        assert!(matches!(during, Err(StoreError::Storage(_))));
        assert!(matches!(index.checkpoints(), Err(StoreError::Storage(_))));
    }
}
