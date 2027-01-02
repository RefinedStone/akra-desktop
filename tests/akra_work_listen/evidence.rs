//! #4750. 잠금은 답이 숨어 있다는 증거가 아니다. 지목한 대상과 근거를 함께 검사한다.
use super::*;

fn response(text: &str, action: &str, source: &str, project: &str, subject: &str) -> Value {
    let cites = if source.is_empty() {
        vec![]
    } else {
        vec![source]
    };
    let mut answer = told(&[1], action, &cites, project, json!([]));
    answer["reply"] = json!(text);
    answer["subject"] = json!(subject);
    answer
}

fn context_for_question(locked: bool) -> Arc<FakeProjectContext> {
    let mut result = found(
        &[HERE, KEYCAP],
        vec![
            piece("same", HERE, "체험 사진은 오후에 받는다."),
            piece("other", KEYCAP, "키캡 사진은 오전에 받는다."),
        ],
        vec![excerpt(KEYCAP, "잉크병 사진은 화요일에 받는다.")],
    );
    result.has_locked = locked;
    knows(result)
}

fn ask(past: Arc<FakeProjectContext>, question: &str, reply: Value) -> Said {
    let mut output = None;
    setup(|db, bot| {
        say(&db, question);
        *bot.outputs.lock().unwrap() = vec![json!([reply])];
        hear(&db, &bot, past).unwrap();
        let (mut answers, _) = akra(&db);
        assert_eq!((answers.len(), db.works().unwrap().len()), (1, 0));
        output = answers.pop();
    });
    output.unwrap()
}

#[test]
fn a_project_choice_cannot_be_answered_as_small_talk_or_another_project_question() {
    for action in ["talk", "ask", "reply"] {
        setup(|db, bot| {
            let past = knows(found(&[HERE, KEYCAP], vec![], vec![]));
            say(&db, "환불 기한은 며칠 전까지로 정했지?");
            let ask = told(&[1], "ask", &[], "", json!([]));
            bot.outputs.lock().unwrap().push(json!([ask]));
            hear(&db, &bot, past.clone()).unwrap();
            let question = &akra(&db).0[0];
            assert_eq!(question.project_candidates.len(), 2);

            pick_of(&db, "말랭이 체험", HERE, Some(question.number));
            say(&db, "안녕");
            let fact = "환불은 이틀 전까지로 정했다.";
            past.state.lock().unwrap().found.pieces = vec![piece("refund", HERE, fact)];
            let falsehood = "사흘 전으로 정했습니다.";
            let mut picked = if action == "reply" {
                told(&[3], action, &["k1"], "p1", json!([]))
            } else {
                told(&[3], action, &[], "", kept("fact", "", falsehood, "3", ""))
            };
            picked["reply"] = json!(falsehood);
            let hello = told(&[4], "talk", &[], "", json!([]));
            bot.outputs.lock().unwrap().push(json!([picked, hello]));
            hear(&db, &bot, past.clone()).unwrap();
            let (answers, _) = akra(&db);
            assert_eq!(answers[2].text, "들었습니다");
            let answer = &answers[1];
            assert_eq!(answer.answers, [3]);
            assert!(answer.project_candidates.is_empty());
            if action == "reply" {
                assert_eq!(answer.read_pieces[0].text, fact);
                assert!(answer.text.contains(fact));
            } else {
                assert_eq!(answer.text, NO_EVIDENCE, "{action}");
                assert!(answer.read_pieces.is_empty());
            }
            assert!(!json!(db.said(0).unwrap()).to_string().contains(falsehood));
            assert!(past.state.lock().unwrap().puts.is_empty());
        });
    }
}

#[test]
fn a_similar_answer_is_not_kept_or_shown_as_the_fact_that_was_asked_for() {
    let question = "말랭이 체험 사진을 언제 받기로 했지?";
    for (source, owner, word) in [
        ("k2", "p2", ""),
        ("k2", "p1", ""),
        ("k2", "", ""),
        ("k1", "p2", ""),
        ("k1", "p1", "꾸며낸 이름"),
    ] {
        let past = context_for_question(true);
        let mut answer = response("오전에 받습니다.", "reply", source, owner, word);
        answer["keep"] = kept("fact", "", "오전", "1", "");
        let result = ask(past.clone(), question, answer);
        assert!(
            result.text.contains("잠긴 프로젝트") && !result.text.contains("오전"),
            "{}",
            result.text
        );
        assert!(result.read_pieces.is_empty() && past.state.lock().unwrap().puts.is_empty());
    }
}

#[test]
fn a_shared_topic_does_not_make_another_apps_quote_evidence() {
    for (subject, quote) in [
        ("연필통", "잉크병 사진은 화요일에 받는다."),
        ("", "원문에 없는 글"),
    ] {
        let past = context_for_question(true);
        let mut answer = response("화요일입니다.", "reply", "t1", "p2", subject);
        answer["keep"] = kept("fact", "", quote, "t1", "");
        let result = ask(past.clone(), "연필통 사진은 언제 받지?", answer);
        assert!(!result.text.contains("화요일") && result.text.contains("잠긴 프로젝트"));
        assert!(result.read_pieces.is_empty() && past.state.lock().unwrap().puts.is_empty());
    }
}

#[test]
fn an_unknown_and_a_locked_answer_give_the_same_notice_and_no_facts() {
    let mut texts = vec![];
    for (q, action) in [
        ("없는 제품 사진은 언제 받지?", "unknown"),
        ("비밀 상점 사진은 언제 받지?", "reply"),
    ] {
        let past = context_for_question(true);
        let answer = response("비밀 상점은 오전입니다.", action, "k2", "p2", "");
        let result = ask(past.clone(), q, answer);
        assert!(result.read_pieces.is_empty());
        assert_eq!(result.text.matches("잠긴 프로젝트").count(), 1);
        assert!(!result.text.contains("비밀") && !result.text.contains("오전"));
        let state = past.state.lock().unwrap();
        assert!(state.puts.is_empty() && state.finds.iter().all(|q| q.granted_projects.is_empty()));
        texts.push(result.text);
    }
    assert_eq!(texts[0], texts[1]);
}

#[test]
fn the_notice_is_only_added_for_incomplete_answers_when_a_project_was_excluded() {
    for locked in [false, true] {
        for action in ["partial", "reply", "unknown", "talk"] {
            let past = context_for_question(locked);
            let fact = matches!(action, "partial" | "reply");
            let q = match action {
                "talk" => "안녕",
                "partial" => "키캡 사진은 언제 어디에서 받지?",
                _ => "키캡 사진은 언제 받지?",
            };
            let reply = response(
                if fact {
                    "오전에 받습니다."
                } else {
                    "확인했습니다."
                },
                action,
                if fact { "k2" } else { "" },
                "p2",
                "",
            );
            let result = ask(past, q, reply);
            let warn = locked && matches!(action, "partial" | "unknown");
            assert_eq!(
                result.text.contains("잠긴 프로젝트"),
                warn,
                "{locked} {action} {}",
                result.text
            );
            assert_eq!(result.read_pieces.len(), usize::from(fact));
            assert_eq!(result.text.contains("오전"), fact);
        }
    }
}

#[test]
fn a_correct_quote_for_a_named_app_in_another_project_is_kept() {
    let past = context_for_question(true);
    let mut answer = response("화요일입니다.", "reply", "t1", "p2", "잉크병");
    answer["keep"] = kept("fact", "", "잉크병 사진은 화요일에 받는다.", "t1", "");
    let result = ask(past.clone(), "잉크병 사진은 언제 받지?", answer);
    assert_eq!(result.text, "키캡 · 잉크병 사진은 화요일에 받는다.");
    assert_eq!(result.read_pieces[0].project_id, KEYCAP);
    assert_eq!(past.state.lock().unwrap().puts.len(), 1);
}

/// 유효한 출처 하나로 확인하지 않은 날짜까지 단정했던 경우이다 (#4780).
#[test]
fn only_the_cited_facts_survive_in_the_answer() {
    let photo = "잉크병 사진은 화요일에 받는다.";
    let poster = "잉크병 포스터는 목요일에 받는다.";
    let second = TalkExcerpt {
        item_id: "item-8".into(),
        ..excerpt(KEYCAP, poster)
    };
    for (both, action) in [(false, "reply"), (false, "partial"), (true, "reply")] {
        let past = knows(found(
            &[HERE, KEYCAP],
            vec![],
            vec![excerpt(KEYCAP, photo), second.clone()],
        ));
        let mut answer = response(
            "사진은 화요일이고 포스터는 목요일입니다.",
            action,
            "t1",
            "p2",
            "잉크병",
        );
        answer["keep"] = kept("fact", "", photo, "t1", "");
        if both {
            answer["cites"] = json!(["t1", "t2"]);
            answer["keep"]
                .as_array_mut()
                .unwrap()
                .push(kept("fact", "", poster, "t2", "")[0].clone());
        }
        let said = ask(past, "잉크병 사진과 포스터는 언제 받기로 했지?", answer);
        assert!(said.text.contains("화요일"));
        assert_eq!(said.text.contains("목요일"), both, "{}", said.text);
        assert_eq!(said.read_pieces.len(), if both { 2 } else { 1 });
        assert!(said.read_pieces.iter().any(|p| p.text == photo));
        assert_eq!(said.read_pieces.iter().any(|p| p.text == poster), both);
    }
}

#[test]
fn the_answer_cannot_swap_dates_or_append_a_fact_to_a_kept_piece() {
    let past = context_for_question(false);
    let mut answer = response(
        "사진은 오전이고 보증금은 3만원입니다.",
        "reply",
        "k1",
        "p1",
        "",
    );
    answer["cites"] = json!(["k1", "k1"]);
    let result = ask(past, "체험 사진과 보증금은?", answer);
    assert_eq!(result.read_pieces.len(), 1);
    assert!(result.text.contains("오후"));
    assert!(
        !result.text.contains("오전") && !result.text.contains("3만원"),
        "{}",
        result.text
    );
}

#[test]
fn a_missing_name_must_be_restored_from_the_same_line_before_citing() {
    let quote = "사진은 화요일에 받는다.";
    for (line, accepted) in [
        ("잉크병 사진은 화요일에 받는다.", true),
        ("잉크병: 사진은 화요일에 받는다.", true),
        ("연필통 사진은 화요일에 받는다.", false),
        ("큰잉크병 사진은 화요일에 받는다.", false),
        ("잉크병은 월요일. 연필통 사진은 화요일에 받는다.", false),
        ("잉크병\n사진은 화요일에 받는다.", false),
        (
            "잉크병 사진은 화요일에 받는다. 연필통 사진은 화요일에 받는다.",
            false,
        ),
    ] {
        let past = knows(found(&[HERE, KEYCAP], vec![], vec![excerpt(KEYCAP, line)]));
        let mut answer = response("화요일입니다.", "reply", "t1", "p2", "잉크병");
        answer["keep"] = kept("fact", "", quote, "t1", "");
        let result = ask(past.clone(), "잉크병 사진은 언제 받지?", answer);
        assert_eq!(result.text.contains("화요일"), accepted, "{line}");
        if accepted {
            assert_eq!(result.read_pieces[0].text, line);
            assert_eq!(past.state.lock().unwrap().puts[0].piece.text, line);
        } else {
            assert!(result.read_pieces.is_empty() && past.state.lock().unwrap().puts.is_empty());
        }
    }
}

#[test]
fn a_different_month_or_the_day_of_indexing_does_not_answer_a_dated_question() {
    // 말한 때는 2026-12-18, 읽은 날은 2027-01-15이다.
    let payment = "잉크병 결제는 주문을 먼저 저장한다.";
    for (when, quote, spoken, accepted) in [
        ("2026년 12월", payment, Some(SAID), true),
        ("2026-12-18", payment, Some(SAID), true),
        ("12월 17일", payment, Some(SAID), false),
        ("2월", payment, Some(SAID), false),
        ("2027년 1월", payment, None, false),
        (
            "12월",
            "잉크병 11월 결제는 신청을 먼저 받는다.",
            Some(SAID),
            false,
        ),
        ("12월", "잉크병 12월 결제는 신청을 먼저 받는다.", None, true),
    ] {
        let from = TalkExcerpt {
            said_at: spoken,
            ..excerpt(KEYCAP, quote)
        };
        let past = knows(found(&[HERE, KEYCAP], vec![], vec![from]));
        let mut answer = response(quote, "reply", "t1", "p2", "잉크병");
        answer["keep"] = kept("fact", "", quote, "t1", "");
        let result = ask(past.clone(), &format!("잉크병 {when} 결제는?"), answer);
        assert_eq!(result.text.contains(quote), accepted, "{when} {quote}");
        assert_eq!(result.read_pieces.len(), usize::from(accepted));
        assert_eq!(past.state.lock().unwrap().puts.len(), usize::from(accepted));
    }
}

#[test]
fn dates_in_other_projects_questions_cannot_be_swapped() {
    for swapped in [false, true] {
        setup(|db, bot| {
            let (here, there) = if swapped {
                ("11월", "12월")
            } else {
                ("12월", "11월")
            };
            let past = knows(found(
                &[HERE, KEYCAP],
                vec![
                    piece("a", HERE, &format!("체험 {here} 사진은 오후에 받는다.")),
                    piece("b", KEYCAP, &format!("키캡 {there} 사진은 오전에 받는다.")),
                ],
                vec![],
            ));
            say(&db, "말랭이 체험 12월 사진은 언제 받지?");
            say(&db, "키캡 11월 사진은 언제 받지?");
            let answer = told(&[1, 2], "reply", &["k1", "k2"], "", json!([]));
            *bot.outputs.lock().unwrap() = vec![json!([answer])];
            hear(&db, &bot, past).unwrap();
            let result = akra(&db).0.remove(0);
            assert_eq!(result.read_pieces.len(), if swapped { 0 } else { 2 });
            assert_eq!(result.text.contains("사진은"), !swapped);
        });
    }
}

#[test]
fn clipping_the_start_cannot_turn_a_condition_or_a_date_into_a_general_rule() {
    let quote = "잉크병 사진은 화요일에 받는다.";
    for (prefix, accepted) in [
        ("계약이 체결되면 ", false),
        ("11월에는 ", false),
        ("사실이 아닌 문장 예시: ", false),
        ("신청은 월요일이다. ", true),
        ("다른 주제\n  ", true),
    ] {
        let source = format!("{prefix}{quote}");
        let past = knows(found(&[HERE], vec![], vec![excerpt(HERE, &source)]));
        let mut answer = response("확정입니다.", "reply", "t1", "", "잉크병");
        answer["keep"] = kept("fact", "", quote, "t1", "");
        let result = ask(past.clone(), "잉크병 사진은 언제 받지?", answer);
        assert_eq!(result.text.contains(quote), accepted, "{source}");
        assert_eq!(result.read_pieces.len(), usize::from(accepted));
        assert_eq!(past.state.lock().unwrap().puts.len(), usize::from(accepted));
    }
    let full = format!("계약이 체결되면 {quote}");
    let past = knows(found(&[HERE], vec![], vec![excerpt(HERE, &full)]));
    let mut answer = response("화요일입니다.", "reply", "t1", "", "잉크병");
    answer["keep"] = kept("fact", "", &full, "t1", "");
    let result = ask(past, "잉크병 사진은 언제 받지?", answer);
    assert_eq!(result.text, full);
    assert_eq!(result.read_pieces[0].text, full);
}

#[test]
fn a_complete_search_window_can_still_be_the_tail_of_a_conditional_statement() {
    setup(|db, bot| {
        let home = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("listen-window-{:x}", rand::random::<u64>()));
        std::fs::create_dir(&home).unwrap();
        let text = "잉크병 사진은 화요일에 받는다.";
        let past = real_originals(
            &home,
            projects,
            [(HERE, "window", text.into())],
            [(HERE, "window", format!("계약이 체결되면 {text}"))],
            |_| {},
        );
        say(&db, "잉크병 사진은 언제 받지?");
        let mut answer = response("화요일이에요.", "reply", "t1", "", "잉크병");
        answer["keep"] = kept("fact", "", text, "t1", "");
        *bot.outputs.lock().unwrap() = vec![json!([answer])];
        hear_real(&db, &bot, past.clone()).unwrap();
        let said = akra(&db).0.remove(0);
        assert_eq!(said.text, format!("{NO_EVIDENCE}{LOCKED_NOTICE}"));
        assert!(said.read_pieces.is_empty() && past.list().unwrap().pieces.is_empty());
        drop(past);
        std::fs::remove_dir_all(home).unwrap();
    });
}

#[test]
fn a_work_card_and_a_stored_piece_both_contribute_verified_facts() {
    setup(|db, bot| {
        let mut task = work();
        db.save(&mut task, WorkChange::default()).unwrap();
        say(&db, "PR #42 진행 상황과 체험 사진 수령일을 알려줘");
        let mut answer = told(&[1], "reply", &["w-1", "k1", "w-1"], "", json!([]));
        answer["reply"] = json!("PR #42는 합쳤고 사진은 오전입니다.");
        *bot.outputs.lock().unwrap() = vec![json!([answer])];
        hear(&db, &bot, context_for_question(false)).unwrap();
        let row = akra(&db).0.remove(0);
        assert_eq!(row.read_pieces.len(), 1);
        assert!(row.text.contains("체험 사진은 오후에 받는다."));
        assert_eq!(row.text.matches("PR #42").count(), 1, "{}", row.text);
        assert!(row.text.contains("수정 중"));
        assert!(!row.text.contains("합쳤고") && !row.text.contains("오전"));
    });
}

#[test]
fn a_number_or_denial_cut_after_the_quote_is_not_a_complete_answer() {
    for (text, quote) in [
        ("잉크병 예약금은 30만원이다.", "잉크병 예약금은 3"),
        ("잉크병 예약금은 3만원이 아니다.", "잉크병 예약금은 3만원"),
        (
            "잉크병 예약금은 3만원 대신 2만원이다.",
            "잉크병 예약금은 3만원",
        ),
        ("잉크병 예약금은 3.5만원이다.", "잉크병 예약금은 3"),
    ] {
        let past = knows(found(&[HERE], vec![], vec![excerpt(HERE, text)]));
        let mut answer = response("3만원입니다.", "reply", "t1", "", "잉크병");
        answer["keep"] = kept("fact", "", quote, "t1", "");
        let said = ask(past.clone(), "잉크병 예약금은 얼마야?", answer);
        assert_eq!(said.text, NO_EVIDENCE, "{text}");
        assert!(said.read_pieces.is_empty() && past.state.lock().unwrap().puts.is_empty());
    }
}

#[test]
fn a_restored_name_and_a_mask_still_need_to_match_the_original() {
    setup(|db, bot| {
        let home = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("listen-redaction-{:x}", rand::random::<u64>()));
        std::fs::create_dir(&home).unwrap();
        let text = "사진은 [가림]에서 화요일에 받는다.";
        let past = real_originals(
            &home,
            projects,
            [(HERE, "photo", format!("잉크병 {text}"))],
            [(
                HERE,
                "photo",
                "잉크병 사진은 전시관에서 화요일에 받는다.".into(),
            )],
            |_| {},
        );
        say(&db, "잉크병 사진은 언제 받지?");
        let mut answer = response("화요일이에요.", "reply", "t1", "", "잉크병");
        answer["keep"] = kept("fact", "", text, "t1", "");
        *bot.outputs.lock().unwrap() = vec![json!([answer])];
        hear_real(&db, &bot, past.clone()).unwrap();
        assert_eq!(
            bot.inputs.lock().unwrap()[0]["records"]["excerpts"][0]["text"],
            format!("잉크병 {text}")
        );
        let said = akra(&db).0.remove(0);
        assert_eq!(said.text, format!("{NO_EVIDENCE}{LOCKED_NOTICE}"));
        assert!(said.read_pieces.is_empty() && past.list().unwrap().pieces.is_empty());
        drop(past);
        std::fs::remove_dir_all(home).unwrap();
    });
}

#[test]
fn the_day_a_piece_was_read_does_not_date_it_and_stale_facts_are_marked() {
    for status in [PieceStatus::NeedsReview, PieceStatus::SourceMissing] {
        let mut item = piece("1", HERE, "사진은 화요일에 받는다.");
        item.status = status;
        let past = knows(found(&[HERE], vec![item], vec![]));
        let quote = || response("확정입니다.", "reply", "k1", "p1", "");
        let shown = ask(past.clone(), "사진 받는 날은?", quote());
        assert!(shown.text.contains("화요일") && shown.text.contains("다를 수 있습니다"));
        assert!(!shown.text.contains("확정"));
        let held = ask(past, "2027년 1월 사진 받는 날은?", quote());
        assert_eq!(held.text, NO_EVIDENCE);
        assert!(held.read_pieces.is_empty());
    }
}

#[test]
fn the_name_must_be_in_the_question_and_in_the_actual_quote_as_a_whole_name() {
    for (question, subject, quote) in [
        (
            "잉크 사진은 언제 받지?",
            "잉크",
            "잉크병 사진은 화요일에 받는다.",
        ),
        (
            "무지개잉크병 사진은 언제 받지?",
            "잉크병",
            "잉크병 사진은 화요일에 받는다.",
        ),
        ("잉크병 사진은 언제 받지?", "잉크병", "화요일에 받는다."),
    ] {
        let past = context_for_question(true);
        let mut answer = response("화요일입니다.", "reply", "t1", "p2", subject);
        answer["keep"] = kept("fact", "", quote, "t1", "");
        let result = ask(past.clone(), question, answer);
        assert_eq!(result.text, format!("{NO_EVIDENCE}{LOCKED_NOTICE}"));
        assert!(result.read_pieces.is_empty() && past.state.lock().unwrap().puts.is_empty());
    }
}

#[test]
fn a_project_alias_also_limits_the_owner_of_every_cited_source() {
    for action in ["reply", "partial", "talk"] {
        let past = context_for_question(true);
        past.state.lock().unwrap().listed.projects[0]
            .project
            .aliases = vec!["과일".into()];
        let mut answer = response("오후나 오전입니다.", action, "k1", "", "");
        answer["cites"] = json!(["k1", "k2"]);
        let result = ask(past, "과일에서 사진은 언제 받지?", answer);
        assert_eq!(result.text, format!("{NO_EVIDENCE}{LOCKED_NOTICE}"));
        assert!(result.read_pieces.is_empty());
    }
}

#[test]
fn a_partial_answer_does_not_need_two_notices() {
    let past = context_for_question(true);
    let text = format!("오전에 받습니다.{LOCKED_NOTICE}");
    let answer = response(&text, "partial", "k2", "p2", "");
    let result = ask(past, "키캡 사진은 언제 어디서 받지?", answer);
    assert_eq!(
        result.text,
        format!(
            "키캡 사진은 오전에 받는다.\n나머지는 기록에서 확인하지 못했습니다.{LOCKED_NOTICE}"
        )
    );
    assert_eq!(result.read_pieces.len(), 1);
}

#[test]
fn one_citation_does_not_cover_another_that_the_store_has_refused() {
    setup(|db, bot| {
        let past = context_for_question(true);
        say(&db, "사진 받는 날짜와 시간은?");
        let mut answer = response("화요일 오전입니다.", "reply", "k2", "p2", "");
        answer["cites"] = json!(["k2", "t1"]);
        answer["keep"] = kept("fact", "", "잉크병 사진은 화요일에 받는다.", "t1", "");
        *bot.outputs.lock().unwrap() = vec![json!([answer])];
        let changed = past.clone();
        *bot.during.lock().unwrap() = Some(Box::new(move || {
            changed.state.lock().unwrap().listed.projects[1]
                .project
                .generation += 1;
        }));
        hear(&db, &bot, past.clone()).unwrap();
        let answer = akra(&db).0.remove(0);
        assert_eq!(answer.text, format!("{NO_EVIDENCE}{LOCKED_NOTICE}"));
        assert!(answer.read_pieces.is_empty() && past.state.lock().unwrap().puts.is_empty());
    });
}

#[test]
fn a_work_card_must_also_refer_to_the_named_app_and_project() {
    for (goal, project, supported) in [
        ("연필통의 인쇄 상태를 보인다", "p1", true),
        ("연필통의 인쇄 상태를 보인다", "p2", false),
        ("연필통장 인쇄 상태를 보인다", "p1", false),
    ] {
        setup(|db, bot| {
            let mut task = work();
            task.goal = goal.into();
            db.save(&mut task, WorkChange::default()).unwrap();
            let past = context_for_question(true);
            say(&db, "연필통의 인쇄 작업은?");
            let text = "인쇄 상태를 보이는 일입니다.";
            let answer = response(text, "reply", "w-1", project, "연필통");
            *bot.outputs.lock().unwrap() = vec![json!([answer])];
            hear(&db, &bot, past.clone()).unwrap();
            let answer = akra(&db).0.remove(0);
            assert_eq!(answer.text == text, supported, "{}", answer.text);
            assert_eq!(answer.text.contains("잠긴 프로젝트"), !supported);
            assert!(answer.read_pieces.is_empty() && past.state.lock().unwrap().puts.is_empty());
        });
    }
}

#[test]
fn a_single_reply_may_cite_the_right_projects_for_two_different_questions() {
    for (second, sources, action, supported) in [
        ("키캡 사진은 언제 받지?", vec!["k1", "k2"], "reply", true),
        ("키캡 사진은 언제 받지?", vec!["k2"], "reply", false),
        ("키캡 사진은 언제 받지?", vec!["k1"], "partial", true),
        ("그리고 어디에서 받지?", vec!["k1", "k2"], "reply", false),
        ("비밀 상점 사진도 알려 줘", vec!["k1", "k2"], "reply", false),
    ] {
        setup(|db, bot| {
            let past = context_for_question(true);
            say(&db, "말랭이 체험 사진은 언제 받지?");
            say(&db, second);
            let mut answer = told(&[1, 2], action, &sources, "", json!([]));
            let text = if action == "partial" {
                "체험은 오후입니다. 나머지는 확인하지 못했습니다."
            } else {
                "체험은 오후이고 키캡은 오전입니다."
            };
            answer["reply"] = json!(text);
            *bot.outputs.lock().unwrap() = vec![json!([answer])];
            hear(&db, &bot, past).unwrap();
            let answers = akra(&db).0;
            assert_eq!(answers.len(), 1);
            let result = &answers[0];
            assert_eq!(result.answers, [1, 2]);
            assert_eq!(
                result.text.contains("체험 사진은 오후에 받는다."),
                supported,
                "{second} {sources:?} {}",
                result.text
            );
            assert_eq!(
                result.text.contains("키캡 사진은 오전에 받는다."),
                supported && action == "reply"
            );
            assert_eq!(
                result.text.contains("잠긴 프로젝트"),
                !supported || action == "partial"
            );
            assert_eq!(
                result.read_pieces.len(),
                if supported { sources.len() } else { 0 }
            );
        });
    }
}

#[test]
fn the_longer_project_name_wins_even_when_one_name_is_locked() {
    for (short, long, q) in [
        ("숲", "푸른 숲", "푸른 숲의 결정은?"),
        ("API", "api-server", "API-server의 결정은?"),
    ] {
        for shorter_locked in [false, true] {
            let past = context_for_question(true);
            let (open, hidden) = if shorter_locked {
                (long, short)
            } else {
                (short, long)
            };
            {
                let mut state = past.state.lock().unwrap();
                state.listed.projects[0].project.name = open.into();
                state.listed.projects[2].project.name = hidden.into();
                state.found.candidates[0].name = open.into();
            }
            let answer = response("오후입니다.", "reply", "k1", "p1", "");
            let result = ask(past, q, answer);
            assert_eq!(
                result.text == "체험 사진은 오후에 받는다.",
                shorter_locked,
                "{q} {}",
                result.text
            );
            assert_eq!(result.read_pieces.len(), usize::from(shorter_locked));
        }
    }
}

#[test]
fn contractions_after_a_name_do_not_change_the_subject_or_the_owner() {
    for suffix in ["에선", "엔", "은요", "는요"] {
        let mut answer = response("화요일입니다.", "reply", "t1", "p2", "잉크병");
        answer["keep"] = kept("fact", "", "잉크병 사진은 화요일에 받는다.", "t1", "");
        let q = format!("잉크병{suffix} 사진을 언제 받지?");
        assert_eq!(
            ask(context_for_question(true), &q, answer).text,
            "키캡 · 잉크병 사진은 화요일에 받는다."
        );
        let q = format!("키캡{suffix} 사진을 언제 받지?");
        let answer = response("오후입니다.", "reply", "k1", "p1", "");
        assert_eq!(
            ask(context_for_question(true), &q, answer).text,
            format!("{NO_EVIDENCE}{LOCKED_NOTICE}")
        );
    }
}

#[test]
fn a_locked_question_cannot_take_or_erase_the_other_questions_source() {
    setup(|db, bot| {
        let past = context_for_question(true);
        say(&db, "말랭이 체험 사진은 언제 받지?");
        say(&db, "비밀 상점 사진은 언제 받지?");
        let first = response("오후입니다.", "reply", "k1", "p1", "");
        let second = told(&[2], "partial", &["k1"], "p1", json!([]));
        *bot.outputs.lock().unwrap() = vec![json!([first, second])];
        hear(&db, &bot, past).unwrap();
        let answers = akra(&db).0;
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0].text, "체험 사진은 오후에 받는다.");
        assert_eq!(answers[0].read_pieces.len(), 1);
        assert_eq!(answers[1].text, format!("{NO_EVIDENCE}{LOCKED_NOTICE}"));
        assert!(answers[1].read_pieces.is_empty());
    });
}
