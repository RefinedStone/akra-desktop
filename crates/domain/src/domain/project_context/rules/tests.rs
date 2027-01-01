use super::*;
use crate::domain::project_context::{SourceKind, TalkProvider};

#[test]
fn a_statement_has_both_edges_even_at_a_decimal_or_a_line_break() {
    for (source, quote, complete) in [
        ("보증금은 3.5만원이다.", "보증금은 3", false),
        ("보증금은 3.5만원이다.", "보증금은 3.", false),
        ("보증금은 3.5만원이다.", "5만원이다.", false),
        ("보증금은 3.5만원이다.", "보증금은 3.5만원이다", true),
        ("12월에는 받지 않는다.", "받지 않는다.", false),
        ("계약하면 받는다.", "받는다.", false),
        ("계약하면 받는다. 다음 날 보낸다.", "다음 날 보낸다.", true),
        ("배송\r\n  받는다.\r\n끝", "받는다", true),
        ("완료。返金する。", "返金する。", true),
        (" ", "", false),
    ] {
        assert_eq!(
            contains_statement(source, quote),
            complete,
            "{source} / {quote}"
        );
    }
}

fn project(id: &str, locked: bool) -> Project {
    Project {
        id: id.into(),
        name: format!("별숲-{id}"),
        aliases: vec![format!("달빛-{id}")],
        places: vec![],
        locked,
        generation: 1,
    }
}

fn piece(project: &str, text: &str) -> Piece {
    Piece {
        id: format!("piece-{text}"),
        project_id: project.into(),
        kind: PieceKind::Fact,
        ask: None,
        text: text.into(),
        source_kind: SourceKind::Talk,
        source_ref: "story/item".into(),
        source_version: None,
        seen_at: 100,
        said_at: None,
        author: PieceAuthor::Bot {
            work_id: "test-work".into(),
        },
        covered_by: None,
        pinned: false,
    }
}

fn excerpt(project: &str, text: &str) -> TalkExcerpt {
    TalkExcerpt {
        project_id: project.into(),
        provider: TalkProvider::Codex,
        source_id: "story".into(),
        item_id: "item".into(),
        text: text.into(),
        source_version: None,
        seen_at: 100,
        said_at: None,
    }
}

fn ids(ranked: &RankedProjects) -> Vec<&str> {
    ranked
        .candidates()
        .iter()
        .map(|p| p.project_id.as_str())
        .collect()
}

#[test]
fn a_folder_has_a_project_only_when_exactly_one_project_is_at_it() {
    let at = |id: &str, path: &str| Project {
        places: vec![ProjectPlace::Folder { path: path.into() }],
        ..project(id, true)
    };
    let found = |projects: &[Project], folders: &[&str]| {
        project_at(projects, folders).map(|project| project.id.clone())
    };
    let one = [at("a", "/work/a"), at("b", "/work/b"), at("none", "")];
    assert_eq!(found(&one, &["/work/a"]).as_deref(), Some("a"));
    assert_eq!(found(&one, &["", "/work/b"]).as_deref(), Some("b"));
    assert_eq!(found(&one, &["/work/a/docs"]), None);
    assert_eq!(found(&one, &["/work"]), None);
    assert_eq!(found(&one, &[""]), None);
    assert_eq!(found(&one, &["/work/a", "/work/b"]), None);
    let two = [at("a", "/work/a"), at("b", "/work/a")];
    assert_eq!(found(&two, &["/work/a"]), None);
    if cfg!(windows) {
        let listed = [at("a", r"C:\work\a")];
        assert_eq!(found(&listed, &["c:/work/a"]).as_deref(), Some("a"));
        assert_eq!(found(&listed, &["D:/work/a"]), None);
    }
}

#[test]
fn grants_add_to_open_and_current_projects_for_one_request_only() {
    let all = [project("a", false), project("b", true), project("c", true)];
    let local = may_lend(&all, Some("b"), &[]);
    assert_eq!(local.ids(), ["a", "b"]);
    assert!(local.has_locked);
    assert!(!local.contains("c"));
    let with_grant = may_lend(&all, Some("b"), &["c".into(), "c".into(), "unknown".into()]);
    assert_eq!(with_grant.ids(), ["a", "b", "c"]);
    assert!(!with_grant.has_locked);
    assert_eq!(may_lend(&all, None, &[]).ids(), ["a"]);
    assert_eq!(
        may_lend(&all, Some("unknown"), &["b".into()]).ids(),
        ["a", "b"]
    );
}

#[test]
fn denied_names_aliases_scores_and_text_never_enter_results_or_omission_counts() {
    let all = [project("hidden", true), project("a", false)];
    let allowed = may_lend(&all, None, &[]);
    let query = "별숲-hidden 달빛-hidden";
    let ranked = rank(&allowed, query, &[("hidden", 999.0), ("unknown", 100.0)]);
    assert!(allowed.has_locked);
    assert!(ranked.candidates().is_empty());
    let ranked = rank(&allowed, query, &[("hidden", 999.0), ("a", 0.1)]);
    assert_eq!(ids(&ranked), ["a"]);
    let cards = [ProjectCard {
        project_id: "hidden",
        text: "카드",
    }];
    let pieces = [Piece {
        pinned: true,
        ..piece("hidden", "결정")
    }];
    let excerpts = [excerpt("hidden", "토막")];
    assert!(rank_pieces(&ranked, &pieces).is_empty());
    assert_eq!(
        limit_context(&ranked, &cards, &pieces, &excerpts),
        LimitedContext::default()
    );
    let only_locked = may_lend(&all[..1], None, &[]);
    assert!(only_locked.has_locked && only_locked.ids().is_empty());
    assert!(
        rank(&only_locked, query, &[("hidden", 99.0)])
            .into_candidates()
            .is_empty()
    );
}

#[test]
fn direct_mentions_win_and_repeat_mentions_do_not_fill_the_three_places() {
    let mut all = ["a", "b", "c", "d"].map(|id| project(id, false));
    all[3].aliases.push("  ".into());
    let allowed = may_lend(&all, Some("b"), &[]);
    let scores = [("d", 7.0), ("c", 1.0)];
    assert_eq!(ids(&rank(&allowed, "달빛-A의 결정", &scores)), ["a"]);
    assert_eq!(
        ids(&rank(
            &allowed,
            "별숲-c 달빛-c 달빛-b 별숲-a 별숲-d",
            &scores
        )),
        ["c", "b", "a"]
    );
    assert_eq!(ids(&rank(&allowed, "", &[])), ["b"]);
}

#[test]
fn a_substring_in_another_word_does_not_displace_current_and_scored_projects() {
    let mut all = ["a", "b", "c"].map(|id| project(id, false));
    all[0].name = "API".into();
    all[0].aliases = vec!["숲".into(), "art".into()];
    let allowed = may_lend(&all, Some("b"), &[]);
    let scores = [("c", 3.0)];
    for query in [
        "capital",
        "api2",
        "my_api",
        "api_key",
        "api-server",
        "party",
        "울창한 숲길",
        "솔숲",
    ] {
        assert_eq!(ids(&rank(&allowed, query, &scores)), ["b", "c"], "{query}");
    }
    for query in [
        "capital API의 결정",
        "(api)",
        "ART는?",
        "숲에서 정한 일",
        "숲길과 숲",
    ] {
        assert_eq!(ids(&rank(&allowed, query, &scores)), ["a"], "{query}");
    }
}

#[test]
fn nested_names_and_aliases_leave_room_for_the_actual_mentions() {
    let names = ["app", "app-api", "app-api-server", "app-api-server-prod"];
    let mut all = ["01", "02", "03", "04"].map(|id| project(id, false));
    for (project, name) in all.iter_mut().zip(names) {
        project.name = name.into();
        project.aliases = vec![name.replace('-', " ")];
    }
    let allowed = may_lend(&all, Some("04"), &[]);
    for query in ["app-api-server-prod 상태", "app api server prod의 상태"] {
        assert_eq!(ids(&rank(&allowed, query, &[])), ["04"], "{query}");
    }
    let query = "app api server prod와 app, app-api의 상태";
    assert_eq!(ids(&rank(&allowed, query, &[])), ["04", "01", "02"]);
}

#[test]
fn an_alias_inside_a_longer_name_is_only_chosen_if_named_separately() {
    let mut all = [project("a", false), project("b", false)];
    all[0].name = "푸른 숲".into();
    all[1].aliases = vec!["숲".into()];
    let allowed = may_lend(&all, None, &[]);
    assert_eq!(ids(&rank(&allowed, "푸른 숲의 결정", &[])), ["a"]);
    assert_eq!(ids(&rank(&allowed, "푸른 숲과 숲", &[])), ["a", "b"]);
}

#[test]
fn fallback_takes_current_then_two_distinct_best_scores_with_stable_ties() {
    let all = ["c", "d", "b", "a"].map(|id| project(id, false));
    let allowed = may_lend(&all, Some("d"), &[]);
    let mut scores = [
        ("b", 2.0),
        ("a", 2.0),
        ("d", 8.0),
        ("c", 1.0),
        ("c", 3.0),
        ("b", f64::NAN),
        ("a", f64::INFINITY),
    ];
    let first = rank(&allowed, "어디였지?", &scores);
    assert_eq!(ids(&first), ["d", "c", "a"]);
    scores.reverse();
    assert_eq!(rank(&allowed, "어디였지?", &scores), first);
    assert_eq!(
        ids(&rank(&may_lend(&all, None, &[]), "", &scores)),
        ["d", "c"]
    );
}

#[test]
fn only_current_pieces_of_candidates_are_ranked_pins_then_latest_states() {
    let all = [project("a", false), project("b", false)];
    let ranked = rank(&may_lend(&all, Some("a"), &[]), "", &[]);
    let pieces = [
        piece("a", "먼저 찾음"),
        Piece {
            kind: PieceKind::State,
            seen_at: 1,
            ..piece("a", "어제")
        },
        Piece {
            pinned: true,
            ..piece("b", "후보 밖")
        },
        Piece {
            pinned: true,
            covered_by: Some("next".into()),
            ..piece("a", "덮임")
        },
        Piece {
            kind: PieceKind::State,
            seen_at: 2,
            ..piece("a", "오늘")
        },
        Piece {
            pinned: true,
            ..piece("a", "고정")
        },
        piece("a", "나중에 찾음"),
    ];
    let ordered = rank_pieces(&ranked, &pieces);
    assert_eq!(
        ordered,
        [&pieces[5], &pieces[4], &pieces[1], &pieces[0], &pieces[6]]
    );
}

fn by_strength(text: &str) -> [Piece; 4] {
    let base = piece("a", text);
    [
        base.clone(),
        Piece {
            author: PieceAuthor::Akra {},
            ..base.clone()
        },
        Piece {
            author: PieceAuthor::Person {},
            ..base.clone()
        },
        Piece {
            pinned: true,
            ..base
        },
    ]
}

#[test]
fn all_sixteen_strength_pairs_obey_precedence_and_pins_require_a_person() {
    use Cover::{Ask, Replace};
    // 행은 현재, 열은 새 조각이다. 제안, 확인, 결정, 고정 순이다.
    let expected = [
        [Replace, Replace, Replace, Replace],
        [Ask, Replace, Replace, Replace],
        [Ask, Ask, Replace, Replace],
        [Ask, Ask, Ask, Ask],
    ];
    for (row, old) in by_strength("기존").iter().enumerate() {
        for (col, mut new) in by_strength("변경").into_iter().enumerate() {
            new.seen_at = old.seen_at + 1;
            assert_eq!(cover(old, &new), expected[row][col], "{row}/{col}");
            new.seen_at = old.seen_at - 1;
            let older = if row == col && !old.pinned {
                Cover::Keep
            } else {
                expected[row][col]
            };
            assert_eq!(cover(old, &new), older, "older {row}/{col}");
        }
    }
}

/// 처음 켜면 옛 대화도 새 대화도 오늘 읽는다. 앞뒤는 말한 때로 가린다.
#[test]
fn what_was_said_later_is_newer_even_when_it_was_read_first() {
    let read = |seen_at, said_at| Piece {
        kind: PieceKind::State,
        seen_at,
        said_at,
        ..piece("a", &format!("{seen_at}"))
    };
    let (new, old, unknown) = (read(900, Some(500)), read(901, Some(300)), read(400, None));
    assert_eq!(cover(&new, &old), Cover::Keep);
    assert_eq!(cover(&old, &new), Cover::Replace);
    // 한쪽의 말한 때를 모르면 둘 다 읽은 때로 견준다. 말한 때와 읽은 때를 섞어 견주지 않는다.
    let legacy = read(700, None);
    assert_eq!(cover(&legacy, &new), Cover::Replace);
    assert_eq!(cover(&new, &legacy), Cover::Keep);

    let projects = [project("a", false)];
    let ranked = rank(&may_lend(&projects, Some("a"), &[]), "", &[]);
    let pieces = [old, unknown, new];
    assert_eq!(
        rank_pieces(&ranked, &pieces),
        [&pieces[2], &pieces[1], &pieces[0]]
    );
}

#[test]
fn the_same_answer_to_another_question_follows_the_strength_order() {
    let decision = |author, ask: &str| Piece {
        kind: PieceKind::Decision,
        ask: Some(ask.into()),
        author,
        ..piece("a", "네")
    };
    let old = decision(PieceAuthor::Person {}, "꽃을 심나요?");
    let mut new = decision(PieceAuthor::Akra {}, "나무를 심나요?");
    new.seen_at += 1;
    assert_eq!(cover(&old, &new), Cover::Ask);
    new.author = PieceAuthor::Person {};
    assert_eq!(cover(&old, &new), Cover::Replace);
    new.ask = old.ask.clone();
    assert_eq!(cover(&old, &new), Cover::Duplicate);
    let fact = piece("a", "네");
    let method = Piece {
        kind: PieceKind::Method,
        seen_at: fact.seen_at + 1,
        ..fact.clone()
    };
    assert_eq!(cover(&fact, &method), Cover::Replace);
}

#[test]
fn duplicate_or_unrelated_pieces_cannot_replace_the_current_piece() {
    let old = piece("a", "기존");
    assert_eq!(cover(&old, &old), Cover::Duplicate);
    let mut new = piece("a", "다른 글");
    assert_eq!(cover(&old, &new), Cover::Keep);
    new.pinned = true;
    new.project_id = "b".into();
    assert_eq!(cover(&old, &new), Cover::Keep);
    new.project_id = "a".into();
    new.covered_by = Some("other".into());
    assert_eq!(cover(&old, &new), Cover::Keep);
    assert_eq!(cover(&new, &old), Cover::Keep);
}

#[test]
fn a_decision_needs_a_question_and_every_piece_needs_a_source_and_one_short_text() {
    let mut p = piece("a", &"봄".repeat(200));
    assert_eq!(validate_piece(&p), Ok(()));
    p.kind = PieceKind::Decision;
    for ask in [None, Some(" ".into())] {
        p.ask = ask;
        assert_eq!(validate_piece(&p), Err(InvalidPiece::MissingQuestion));
    }
    p.ask = Some("어떤 계절인가요?".into());
    assert_eq!(validate_piece(&p), Ok(()));
    p.kind = PieceKind::State;
    assert_eq!(validate_piece(&p), Err(InvalidPiece::UnexpectedQuestion));
    p.ask = None;
    p.text.push('날');
    assert_eq!(validate_piece(&p), Err(InvalidPiece::TextTooLong));
    p.text = " ".into();
    assert_eq!(validate_piece(&p), Err(InvalidPiece::EmptyText));
    p.text = "새싹".into();
    p.source_ref = " ".into();
    assert_eq!(validate_piece(&p), Err(InvalidPiece::MissingSource));
}

#[test]
fn a_known_version_wins_over_age_and_only_states_age() {
    use PieceStatus::{Current, NeedsReview};
    let mut p = Piece {
        kind: PieceKind::State,
        source_version: Some("v1".into()),
        ..piece("a", "작업 중")
    };
    assert_eq!(freshness(&p, Some("v1"), i64::MAX), Current);
    assert_eq!(freshness(&p, Some("v2"), p.seen_at), NeedsReview);
    for kind in [PieceKind::Decision, PieceKind::Fact, PieceKind::Method] {
        p.kind = kind;
        assert_eq!(freshness(&p, Some("v2"), i64::MAX), Current);
        assert_eq!(freshness(&p, None, i64::MAX), Current);
    }
}

#[test]
fn unknown_version_expires_at_seven_days_in_milliseconds_without_overflow() {
    use PieceStatus::{Current, NeedsReview};
    let mut p = Piece {
        kind: PieceKind::State,
        ..piece("a", "작업 중")
    };
    let deadline = p.seen_at + 604_800_000;
    for (stored, observed) in [
        (None, None),
        (None, Some("v2")),
        (Some("v1"), None),
        (Some(" "), Some("v2")),
    ] {
        p.source_version = stored.map(str::to_owned);
        assert_eq!(freshness(&p, observed, deadline - 1), Current);
        assert_eq!(freshness(&p, observed, deadline), NeedsReview);
        assert_eq!(freshness(&p, observed, i64::MIN), Current);
    }
    p.seen_at = i64::MIN;
    assert_eq!(freshness(&p, None, i64::MAX), NeedsReview);
}

#[test]
fn conflicting_lock_values_cannot_reopen_a_denied_id() {
    let mut all = [project("a", true), project("a", false)];
    for _ in 0..2 {
        let allowed = may_lend(&all, None, &[]);
        assert!(allowed.has_locked);
        assert!(allowed.ids().is_empty());
        all.reverse();
    }
}

fn rendered_length(result: &LimitedContext<'_>) -> usize {
    let mut lines: Vec<_> = result.cards.iter().map(|card| card.text).collect();
    for piece in &result.pieces {
        if let Some(ask) = piece.ask.as_deref() {
            lines.push(ask);
        }
        lines.push(&piece.text);
    }
    lines.extend(result.excerpts.iter().map(|item| item.text.as_str()));
    lines.join("\n").chars().count()
}

#[test]
fn one_or_three_hundred_projects_share_one_budget_in_candidate_order() {
    let card_text = "봄".repeat(500);
    for (count, card_count, excerpt_count, length) in [(1, 1, 8, 5718), (300, 3, 6, 5918)] {
        let all: Vec<_> = (0..count)
            .map(|i| project(&format!("p{i:03}"), false))
            .collect();
        let allowed = may_lend(&all, Some("p000"), &[]);
        let scores: Vec<_> = all
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.as_str(), i as f64))
            .collect();
        let ranked = rank(&allowed, "", &scores);
        let cards: Vec<_> = all
            .iter()
            .rev()
            .map(|p| ProjectCard {
                project_id: &p.id,
                text: &card_text,
            })
            .collect();
        let pieces: Vec<_> = (0..12)
            .map(|i| {
                piece(
                    &ranked.candidates()[i % card_count].project_id,
                    &"잎".repeat(200),
                )
            })
            .collect();
        let excerpts: Vec<_> = (0..12)
            .map(|i| {
                excerpt(
                    &ranked.candidates()[i % card_count].project_id,
                    &"꽃".repeat(400),
                )
            })
            .collect();
        let result = limit_context(&ranked, &cards, &pieces, &excerpts);
        assert_eq!(result.cards.len(), card_count);
        assert_eq!(
            result
                .cards
                .iter()
                .map(|c| c.project_id)
                .collect::<Vec<_>>(),
            ids(&ranked)
        );
        assert_eq!(result.pieces.len(), 10);
        assert_eq!(result.excerpts.len(), excerpt_count);
        assert_eq!(result.omitted, (2 + 12 - excerpt_count) as u64);
        assert_eq!(rendered_length(&result), length);
        assert!(length <= 6_000);
    }
}

#[test]
fn count_limits_are_independent_and_only_count_eligible_omissions() {
    let all = [project("a", false), project("b", false)];
    let ranked = rank(&may_lend(&all, Some("a"), &[]), "", &[]);
    let mut pieces: Vec<_> = (0..11).map(|i| piece("a", &i.to_string())).collect();
    pieces.push(Piece {
        pinned: true,
        ..piece("a", "고정")
    });
    pieces.push(Piece {
        covered_by: Some("next".into()),
        ..piece("a", "과거")
    });
    let mut excerpts: Vec<_> = (0..13).map(|i| excerpt("a", &i.to_string())).collect();
    excerpts.push(excerpt("b", "후보 밖"));
    let result = limit_context(&ranked, &[], &pieces, &excerpts);
    assert_eq!(result.pieces.len(), 10);
    assert_eq!(result.pieces[0].text, "고정");
    assert_eq!(result.pieces[9].text, "8");
    assert_eq!(result.excerpts.len(), 10);
    assert_eq!(result.excerpts[9].text, "9");
    assert_eq!(result.omitted, 5);
}

#[test]
fn questions_and_separators_count_and_shorter_items_cannot_fill_a_gap() {
    let all = [project("a", false)];
    let ranked = rank(&may_lend(&all, Some("a"), &[]), "", &[]);
    let pieces = [Piece {
        kind: PieceKind::Decision,
        ask: Some("왜?".into()),
        ..piece("a", "🌱")
    }];
    let excerpts = [excerpt("a", "끝")];
    for (size, kept, omitted, length) in [(5995, 1, 1, 6000), (5996, 0, 2, 5996), (6001, 0, 3, 0)] {
        let text = "글".repeat(size);
        let cards = [ProjectCard {
            project_id: "a",
            text: &text,
        }];
        let result = limit_context(&ranked, &cards, &pieces, &excerpts);
        assert_eq!(result.pieces.len(), kept);
        assert!(result.excerpts.is_empty());
        assert_eq!(result.omitted, omitted);
        assert_eq!(rendered_length(&result), length);
    }
}

#[test]
fn even_an_empty_first_card_needs_a_line_separator() {
    let all = [project("a", false), project("b", false)];
    let ranked = rank(&may_lend(&all, Some("a"), &[]), "", &[("b", 1.0)]);
    let text = "글".repeat(6000);
    let cards = [
        ProjectCard {
            project_id: "a",
            text: "",
        },
        ProjectCard {
            project_id: "b",
            text: &text,
        },
    ];
    let result = limit_context(&ranked, &cards, &[], &[]);
    assert_eq!(result.cards, [cards[0]]);
    assert_eq!(result.omitted, 1);
}

#[test]
fn the_windows_of_a_message_overlap_and_the_last_one_ends_with_it() {
    let text: String = (0..1_100u32)
        .map(|at| char::from_u32(0xAC00 + at).unwrap())
        .collect();
    let part = |from, chars| -> String { text.chars().skip(from).take(chars).collect() };
    let starts = |chars| -> Vec<usize> {
        let windows = meaning_windows(&part(0, chars));
        assert!(
            windows
                .iter()
                .all(|(start, it)| *it == part(*start, chars.min(400)))
        );
        windows.into_iter().map(|(start, _)| start).collect()
    };
    assert_eq!(starts(1), [0]);
    assert_eq!(starts(400), [0]);
    assert_eq!(starts(401), [0, 1]);
    assert_eq!(starts(600), [0, 200]);
    assert_eq!(starts(1_100), [0, 200, 400, 600, 700]);
}

#[test]
fn a_piece_is_shown_only_when_every_project_that_its_writer_saw_can_be_shown() {
    let id = |of: &str| format!("project-{}", of.repeat(64));
    let [here, open, locked] = ["a", "b", "c"].map(id);
    let projects = [
        project(&here, false),
        project(&open, false),
        project(&locked, true),
    ];
    let mark = |seen: &[&String]| mark_seen("x/1", &here, seen.iter().map(|it| it.as_str()));
    let shown = |piece_id: &str, granted: &[String]| {
        may_lend(&projects, Some(&here), granted).shows(&here, piece_id)
    };
    // 조각의 프로젝트만 보았으면 id 는 한 글자도 바뀌지 않는다.
    assert_eq!([mark(&[]), mark(&[&here])], ["x/1", "x/1"]);
    assert_eq!(mark(&[&locked, &here, &open]), "x/1/saw/bbbbbbbb,cccccccc");
    assert!(shown("x/1", &[]) && shown(&mark(&[&open]), &[]));
    let both = mark(&[&open, &locked]);
    assert!(!shown(&both, &[]) && shown(&both, std::slice::from_ref(&locked)));
    // 잊었거나 깨진 표시는 가린다.
    for id in [&*mark(&[&id("d")]), "x/1/saw/", "x/1/saw/bbbbbbbb,"] {
        assert!(!shown(id, &[]), "{id}");
    }
    // 줄인 id 가 잠긴 것도 가리키면 가린다.
    let twin = [
        project(&here, false),
        project(&open, false),
        project("bbbbbbbb", true),
    ];
    assert!(!may_lend(&twin, Some(&here), &[]).shows(&here, &mark(&[&open])));
    // 아무리 많이 보았어도 모두 열려 있으면 보인다. 다시 적어도 같고, 떼면 처음의 id 이다.
    let mut many: Vec<_> = (0..300)
        .map(|n| project(&format!("many-{n:03}"), false))
        .collect();
    let seen = mark_seen("x/1", "y", many.iter().map(|it| it.id.as_str()));
    assert_eq!(mark_seen(&seen, "y", seen_by_writer(&seen)), seen);
    assert_eq!([unmarked(&seen), unmarked("x/1")], ["x/1", "x/1"]);
    assert!(may_lend(&many, None, &[]).shows("many-000", &seen));
    many[299].locked = true;
    assert!(!may_lend(&many, None, &[]).shows("many-000", &seen));
}

#[test]
fn a_repeated_text_keeps_every_project_that_was_seen_and_the_words_of_the_person_stay_open() {
    let made = |id: &str, said: bool| Piece {
        id: id.into(),
        source_kind: if said {
            SourceKind::Said
        } else {
            SourceKind::Commit
        },
        author: if said {
            PieceAuthor::Person {}
        } else {
            PieceAuthor::Bot {
                work_id: "w".into(),
            }
        },
        ..piece("a", "같은 글")
    };
    for (current, proposed, after) in [
        (("1", true), ("2/saw/b", false), None),
        (("1", true), ("2/saw/b", true), None),
        (("1", false), ("2", false), None),
        // 봇의 글이지만 사람이 고정했다.
        (("1", false), ("2/saw/b", false), None),
        (("1/saw/b", false), ("2", false), None),
        (("1/saw/b,c", true), ("2/saw/c", true), None),
        (("1/saw/b", true), ("2/saw/c", true), Some("2/saw/b,c")),
        // 사람이 자기 말로 다시 했다.
        (("1/saw/b", false), ("2", true), Some("2")),
    ] {
        let current = Piece {
            pinned: true,
            ..made(current.0, current.1)
        };
        let marked = seen_together(&current, &made(proposed.0, proposed.1));
        assert_eq!(marked.as_ref().map(|it| it.id.as_str()), after);
        assert!(marked.is_none_or(|it| it.pinned && same_piece(&it, &current)));
    }
    // 사람이 고정하지 않은 봇의 글에는 표시가 붙는다.
    let marked = seen_together(&made("1", false), &made("2/saw/b", false));
    assert_eq!(marked.unwrap().id, "2/saw/b");
    // 대화의 인용과 사람이 고친 글도 B 를 보기 전부터 여기에 있었다.
    let quote = Piece {
        source_kind: SourceKind::Talk,
        ..made("1", false)
    };
    let edited = Piece {
        author: PieceAuthor::Person {},
        ..made("1", false)
    };
    for current in [quote, edited] {
        assert_eq!(seen_together(&current, &made("2/saw/b", false)), None);
    }
}
