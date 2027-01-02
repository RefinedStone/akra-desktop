//! #4807. 대화 토막 하나에서 인용을 다시 고른다. 실제 모델과 사용자 자료는 쓰지 않는다.
use super::*;

const QUESTION: &str = "은방울 사진과 봉투는 언제 받기로 했지?";
const PHOTO: &str = "은방울 사진은 수요일에 받는다.";
const OTHER: &str = "봉투는 금요일에 받는다.";
const JOINED: &str = "은방울 사진은 수요일에 받는다. 봉투는 금요일에 받는다.";
const BOTH: &str = "은방울 사진은 수요일, 은방울 봉투는 금요일에 받는다.";

fn sample() -> Arc<FakeProjectContext> {
    let mut records = found(
        &[HERE, KEYCAP],
        vec![],
        vec![excerpt(KEYCAP, &format!("{JOINED} {BOTH}"))],
    );
    records.has_locked = true;
    knows(records)
}

fn quote(text: &str) -> Value {
    let mut answer = told(
        &[1],
        "reply",
        &["t1"],
        "p2",
        kept("fact", "", text, "t1", ""),
    );
    answer["subject"] = json!("은방울");
    answer["reply"] = json!("근거 없는 모델 요약");
    answer
}

fn divided() -> Value {
    let mut answer = quote(PHOTO);
    answer["keep"]
        .as_array_mut()
        .unwrap()
        .push(kept("fact", "", OTHER, "t1", "")[0].clone());
    answer
}

#[test]
fn only_the_rechecked_quote_is_saved_and_shown() {
    let mut no_question = quote(PHOTO);
    no_question["keep"][0]["kind"] = json!("decision");
    for first in [divided(), no_question, quote(OTHER)] {
        setup(|db, bot| {
            let past = sample();
            say(&db, QUESTION);
            *bot.outputs.lock().unwrap() = vec![json!([first]), json!([quote(BOTH)])];
            hear(&db, &bot, past.clone()).unwrap();
            let requests = bot.inputs.lock().unwrap();
            assert_eq!(requests.len(), 2);
            assert_eq!(requests[0], requests[1]);
            let (answers, _) = akra(&db);
            assert_eq!(answers.len(), 1);
            assert_eq!(answers[0].text, format!("키캡 · {BOTH}"));
            assert_eq!(answers[0].read_pieces.len(), 1);
            let state = past.state.lock().unwrap();
            assert_eq!(state.puts.len(), 1);
            assert_eq!(state.puts[0].piece.text, BOTH);
            assert!(db.works().unwrap().is_empty());
        });
    }
}

fn rejected(db: &SqliteAkraWorkStore, past: &FakeProjectContext) {
    let (answers, _) = akra(db);
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].text, format!("{NO_EVIDENCE}{LOCKED_NOTICE}"));
    assert!(answers[0].read_pieces.is_empty());
    assert!(db.works().unwrap().is_empty());
    assert!(past.state.lock().unwrap().puts.is_empty());
}

#[test]
fn the_second_answer_cannot_change_the_target_or_start_work() {
    for (field, value) in [
        ("subject", json!("")),
        ("project", json!("p1")),
        ("heard", json!([2])),
        ("cites", json!(["t2"])),
        ("workId", json!("w-1")),
        ("keep", kept("decision", "", PHOTO, "t1", "")),
        ("keep", kept("fact", "", OTHER, "t1", "")),
        ("keep", kept("fact", "", JOINED, "t1", "")),
        ("keep", kept("fact", "", "은방울 사진은 수요일", "t1", "")),
        ("keep", kept("fact", "", PHOTO, "1", "")),
        ("keep", kept("fact", "", PHOTO, "t1", "k1")),
        ("action", json!("plan")),
        ("action", json!("talk")),
        ("action", json!("unknown")),
    ] {
        setup(|db, bot| {
            let past = sample();
            say(&db, QUESTION);
            let mut next = quote(BOTH);
            next[field] = value;
            *bot.outputs.lock().unwrap() = vec![json!([divided()]), json!([next])];
            hear(&db, &bot, past.clone()).unwrap();
            assert_eq!(bot.inputs.lock().unwrap().len(), 2);
            rejected(&db, &past);
        });
    }
}

#[test]
fn the_original_question_and_each_quote_must_name_the_same_subject() {
    setup(|db, bot| {
        let past = sample();
        say(&db, "금방울 사진은 언제 받기로 했지?");
        *bot.outputs.lock().unwrap() = vec![json!([divided()])];
        hear(&db, &bot, past.clone()).unwrap();
        assert_eq!(bot.inputs.lock().unwrap().len(), 1);
        rejected(&db, &past);
    });
}

#[test]
fn lock_forget_or_disable_before_or_during_the_second_read_blocks_the_quote() {
    let changes: [FakeContextChange; 4] = [
        |s| s.listed.projects[1].project.locked = true,
        |s| s.listed.projects[1].project.generation += 1,
        |s| s.listed.projects.retain(|p| p.project.id != KEYCAP),
        |s| s.status.enabled = false,
    ];
    for change in changes {
        for during_second in [true, false] {
            setup(|db, bot| {
                let past = sample();
                say(&db, QUESTION);
                let project = past.clone();
                let mutate = move || change(&mut project.state.lock().unwrap());
                let handle = bot.clone();
                *bot.during.lock().unwrap() = Some(Box::new(move || {
                    if during_second {
                        *handle.during.lock().unwrap() = Some(Box::new(mutate));
                    } else {
                        mutate();
                    }
                }));
                *bot.outputs.lock().unwrap() = vec![json!([divided()]), json!([quote(BOTH)])];
                hear(&db, &bot, past.clone()).unwrap();
                assert_eq!(
                    bot.inputs.lock().unwrap().len(),
                    if during_second { 2 } else { 1 }
                );
                rejected(&db, &past);
            });
        }
    }
}

#[test]
fn a_search_uses_the_last_call_even_if_both_answers_have_incomplete_quotes() {
    setup(|db, bot| {
        let past = sample();
        say(&db, QUESTION);
        let first = json!({"turns":[divided()],"search":[{"number":1,"terms":["사진"]}]});
        *bot.outputs.lock().unwrap() = vec![first, json!([divided()])];
        hear(&db, &bot, past.clone()).unwrap();
        assert_eq!(bot.inputs.lock().unwrap().len(), 2);
        assert!(bot.requests.lock().unwrap()[1].contains("여러 프로젝트의 글이 섞여 있다"));
        rejected(&db, &past);
    });
}

#[test]
fn a_failed_second_read_does_not_write_the_first_answer() {
    setup(|db, bot| {
        let past = sample();
        say(&db, QUESTION);
        *bot.outputs.lock().unwrap() = vec![json!([divided()]), Value::Null];
        let err = hear(&db, &bot, past.clone()).unwrap_err();
        assert_eq!(err.to_string(), "offline");
        assert_eq!(bot.inputs.lock().unwrap().len(), 2);
        assert!(akra(&db).0.is_empty());
        assert_eq!(
            ListenService::new(db, bot.clone(), bot)
                .owed()
                .unwrap()
                .len(),
            1
        );
        assert!(past.state.lock().unwrap().puts.is_empty());
    });
}

// 첫 응답을 받은 뒤 두 번째 호출 직전의 설정 확인에서 취소한다.
struct StopWhenChecking {
    bot: Arc<Bot>,
    stop: Arc<AtomicBool>,
}

impl EngineSettingsPort for StopWhenChecking {
    fn load(&self) -> EngineSettings {
        if self.bot.inputs.lock().unwrap().len() == 1 {
            self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.bot.load()
    }

    fn save(&self, settings: &EngineSettings) -> anyhow::Result<()> {
        self.bot.save(settings)
    }
}

#[test]
fn stopping_or_disabling_codex_keeps_the_original_question_unanswered() {
    for during_second in [false, true] {
        for disable in [false, true] {
            setup(|db, bot| {
                let past = sample();
                say(&db, QUESTION);
                *bot.outputs.lock().unwrap() = vec![json!([divided()]), json!([quote(BOTH)])];
                let stop = Arc::new(AtomicBool::new(false));
                let settings: Arc<dyn EngineSettingsPort> = if !disable && !during_second {
                    Arc::new(StopWhenChecking {
                        bot: bot.clone(),
                        stop: stop.clone(),
                    })
                } else {
                    let flag = stop.clone();
                    let engine = bot.clone();
                    let change = move || {
                        if disable {
                            engine.settings.lock().unwrap().on.clear();
                        } else {
                            flag.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    };
                    let next = bot.clone();
                    *bot.during.lock().unwrap() = Some(Box::new(move || {
                        if during_second {
                            *next.during.lock().unwrap() = Some(Box::new(change));
                        } else {
                            change();
                        }
                    }));
                    bot.clone()
                };
                let service = ListenService::new(db.clone(), bot.clone(), settings);
                service
                    .drain(
                        &context(Some(past.clone())),
                        &stop,
                        Duration::from_secs(1),
                        || 2,
                        || (),
                    )
                    .unwrap();
                assert_eq!(
                    bot.inputs.lock().unwrap().len(),
                    if during_second { 2 } else { 1 }
                );
                assert!(akra(&db).0.is_empty());
                assert!(past.state.lock().unwrap().puts.is_empty());
                assert!(db.works().unwrap().is_empty());
                assert_eq!(service.owed().unwrap()[0].text, QUESTION);
            });
        }
    }
}

#[test]
fn an_incomplete_or_ambiguous_revision_is_not_a_second_chance_to_answer() {
    let corrected = quote(BOTH);
    for bad in [
        json!({"turns": []}),
        json!({"turns": [null]}),
        json!({"turns": "잘못된 모양"}),
        json!({"turns": [corrected,corrected]}),
        json!({"turns": [corrected], "search":[{"number":1,"terms":["봉투"]}]}),
    ] {
        setup(|db, bot| {
            let past = sample();
            say(&db, QUESTION);
            *bot.outputs.lock().unwrap() = vec![json!([divided()]), bad];
            hear(&db, &bot, past.clone()).unwrap();
            assert_eq!(bot.inputs.lock().unwrap().len(), 2);
            rejected(&db, &past);
        });
    }
}

#[test]
fn a_verified_quote_is_used_once_without_a_retry() {
    setup(|db, bot| {
        let past = sample();
        say(&db, QUESTION);
        *bot.outputs.lock().unwrap() = vec![json!([quote(BOTH)])];
        hear(&db, &bot, past.clone()).unwrap();
        assert_eq!(bot.inputs.lock().unwrap().len(), 1);
        assert_eq!(akra(&db).0[0].text, format!("키캡 · {BOTH}"));
        assert_eq!(past.state.lock().unwrap().puts.len(), 1);
    });
}

#[test]
fn a_reply_with_a_second_message_never_replays_either_message() {
    setup(|db, bot| {
        let past = sample();
        say(&db, QUESTION);
        say(&db, "고마워");
        let hello = told(&[2], "talk", &[], "", json!([]));
        *bot.outputs.lock().unwrap() = vec![json!([divided(), hello])];
        hear(&db, &bot, past.clone()).unwrap();
        let inputs = bot.inputs.lock().unwrap();
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0]["messages"].as_array().unwrap().len(), 2);
        let (answers, _) = akra(&db);
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0].text, format!("{NO_EVIDENCE}{LOCKED_NOTICE}"));
        assert_eq!(answers[1].answers, [2]);
        assert!(past.state.lock().unwrap().puts.is_empty());
    });
}

#[test]
fn an_earlier_question_or_an_explicit_project_choice_excludes_the_retry() {
    for picked in [true, false] {
        setup(|db, bot| {
            let past = sample();
            let talk = before::Talk::new(&db, &bot, Some(past.clone()));
            let mut ask = told(
                &[1],
                if picked { "ask" } else { "talk" },
                &[],
                "",
                json!([]),
            );
            ask["reply"] = json!("어느 작업의 사진을 말씀하시나요?");
            talk.say(QUESTION, ask);
            let number = akra(&db).0[0].number;
            if picked {
                pick_of(&db, "키캡", KEYCAP, Some(number));
            } else {
                say(&db, QUESTION);
            }
            let next = db.said(number).unwrap().last().unwrap().number;
            let mut second = divided();
            second["heard"] = json!([next]);
            if picked {
                second["project"] = json!("");
            }
            *bot.outputs.lock().unwrap() = vec![json!([second])];
            hear(&db, &bot, past.clone()).unwrap();
            let inputs = bot.inputs.lock().unwrap();
            assert_eq!(inputs.len(), 2);
            if picked {
                assert!(inputs[1]["messages"][0]["picked"].is_object());
            } else {
                assert!(inputs[1]["before"].is_object());
            }
            assert_eq!(
                akra(&db).0[1].text,
                format!("{NO_EVIDENCE}{LOCKED_NOTICE}"),
                "picked={picked}"
            );
            assert!(past.state.lock().unwrap().puts.is_empty());
        });
    }
}
