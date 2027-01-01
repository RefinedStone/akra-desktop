//! #4757. 같은 Gateway의 다음 듣기에서만 바로 앞의 물음을 확인한다.
use super::*;

const WISH: &str = "파랑 후기에 별점을 남기고 싶은데 지금은 글만 됩니다.";
const ASK: &str = "후기에 별점을 남기는 기능을 기획할까요?";
const OTHER: &str = "노랑에 예약 달력을 추가해 줘.";

fn first(input: &Value, n: usize) -> Value {
    let mut answer = script(input, n);
    for turn in answer["turns"].as_array_mut().unwrap() {
        if turn["text"] == WISH {
            turn["action"] = json!("talk");
            turn["reply"] = json!(ASK);
        }
    }
    answer
}

fn continue_plan(input: &Value, id: &str) -> Value {
    let mut t = turn(&input["messages"][0], id, "plan");
    t["continues"] = json!(true);
    json!({"turns":[t], "search":[]})
}

fn hear_next(service: &ListenService, env: &ManyContext<'_>) {
    assert!(
        service
            .hear_many(env, &AtomicBool::new(false), Duration::from_secs(1))
            .unwrap()
    );
}

fn service(db: &Arc<SqliteAkraWorkStore>, bot: &Arc<Splitter>) -> ListenService {
    ListenService::new(db.clone(), bot.clone(), Arc::new(Bot::default()))
}

#[test]
fn a_yes_keeps_only_the_questioned_clause_and_never_replays_a_sibling() {
    for text in [
        WISH.to_owned(),
        format!("{OTHER} {WISH}"),
        format!("{WISH} {OTHER}"),
    ] {
        setup(|db, _| {
            let repos = Repos::default();
            let context = catalog();
            let env = env(&repos, &context);
            let bot = Splitter::new(|input, n| {
                if n == 1 {
                    assert!(input.get("before").is_none());
                    return first(input, n);
                }
                assert_eq!(input["before"], json!({"asked":WISH, "akra":ASK}));
                assert_eq!(input["messages"].as_array().unwrap().len(), 1);
                assert_eq!(input["messages"][0]["text"], "네");
                assert_eq!(input["messages"][0]["number"], 3);
                continue_plan(input, "p1")
            });
            let listener = service(&db, &bot);
            say(&db, &text);
            hear_next(&listener, &env);
            say(&db, "네");
            hear_next(&listener, &env);
            assert!(
                !listener
                    .hear_many(&env, &AtomicBool::new(false), Duration::from_secs(1))
                    .unwrap()
            );
            let state = db.many().unwrap().snapshot(0).unwrap();
            assert_eq!(state.works.len(), if text == WISH { 1 } else { 2 });
            let work = state
                .works
                .iter()
                .find(|w| w.project == "sample/p1")
                .unwrap();
            assert!(work.goal.contains(WISH));
            assert!(!work.goal.contains(ASK) && !work.goal.contains(OTHER));
            assert_eq!(state.said.last().unwrap().answers, [3]);
            assert!(state.parts.iter().all(|p| p.state.finished()));
            assert_eq!(
                state
                    .parts
                    .iter()
                    .filter(
                        |p| p.state == PartState::Assigned && p.work_id.as_ref() == Some(&work.id)
                    )
                    .count(),
                1
            );
            if text != WISH {
                assert_eq!(
                    state
                        .works
                        .iter()
                        .find(|w| w.project == "sample/p2")
                        .unwrap()
                        .goal,
                    OTHER
                );
            }
        });
    }
}

#[test]
fn unrelated_work_does_not_inherit_the_previous_goal() {
    setup(|db, _| {
        let (repos, context, bot) = (Repos::default(), catalog(), Splitter::new(first));
        let env = env(&repos, &context);
        let listener = service(&db, &bot);
        say(&db, WISH);
        hear_next(&listener, &env);
        say(&db, OTHER);
        hear_next(&listener, &env);
        let works = db.works().unwrap();
        assert_eq!(works.len(), 1);
        assert_eq!(works[0].goal, OTHER);
        assert!(bot.calls.lock().unwrap()[1].get("before").is_none());
    });
}

#[test]
fn locked_forgotten_or_recreated_owners_cannot_supply_a_question() {
    for how in ["lock", "forget", "replace"] {
        setup(|db, _| {
            let (repos, context) = (Repos::default(), catalog());
            let env = env(&repos, &context);
            let bot = Splitter::new(|input, n| {
                if n == 1 {
                    return first(input, n);
                }
                assert!(input.get("before").is_none());
                let text = input.to_string();
                assert!(!text.contains("별점"));
                script(input, n)
            });
            let listener = service(&db, &bot);
            say(&db, WISH);
            hear_next(&listener, &env);
            {
                let mut state = context.state.lock().unwrap();
                match how {
                    "lock" => state.listed.projects[0].project.locked = true,
                    "forget" => {
                        state.listed.projects.remove(0);
                    }
                    _ => state.listed.projects[0].project.generation += 1,
                }
            }
            say(&db, "네");
            hear_next(&listener, &env);
            assert!(db.works().unwrap().is_empty());
            if how != "replace" {
                assert!(!bot.calls.lock().unwrap()[1].to_string().contains("파랑"));
            }
        });
    }
}

#[test]
fn a_yes_can_only_accept_the_original_project_once() {
    setup(|db, _| {
        let (repos, context) = (Repos::default(), catalog());
        let env = env(&repos, &context);
        let bot = Splitter::new(|input, n| {
            if n == 1 {
                return first(input, n);
            }
            continue_plan(input, "p2")
        });
        let listener = service(&db, &bot);
        say(&db, WISH);
        hear_next(&listener, &env);
        say(&db, "네");
        hear_next(&listener, &env);
        assert!(repos.reads.lock().unwrap().is_empty());
        assert!(db.works().unwrap().is_empty());
    });
}

#[test]
fn a_yes_with_a_comma_and_an_explicit_request_is_one_confirmation() {
    setup(|db, _| {
        let (repos, context) = (Repos::default(), catalog());
        let env = env(&repos, &context);
        let bot = Splitter::new(|input, n| {
            if n == 1 {
                return first(input, n);
            }
            assert_eq!(input["messages"].as_array().unwrap().len(), 1);
            assert_eq!(input["messages"][0]["text"], "네, 이대로 기획해 주세요.");
            continue_plan(input, "p1")
        });
        let listener = service(&db, &bot);
        say(&db, WISH);
        hear_next(&listener, &env);
        say(&db, "네, 이대로 기획해 주세요.");
        hear_next(&listener, &env);
        let snapshot = db.many().unwrap().snapshot(0).unwrap();
        let w = &snapshot.works[0];
        assert_eq!(w.goal, format!("{WISH}\n네, 이대로 기획해 주세요."));
        let original = snapshot.parts.iter().find(|p| p.id.number == 1).unwrap();
        assert_eq!((original.version, original.state), (2, PartState::Assigned));
        assign(db.as_ref(), &env, &pick(original, 2, Some(w))).unwrap();
        let after = db.many().unwrap().snapshot(0).unwrap();
        assert!(
            after
                .works
                .iter()
                .any(|w| w.project == "sample/p2" && w.goal.contains(WISH))
        );
        assert_eq!(
            after
                .works
                .iter()
                .filter(|w| w.stage != WorkStage::Stopped)
                .count(),
            1
        );
    });
}

#[test]
fn an_asked_change_replaces_the_choice_and_refuses_a_late_button() {
    setup(|db, _| {
        let (repos, context) = (Repos::default(), catalog());
        // 이름의 "언제"는 기획할 시점을 되묻는 말이 아니다.
        {
            let mut state = context.state.lock().unwrap();
            let p = &mut state.listed.projects[1].project;
            p.name = "언제나노랑".into();
            p.aliases.push("노랑".into());
        }
        let env = env(&repos, &context);
        let bot = Splitter::new(|input, n| {
            if n == 1 {
                let mut answer = script(input, n);
                answer["turns"][1]["action"] = json!("ask");
                return answer;
            }
            assert_eq!(input["before"]["asked"], OTHER);
            assert_eq!(
                input["before"]["akra"],
                "언제나노랑에 이 변경을 기획할까요?"
            );
            continue_plan(input, "p2")
        });
        let listener = service(&db, &bot);
        say(&db, &format!("파랑에 색을 추가해 줘. {OTHER}"));
        hear_next(&listener, &env);
        let before = db.many().unwrap().snapshot(0).unwrap();
        let question = &before.parts[1];
        assert_eq!(question.state, PartState::Asking);
        say(&db, "네");
        hear_next(&listener, &env);
        let after = db.many().unwrap().snapshot(0).unwrap();
        assert_eq!(after.works.len(), 2);
        assert_eq!(after.parts[0], before.parts[0]);
        assert!(after.parts.iter().all(|p| p.state.finished()));
        assert!(assign(db.as_ref(), &env, &pick(question, 2, None)).is_err());
        assert_eq!(db.works().unwrap().len(), 2);
    });
}

#[test]
fn only_a_name_is_masked_but_a_locked_source_blocks_the_question() {
    use akra_domain::domain::project_context::ProjectCard;
    for with_card in [false, true] {
        setup(|db, _| {
            let (repos, context) = (Repos::default(), catalog());
            let env = env(&repos, &context);
            if with_card {
                context.state.lock().unwrap().found.cards.push(ProjectCard {
                    project_id: "p2".into(),
                    text: "다홍색 별".into(),
                });
            }
            let bot = Splitter::new(move |input, n| {
                if n == 1 {
                    let mut answer = first(input, n);
                    answer["turns"][0]["reply"] = json!("노랑처럼 별점을 넣을까요?");
                    return answer;
                }
                assert!(!input.to_string().contains("노랑"));
                if with_card {
                    assert!(input.get("before").is_none());
                    script(input, n)
                } else {
                    assert_eq!(
                        input["before"]["akra"],
                        "(잠긴 프로젝트)처럼 별점을 넣을까요?"
                    );
                    continue_plan(input, "p1")
                }
            });
            let listener = service(&db, &bot);
            say(&db, WISH);
            hear_next(&listener, &env);
            context.state.lock().unwrap().listed.projects[1]
                .project
                .locked = true;
            say(&db, "네");
            hear_next(&listener, &env);
            assert_eq!(db.works().unwrap().is_empty(), with_card);
        });
    }
}

#[test]
fn a_lock_between_search_and_send_cancels_the_call() {
    setup(|db, _| {
        let (repos, context, bot) = (Repos::default(), catalog(), Splitter::new(first));
        let env = env(&repos, &context);
        let listener = service(&db, &bot);
        say(&db, WISH);
        hear_next(&listener, &env);
        context.state.lock().unwrap().after =
            Some(("find", |s| s.listed.projects[0].project.locked = true));
        say(&db, "네");
        hear_next(&listener, &env);
        assert_eq!(bot.calls.lock().unwrap().len(), 1);
        assert!(db.works().unwrap().is_empty());
    });
}

#[test]
fn stale_or_ambiguous_confirmations_do_not_start_anything() {
    for text in [
        "아니요",
        "기존 내용을 삭제해 줘.",
        "‘네’라고 했대요.",
        "네. 하지만 하지 마.",
    ] {
        setup(|db, _| {
            let (repos, context) = (Repos::default(), catalog());
            let env = env(&repos, &context);
            let bot = Splitter::new(|input, n| {
                if n == 1 {
                    return first(input, n);
                }
                let mut response = script(input, n);
                response["turns"][0] = continue_plan(input, "p1")["turns"][0].clone();
                response
            });
            let listener = service(&db, &bot);
            say(&db, WISH);
            hear_next(&listener, &env);
            say(&db, text);
            hear_next(&listener, &env);
            assert!(db.works().unwrap().is_empty(), "{text}");
        });
    }
}

#[test]
fn a_restart_or_an_intervening_turn_drops_the_pending_question() {
    for restart in [true, false] {
        setup(|db, _| {
            let (repos, context) = (Repos::default(), catalog());
            let env = env(&repos, &context);
            let bot = Splitter::new(|input, n| {
                if n == 1 {
                    return first(input, n);
                }
                if input["messages"][0]["text"] == "네" {
                    assert!(input.get("before").is_none());
                    return continue_plan(input, "p1");
                }
                script(input, n)
            });
            let mut listener = service(&db, &bot);
            say(&db, WISH);
            hear_next(&listener, &env);
            if restart {
                listener = service(&db, &bot);
            } else {
                say(&db, "안녕하세요");
                hear_next(&listener, &env);
            }
            say(&db, "네");
            hear_next(&listener, &env);
            assert!(db.works().unwrap().is_empty());
        });
    }
}

#[test]
fn a_matching_question_keeps_the_owner_on_both_passes_with_three_hundred_projects() {
    setup(|db, _| {
        let (repos, context) = (Repos::default(), catalog());
        let env = env(&repos, &context);
        context
            .state
            .lock()
            .unwrap()
            .listed
            .projects
            .extend((4..=300).map(|i| project(i, &format!("합성가게{i}"), false)));
        let bot = Splitter::new(|input, n| {
            if n == 1 {
                let mut answer = first(input, n);
                answer["turns"][0]["action"] = json!("ask");
                answer["turns"][0]["project"] = json!("");
                return answer;
            }
            assert_eq!(input["before"], json!({"asked":WISH,"akra":ASK}));
            assert_eq!(input["projects"][0]["id"], "p1");
            let mut response = continue_plan(input, "p1");
            if n == 2 {
                response["search"] = json!(["별점"]);
            }
            response
        });
        let listener = service(&db, &bot);
        say(&db, WISH);
        hear_next(&listener, &env);
        say(&db, "네");
        hear_next(&listener, &env);
        assert_eq!(bot.calls.lock().unwrap().len(), 3);
        assert_eq!(db.works().unwrap()[0].goal, format!("{WISH}\n네"));
        assert_eq!(*repos.reads.lock().unwrap(), ["p1"]);
    });
}

fn renamed_catalog() -> Arc<FakeProjectContext> {
    let context = catalog();
    {
        let mut state = context.state.lock().unwrap();
        let p = &mut state.listed.projects[0].project;
        p.name = "언제나파랑".into();
        p.aliases.push("파랑".into());
    }
    context
}

#[test]
fn a_yes_accepts_a_direct_proposal_in_korean_or_english() {
    for proposal in [
        "별점 기능을 기획해 볼까요？",
        "지금 기획을 시작할까요?",
        "별점을 추가할까?",
        "Shall I plan a rating feature?",
        "Would you like me to plan it?",
        "언제나파랑에 별점 기능을 기획할까요?",
        "Shall I plan a read-only mode?",
    ] {
        setup(|db, _| {
            let (repos, context) = (Repos::default(), renamed_catalog());
            let env = env(&repos, &context);
            let bot = Splitter::new(move |input, n| {
                if n == 1 {
                    let mut response = first(input, n);
                    response["turns"][0]["reply"] = json!(proposal);
                    return response;
                }
                continue_plan(input, "p1")
            });
            let listener = service(&db, &bot);
            for text in [WISH, "네"] {
                say(&db, text);
                hear_next(&listener, &env);
            }
            assert_eq!(db.works().unwrap().len(), 1, "{proposal}");
            assert_eq!(db.works().unwrap()[0].goal, format!("{WISH}\n네"));
        });
    }
}

#[test]
fn a_yes_does_not_answer_two_questions_or_authorize_an_informational_reply() {
    for (text, reply) in [
        ("파랑 어디까지 됐어?".to_owned(), "기록 검색을 진행할까요?"),
        (
            "파랑 어디까지 됐어?".to_owned(),
            "진행 상황을 더 보여 드릴까요?",
        ),
        ("파랑 어디까지 됐어?".to_owned(), ASK),
        (WISH.to_owned(), "기록 검색을 진행할까요?"),
        (
            WISH.to_owned(),
            "기획을 시작하기 전에 관련 기록을 검색할까요?",
        ),
        (WISH.to_owned(), "기획을 시작한 날짜를 찾아볼까요?"),
        (WISH.to_owned(), "기획을 시작하지 말까요?"),
        (
            WISH.to_owned(),
            "별점을 추가할까요, 아니면 기록을 검색할까요?",
        ),
        (WISH.to_owned(), "기록을 검색할까요? 아니면 기획할까요?"),
        (WISH.to_owned(), "기록 확인 또는 기획을 시작할까요?"),
        (WISH.to_owned(), "먼저 기록을 찾아볼까요, 바로 기획할까요?"),
        (WISH.to_owned(), "먼저 기록을 찾아볼까요,\n바로 기획할까요?"),
        (WISH.to_owned(), "어떤 기능을 추가할까요?"),
        (WISH.to_owned(), "별점을 어디에 넣을까요?"),
        (WISH.to_owned(), "언제나파랑에 언제 별점을 넣을까요?"),
        (WISH.to_owned(), "준비가 끝나면 기획할까요?"),
        (
            WISH.to_owned(),
            "Would you like me to plan this once the API is ready?",
        ),
        (WISH.to_owned(), "Should I plan this when the API is ready?"),
        (WISH.to_owned(), "먼저 기록을 찾아볼까\n바로 기획할까?"),
        (
            WISH.to_owned(),
            "Shall I plan the feature. Should I check the records?",
        ),
        (
            WISH.to_owned(),
            "Would you like me to check how to plan this?",
        ),
        (WISH.to_owned(), "Shall I plan this or check the records?"),
        (format!("{WISH} 노랑에도 별점을 남기고 싶어요."), ASK),
    ] {
        setup(|db, _| {
            let (repos, context) = (Repos::default(), renamed_catalog());
            let env = env(&repos, &context);
            let bot = Splitter::new(move |input, n| {
                if n > 1 {
                    return continue_plan(input, "p1");
                }
                let mut response = script(input, n);
                for t in response["turns"].as_array_mut().unwrap() {
                    t["action"] = json!("talk");
                    t["reply"] = json!(reply);
                }
                response
            });
            let listener = service(&db, &bot);
            say(&db, &text);
            hear_next(&listener, &env);
            say(&db, "네");
            hear_next(&listener, &env);
            assert!(db.works().unwrap().is_empty(), "{reply}");
            assert!(repos.reads.lock().unwrap().is_empty());
        });
    }
}

#[test]
fn a_manual_choice_during_the_call_wins_without_duplicating_the_work() {
    setup(|db, _| {
        let (repos, context) = (Arc::new(Repos::default()), catalog());
        let env = env(&repos, &context);
        let (store, projects, directory) = (db.clone(), repos.clone(), context.clone());
        let bot = Splitter::new(move |input, n| {
            if n == 1 {
                let mut response = script(input, n);
                response["turns"][0]["action"] = json!("ask");
                return response;
            }
            let before = store.many().unwrap().snapshot(0).unwrap();
            let choice = pick(&before.parts[0], 2, None);
            assign(store.as_ref(), &super::env(&projects, &directory), &choice).unwrap();
            continue_plan(input, "p2")
        });
        let listener = service(&db, &bot);
        say(&db, OTHER);
        hear_next(&listener, &env);
        say(&db, "네");
        hear_next(&listener, &env);
        let snapshot = db.many().unwrap().snapshot(0).unwrap();
        assert_eq!(snapshot.works.len(), 1);
        assert_eq!(snapshot.works[0].goal, OTHER);
        assert_eq!(snapshot.parts[0].version, 2);
        assert_eq!(snapshot.parts[0].state, PartState::Assigned);
        assert_eq!(
            snapshot
                .parts
                .iter()
                .filter(|p| p.state == PartState::Assigned)
                .count(),
            1
        );
        assert!(snapshot.parts.iter().any(|p| p.id.number == 3
            && p.state == PartState::Answered
            && p.work_id.as_ref() == Some(&snapshot.works[0].id)));
    });
}

#[test]
fn another_clarification_keeps_the_first_wish_and_only_the_joined_words() {
    for initial in [WISH, "파랑 후기에 별점을 추가해 줘."] {
        setup(|db, _| {
            let (repos, context) = (Repos::default(), catalog());
            let env = env(&repos, &context);
            const EXTRA: &str = "사진도 남기고 싶어요.";
            let bot = Splitter::new(move |input, n| {
                if n == 1 {
                    let mut reply = first(input, n);
                    if initial != WISH {
                        reply["turns"][0]["action"] = json!("ask");
                    }
                    reply["turns"][0]["reply"] = json!("별점만 남기면 될까요?");
                    return reply;
                }
                if n == 2 {
                    assert_eq!(input["before"]["asked"], initial);
                    let mut response = continue_plan(input, "p1");
                    response["turns"][0]["action"] = json!("talk");
                    response["turns"][0]["reply"] = json!(ASK);
                    return response;
                }
                assert_eq!(input["before"]["asked"], format!("{initial}\n{EXTRA}"));
                assert_eq!(input["before"]["akra"], ASK);
                continue_plan(input, "p1")
            });
            let listener = service(&db, &bot);
            for text in [initial, EXTRA, "네"] {
                say(&db, text);
                hear_next(&listener, &env);
            }
            let works = db.works().unwrap();
            assert_eq!(works.len(), 1);
            assert_eq!(works[0].goal, format!("{initial}\n{EXTRA}\n네"));
            let view = db.many().unwrap().snapshot(0).unwrap();
            assert_eq!(view.parts[0].state, PartState::Assigned);
            assert_eq!(view.parts[0].version, 2);
            assert_eq!(view.parts[0].work_id.as_ref(), Some(&works[0].id));
            assert_eq!(view.said.last().unwrap().answers, [5]);
        });
    }
}

#[test]
fn a_borrowed_source_is_rechecked_on_the_second_search_even_when_not_cited() {
    use akra_domain::domain::project_context::ProjectCard;
    setup(|db, _| {
        let (repos, context) = (Repos::default(), catalog());
        let env = env(&repos, &context);
        context.state.lock().unwrap().found.cards.push(ProjectCard {
            project_id: "p2".into(),
            text: "표시는 보라색".into(),
        });
        let changed = context.clone();
        let bot = Splitter::new(move |input, n| {
            if n == 1 {
                return first(input, n);
            }
            assert_eq!(n, 2);
            assert_eq!(input["before"]["asked"], WISH);
            changed.state.lock().unwrap().after = Some(("find", |s| {
                s.listed.projects.remove(1);
            }));
            json!({"turns":[], "search":["색상"]})
        });
        let listener = service(&db, &bot);
        for text in [WISH, "네"] {
            say(&db, text);
            hear_next(&listener, &env);
        }
        assert_eq!(bot.calls.lock().unwrap().len(), 2);
        assert!(db.works().unwrap().is_empty());
    });
}

#[test]
fn a_yes_cannot_pick_an_identical_option_of_a_different_work() {
    for proposal in [ASK, "기록 검색을 진행할까요?"] {
        for continues in [true, false] {
            same_choice(proposal, continues, "네", false);
        }
    }
}

#[test]
fn a_search_reply_cannot_answer_a_card_even_when_split_at_a_comma() {
    for speech in [
        "네, 검색해 주세요",
        "네,검색해 주세요",
        "네 검색해 주세요",
        "네. 검색해 주세요",
    ] {
        same_choice("기록 검색을 진행할까요?", false, speech, false);
    }
    same_choice("기록 검색을 진행할까요?", false, "노랑은 네", true);
}

fn same_choice(proposal: &'static str, continues: bool, speech: &str, named: bool) {
    use akra_domain::domain::akra_work::QuestionOption;
    setup(|db, _| {
        let mut open = asking(1);
        open.project_id = Some(ProjectKey {
            id: "p2".into(),
            generation: 4,
        });
        open.questions[0].options = vec![QuestionOption {
            id: "ok".into(),
            label: "네".into(),
        }];
        db.save(&mut open, WorkChange::default()).unwrap();
        let (repos, context) = (Repos::default(), catalog());
        let env = env(&repos, &context);
        let bot = Splitter::new(move |input, n| {
            if n == 1 {
                let mut response = first(input, n);
                response["turns"][0]["reply"] = json!(proposal);
                return response;
            }
            assert_eq!(input.get("before").is_none(), named);
            let mut reply = script(input, n);
            for t in reply["turns"].as_array_mut().unwrap() {
                t["action"] = json!("talk");
                t["continues"] = json!(false);
            }
            let turn = &mut reply["turns"][0];
            turn["project"] = json!("p2");
            turn["action"] = json!("decide");
            turn["continues"] = json!(continues);
            turn["workId"] = input["works"][0]["card"]["id"].clone();
            turn["answers"] = json!([{"decisionId":"choice-0","answer":"네"}]);
            reply
        });
        let listener = service(&db, &bot);
        for text in [WISH, speech] {
            say(&db, text);
            hear_next(&listener, &env);
        }
        let works = db.works().unwrap();
        assert_eq!(works.len(), 1);
        assert_eq!(works[0].questions.is_empty(), named, "{speech}");
        if named {
            let choice = works[0]
                .decisions
                .iter()
                .find(|d| d.id == "choice-0")
                .unwrap();
            assert_eq!(choice.answer.as_deref(), Some("네"));
        } else {
            assert_eq!(works[0], open, "{speech}");
        }
        assert!(repos.reads.lock().unwrap().is_empty());
    });
}

#[test]
fn a_condition_on_the_first_wish_or_a_qualification_after_yes_must_not_disappear() {
    for (limit, action) in [
        ("승인 전에는 시작하지 마.", "skip"),
        ("배포는 하지 마.", "talk"),
        ("배포는 하지 마.", "skip"),
        ("승인 후에만.", "talk"),
        ("", "talk"),
    ] {
        let conditional = !limit.is_empty();
        setup(|db, _| {
            let (repos, context) = (Repos::default(), catalog());
            let env = env(&repos, &context);
            let bot = Splitter::new(move |input, n| {
                if n == 1 {
                    let mut reply = first(input, n);
                    if conditional {
                        reply["turns"][1]["action"] = json!(action);
                    }
                    return reply;
                }
                let mut reply = script(input, n);
                reply["turns"][0] = continue_plan(input, "p1")["turns"][0].clone();
                if !conditional {
                    reply["turns"][1]["action"] = json!("talk");
                }
                reply
            });
            let listener = service(&db, &bot);
            let text = if conditional {
                format!("{WISH} {limit}")
            } else {
                WISH.to_owned()
            };
            say(&db, &text);
            hear_next(&listener, &env);
            say(
                &db,
                if conditional {
                    "네"
                } else {
                    "네. 잠깐 보류할게요."
                },
            );
            hear_next(&listener, &env);
            assert!(db.works().unwrap().is_empty(), "{text}");
            assert!(repos.reads.lock().unwrap().is_empty());
        });
    }
}
