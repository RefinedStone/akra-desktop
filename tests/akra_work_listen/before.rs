//! Akra 가 되물은 뒤의 "네" 이다 (#4752). 앞의 말은 자료로만 가고, 이어진 말일 때만 기획의 목표에 처음의 부탁이 들어간다.
use super::*;

const REQUEST: &str = "후기에 별점을 남기고 싶은데 지금은 글만 됩니다";
const ASKS: &str = "후기에 별점을 남기는 기능을 기획할까요?";
const YES: &str = "네, 이대로 기획해 주세요.";

/// 앞의 말에 이어진다고 답한다.
fn goes_on(mut turn: Value) -> Value {
    turn["continues"] = json!(true);
    turn
}

fn says(mut turn: Value, reply: &str) -> Value {
    turn["reply"] = json!(reply);
    turn
}

/// 켜 둔 Gateway 하나이다. 말을 하나 하고 봇이 답하게 한다.
pub(super) struct Talk {
    db: Arc<SqliteAkraWorkStore>,
    bot: Arc<Bot>,
    service: ListenService,
    past: Option<Arc<dyn ProjectContextPort>>,
}

impl Talk {
    pub(super) fn new(
        db: &Arc<SqliteAkraWorkStore>,
        bot: &Arc<Bot>,
        past: Option<Arc<dyn ProjectContextPort>>,
    ) -> Self {
        Self {
            db: db.clone(),
            bot: bot.clone(),
            service: ListenService::new(db.clone(), bot.clone(), bot.clone()),
            past,
        }
    }

    fn drain(&self, context: &ListenContext) {
        // 실제 SQLite를 쓰는 경우에도 제품의 대기 한도를 쓴다.
        let (stop, wait) = (AtomicBool::new(false), Duration::from_secs(5));
        let heard = self.service.drain(context, &stop, wait, || 2, || ());
        heard.unwrap();
        assert!(self.bot.outputs.lock().unwrap().is_empty());
    }

    /// 봇이 받은 자료를 준다.
    fn hear_in(&self, context: &ListenContext, answer: Value) -> Value {
        self.bot.outputs.lock().unwrap().push(json!([answer]));
        self.drain(context);
        self.bot.inputs.lock().unwrap().last().unwrap().clone()
    }

    fn hear(&self, answer: Value) -> Value {
        self.hear_in(&context(self.past.clone()), answer)
    }

    pub(super) fn say(&self, text: &str, answer: Value) -> Value {
        say(&self.db, text);
        self.hear(answer)
    }

    fn goals(&self) -> Vec<String> {
        let works = self.db.works().unwrap();
        works.into_iter().map(|it| it.goal).collect()
    }
}

#[test]
fn a_yes_to_the_question_of_akra_plans_the_first_request() {
    setup(|db, bot| {
        let talk = Talk::new(&db, &bot, None);
        let first = talk.say(REQUEST, says(turn(&[1], "talk"), ASKS));
        assert!(first.get("before").is_none());
        let second = talk.say(YES, goes_on(turn(&[3], "plan")));
        assert_eq!(second["before"], json!({"asked": REQUEST, "akra": ASKS}));
        // 앞의 말은 새 말이 아니다.
        assert_eq!(second["messages"].as_array().unwrap().len(), 1);
        assert_eq!(second["messages"][0]["number"], 3);
        assert_eq!(talk.goals(), [format!("{REQUEST}\n{YES}")]);
        let attempts = db.attempts(None).unwrap();
        assert_eq!((attempts.len(), &*attempts[0].id), (1, "plan-3"));
        assert_eq!(db.said(3).unwrap()[0].answers, [3]);
        // 이어지는지는 앞의 말을 준 때에만 묻는다.
        let sent = bot.requests.lock().unwrap();
        let asks: Vec<_> = sent.iter().map(|it| it.contains("continues")).collect();
        assert_eq!(asks, [false, true]);
    });
}

#[test]
fn a_request_stays_after_akra_asks_twice() {
    setup(|db, bot| {
        let talk = Talk::new(&db, &bot, None);
        talk.say(REQUEST, says(turn(&[1], "talk"), "별점만 남기면 될까요?"));
        let more = "사진도 남기고 싶어요";
        talk.say(more, goes_on(says(turn(&[3], "talk"), ASKS)));
        let sent = talk.say(YES, goes_on(turn(&[5], "plan")));
        let asked = format!("{REQUEST}\n{more}");
        assert_eq!(sent["before"], json!({"asked": asked, "akra": ASKS}));
        assert_eq!(talk.goals(), [format!("{asked}\n{YES}")]);
    });
}

/// 앞의 답의 출처를 늦게 이은 말은 새 답이 아니다.
#[test]
fn a_late_source_after_the_question_does_not_hide_it() {
    setup(|db, bot| {
        let talk = Talk::new(&db, &bot, None);
        talk.say(REQUEST, says(turn(&[1], "talk"), ASKS));
        let answer = db.said(1).unwrap().remove(0);
        db.say(&Said {
            text: "앞의 답의 출처를 확인했습니다.".into(),
            answers: vec![],
            question_number: Some(answer.number),
            ..answer
        })
        .unwrap();
        let sent = talk.say(YES, goes_on(turn(&[4], "plan")));
        assert_eq!(sent["before"], json!({"asked": REQUEST, "akra": ASKS}));
    });
}

#[test]
fn a_new_request_does_not_take_the_words_before_it() {
    setup(|db, bot| {
        let talk = Talk::new(&db, &bot, None);
        talk.say(REQUEST, says(turn(&[1], "talk"), ASKS));
        // 다른 이야기를 한 번 하면 그 앞의 부탁은 더 이어지지 않는다.
        talk.say("고마워요", turn(&[3], "talk"));
        let other = "검색을 빠르게 해 주세요";
        let sent = talk.say(other, turn(&[5], "plan"));
        assert_eq!(sent["before"]["asked"], "고마워요");
        assert_eq!(talk.goals(), [other]);
    });
}

/// 새 말의 바로 앞이 일 없이 한 답일 때만 준다.
#[test]
fn words_that_are_not_right_before_are_not_given() {
    setup(|db, bot| {
        let talk = Talk::new(&db, &bot, None);
        // 되묻기 전에 한 말은 그 물음의 답이 아니다.
        let answer = |heard: u64| says(turn(&[heard], "talk"), ASKS);
        *bot.append.lock().unwrap() = Some(db.clone());
        say(&db, REQUEST);
        bot.outputs.lock().unwrap().push(json!([answer(1)]));
        let sent = talk.hear(turn(&[2, 3], "talk"));
        assert_eq!(sent["messages"].as_array().unwrap().len(), 2);
        assert!(sent.get("before").is_none(), "{sent}");
        // 다른 폴더에서 한 말이다.
        let mut elsewhere = context(None);
        elsewhere.workspace = Some("/work/other".into());
        let last = db.said(0).unwrap().pop().unwrap();
        let mut other = Said {
            number: 0,
            who: Speaker::Me,
            answers: vec![],
            workspace: elsewhere.workspace.clone(),
            ..last
        };
        let number = db.say(&other).unwrap();
        let sent = talk.hear_in(&elsewhere, turn(&[number], "talk"));
        assert!(sent.get("before").is_none(), "{sent}");
        // 일이 있는 답 뒤의 말이다.
        other.workspace = context(None).workspace;
        let number = db.say(&other).unwrap();
        let sent = talk.hear(turn(&[number], "plan"));
        assert!(sent.get("before").is_some());
        let sent = talk.say("고마워요", turn(&[number + 2], "talk"));
        assert!(sent.get("before").is_none(), "{sent}");
    });
}

/// 정한 말은 사람의 말 그대로인지 견준다. 앞의 말까지 합치면 이름만 부른 다른 결정에도 답해야 한다.
#[test]
fn a_decision_is_taken_from_the_new_words_only() {
    setup(|db, bot| {
        db.save(&mut asking(2), WorkChange::default()).unwrap();
        let talk = Talk::new(&db, &bot, None);
        talk.say("choice-0 은 무엇인가요?", turn(&[1], "talk"));
        let mut decide = goes_on(turn(&[3], "decide"));
        decide["workId"] = json!("w-1");
        decide["answers"] = json!([{"decisionId": "choice-1", "answer": "파랑"}]);
        talk.say("다른 물음은 파랑", decide);
        let work = db.work("w-1").unwrap().unwrap();
        let answer = |id: &str| {
            let decision = work.decisions.iter().find(|it| it.id == id).unwrap();
            decision.answer.as_deref()
        };
        assert_eq!(
            (answer("choice-0"), answer("choice-1")),
            (None, Some("파랑"))
        );
    });
}

/// 예산이 모자라 시작하지 못한 뒤에 다시 해 달라고 한다. 후보의 단추로 고른 말은 그 단추가 묻던 말로 이어진다.
#[test]
fn a_request_that_could_not_start_and_a_choice_keep_the_first_words() {
    setup(|db, bot| {
        let talk = Talk::new(&db, &bot, None);
        talk.say(REQUEST, says(turn(&[1], "talk"), ASKS));
        say(&db, YES);
        let mut empty = context(None);
        empty.budget.sends_left = 0;
        talk.hear_in(&empty, goes_on(turn(&[3], "plan")));
        assert!(db.works().unwrap().is_empty());
        talk.say("다시 해 주세요", goes_on(turn(&[5], "plan")));
        assert_eq!(talk.goals(), [format!("{REQUEST}\n{YES}\n다시 해 주세요")]);
    });
    setup(|db, bot| {
        let own = excerpt(HERE, "후기는 글로 남긴다");
        let other = excerpt(KEYCAP, "후기는 사진으로 남긴다");
        let past = knows(found(&[HERE, KEYCAP], vec![], vec![own, other]));
        let talk = Talk::new(&db, &bot, Some(past));
        talk.say(REQUEST, told(&[1], "ask", &[], "", json!([])));
        let ask = db.said(0).unwrap().pop().unwrap();
        assert_eq!(ask.project_candidates.len(), 2);
        pick_of(&db, "말랭이 체험", HERE, Some(ask.number));
        let number = ask.number + 1;
        let sent = talk.hear(says(told(&[number], "talk", &[], "p1", json!([])), ASKS));
        // 고른 말은 무엇에 대한 답인지 이미 안다.
        assert!(sent.get("before").is_none(), "{sent}");
        say(&db, YES);
        let number = db.said(0).unwrap().pop().unwrap().number;
        talk.hear(goes_on(told(&[number], "plan", &[], "", json!([]))));
        assert_eq!(talk.goals(), [format!("{REQUEST}\n{YES}")]);
    });
}

/// 새 말이 먼저이다. 봇은 앞의 말의 앞부분만 받지만 목표에는 모두 들어간다. 너무 길어 듣지 않은 말은 이어지지 않는다.
#[test]
fn the_new_words_come_first_and_long_words_are_cut_only_for_the_bot() {
    let long = |count: usize| "가".repeat(count);
    for (asked, new, given) in [(3000, 10, true), (3000, 5500, false)] {
        setup(|db, bot| {
            let talk = Talk::new(&db, &bot, None);
            talk.say(&long(asked), says(turn(&[1], "talk"), &long(900)));
            let sent = talk.say(&long(new), goes_on(turn(&[3], "plan")));
            assert_eq!(sent["messages"][0]["text"], long(new));
            let before = json!({"asked": long(1000), "akra": long(500)});
            assert_eq!(sent.get("before"), given.then_some(&before));
            let first = if given {
                long(asked) + "\n"
            } else {
                String::new()
            };
            assert_eq!(talk.goals(), [first + &long(new)]);
        });
    }
    setup(|db, bot| {
        let talk = Talk::new(&db, &bot, None);
        say(&db, &long(6001));
        talk.drain(&context(None));
        assert_eq!(db.said(1).unwrap()[0].answers, [1]);
        let sent = talk.say(YES, turn(&[3], "talk"));
        assert!(sent.get("before").is_none(), "{sent}");
    });
}

/// Akra 의 물음은 다른 프로젝트의 기록을 보고 썼다. 인용하지 않았으므로 장부에는 표시가 없다. 그 프로젝트를 잠그거나 잊었거나,
/// 목록을 읽지 못하거나, 무엇을 보았는지 모르면 그 글은 나가지 않는다. 사람의 말은 그래도 나가고 기획이 시작된다.
#[test]
fn the_question_of_akra_is_sent_only_while_every_project_that_it_saw_is_open() {
    type Change = fn(&mut FakeContextState);
    const QUOTES: &str = "주문서를 먼저 쓰는 방식으로 기획할까요?";
    let with_records: [(Change, bool); 6] = [
        (|_| (), true),
        (
            |state| state.listed.projects[2].project.locked = false,
            true,
        ),
        (
            |state| state.listed.projects[1].project.locked = true,
            false,
        ),
        (|state| drop(state.listed.projects.remove(1)), false),
        (
            |state| state.listed.projects[1].project.generation += 1,
            false,
        ),
        (
            |state| state.listed.projects[2].project.generation += 1,
            true,
        ),
    ];
    let without_records: [Change; 3] = [
        |state| state.fails = Some("known"),
        |state| state.status.enabled = false,
        // 잠그고 맥락을 껐다.
        |state| {
            state.listed.projects[1].project.locked = true;
            state.status.enabled = false;
        },
    ];
    let plain = |heard: u64, action: &str| told(&[heard], action, &[], "", json!([]));
    let last = |db: &SqliteAkraWorkStore| db.said(0).unwrap().pop().unwrap();
    let changes = with_records
        .map(|(change, given)| (change, given, true))
        .into_iter()
        .chain(without_records.map(|change| (change, false, false)));
    for (index, (change, given, records)) in changes.enumerate() {
        // 준비하기 앞에 바꾸거나, 준비한 뒤 보내기 앞에 바꾼다. 두 번째 물음은 첫 물음을 보고 썼다.
        for (late, twice) in [(false, false), (true, false), (false, true), (true, true)] {
            setup(|db, bot| {
                let other = excerpt(KEYCAP, "결제 저장은 주문서가 먼저이다");
                let past = knows(found(&[KEYCAP], vec![], vec![other]));
                let talk = Talk::new(&db, &bot, Some(past.clone()));
                talk.say(REQUEST, says(plain(1, "talk"), QUOTES));
                // 이제 그 프로젝트의 글은 Akra 의 물음에만 있다.
                let own = excerpt(HERE, "후기는 글로 남긴다");
                past.state.lock().unwrap().found = found(&[HERE], vec![], vec![own]);
                let mut asked = REQUEST.to_owned();
                if twice {
                    let number = last(&db).number + 1;
                    let answer = says(plain(number, "talk"), QUOTES);
                    talk.say("사진도 남겨요", goes_on(answer));
                    asked.push_str("\n사진도 남겨요");
                }
                let answer = last(&db);
                assert!(answer.text == QUOTES && answer.read_pieces.is_empty());
                if late {
                    past.state.lock().unwrap().after = Some(("find", change));
                } else {
                    change(&mut past.state.lock().unwrap());
                }
                say(&db, YES);
                let number = answer.number + 1;
                // 목록을 읽지 못하거나 맥락을 끄면 기록 없이 듣는다.
                let plan = if records {
                    plain(number, "plan")
                } else {
                    turn(&[number], "plan")
                };
                let sent = talk.hear(goes_on(plan));
                let case = format!("{index} {late} {twice}: {sent}");
                assert_eq!(sent.get("records").is_some(), records, "{case}");
                assert_eq!(sent["before"].get("akra").is_some(), given, "{case}");
                assert_eq!(sent["before"]["asked"], *asked, "{case}");
                assert_eq!(sent.to_string().contains("주문서"), given, "{case}");
                assert_eq!(talk.goals(), [format!("{asked}\n{YES}")]);
                assert_eq!(bot.inputs.lock().unwrap().len(), if twice { 3 } else { 2 });
            });
        }
    }
    // Gateway 를 다시 켰다.
    setup(|db, bot| {
        Talk::new(&db, &bot, None).say(REQUEST, says(turn(&[1], "talk"), ASKS));
        let sent = Talk::new(&db, &bot, None).say(YES, goes_on(turn(&[3], "plan")));
        assert_eq!(sent["before"], json!({"asked": REQUEST}));
        assert_eq!(db.works().unwrap()[0].goal, format!("{REQUEST}\n{YES}"));
    });
}

/// 다른 곳의 말을 쓴 물음도 맥락을 끄면 다시 보내지 않는다. 잠금은 하나도 바꾸지 않는다.
#[test]
fn turning_off_context_keeps_the_request_but_not_a_question_based_on_past_records() {
    let request = "결제 저장이 가끔 중간에 끊겨요";
    let question = "주문서를 먼저 쓰는 방식으로 기획할까요?";
    for (restart, twice) in [(false, false), (true, false), (false, true)] {
        setup(|db, bot| {
            let home = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("listen-off-{:x}", rand::random::<u64>()));
            std::fs::create_dir(&home).unwrap();
            let past = real(
                &home,
                projects,
                [(
                    KEYCAP,
                    "talk-1",
                    "키캡 결제 저장은 주문서를 먼저 쓴다".into(),
                )],
            );
            let mut talk = Talk::new(&db, &bot, Some(past.clone()));
            let ask = told(&[1], "talk", &[], "", json!([]));
            let first = talk.say(request, says(ask, question));
            assert!(first["records"].to_string().contains("주문서"));
            let number = || db.said(0).unwrap().pop().unwrap().number + 1;
            let mut asked = request.to_owned();
            if twice {
                let more = "문제가 생기면 이어서 쓰고 싶어요";
                let ask = told(&[number()], "talk", &[], "", json!([]));
                let input = talk.say(more, goes_on(says(ask, question)));
                assert_eq!(input["before"]["akra"], question);
                asked.push('\n');
                asked.push_str(more);
            }
            // 다시 시작할 때는 맥락을 켜 둔다. 장부에 있는 직전 답의 출처를 증명할 수 없다.
            let next = if restart {
                drop(talk);
                talk = Talk::new(&db, &bot, Some(past.clone()));
                told(&[number()], "plan", &[], "", json!([]))
            } else {
                past.configure(ConfigureRequest {
                    enabled: false,
                    locked_projects: vec![],
                })
                .unwrap();
                turn(&[number()], "plan")
            };
            let sent = talk.say(YES, goes_on(next));
            assert_eq!(sent.get("records").is_some(), restart);
            assert_eq!(sent["before"], json!({"asked": asked}));
            assert_eq!(talk.goals(), [format!("{asked}\n{YES}")]);
            assert_eq!(bot.inputs.lock().unwrap().len(), if twice { 3 } else { 2 });
            drop(talk);
            drop(past);
            std::fs::remove_dir_all(home).unwrap();
        });
    }
}

/// 봇이 보지 않은 프로젝트도 Akra 의 물음에 이름이 있을 수 있다. 화면처럼 이름만 가리고 물음은 준다. 사람의 말은 바꾸지 않는다.
#[test]
fn the_name_of_a_project_that_was_locked_after_the_question_is_hidden_in_it() {
    let lock: FakeContextChange = |state| state.listed.projects[1].project.locked = true;
    let own = || vec![excerpt(HERE, "후기는 글로 남긴다")];
    for (late, finds) in [
        (false, own()),
        (true, own()),
        (false, vec![]),
        (true, vec![]),
    ] {
        setup(|db, bot| {
            let past = knows(found(&[], vec![], vec![]));
            if !finds.is_empty() {
                past.state.lock().unwrap().found = found(&[HERE], vec![], finds);
            }
            let talk = Talk::new(&db, &bot, Some(past.clone()));
            let next = || db.said(0).unwrap().last().map_or(1, |it| it.number + 1);
            let plain = |heard: u64, action: &str| told(&[heard], action, &[], "", json!([]));
            let asks = "키캡처럼 별점을 남기는 기능을 기획할까요?";
            let request = "키캡처럼 해 주세요";
            talk.say(request, says(plain(1, "talk"), asks));
            let again = talk.say("다시 물어봐 주세요", says(plain(next(), "talk"), asks));
            assert_eq!(again["before"]["akra"], asks);
            if late {
                past.state.lock().unwrap().after = Some(("find", lock));
            } else {
                lock(&mut past.state.lock().unwrap());
            }
            let sent = talk.say(YES, plain(next(), "talk"));
            let hidden = asks.replace("키캡", "(잠긴 프로젝트)");
            let before = json!({"asked": "다시 물어봐 주세요", "akra": hidden});
            assert_eq!(sent["before"], before, "{late}");
        });
    }
}

/// 되물은 뒤의 두 말을 함께 듣고 따로 답했다. 둘 다 이어지면 목표에 모두 있다.
#[test]
fn words_that_go_on_in_the_same_call_are_all_in_the_goal() {
    setup(|db, bot| {
        let talk = Talk::new(&db, &bot, None);
        talk.say(REQUEST, says(turn(&[1], "talk"), ASKS));
        say(&db, "사진도 추가해 주세요");
        say(&db, YES);
        let turns = json!([goes_on(turn(&[3], "talk")), goes_on(turn(&[4], "plan"))]);
        bot.outputs.lock().unwrap().push(turns);
        talk.drain(&context(None));
        assert_eq!(
            talk.goals(),
            [format!(
                "{REQUEST}
사진도 추가해 주세요
{YES}"
            )]
        );
    });
}

/// 단추로 고른 말을 처리하지 못했다. 다음 말은 그 단추가 묻던 처음의 부탁에 이어진다. 그 물음을 모르면 앞의 말이 없다.
#[test]
fn a_choice_that_was_not_handled_goes_on_from_what_the_button_asked() {
    for known in [true, false] {
        setup(|db, bot| {
            let own = excerpt(HERE, "후기는 글로 남긴다");
            let other = excerpt(KEYCAP, "후기는 사진으로 남긴다");
            let past = knows(found(&[HERE, KEYCAP], vec![], vec![own, other]));
            let talk = Talk::new(&db, &bot, Some(past.clone()));
            talk.say(REQUEST, told(&[1], "ask", &[], "", json!([])));
            let last = || db.said(0).unwrap().pop().unwrap();
            let ask = last().number;
            pick_of(&db, "말랭이 체험", HERE, Some(if known { ask } else { 1 }));
            past.state.lock().unwrap().fails = Some("find");
            talk.drain(&context(Some(past.clone())));
            assert_eq!(last().answers, [ask + 1]);
            past.state.lock().unwrap().fails = None;
            say(&db, "다시 해 주세요");
            let number = last().number;
            let sent = talk.hear(told(&[number], "talk", &[], "", json!([])));
            let before = known.then(|| json!({"asked": REQUEST}));
            assert_eq!(sent.get("before"), before.as_ref(), "{sent}");
        });
    }
}
