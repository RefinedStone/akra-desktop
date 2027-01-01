use super::*;
use crate::application::port::outbound::talk_index_port::TalkMatch;
mod fake;
mod locked_names;
use fake::*;
use std::sync::{Mutex, mpsc::channel};
use std::time::Duration;

const NOW: i64 = 1_800_000_000_000;

fn project(id: &str, locked: bool) -> Project {
    Project {
        id: id.into(),
        name: format!("별밭-{id}"),
        aliases: vec![format!("꽃길-{id}")],
        places: vec![],
        locked,
        generation: 3,
    }
}

fn piece(project: &str, id: &str, text: &str) -> Piece {
    Piece {
        project_id: project.into(),
        id: id.into(),
        text: text.into(),
        kind: PieceKind::Fact,
        ask: None,
        source_kind: SourceKind::Talk,
        source_ref: format!("{project}/대화/한마디"),
        source_version: Some("v1".into()),
        seen_at: NOW - 1,
        said_at: None,
        author: PieceAuthor::Bot {
            work_id: "햇살".into(),
        },
        covered_by: None,
        pinned: false,
    }
}

fn hit(project: &str, score: f64, text: &str) -> TalkMatch {
    TalkMatch {
        score,
        excerpt: TalkExcerpt {
            project_id: project.into(),
            provider: TalkProvider::Codex,
            source_id: "대화".into(),
            item_id: "한마디".into(),
            text: text.into(),
            source_version: None,
            seen_at: NOW - 10,
            said_at: None,
        },
    }
}

fn enabled() -> Data {
    Data {
        status: ContextStatus {
            enabled: true,
            ..Default::default()
        },
        projects: vec![project("a", false)],
        ..Default::default()
    }
}

fn query(text: &str) -> FindRequest {
    FindRequest {
        query: text.into(),
        terms: vec![],
        current_project: Some("a".into()),
        granted_projects: vec![],
    }
}

fn reference(id: &str, piece: &str) -> PieceRef {
    PieceRef {
        project_id: id.into(),
        piece_id: piece.into(),
    }
}

fn loan() -> LendRequest {
    LendRequest {
        work_id: "일".into(),
        attempt_id: "시도".into(),
        current_project: Some("a".into()),
        recipient: ContextRecipient::Local,
        pieces: vec![reference("a", "1")],
        granted_projects: vec![],
    }
}

fn put(piece: Piece) -> PutPieceRequest {
    PutPieceRequest {
        piece,
        covers: None,
        current_project: None,
        expected_generation: 3,
    }
}

#[test]
fn off_only_previews_projects_and_never_opens_the_store_or_index() {
    let (s, f) = service(Data {
        projects: vec![project("a", false)],
        ..Default::default()
    });
    let disabled = ProjectContextError::Disabled;
    assert!(!s.status().unwrap().enabled);
    assert_eq!(
        s.list().unwrap(),
        ListResponse {
            projects: vec![ListedProject {
                project: project("a", false),
                talks: 7,
                repository_unclear: false,
            }],
            ..ListResponse::default()
        }
    );
    assert_eq!(s.find(query("꽃")).unwrap_err(), disabled);
    assert_eq!(s.lend(loan()).unwrap_err(), disabled);
    assert_eq!(s.lends(&[]).unwrap_err(), disabled);
    assert_eq!(
        s.put_piece(put(piece("a", "1", "꽃"))).unwrap_err(),
        disabled
    );
    assert_eq!(
        s.edit_piece(EditPieceRequest {
            piece: reference("a", "1"),
            ask: None,
            text: "새싹".into(),
            expected_generation: 3
        })
        .unwrap_err(),
        disabled
    );
    assert_eq!(
        s.pin_piece(PinPieceRequest {
            piece: reference("a", "1"),
            pinned: true,
            expected_generation: 3
        })
        .unwrap_err(),
        disabled
    );
    assert_eq!(
        s.delete_piece(DeletePieceRequest {
            piece: reference("a", "1"),
            expected_generation: 3
        })
        .unwrap_err(),
        disabled
    );
    assert_eq!(
        s.lock(LockRequest {
            project_id: "a".into(),
            locked: true,
            expected_generation: 3
        })
        .unwrap_err(),
        disabled
    );
    assert_eq!(
        s.forget(ForgetRequest {
            project_id: "a".into(),
            expected_generation: 3
        })
        .unwrap_err(),
        disabled
    );
    assert_eq!(
        s.clear_index(ClearIndexRequest { project_id: None })
            .unwrap_err(),
        disabled
    );
    assert_eq!(s.set_reading(true).unwrap_err(), disabled);
    assert!(f.0.lock().unwrap().calls.is_empty());
}

#[test]
fn configure_publishes_only_committed_locks_and_keeps_collection_progress() {
    let (s, f) = service(Data {
        projects: vec![project("a", false)],
        fail_save: true,
        ..Default::default()
    });
    let turn_on = ConfigureRequest {
        enabled: true,
        locked_projects: vec!["a".into()],
    };
    assert_eq!(
        s.configure(turn_on.clone()),
        Err(ProjectContextError::Stale)
    );
    assert!(!s.status().unwrap().enabled);
    f.0.lock().unwrap().fail_save = false;
    assert!(s.configure(turn_on.clone()).unwrap().enabled);
    assert!(s.list().unwrap().projects[0].project.locked);
    s.set_reading(false).unwrap();
    s.configure(ConfigureRequest {
        enabled: false,
        locked_projects: vec![],
    })
    .unwrap();
    assert_eq!(s.find(query("꽃")), Err(ProjectContextError::Disabled));
    assert_eq!(
        s.configure(turn_on).unwrap().progress.state,
        ReadState::Stopped
    );
}

#[test]
fn claude_talks_need_an_answer_each_time_context_is_turned_on() {
    let (s, f) = service(Data {
        discovered: vec![project("a", true)],
        ..Default::default()
    });
    let configure = |enabled| {
        s.configure(ConfigureRequest {
            enabled,
            locked_projects: vec![],
        })
        .unwrap()
    };
    let asked = || std::mem::take(&mut f.0.lock().unwrap().asked_claude);
    s.list().unwrap();
    // 켜기 전의 답은 목록에만 쓰고 장부에 적지 않는다.
    assert!(s.set_claude(true).unwrap().claude_talks);
    assert!(s.status().unwrap().claude_talks);
    s.list().unwrap();
    assert_eq!(asked(), [false, true]);
    assert!(f.0.lock().unwrap().calls.is_empty());
    assert!(configure(true).claude_talks);
    assert!(f.0.lock().unwrap().status.claude_talks);
    // 다른 창이 켜기를 한 번 더 보내도 답은 그대로이고, 끄면 없어진다.
    assert!(configure(true).claude_talks);
    assert!(!configure(false).claude_talks);
    assert!(!configure(true).claude_talks);

    // 켠 뒤의 답은 잠글 프로젝트를 목록에서 받아 넣는다.
    f.0.lock().unwrap().discovered = vec![project("b", true)];
    asked();
    assert!(s.set_claude(true).unwrap().claude_talks);
    assert_eq!(asked(), [true]);
    let locked = |f: &Fake| f.0.lock().unwrap().projects.iter().all(|it| it.locked);
    assert!(f.0.lock().unwrap().projects.len() == 2 && locked(&f));
    // 그만 읽는 것은 목록을 묻지 않는다. 기록을 열지 않아야 한다.
    assert!(!s.set_claude(false).unwrap().claude_talks);
    assert!(asked().is_empty() && s.status().unwrap().enabled);

    // 켜지 않고 그만둔 답은 남지 않는다.
    configure(false);
    s.set_claude(true).unwrap();
    assert!(!configure(false).claude_talks);
}

#[test]
fn locked_answers_do_not_reach_either_search_and_grants_are_not_saved() {
    let (s, f) = service(Data {
        projects: vec![project("a", false), project("b", true)],
        pieces: vec![piece("b", "1", "달맞이꽃")],
        hits: vec![hit("b", 9.0, "달맞이꽃")],
        ..enabled()
    });
    let mut q = query("꽃길-b의 달맞이꽃");
    q.current_project = None;
    q.terms = vec!["달맞이꽃".into()];
    let denied = FindResponse {
        has_locked: true,
        ..Default::default()
    };
    assert_eq!(s.find(q.clone()).unwrap(), denied);
    {
        let data = f.0.lock().unwrap();
        assert_eq!(data.reads[0], ["a"]);
        assert_eq!(data.searches[0].allowed_projects, ["a"]);
        assert_eq!(data.searches[0].limit, 10);
        assert_eq!(data.searches[0].excerpt_chars, 400);
    }
    let found = s
        .find(FindRequest {
            granted_projects: vec!["b".into()],
            ..q.clone()
        })
        .unwrap();
    assert_eq!(found.pieces[0].text, "달맞이꽃");
    assert_eq!(found.cards[0].text, "별밭-b\n- 달맞이꽃");
    assert!(!found.has_locked);
    assert_eq!(s.find(q).unwrap(), denied);
    assert_eq!(f.0.lock().unwrap().searches.len(), 2);
}

#[test]
fn an_empty_scope_stops_before_reading_pieces_or_searching() {
    let (s, f) = service(Data {
        projects: vec![project("b", true)],
        ..enabled()
    });
    let result = s.find(query("별밭-b")).unwrap();
    assert_eq!(
        result,
        FindResponse {
            has_locked: true,
            ..Default::default()
        }
    );
    assert_eq!(f.0.lock().unwrap().calls, ["projects"]);
}

#[test]
fn matching_decision_question_avoids_the_index_but_unrelated_pins_do_not() {
    let (s, f) = service(Data {
        pieces: vec![
            Piece {
                kind: PieceKind::Decision,
                ask: Some("무슨 계절?".into()),
                ..piece("a", "1", "봄")
            },
            Piece {
                pinned: true,
                ..piece("a", "2", "바람")
            },
            Piece {
                covered_by: Some("2".into()),
                ..piece("a", "3", "우산")
            },
        ],
        hits: vec![hit("a", 1.0, "우산은 파랗다")],
        ..enabled()
    });
    let found = s.find(query("계절")).unwrap();
    assert_eq!(found.pieces[0].piece_id, "2");
    assert_eq!(found.pieces[1].text, "봄");
    assert!(f.0.lock().unwrap().searches.is_empty());
    let other = s.find(query("우산")).unwrap();
    assert_eq!(other.pieces.len(), 1);
    assert_eq!(other.excerpts[0].text, "우산은 파랗다");
    assert_eq!(f.0.lock().unwrap().searches.len(), 1);
}

#[test]
fn current_and_best_two_scores_lead_to_a_second_piece_check_before_using_excerpts() {
    let (s, _) = service(Data {
        projects: ["a", "b", "c", "d"].map(|id| project(id, false)).to_vec(),
        pieces: vec![piece("c", "1", "물결")],
        hits: vec![
            hit("b", 2.0, "모래"),
            hit("d", 1.0, "조개"),
            hit("c", 3.0, "바다"),
        ],
        ..enabled()
    });
    let result = s.find(query("물결")).unwrap();
    assert_eq!(
        result
            .candidates
            .iter()
            .map(|c| c.project_id.as_str())
            .collect::<Vec<_>>(),
        ["a", "c", "b"]
    );
    assert_eq!(result.pieces[0].text, "물결");
    assert!(result.excerpts.is_empty());
}

#[test]
fn three_hundred_projects_share_the_rendered_budget_including_questions() {
    let mut data = enabled();
    data.projects
        .extend((1..300).map(|n| project(&n.to_string(), false)));
    data.pieces = (0..12)
        .map(|i| Piece {
            pinned: true,
            kind: PieceKind::Decision,
            ask: Some("왜?".repeat(50)),
            ..piece("a", &i.to_string(), &"🌱".repeat(200))
        })
        .collect();
    data.hits = (0..10)
        .map(|i| {
            hit(
                if i % 2 == 0 { "1" } else { "2" },
                i as f64,
                &"가".repeat(400),
            )
        })
        .collect();
    let (s, f) = service(data);
    let result = s.find(query("산책")).unwrap();
    assert_eq!(f.0.lock().unwrap().searches[0].allowed_projects.len(), 300);
    assert_eq!(result.candidates.len(), 3);
    assert_eq!(result.pieces.len(), 10);
    let mut lines: Vec<_> = result.cards.iter().map(|c| c.text.as_str()).collect();
    for p in &result.pieces {
        lines.push(p.ask.as_deref().unwrap());
        lines.push(&p.text);
    }
    lines.extend(result.excerpts.iter().map(|e| e.text.as_str()));
    let chars = lines.join("\n").chars().count();
    assert!(chars <= 6000 && chars + 401 > 6000);
    assert_eq!(result.omitted, 2 + 10 - result.excerpts.len() as u64);
    assert!(result.cards.iter().all(|c| c.text.chars().count() <= 500));
}

#[test]
fn a_locked_current_project_needs_a_grant_for_an_external_recipient_only() {
    let (s, f) = service(Data {
        projects: vec![project("a", true), project("b", false)],
        pieces: vec![piece("a", "1", "꽃"), piece("b", "2", "꽃밭")],
        ..enabled()
    });
    assert_eq!(s.find(query("꽃")).unwrap().pieces[0].text, "꽃");
    let local = s.lend(loan()).unwrap();
    assert_eq!(local.lends.len(), 1);
    let mut external = LendRequest {
        recipient: ContextRecipient::Dot,
        ..loan()
    };
    assert!(s.lend(external.clone()).unwrap().lends.is_empty());
    external.attempt_id = "둘".into();
    external
        .pieces
        .extend([reference("b", "2"), reference("b", "2")]);
    let ordinary = s.lend(external.clone()).unwrap();
    assert_eq!(ordinary.lends.len(), 1);
    assert_eq!(ordinary.lends[0].piece.project_id, "b");
    external.granted_projects = vec!["a".into()];
    assert_eq!(s.lend(external).unwrap().lends.len(), 2);
    assert_eq!(f.0.lock().unwrap().lends.len(), 3);
}

#[test]
fn lending_saves_before_return_and_retry_keeps_the_original_after_an_edit() {
    let (s, f) = service(Data {
        pieces: vec![piece("a", "1", "원래 글")],
        fail_save: true,
        ..enabled()
    });
    assert_eq!(s.lend(loan()), Err(ProjectContextError::Stale));
    assert!(s.lends(&["시도".into()]).unwrap().lends.is_empty());
    f.0.lock().unwrap().fail_save = false;
    let first = s.lend(loan()).unwrap();
    assert_eq!(first.lends[0].piece.text, "원래 글");
    assert_eq!(first.lends[0].at, NOW);
    assert_eq!(first.lends[0].work_id, "일");
    assert_eq!(f.0.lock().unwrap().generations[0].generation, 3);
    let edit = s
        .edit_piece(EditPieceRequest {
            piece: reference("a", "1"),
            text: "바꾼 글".into(),
            ask: None,
            expected_generation: 3,
        })
        .unwrap();
    assert_eq!(edit.author, PieceAuthor::Person {});
    assert_eq!(s.lends(&["시도".into()]).unwrap(), first);
    assert_eq!(s.lend(loan()).unwrap(), first);
    let second = s
        .lend(LendRequest {
            attempt_id: "새 시도".into(),
            ..loan()
        })
        .unwrap();
    assert_eq!(second.lends[0].piece.text, "바꾼 글");
    assert_eq!(f.0.lock().unwrap().lends.len(), 2);
}

#[test]
fn invalid_quotes_missing_sources_and_reused_ids_cannot_create_or_overwrite_pieces() {
    let (s, f) = service(enabled());
    for source_ref in ["", "미상", "b/대화/한마디"] {
        let invalid = Piece {
            source_ref: source_ref.into(),
            ..piece("a", "1", "파란 꽃")
        };
        assert!(matches!(
            s.put_piece(put(invalid)),
            Err(ProjectContextError::Refused(_))
        ));
    }
    assert_eq!(
        s.put_piece(put(piece("a", "1", "파란꽃"))),
        Err(refused("quote_missing"))
    );
    let first = s.put_piece(put(piece("a", "1", "파란 꽃"))).unwrap();
    assert_eq!(s.put_piece(put(piece("a", "2", "파란 꽃"))).unwrap(), first);
    assert_eq!(
        s.put_piece(put(piece("a", "1", "노란 꽃"))),
        Err(refused("piece_id_in_use"))
    );
    assert_eq!(f.0.lock().unwrap().pieces, [first]);
    f.0.lock().unwrap().fail_save = true;
    assert_eq!(
        s.put_piece(put(piece("a", "3", "노란 꽃"))),
        Err(refused("secret_in_text"))
    );
}

#[test]
fn the_same_answer_to_another_question_is_another_decision() {
    let (s, f) = service(enabled());
    let decision = |id: &str, ask: &str| Piece {
        kind: PieceKind::Decision,
        ask: Some(ask.into()),
        author: PieceAuthor::Person {},
        ..piece("a", id, "파란 꽃")
    };
    let first = s.put_piece(put(decision("1", "뜰에 심을 것은?"))).unwrap();
    let second = s.put_piece(put(decision("2", "길에 심을 것은?"))).unwrap();
    let fact = s.put_piece(put(piece("a", "3", "파란 꽃"))).unwrap();
    assert_eq!([&*second.id, &*fact.id], ["2", "3"]);
    let again = decision("4", "뜰에 심을 것은?");
    assert_eq!(s.put_piece(put(again)).unwrap(), first);
    let kept = [first, second, fact];
    assert_eq!(f.0.lock().unwrap().pieces, kept);

    // 덮는 대상과 글이 같아도 물음이 다르면 힘의 규칙이 정한다.
    let mut weaker = put(Piece {
        author: PieceAuthor::Akra {},
        seen_at: NOW,
        ..decision("5", "창가에 심을 것은?")
    });
    weaker.covers = Some("1".into());
    assert_eq!(
        s.put_piece(weaker.clone()),
        Err(ProjectContextError::AskPerson)
    );
    assert_eq!(f.0.lock().unwrap().pieces, kept);
    weaker.piece.author = PieceAuthor::Person {};
    s.put_piece(weaker).unwrap();
    assert_eq!(
        f.0.lock().unwrap().pieces[0].covered_by.as_deref(),
        Some("5")
    );
}

#[test]
fn a_covered_piece_or_another_project_does_not_hold_back_the_same_piece() {
    let (s, f) = service(Data {
        projects: vec![project("a", false), project("b", false)],
        ..enabled()
    });
    s.put_piece(put(piece("a", "1", "파란 꽃"))).unwrap();
    let mut change = put(piece("a", "2", "노란 꽃"));
    change.covers = Some("1".into());
    change.piece.seen_at = NOW;
    s.put_piece(change).unwrap();
    // 처음 답으로 되돌린다. 덮인 옛 조각이 아니라 새 조각이 남는다.
    let back = piece("a", "3", "파란 꽃");
    assert_eq!(s.put_piece(put(back.clone())).unwrap(), back);
    let other = piece("b", "4", "파란 꽃");
    assert_eq!(s.put_piece(put(other.clone())).unwrap(), other);
    assert_eq!(f.0.lock().unwrap().pieces.len(), 4);
}

#[test]
fn weak_or_pinned_conflicts_ask_and_a_valid_cover_preserves_the_previous_record() {
    let old = Piece {
        author: PieceAuthor::Person {},
        ..piece("a", "1", "파란 꽃")
    };
    let (s, f) = service(Data {
        pieces: vec![old.clone()],
        ..enabled()
    });
    let mut change = put(piece("a", "2", "노란 꽃"));
    change.covers = Some("1".into());
    change.piece.seen_at = NOW;
    assert_eq!(
        s.put_piece(change.clone()),
        Err(ProjectContextError::AskPerson)
    );
    let pin = PinPieceRequest {
        piece: reference("a", "1"),
        pinned: true,
        expected_generation: 3,
    };
    s.pin_piece(pin.clone()).unwrap();
    change.piece.pinned = true;
    assert_eq!(
        s.put_piece(change.clone()),
        Err(ProjectContextError::AskPerson)
    );
    s.pin_piece(PinPieceRequest {
        pinned: false,
        ..pin
    })
    .unwrap();
    assert_eq!(f.0.lock().unwrap().pieces, [old]);
    change.piece.pinned = false;
    change.piece.author = PieceAuthor::Person {};
    let saved = s.put_piece(change).unwrap();
    assert_eq!(
        f.0.lock().unwrap().pieces[0].covered_by.as_deref(),
        Some("2")
    );
    let listed = s.list().unwrap();
    assert_eq!(listed.pieces.len(), 1);
    assert_eq!(listed.pieces[0].piece, saved);
    assert_eq!(s.lend(loan()), Err(refused("piece_missing")));
    s.delete_piece(DeletePieceRequest {
        piece: reference("a", "2"),
        expected_generation: 3,
    })
    .unwrap();
    assert!(s.list().unwrap().pieces.is_empty());
}

#[test]
fn finds_listings_and_lends_check_state_versions_and_expiry_at_read_time() {
    let state = Piece {
        kind: PieceKind::State,
        ..piece("a", "1", "꽃")
    };
    let old = Piece {
        id: "2".into(),
        source_version: None,
        seen_at: NOW - 604_800_000,
        ..state.clone()
    };
    let missing = Piece {
        id: "3".into(),
        source_ref: "없는 자리".into(),
        ..state.clone()
    };
    let (s, f) = service(Data {
        pieces: vec![state, old, missing],
        version: Some("v1".into()),
        ..enabled()
    });
    let listed = s.list().unwrap();
    assert_eq!(listed.pieces[0].status, PieceStatus::Current);
    assert_eq!(listed.pieces[1].status, PieceStatus::NeedsReview);
    assert_eq!(listed.pieces[2].status, PieceStatus::SourceMissing);
    f.0.lock().unwrap().version = Some("v2".into());
    let found = s.find(query("꽃")).unwrap();
    assert_eq!(found.pieces[0].status, PieceStatus::NeedsReview);
    assert!(!found.cards[0].text.contains("꽃"));
    assert_eq!(
        s.lend(loan()).unwrap().lends[0].piece.status,
        PieceStatus::NeedsReview
    );
}

#[test]
fn locking_takes_effect_before_the_next_find_and_stale_unlocks_fail() {
    let (s, _) = service(Data {
        pieces: vec![piece("a", "1", "꽃")],
        ..enabled()
    });
    let request = LockRequest {
        project_id: "a".into(),
        locked: true,
        expected_generation: 3,
    };
    s.lock(request.clone()).unwrap();
    let q = FindRequest {
        current_project: None,
        ..query("별밭-a")
    };
    assert!(s.find(q.clone()).unwrap().has_locked);
    assert_eq!(
        s.lock(LockRequest {
            locked: false,
            expected_generation: 2,
            ..request.clone()
        }),
        Err(ProjectContextError::Stale)
    );
    assert!(s.find(q.clone()).unwrap().has_locked);
    s.lock(LockRequest {
        locked: false,
        ..request
    })
    .unwrap();
    assert!(!s.find(q).unwrap().has_locked);
}

#[test]
fn clearing_stops_collection_preserves_total_and_keeps_pieces_and_lends() {
    let mut data = enabled();
    data.status.progress = ReadProgress {
        state: ReadState::Reading,
        read_talks: 5,
        failed_talks: 1,
        total_talks: 10,
    };
    data.pieces.push(piece("a", "1", "꽃"));
    data.hits.push(hit("a", 1.0, "기록"));
    let (s, f) = service(data);
    let old = s.lend(loan()).unwrap();
    let status = s
        .clear_index(ClearIndexRequest { project_id: None })
        .unwrap();
    assert_eq!(
        status.progress,
        ReadProgress {
            state: ReadState::Stopped,
            total_talks: 10,
            ..Default::default()
        }
    );
    assert_eq!(s.status().unwrap(), status);
    assert!(f.0.lock().unwrap().hits.is_empty());
    assert_eq!(s.lends(&["시도".into()]).unwrap(), old);
    assert_eq!(s.list().unwrap().pieces.len(), 1);
}

#[test]
fn forgetting_removes_history_and_rejects_a_late_write() {
    let (s, f) = service(Data {
        pieces: vec![piece("a", "1", "꽃")],
        hits: vec![hit("a", 1.0, "꽃")],
        source_ids: vec!["대화".into()],
        ..enabled()
    });
    s.lend(loan()).unwrap();
    let marker = s
        .forget(ForgetRequest {
            project_id: "a".into(),
            expected_generation: 3,
        })
        .unwrap();
    assert_eq!(marker.source_ids, ["대화"]);
    assert_eq!(marker.generation, 4);
    assert!(f.0.lock().unwrap().hits.is_empty());
    assert!(s.lends(&["시도".into()]).unwrap().lends.is_empty());
    assert_eq!(
        s.put_piece(put(piece("a", "2", "노란 꽃"))),
        Err(ProjectContextError::Stale)
    );
}

#[test]
fn an_interrupted_forget_can_finish_without_incrementing_the_generation_again() {
    let (s, f) = service(Data {
        fail_forget: true,
        hits: vec![hit("a", 1.0, "꽃")],
        source_ids: vec!["대화".into()],
        ..enabled()
    });
    let request = ForgetRequest {
        project_id: "a".into(),
        expected_generation: 3,
    };
    assert!(s.forget(request.clone()).is_err());
    f.0.lock().unwrap().fail_forget = false;
    let marker = s.forget(request).unwrap();
    assert_eq!(marker.generation, 4);
    let data = f.0.lock().unwrap();
    assert!(data.hits.is_empty());
    assert_eq!(data.forgotten, [marker]);
}

#[test]
fn the_selected_project_is_not_crowded_out_by_ten_unrelated_index_hits() {
    let mut data = enabled();
    data.projects.push(project("b", false));
    data.hits = vec![hit("b", 9.0, "우산"); 10];
    data.hits.push(hit("a", 0.5, "작은 우산"));
    let (s, _) = service(data);
    let q = FindRequest {
        terms: vec!["우산".into()],
        ..query("별밭-a의 우산")
    };
    let found = s.find(q).unwrap();
    assert_eq!(found.excerpts.len(), 1);
    assert_eq!(found.excerpts[0].text, "작은 우산");
}

#[test]
fn a_query_naming_only_a_project_reads_its_pieces_without_an_index() {
    let (s, f) = service(Data {
        pieces: vec![piece("a", "1", "봄에 핀다")],
        ..enabled()
    });
    let found = s.find(query("꽃길-a")).unwrap();
    assert_eq!(found.pieces.len(), 1);
    assert!(f.0.lock().unwrap().searches.is_empty());
}

#[test]
fn forget_still_has_original_ids_after_clearing_or_before_the_first_read() {
    let (s, _) = service(Data {
        source_ids: vec!["이미 읽음".into()],
        originals: vec!["이미 읽음".into(), "읽기 전".into()],
        ..enabled()
    });
    s.clear_index(ClearIndexRequest { project_id: None })
        .unwrap();
    let forgotten = s
        .forget(ForgetRequest {
            project_id: "a".into(),
            expected_generation: 3,
        })
        .unwrap();
    assert_eq!(forgotten.source_ids, ["이미 읽음", "읽기 전"]);
}

#[test]
fn enabling_requires_every_chosen_id_and_registration_before_atomic_configuration() {
    let (s, f) = service(Data {
        discovered: vec![project("a", false)],
        fail_add: true,
        ..Default::default()
    });
    let request = ConfigureRequest {
        enabled: true,
        locked_projects: vec!["a".into()],
    };
    assert_eq!(s.list().unwrap().projects.len(), 1);
    let stale = ConfigureRequest {
        enabled: true,
        locked_projects: vec!["a".into(), "missing".into()],
    };
    assert_eq!(s.configure(stale), Err(ProjectContextError::Stale));
    assert!(f.0.lock().unwrap().calls.is_empty());
    assert_eq!(
        s.configure(request.clone()),
        Err(ProjectContextError::Stale)
    );
    assert!(!s.status().unwrap().enabled);
    assert_eq!(f.0.lock().unwrap().calls, ["add_projects"]);
    f.0.lock().unwrap().fail_add = false;
    assert!(s.configure(request).unwrap().enabled);
    assert_eq!(
        f.0.lock().unwrap().calls,
        ["add_projects", "add_projects", "configure"]
    );
    assert!(s.list().unwrap().projects[0].project.locked);
}

#[test]
fn a_match_after_ten_pins_does_not_suppress_the_only_relevant_excerpt() {
    let mut data = enabled();
    data.pieces = (0..10)
        .map(|i| Piece {
            pinned: true,
            ..piece("a", &i.to_string(), &"비".repeat(100))
        })
        .collect();
    data.pieces.push(piece("a", "뒤", "소나기"));
    data.hits.push(hit("a", 1.0, "소나기는 잠깐 내린다"));
    let (s, f) = service(data);
    let result = s.find(query("소나기")).unwrap();
    assert_eq!(result.pieces.len(), 10);
    assert_eq!(result.omitted, 1);
    assert_eq!(result.excerpts.len(), 1);
    assert_eq!(f.0.lock().unwrap().searches.len(), 1);
}

#[test]
fn a_match_beyond_the_character_limit_does_not_skip_search() {
    let mut data = enabled();
    data.pieces = vec![Piece {
        kind: PieceKind::Decision,
        ask: Some("물음".repeat(3000)),
        ..piece("a", "1", "소나기")
    }];
    let (s, f) = service(data);
    let result = s.find(query("소나기")).unwrap();
    assert_eq!(result.omitted, 1);
    assert!(result.pieces.is_empty());
    assert_eq!(f.0.lock().unwrap().searches.len(), 1);
}

#[test]
fn ten_hits_from_one_project_do_not_hide_the_next_best_project() {
    for leader in ["a", "b"] {
        let mut data = enabled();
        data.projects
            .extend([project("b", false), project("c", false), project("d", true)]);
        data.hits = vec![hit(leader, 8.0, "물결"); 10];
        data.hits
            .extend([hit("b", 5.0, "파도"), hit("c", 3.0, "바람")]);
        let (s, f) = service(data);
        let result = s.find(query("바다")).unwrap();
        assert_eq!(
            result
                .candidates
                .iter()
                .map(|c| c.project_id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert_eq!(result.excerpts.len(), 10);
        let data = f.0.lock().unwrap();
        assert!(
            data.searches
                .iter()
                .all(|search| search.allowed_projects == ["a", "b", "c"])
        );
        assert!(
            data.searches
                .iter()
                .any(|search| search.limit > 10 && search.excerpt_chars == 0)
        );
    }
}

#[test]
fn retry_checks_new_locks_and_rejects_a_different_work_for_the_same_attempt() {
    let (s, f) = service(Data {
        pieces: vec![piece("a", "1", "노란 꽃")],
        ..enabled()
    });
    let mut request = LendRequest {
        current_project: None,
        ..loan()
    };
    let first = s.lend(request.clone()).unwrap();
    s.lock(LockRequest {
        project_id: "a".into(),
        expected_generation: 3,
        locked: true,
    })
    .unwrap();
    assert!(s.lend(request.clone()).unwrap().lends.is_empty());
    request.granted_projects = vec!["a".into()];
    assert_eq!(s.lend(request.clone()).unwrap(), first);
    request.work_id = "다른 일".into();
    assert_eq!(s.lend(request), Err(refused("attempt_work_mismatch")));
    assert_eq!(f.0.lock().unwrap().lends, first.lends);
}

#[test]
fn forget_preserves_provider_qualified_keys_without_merging_two_providers() {
    let (s, _) = service(Data {
        source_ids: vec!["codex:t:1".into()],
        originals: vec!["claude:t:1".into(), "codex:t:1".into()],
        ..enabled()
    });
    let forgotten = s
        .forget(ForgetRequest {
            project_id: "a".into(),
            expected_generation: 3,
        })
        .unwrap();
    assert_eq!(forgotten.source_ids, ["claude:t:1", "codex:t:1"]);
}

#[test]
fn clearing_can_be_retried_after_stop_delete_or_count_failure() {
    for stage in ["stop", "clear", "count"] {
        let mut data = enabled();
        data.status.progress.read_talks = 1;
        data.status.progress.total_talks = 2;
        data.hits.push(hit("a", 1.0, "기록"));
        data.fail_clear_at = Some(stage);
        let (s, f) = service(data);
        let request = ClearIndexRequest { project_id: None };
        assert_eq!(
            s.clear_index(request.clone()),
            Err(ProjectContextError::Stale)
        );
        {
            let mut data = f.0.lock().unwrap();
            assert_eq!(data.status.progress.read_talks, 1);
            assert_eq!(
                data.status.progress.state == ReadState::Reading,
                stage == "stop"
            );
            assert_eq!(data.hits.is_empty(), stage == "count");
            data.fail_clear_at = None;
        }
        let status = s.clear_index(request).unwrap();
        assert_eq!(
            status.progress,
            ReadProgress {
                state: ReadState::Stopped,
                total_talks: 2,
                ..Default::default()
            }
        );
        assert!(f.0.lock().unwrap().hits.is_empty());
    }
}

#[test]
fn list_keeps_the_collectors_counts_and_enabling_only_adds_locks() {
    let (s, f) = service(Data {
        projects: vec![project("a", true)],
        discovered: vec![project("a", false), project("b", false)],
        ..Default::default()
    });
    let before = s.list().unwrap();
    assert_eq!(before.projects[0].talks, 7);
    assert_eq!(before.projects[1].talks, 8);
    s.configure(ConfigureRequest {
        enabled: true,
        locked_projects: vec!["b".into()],
    })
    .unwrap();
    let after = s.list().unwrap();
    assert!(after.projects.iter().all(|entry| entry.project.locked));
    assert_eq!(after.projects[0].talks, 7);
    assert_eq!(after.projects[1].talks, 8);
    assert_eq!(f.0.lock().unwrap().projects.len(), 2);
}

#[test]
fn a_forgotten_project_from_an_old_listing_cannot_be_silently_enabled_or_written() {
    let (s, f) = service(enabled());
    s.forget(ForgetRequest {
        project_id: "a".into(),
        expected_generation: 3,
    })
    .unwrap();
    s.configure(ConfigureRequest {
        enabled: false,
        locked_projects: vec![],
    })
    .unwrap();
    // 목록에서 고른 뒤 잊기가 끝나, 오래된 목록을 등록해도 장부가 넣지 않는 경우다.
    f.0.lock().unwrap().discovered.push(project("a", false));
    let turn_on = ConfigureRequest {
        enabled: true,
        locked_projects: vec!["a".into()],
    };
    assert_eq!(s.configure(turn_on), Err(ProjectContextError::Stale));
    assert!(!s.status().unwrap().enabled);
    s.configure(ConfigureRequest {
        enabled: true,
        locked_projects: vec![],
    })
    .unwrap();
    assert_eq!(
        s.put_piece(put(piece("a", "2", "노란 꽃"))),
        Err(ProjectContextError::Stale)
    );
    assert!(f.0.lock().unwrap().projects.is_empty());
}

#[test]
fn known_projects_are_the_ledgers_with_the_lock_of_now_and_read_no_source() {
    let (s, _) = service(Data {
        discovered: vec![project("new", false)],
        ..enabled()
    });
    assert_eq!(s.known().unwrap(), [project("a", false)]);
    s.lock(LockRequest {
        project_id: "a".into(),
        locked: true,
        expected_generation: 3,
    })
    .unwrap();
    assert_eq!(s.known().unwrap(), [project("a", true)]);

    let (off, f) = service(Data::default());
    assert_eq!(off.known(), Err(ProjectContextError::Disabled));
    assert!(f.0.lock().unwrap().calls.is_empty());
}

/// 허용 목록을 정한 찾기가 끝나기 전에는 잠금도 끝나지 않는다. 잠금이 끝난 뒤의 찾기에는 그 글이 없다.
#[test]
fn a_lock_waits_for_the_running_search_and_the_next_search_obeys_it() {
    let (mut s, _) = service(Data {
        projects: vec![project("a", false), project("b", false)],
        hits: vec![hit("b", 1.0, "가을 정원은 넓다")],
        ..enabled()
    });
    let ((started, begun), (release, wait)) = (channel(), channel::<()>());
    let gate = Mutex::new(Some((started, wait)));
    s.inputs.now_ms = Box::new(move || {
        let first = gate.lock().unwrap().take();
        if let Some((started, wait)) = first {
            started.send(()).unwrap();
            let _ = wait.recv();
        }
        NOW
    });
    let lock = || {
        s.lock(LockRequest {
            project_id: "b".into(),
            locked: true,
            expected_generation: 3,
        })
    };
    std::thread::scope(|scope| {
        let finding = scope.spawn(|| s.find(query("가을 정원")));
        begun.recv().unwrap();
        let (entering, entered) = channel();
        let locking = scope.spawn(move || {
            entering.send(()).unwrap();
            lock()
        });
        entered.recv().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(!locking.is_finished());
        drop(release);
        assert_eq!(finding.join().unwrap().unwrap().excerpts.len(), 1);
        locking.join().unwrap().unwrap();
    });
    let after = s.find(query("가을 정원")).unwrap();
    assert!(after.excerpts.is_empty() && after.has_locked);
}

fn within_20_seconds(done: impl Fn() -> bool) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !done() && std::time::Instant::now() < deadline {
        std::thread::yield_now();
    }
    done()
}

/// 화면은 상태를 보고 거둘 동의가 있는지 정한다. 먼저 온 동의와 거두기가 목록이나 다른 요청의 뒤에서 기다리고 있어도
/// 상태는 그 답을 보인다 (#4656).
#[test]
fn a_status_shows_the_answer_that_came_before_it() {
    let ahead: [&[&str]; 3] = [&[], &["list"], &["list", "lock"]];
    for (read, ahead) in [true, false]
        .map(|read| ahead.map(|it| (read, it)))
        .concat()
    {
        let mut data = enabled();
        data.status.claude_talks = !read;
        let (s, f) = service(data);
        let s = &s;
        let arrived = |count: usize| {
            let count = count as u64;
            let came = || s.order.numbers.lock().unwrap().next == count;
            assert!(within_20_seconds(came));
        };
        std::thread::scope(|threads| {
            // 장부와 원본이 답하지 않는다.
            let stuck = f.0.lock().unwrap();
            for (before, request) in ahead.iter().enumerate() {
                threads.spawn(move || match *request {
                    "list" => drop(s.list().unwrap()),
                    _ => drop(s.lock(lock_a()).unwrap()),
                });
                arrived(before + 1);
            }
            let answer = threads.spawn(|| s.set_claude(read).unwrap().claude_talks);
            arrived(ahead.len() + 1);
            let status = threads.spawn(|| s.status().unwrap().claude_talks);
            arrived(ahead.len() + 2);
            drop(stuck);
            assert_eq!(answer.join().unwrap(), read);
            assert_eq!(status.join().unwrap(), read, "behind {ahead:?}");
        });
    }
}

fn lock_a() -> LockRequest {
    LockRequest {
        project_id: "a".into(),
        locked: true,
        expected_generation: 3,
    }
}

/// 목록은 대화가 많으면 몇 초가 걸린다. 바꾸는 요청이 없으면 물음과 상태는 도는 목록을 기다리지 않는다.
#[test]
fn reads_do_not_wait_for_a_running_list() {
    let (mut s, _) = service(enabled());
    let ((started, begun), (release, wait)) = (channel(), channel::<()>());
    let gate = Mutex::new(Some((started, wait)));
    s.inputs.list_projects = Box::new(move |_| {
        let first = gate.lock().unwrap().take();
        if let Some((started, wait)) = first {
            started.send(()).unwrap();
            let _ = wait.recv();
        }
        Ok(Vec::new())
    });
    std::thread::scope(|scope| {
        let listing = scope.spawn(|| s.list().unwrap());
        begun.recv().unwrap();
        let reads = scope.spawn(|| {
            s.known().unwrap();
            s.status().unwrap();
            s.find(query("가을 정원")).unwrap();
            s.lends(&[]).unwrap();
            s.list().unwrap();
        });
        let answered = within_20_seconds(|| reads.is_finished());
        assert!(!listing.is_finished());
        drop(release);
        assert!(answered);
    });
}

/// 차례가 한 번이라도 넘어가지 않으면 그 뒤의 모든 요청이 멈춘다.
#[test]
fn a_panic_or_a_broken_lock_does_not_stop_the_requests_behind_it() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let (mut s, _) = service(enabled());
    s.inputs.list_projects = Box::new(|_| panic!("목록이 패닉한다"));
    let requests = std::thread::spawn(move || {
        let in_turn = || {
            let _turn = s.order.wait();
            panic!("차례를 쥔 채 패닉한다")
        };
        assert!(catch_unwind(AssertUnwindSafe(in_turn)).is_err());
        assert!(s.status().unwrap().enabled);
        // 쓰기로 쥔 채 패닉한다. 그 뒤로 잠금은 오류를 준다.
        assert!(catch_unwind(AssertUnwindSafe(|| s.set_claude(true))).is_err());
        let broken = Err(ProjectContextError::Storage("project_context_state".into()));
        for _ in 0..2 {
            assert_eq!(s.status(), broken);
            assert_eq!(s.set_claude(false), broken);
        }
    });
    assert!(within_20_seconds(|| requests.is_finished()));
    requests.join().unwrap();
}

/// 글자에는 봇의 검색어를 쓰고 뜻에는 사람의 말을 쓴다. 모델이 없거나 고장 나면 글자만으로 찾는다.
#[test]
fn the_meaning_is_the_one_of_the_words_that_were_said() {
    let found = |vector: Option<Vec<f32>>| {
        let (s, f) = service(Data {
            hits: vec![hit("a", 1.0, "환불은 사흘 전까지")],
            vector,
            ..enabled()
        });
        let request = FindRequest {
            terms: vec!["환불".into()],
            ..query("돈은 언제 돌려주지?")
        };
        let found = s.find(request.clone()).unwrap();
        assert_eq!(f.0.lock().unwrap().embedded.len(), 1);
        let once = f.0.lock().unwrap().searches.len();
        s.find_more(request).unwrap();
        let data = f.0.lock().unwrap();
        // 뜻은 물을 때마다 한 번만 만든다.
        assert_eq!(data.embedded, ["돈은 언제 돌려주지?"; 2]);
        // 다시 들을 때도 뜻은 하나다. 처음 물은 말로 글자를 다시 찾는 것은 한 번뿐이다.
        assert_eq!(data.searches.len(), once * 2 + 1 + 3);
        assert_eq!(data.searches.last().unwrap().allowed_projects, ["a"]);
        for (at, search) in data.searches.iter().enumerate() {
            if at == once * 2 {
                assert_eq!(search.terms, ["돈은", "언제", "돌려주지?"]);
            } else {
                assert_eq!(search.terms, ["환불"]);
            }
        }
        let first = data.searches[0].meaning.clone();
        assert!(data.searches.iter().all(|it| it.meaning == first));
        (found, first)
    };
    let (letters, none) = found(None);
    assert_eq!((letters.excerpts.len(), none), (1, None));
    assert_eq!(found(Some(vec![])), (letters.clone(), None));
    assert_eq!(found(Some(vec![1.0])), (letters, Some(vec![1.0])));
}

/// 같은 글을 다시 적을 때도 새 글을 쓴 봇이 본 프로젝트를 잃지 않는다. 앞의 조각이 사람의 말이면 그대로 보인다.
#[test]
fn the_same_text_from_a_bot_that_saw_another_project_is_hidden_with_that_project() {
    let person = || Piece {
        source_kind: SourceKind::Said,
        author: PieceAuthor::Person {},
        ..piece("a", "1", "노란 꽃")
    };
    let fact = |id: &str, text: &str| Piece {
        source_kind: SourceKind::Commit,
        ..piece("a", id, text)
    };
    let marked = || fact("2/saw/b", "노란 꽃");
    for (first, second, kept, hidden) in [
        (fact("1", "노란 꽃"), marked(), "2/saw/b", true),
        (fact("2", "노란 꽃"), marked(), "2/saw/b", true),
        (person(), marked(), "1", false),
        (marked(), person(), "1", false),
    ] {
        let (s, f) = service(Data {
            projects: vec![project("a", false), project("b", false)],
            ..enabled()
        });
        s.put_piece(put(first)).unwrap();
        assert_eq!(s.put_piece(put(second.clone())).unwrap().id, kept);
        // 다시 보내도 같다.
        assert_eq!(s.put_piece(put(second)).unwrap().id, kept);
        let pieces = f.0.lock().unwrap().pieces.clone();
        let current: Vec<_> = pieces.iter().filter(|it| it.covered_by.is_none()).collect();
        assert_eq!(current.len(), 1, "{pieces:?}");
        let request = |attempt: &str| LendRequest {
            attempt_id: attempt.into(),
            pieces: vec![reference("a", kept)],
            ..loan()
        };
        let shown = |attempt: &str| {
            let found = s.find(query("노란 꽃")).unwrap();
            let lent = s.lend(request(attempt)).unwrap().lends;
            assert_eq!(found.pieces.len(), lent.len());
            // 다른 프로젝트를 본 봇의 글은 카드에 섞지 않는다.
            let card = found.cards.iter().any(|it| it.text.contains("노란 꽃"));
            assert_eq!(card, !hidden);
            !lent.is_empty()
        };
        assert!(shown("열림"));
        f.0.lock().unwrap().projects[1].locked = true;
        assert_eq!(shown("잠김"), !hidden);
        f.0.lock().unwrap().projects.pop();
        assert_eq!(shown("잊음"), !hidden);
    }
    // 이미 쓰는 id 를 덮지 않는다.
    let (s, _) = service(enabled());
    s.put_piece(put(fact("1", "노란 꽃"))).unwrap();
    s.put_piece(put(fact("2/saw/b", "파란 꽃"))).unwrap();
    let used = Err(refused("piece_id_in_use"));
    assert_eq!(s.put_piece(put(marked())), used);
    // 옛 판이 표시 없이 적은 것을 사람이 고쳤다. 표시를 붙인 앞의 글이 돌아와 나란히 남지 않는다.
    let edit = EditPieceRequest {
        piece: reference("a", "1"),
        ask: None,
        text: "하얀 꽃".into(),
        expected_generation: 3,
    };
    s.edit_piece(edit).unwrap();
    assert_eq!(s.put_piece(put(fact("1/saw/b", "노란 꽃"))), used);
    // 표시가 있는 것을 고친 뒤에, 표시가 없거나 다른 앞의 글이 와도 같다.
    let edit = EditPieceRequest {
        piece: reference("a", "2/saw/b"),
        ask: None,
        text: "검은 꽃".into(),
        expected_generation: 3,
    };
    s.edit_piece(edit).unwrap();
    for id in ["2", "2/saw/c"] {
        assert_eq!(s.put_piece(put(fact(id, "파란 꽃"))), used, "{id}");
    }
}
