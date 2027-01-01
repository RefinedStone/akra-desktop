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
    assert_eq!(result.text, "화요일입니다.");
    assert_eq!(result.read_pieces[0].project_id, KEYCAP);
    assert_eq!(past.state.lock().unwrap().puts.len(), 1);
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
        (
            "잉크병 사진은 언제 받지?",
            "잉크병",
            "사진은 화요일에 받는다.",
        ),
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
    assert_eq!(result.text, text);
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
                result.text.starts_with(text),
                supported,
                "{second} {sources:?} {}",
                result.text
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
                result.text == "오후입니다.",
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
            "화요일입니다."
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
        assert_eq!(answers[0].text, "오후입니다.");
        assert_eq!(answers[0].read_pieces.len(), 1);
        assert_eq!(answers[1].text, format!("{NO_EVIDENCE}{LOCKED_NOTICE}"));
        assert!(answers[1].read_pieces.is_empty());
    });
}
