//! 넓힌 검색어로 한 번 더 듣기이다 (#4591). 기록과 이름은 모두 지어냈다. 봇은 가짜이고 모델을 부르지 않는다.
use super::*;

const UNKNOWN: &str = "지금 찾은 기록에는 없습니다";
/// 색인의 낱말이 아래 `ENGRAVING` 과 하나도 겹치지 않는다.
const QUESTION: &str = "글자 새기는 방식을 왜 달리했지?";
const ENGRAVING: &str = "키캡 각인은 염료 승화로 바꿨다";

/// 모른다고 하고 다시 찾을 낱말을 낸 답이다.
fn unknown(heard: &[u64], terms: &[&str]) -> Value {
    let mut turn = told(heard, "unknown", &[], "", json!([]));
    turn["reply"] = json!(UNKNOWN);
    json!({"turns": [turn], "search": [{"number": heard[0], "terms": terms}]})
}

fn talk(heard: &[u64]) -> Value {
    json!([told(heard, "talk", &[], "", json!([]))])
}

fn calls(bot: &Bot) -> usize {
    bot.requests.lock().unwrap().len()
}

/// 받은 말의 번호이다.
fn numbers(input: &Value) -> Vec<u64> {
    let messages = input["messages"].as_array().unwrap().iter();
    messages.map(|it| it["number"].as_u64().unwrap()).collect()
}

fn home(name: &str) -> std::path::PathBuf {
    let home = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("listen-{name}-{:x}", rand::random::<u64>()));
    std::fs::create_dir(&home).unwrap();
    home
}

/// 실제 장부와 색인이다. 그대로는 못 찾는 물음에 출처를 단 답이 나온다. 잠금은 처음부터이든 첫 답을 기다리는 동안이든 두 번째에도
/// 찾기 전에 적용된다.
#[test]
fn wider_words_find_what_the_question_does_not_and_locks_still_hold() {
    for locked_meanwhile in [false, true] {
        setup(|db, bot| {
            let home = home("wider");
            let talks = [
                (
                    KEYCAP,
                    "talk-1",
                    format!("{ENGRAVING}. 레이저는 표면이 녹았다."),
                ),
                (SECRET, "talk-2", "비밀 각인은 새벽에 승화한다".to_owned()),
            ];
            let past = real(&home, projects, talks);
            say(&db, QUESTION);
            let keep = kept("fact", "", ENGRAVING, "t1", "");
            *bot.outputs.lock().unwrap() = vec![
                unknown(&[1], &["각인", "승화"]),
                if locked_meanwhile {
                    unknown(&[1], &["각인"])
                } else {
                    json!([told(&[1], "reply", &["t1"], "p2", keep)])
                },
            ];
            if locked_meanwhile {
                let past = past.clone();
                *bot.during.lock().unwrap() = Some(Box::new(move || {
                    past.lock(LockRequest {
                        project_id: KEYCAP.into(),
                        locked: true,
                        expected_generation: 4,
                    })
                    .unwrap();
                }));
            }
            hear_real(&db, &bot, past.clone()).unwrap();

            let said = db.said(0).unwrap();
            let (answers, _) = akra(&db);
            assert_eq!((calls(&bot), said[0].text.as_str()), (2, QUESTION));
            assert_eq!(answers.len(), 1);
            let inputs = bot.inputs.lock().unwrap();
            assert_eq!(inputs[0]["records"]["excerpts"], json!([]));
            assert_eq!(inputs[1]["messages"], inputs[0]["messages"]);
            assert_eq!(inputs[1]["records"]["locked"], true);
            let everything =
                bot.requests.lock().unwrap().join("\n") + &json!([said, *inputs]).to_string();
            for hidden in ["비밀", SECRET, "새벽", "talk-2"] {
                assert!(!everything.contains(hidden), "{hidden}");
            }
            if locked_meanwhile {
                // 넓힌 뒤에도 없으면 모른다고 한다. 세 번째는 없다.
                assert_eq!(answers[0].text, format!("{NO_EVIDENCE}{LOCKED_NOTICE}"));
                assert!(answers[0].read_pieces.is_empty());
                for hidden in ["키캡", KEYCAP, "염료", "talk-1"] {
                    assert!(!everything.contains(hidden), "{hidden}");
                }
            } else {
                assert_eq!(inputs[1]["records"]["excerpts"][0]["project"], "p2");
                assert_eq!(answers[0].text, ENGRAVING);
                assert_eq!(answers[0].read_pieces[0].text, ENGRAVING);
                assert_eq!(answers[0].read_pieces[0].source_ref, "codex:talk-1:item");
                assert!(!json!(said).to_string().contains(UNKNOWN));
            }
            drop((inputs, past));
            std::fs::remove_dir_all(home).unwrap();
        });
    }
}

/// 처음 찾은 신청 기한과 다른 낱말로 찾은 위약금이 같은 답의 두 출처가 된다 (#4781).
#[test]
fn a_new_term_keeps_the_first_deadline_and_its_source() {
    setup(|db, bot| {
        let home = home("deadline");
        let first = "별빛권 신청은 사흘 전까지 받는다.";
        let second = "위약금은 15%다.";
        let talks = [
            (HERE, "early", first.to_owned()),
            (HERE, "late", second.to_owned()),
            (
                SECRET,
                "private",
                "별빛권 위약금은 비공개 수치다.".to_owned(),
            ),
        ];
        let past = real(&home, projects, talks);
        let question = "별빛권 신청은 며칠 전까지고 어기면 얼마야?";
        say(&db, question);
        let keep = json!([
            kept("fact", "", second, "t1", "")[0],
            kept("fact", "", first, "t2", "")[0]
        ]);
        let mut reply = told(&[1], "reply", &["t1", "t2"], "", keep);
        reply["reply"] = json!(format!("{first} {second}"));
        *bot.outputs.lock().unwrap() = vec![unknown(&[1], &["위약금"]), json!([reply])];
        hear_real(&db, &bot, past.clone()).unwrap();

        let inputs = bot.inputs.lock().unwrap();
        assert_eq!(inputs.len(), 2);
        let texts = |at: usize| -> Vec<Value> {
            inputs[at]["records"]["excerpts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["text"].clone())
                .collect()
        };
        assert_eq!(texts(0), [first]);
        assert_eq!(texts(1), [second, first]);
        assert_eq!(inputs[0]["messages"], inputs[1]["messages"]);
        assert_eq!(inputs[1]["records"]["omitted"], 0);
        assert!(inputs[0].to_string().chars().count() <= 6000);
        assert!(inputs[1].to_string().chars().count() <= 16000);
        assert!(!bot.requests.lock().unwrap().join("").contains("비공개"));
        let (answers, _) = akra(&db);
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].text, format!("{second}\n{first}"));
        let sources: BTreeSet<_> = answers[0]
            .read_pieces
            .iter()
            .map(|it| {
                assert_eq!(it.project_id, HERE);
                (it.source_ref.as_str(), it.text.as_str())
            })
            .collect();
        assert_eq!(
            sources,
            BTreeSet::from([("codex:early:item", first), ("codex:late:item", second)])
        );
        drop((inputs, past));
        std::fs::remove_dir_all(home).unwrap();
    });
}

#[test]
fn a_new_term_never_replays_text_locked_or_forgotten_after_the_first_call() {
    for forget in [false, true] {
        setup(|db, bot| {
            let home = home("changed-between");
            let talks = [
                (KEYCAP, "earlier", "은하권 신청은 화요일까지".to_owned()),
                (HERE, "later", "위약금은 15%다".to_owned()),
            ];
            let past = real(&home, projects, talks);
            say(&db, "은하권 신청은 언제까지고 어기면 얼마야?");
            *bot.outputs.lock().unwrap() = vec![unknown(&[1], &["위약금"]), talk(&[1])];
            let changing = past.clone();
            *bot.during.lock().unwrap() = Some(Box::new(move || hide_keycap(&changing, forget)));
            hear_real(&db, &bot, past.clone()).unwrap();
            let inputs = bot.inputs.lock().unwrap();
            assert_eq!(inputs.len(), 2);
            assert!(inputs[0]["records"].to_string().contains("화요일"));
            let after = inputs[1]["records"].to_string();
            assert!(
                after.contains("위약금") && !after.contains("화요일"),
                "{after}"
            );
            assert!(!after.contains("키캡"));
            drop((inputs, past));
            std::fs::remove_dir_all(home).unwrap();
        });
    }
}

/// 다시 들을 때만 토막을 더 받는다. 첫 입력은 6,000자, 두 번째는 16,000자까지이고 넘치면 뒤의 토막부터 빠진다. 더한 토막에는 그
/// 프로젝트가 붙고, 옮겨 적은 것은 그 프로젝트에 남는다. 사람에게 보이는 후보는 셋까지이다.
#[test]
fn only_the_second_call_gets_more_records_and_they_name_their_project() {
    let added = |at: usize, project: &str| TalkExcerpt {
        item_id: format!("item-{at}"),
        ..excerpt(project, &format!("각인 {at}. {}", "염료 승화 ".repeat(90)))
    };
    let first: Vec<_> = (0..10).map(|at| added(at, HERE)).collect();
    let mut more = first.clone();
    more.push(added(10, KEYCAP));
    more.extend((11..30).map(|at| added(at, "p-4")));
    let mut wide = found(&[HERE], vec![], more);
    let named = |id: &str, name: &str| ProjectCandidate {
        project_id: id.into(),
        name: name.into(),
    };
    wide.candidates.extend([
        candidate(KEYCAP),
        named("p-3", "찻집"),
        named("p-4", "우산 가게"),
    ]);
    for asks in [false, true] {
        setup(|db, bot| {
            let past = knows(found(&[HERE], vec![], first.clone()));
            {
                let mut state = past.state.lock().unwrap();
                state.more = Some(wide.clone());
                let others = [("p-3", "찻집"), ("p-4", "우산 가게")];
                let others = others.map(|(id, name)| project(id, name, "/work/other"));
                state.listed.projects.extend(others);
            }
            say(&db, QUESTION);
            let keep = kept("fact", "", "각인 10.", "t11", "");
            *bot.outputs.lock().unwrap() = vec![
                unknown(&[1], &["각인"]),
                if asks {
                    json!([told(&[1], "ask", &[], "", json!([]))])
                } else {
                    json!([told(&[1], "reply", &["t11"], "", keep)])
                },
            ];
            hear(&db, &bot, past.clone()).unwrap();

            let inputs = bot.inputs.lock().unwrap();
            let size = |at: usize| inputs[at].to_string().chars().count();
            assert_eq!(inputs.len(), 2);
            assert!(size(0) <= 6000, "{}", size(0));
            assert!((15_000..=16_000).contains(&size(1)), "{}", size(1));
            let records = &inputs[1]["records"];
            let excerpts = records["excerpts"].as_array().unwrap();
            assert!(records["omitted"].as_u64() == Some(30 - excerpts.len() as u64));
            assert_eq!(records["projects"][1]["name"], "키캡");
            assert_eq!(
                (&excerpts[10]["id"], &excerpts[10]["project"]),
                (&json!("t11"), &records["projects"][1]["id"])
            );
            let state = past.state.lock().unwrap();
            let (answers, _) = akra(&db);
            if asks {
                let shown = &answers[0].project_candidates;
                let shown: Vec<_> = shown.iter().map(|it| it.name.as_str()).collect();
                assert_eq!(shown, ["말랭이 체험", "키캡", "찻집"]);
            } else {
                assert_eq!(answers[0].text, "키캡 · 각인 10.");
                assert_eq!(state.puts[0].piece.project_id, KEYCAP);
            }
        });
    }
}

/// 실제 찾기의 상한이다. 벡터가 없어도 글자만으로 처음의 열 개보다 더 준다.
#[test]
fn the_real_records_stay_within_each_limit() {
    setup(|db, bot| {
        let home = home("limit");
        let talks: [_; 14] = std::array::from_fn(|at| {
            let id: &'static str = format!("talk-{at}").leak();
            (
                KEYCAP,
                id,
                format!("각인 {at}. {}", "염료 승화 ".repeat(120)),
            )
        });
        let past = real(&home, projects, talks);
        say(&db, QUESTION);
        *bot.outputs.lock().unwrap() = vec![unknown(&[1], &["각인", "승화"]), talk(&[1])];
        hear_real(&db, &bot, past.clone()).unwrap();
        let inputs = bot.inputs.lock().unwrap();
        let excerpts = inputs[1]["records"]["excerpts"].as_array().unwrap();
        assert!((11..=30).contains(&excerpts.len()), "{}", excerpts.len());
        assert!(inputs[1].to_string().chars().count() <= 16_000);
        drop(past);
        std::fs::remove_dir_all(home).unwrap();
    });
}

#[test]
fn an_answer_that_needs_no_more_records_is_one_call() {
    let given = |action: &str, cites: &[&str]| told(&[1], action, cites, "", json!([]));
    let search = |terms: Value| json!([{"number": 1, "terms": terms}]);
    let words = || search(json!(["각인"]));
    let long = "가".repeat(41);
    for (turn, search) in [
        // 새 일은 검색어를 내도 다시 부르지 않는다.
        (given("plan", &[]), words()),
        // 쓸 검색어가 없다. 봇의 답은 믿지 않는다.
        (given("reply", &["k1"]), json!([])),
        (given("ask", &[]), json!([])),
        (given("talk", &[]), json!([])),
        (given("talk", &[]), search(json!([]))),
        (given("talk", &[]), search(json!([" ", long]))),
        (given("talk", &[]), search(json!("각인"))),
        (
            given("talk", &[]),
            json!([{"number": 9, "terms": ["각인"]}]),
        ),
        (given("talk", &[]), json!(["각인", 3, null])),
    ] {
        setup(|db, bot| {
            let piece = piece("piece-1", KEYCAP, ENGRAVING);
            let past = knows(found(&[HERE, KEYCAP], vec![piece], vec![]));
            say(&db, "키캡 각인은?");
            let expected = if turn["action"] == "reply" {
                ENGRAVING
            } else {
                "들었습니다"
            };
            *bot.outputs.lock().unwrap() = vec![json!({"turns": [turn], "search": search})];
            hear(&db, &bot, past.clone()).unwrap();
            assert_eq!(calls(&bot), 1, "{search}");
            assert_eq!(past.state.lock().unwrap().finds.len(), 1);
            assert_eq!(akra(&db).0[0].text, expected);
        });
    }
}

/// 토막을 인용했거나 프로젝트를 되물은 첫 답도 검색어를 냈으면 버린다. 두 번째 답만 사람에게 가고, 그것이 실패하면 말만 남는다.
#[test]
fn a_first_answer_that_cites_or_asks_is_dropped_when_it_gives_words() {
    for first in ["reply", "ask"] {
        for second in ["reply", "ask", "fails"] {
            setup(|db, bot| {
                let past = knows(found(
                    &[HERE, KEYCAP],
                    vec![],
                    vec![excerpt(KEYCAP, ENGRAVING)],
                ));
                say(&db, QUESTION);
                let answer = |action: &str, text: &str| {
                    let mut turn = if action == "reply" {
                        let keep = kept("fact", "", ENGRAVING, "t1", "");
                        told(&[1], action, &["t1"], "p2", keep)
                    } else {
                        told(&[1], action, &[], "", json!([]))
                    };
                    turn["reply"] = json!(text);
                    turn
                };
                *bot.outputs.lock().unwrap() = vec![
                    json!({"turns": [answer(first, "앞의 답")],
                        "search": [{"number": 1, "terms": ["각인"]}]}),
                    match second {
                        "fails" => Value::Null,
                        _ => json!([answer(second, "뒤의 답")]),
                    },
                ];
                let heard = hear(&db, &bot, past.clone());
                assert_eq!((calls(&bot), heard.is_err()), (2, second == "fails"));
                let state = past.state.lock().unwrap();
                assert_eq!(state.finds[1].terms, ["각인"]);
                assert_eq!(state.puts.len(), usize::from(second == "reply"));
                assert!(!json!(db.said(0).unwrap()).to_string().contains("앞의 답"));
                let answers = akra(&db).0;
                let texts: Vec<_> = answers.iter().map(|it| it.text.as_str()).collect();
                let expected: &[&str] = if second == "fails" {
                    &[]
                } else if second == "reply" {
                    &[ENGRAVING]
                } else {
                    &["뒤의 답"]
                };
                assert_eq!(texts, expected, "{first} {second}");
                if let [answer] = &answers[..] {
                    assert_eq!(answer.project_candidates.is_empty(), second == "reply");
                }
            });
        }
    }
}

/// 사람이 정해 둔 조각이다. 고정하지 않았으므로 낱말이 맞을 때만 온다.
fn decide(past: &ProjectContextService, id: &str, ask: &str, text: &str) {
    let piece = Piece {
        id: id.into(),
        project_id: KEYCAP.into(),
        kind: PieceKind::Decision,
        ask: Some(ask.into()),
        text: text.into(),
        source_kind: SourceKind::Said,
        source_ref: "7".into(),
        source_version: None,
        seen_at: SEEN,
        said_at: Some(SEEN),
        author: PieceAuthor::Person {},
        covered_by: None,
        pinned: false,
    };
    past.put_piece(PutPieceRequest {
        piece,
        covers: None,
        current_project: None,
        expected_generation: 4,
    })
    .unwrap();
}

/// 둘을 물었고 첫 답은 정한 조각으로 하나만 답했다. 검색어는 모자란 쪽의 것뿐이고, 옛 대화는 정한 것과 반대로 말한다. 그래도
/// 두 번째 기록에 그 조각이 있다. 그 사이에 잠갔으면 없다. 그 글을 쓴 봇이 본 프로젝트를 잠가도 그 조각은 없다.
#[test]
fn a_kept_decision_of_the_first_call_is_in_the_second_call_too() {
    let kept_text = "오만 원부터 배송비를 받지 않는다";
    let old = "배송비는 삼만 원부터 받지 말고, 환불은 이레 안에 하자";
    for locked in [None, Some(KEYCAP), Some(SECRET)] {
        let locked_meanwhile = locked.is_some();
        setup(|db, bot| {
            let home = home("kept");
            let past = real(&home, projects, [(KEYCAP, "talk-1", old.to_owned())]);
            let lock = |project: &str, locked| LockRequest {
                project_id: project.into(),
                locked,
                expected_generation: 4,
            };
            let id = if locked == Some(SECRET) {
                past.lock(lock(SECRET, false)).unwrap();
                "piece-01/saw/p-secret"
            } else {
                "piece-01"
            };
            decide(&past, id, "배송비는 얼마부터 받지 않나", kept_text);
            say(&db, "배송비 기준이랑 환불 기한이 뭐였지?");
            let reply = |cites: &[&str]| told(&[1], "reply", cites, "", json!([]));
            *bot.outputs.lock().unwrap() = vec![
                json!({"turns": [reply(&["k1"])],
                    "search": [{"number": 1, "terms": ["환불", "refund"]}]}),
                if locked_meanwhile {
                    talk(&[1])
                } else {
                    json!([reply(&["k1"])])
                },
            ];
            if let Some(locked) = locked {
                let (past, lock) = (past.clone(), lock(locked, true));
                *bot.during.lock().unwrap() = Some(Box::new(move || {
                    past.lock(lock).unwrap();
                }));
            }
            hear_real(&db, &bot, past.clone()).unwrap();
            let inputs = bot.inputs.lock().unwrap();
            assert_eq!(inputs.len(), 2);
            let first = &inputs[0]["records"];
            assert_eq!(first["pieces"][0]["text"], kept_text);
            if locked == Some(SECRET) {
                let second = inputs[1].to_string();
                assert!(second.contains("삼만") && !second.contains("오만"));
            } else if locked_meanwhile {
                for hidden in ["오만", "삼만", "키캡", KEYCAP] {
                    assert!(!inputs[1].to_string().contains(hidden), "{hidden}");
                }
            } else {
                let second = &inputs[1]["records"];
                assert_eq!(second["pieces"], first["pieces"]);
                assert_eq!(second["excerpts"][0]["text"], old);
                assert_eq!(akra(&db).0[0].read_pieces[0].text, kept_text);
            }
            drop((inputs, past));
            std::fs::remove_dir_all(home).unwrap();
        });
    }
}

/// 두 번째 글이 넘치면 토막이 먼저 빠진다. 처음에 준 조각도, 검색어로 찾은 조각도 남는다.
#[test]
fn a_full_second_call_drops_excerpts_and_keeps_every_piece() {
    setup(|db, bot| {
        let home = home("full");
        let talks: [_; 31] = std::array::from_fn(|at| {
            let id: &'static str = format!("talk-{at}").leak();
            let about = ["환불", "환불 영수증", "배송비"][at.saturating_sub(28)];
            (
                KEYCAP,
                id,
                format!("{about} {at}. {}", "이레 안에 ".repeat(90)),
            )
        });
        let past = real(&home, projects, talks);
        for at in 0..20 {
            let about = ["배송비", "환불"][at / 10];
            let text = format!("{about} {at}. {}", "그대로 둔다 ".repeat(26));
            let ask = format!("{about} {at}번은 {}하나", "어떻게 ".repeat(25));
            decide(&past, &format!("piece-{at:02}"), &ask, &text);
        }
        let question = format!("배송비 규칙이 뭐였지{}", "?".repeat(1200));
        say(&db, &question);
        *bot.outputs.lock().unwrap() = vec![
            json!({"turns": [told(&[1], "reply", &["k1"], "", json!([]))],
                "search": [{"number": 1, "terms": ["환불", "영수증"]}]}),
            talk(&[1]),
        ];
        hear_real(&db, &bot, past.clone()).unwrap();
        let found = past.find_more(FindRequest {
            query: question,
            terms: vec!["환불".into(), "영수증".into()],
            current_project: Some(HERE.into()),
            granted_projects: vec![],
        });
        let found = found.unwrap();
        let inputs = bot.inputs.lock().unwrap();
        let texts = |at: usize, name: &str| -> Vec<Value> {
            let records = inputs[at]["records"][name].as_array().unwrap().iter();
            records.map(|it| it["text"].clone()).collect()
        };
        let (first, second) = (texts(0, "pieces"), texts(1, "pieces"));
        assert_eq!((first.len(), second.len()), (10, 20));
        assert_eq!(second[..10], first);
        let left = texts(1, "excerpts").len();
        let dropped = found.excerpts.len() - left;
        assert!(left > 0 && dropped > 0, "{left} {dropped}");
        let omitted = found.omitted + dropped as u64;
        assert_eq!(inputs[1]["records"]["omitted"], json!(omitted));
        assert!(inputs[1].to_string().chars().count() <= 16_000);
        drop((inputs, past));
        std::fs::remove_dir_all(home).unwrap();
    });
}

/// 로컬의 12,000자보다 모델의 16,000자 제한이 먼저 걸릴 수 있다. 긴 물음과 인용 부호를
/// 넣어 JSON까지 센다. 처음 찾은 두 토막이 들어갔는지는 실제로 보낸 입력에서 확인한다.
#[test]
fn the_final_input_counts_restored_excerpts_cut_by_the_json_limit() {
    for padding in [2000, 5300] {
        setup(|db, bot| {
            let home = home("full-retry");
            let talks: [_; 33] = std::array::from_fn(|at| {
                let id: &'static str = format!("talk-{at}").leak();
                let text = match at {
                    0 => "별빛권 신청은 화요일까지".to_owned(),
                    1 => "별빛권 발급은 목요일부터".to_owned(),
                    2 => "영수증에 위약금을 표시한다".to_owned(),
                    _ => format!("위약금 {at}. {}", "\"".repeat(395)),
                };
                (KEYCAP, id, text)
            });
            let past = real(&home, projects, talks);
            for at in 0..10 {
                let text = format!("위약금 {at}. {}", "\\".repeat(170));
                let ask = format!("위약금 {at}번은 {}하나", "\"".repeat(110));
                decide(&past, &format!("price-{at:02}"), &ask, &text);
            }
            let question = format!("별빛권 신청과 발급은 언제지{}", "?".repeat(padding));
            let terms = ["위약금", "영수증"];
            say(&db, &question);
            *bot.outputs.lock().unwrap() = vec![unknown(&[1], &terms), talk(&[1])];
            hear_real(&db, &bot, past.clone()).unwrap();
            let found = past
                .find_more(FindRequest {
                    query: question,
                    terms: terms.map(str::to_owned).to_vec(),
                    current_project: Some(HERE.into()),
                    granted_projects: vec![],
                })
                .unwrap();
            let inputs = bot.inputs.lock().unwrap();
            assert_eq!(inputs.len(), 2);
            assert!(inputs[0].to_string().chars().count() <= 6_000);
            let first = inputs[0]["records"]["excerpts"].as_array().unwrap();
            assert_eq!(first.len(), 2);
            let second = &inputs[1]["records"];
            let given = second["excerpts"].as_array().unwrap();
            let omitted = found.excerpts.len() - given.len();
            assert!(omitted > 0 && !given.is_empty());
            assert_eq!(second["omitted"], found.omitted + omitted as u64);
            assert!(inputs[1].to_string().chars().count() <= 16_000);
            assert!(given[0]["text"].as_str().unwrap().contains("영수증"));
            assert_eq!(given[1]["text"], first[0]["text"]);
            assert_eq!(given[3]["text"], first[1]["text"]);
            assert_eq!(second["pieces"].as_array().unwrap().len(), 10);
            for (row, source) in given.iter().zip(&found.excerpts) {
                assert_eq!(row["text"], source.text);
            }
            drop((inputs, past));
            std::fs::remove_dir_all(home).unwrap();
        });
    }
}

/// #4567 에서 잰 두 번째 입력에서 빠졌던 첫 토막 하나를 더한다. 그 밖에 순위나 글이 바뀌지 않았는지
/// 조각을 다시 주기 전의 `0253551b5` 에서 잰 값으로 확인한다.
#[test]
fn without_pieces_the_second_call_recovers_only_the_missing_excerpt() {
    setup(|db, bot| {
        let home = home("measured");
        let talks: [_; 40] = std::array::from_fn(|at| {
            let id: &'static str = format!("talk-{at}").leak();
            let project = [KEYCAP, HERE, SECRET][at % 3];
            (
                project,
                id,
                format!("각인 {at}. {}", "염료 승화 ".repeat(at)),
            )
        });
        let past = real(&home, projects, talks);
        say(&db, "키캡 각인은 왜 달리했지?");
        *bot.outputs.lock().unwrap() = vec![unknown(&[1], &["승화", "각인"]), talk(&[1])];
        hear_real(&db, &bot, past.clone()).unwrap();
        let inputs = bot.inputs.lock().unwrap();
        let mut second = inputs[1].clone();
        let projects = second["records"]["projects"].as_array().unwrap();
        let here = projects.iter().find(|it| it["now"] == true).unwrap()["id"].clone();
        let excerpts = second["records"]["excerpts"].as_array_mut().unwrap();
        assert_eq!(excerpts.len(), 24);
        for (at, excerpt) in excerpts.iter().enumerate() {
            assert_eq!(excerpt["id"], format!("t{}", at + 1));
        }
        // "승화"가 없는 0번은 첫 입력에만 있었다. 나머지 스무 개를 이전과 같은 번호로 대조한다.
        let mut recovered = excerpts.remove(1);
        recovered["id"] = json!("t1");
        assert_eq!(recovered, inputs[0]["records"]["excerpts"][0]);
        assert_eq!(recovered["text"].as_str().unwrap().trim(), "각인 0.");
        for (at, excerpt) in excerpts.iter_mut().enumerate().skip(1) {
            excerpt["id"] = json!(format!("t{}", at + 1));
        }
        // 열린 프로젝트의 말은 열셋이고, 앞의 스무 개에 열이 이미 있다.
        let added = excerpts.split_off(20);
        assert_eq!(added.len(), 3);
        assert!(added.iter().all(|it| it["project"] == here));
        assert_eq!(
            format!("{:x}", Sha256::digest(second.to_string())),
            "ae6fb856306711fd8b25db5b47acbac6f6b7cf9dd20e027cfac1c600292c90bb"
        );
        drop((inputs, past));
        std::fs::remove_dir_all(home).unwrap();
    });
}

/// 두 번째에 보낸 글이다. `find` 는 두 찾기에 모두 답한다. 말 `n` 의 검색어는 `n` 이다.
fn second_input(turns: &[&str], find: Find) -> Value {
    let mut second = Value::Null;
    setup(|db, bot| {
        let past = Between(knows(FindResponse::default()), find);
        let numbers: Vec<_> = (1..=turns.len() as u64).collect();
        turns.iter().for_each(|turn| say(&db, turn));
        let terms = numbers.iter();
        let terms = terms.map(|it| json!({"number": it, "terms": [it.to_string()]}));
        let mut first = unknown(&numbers, &[]);
        first["search"] = terms.collect();
        *bot.outputs.lock().unwrap() = vec![first, talk(&numbers)];
        hear(&db, &bot, Arc::new(past)).unwrap();
        second = bot.inputs.lock().unwrap()[1].clone();
    });
    second
}

/// 찾은 토막 `count` 개이다.
fn many(request: &FindRequest, count: usize) -> FindResponse {
    let of = request.terms.join("");
    let text = |at: usize| format!("{of}-{at:02} {}", "가".repeat(500));
    let excerpts = (0..count).map(|at| excerpt(KEYCAP, &text(at))).collect();
    found(&[KEYCAP], vec![], excerpts)
}

/// 열린 프로젝트의 토막 다섯 개이다. 그 프로젝트는 후보에 없다.
fn five(request: &FindRequest) -> Vec<TalkExcerpt> {
    let of = request.terms.join("");
    let text = |at| excerpt(HERE, &format!("열림 {of}-{at} {}", "나".repeat(500)));
    (0..5).map(text).collect()
}

/// 여러 말을 함께 다시 찾아도, 글이 넘치면 열린 프로젝트의 토막이 다른 말이 찾은 것보다 먼저 빠진다.
#[test]
fn the_added_excerpts_go_before_those_of_another_question() {
    let input = second_input(&["앞의 물음", "뒤의 물음"], |_, request| {
        let count = if request.terms == ["1"] { 5 } else { 20 };
        let mut found = many(&request, count);
        found.from_current = five(&request);
        Ok(found)
    });
    let excerpts = input["records"]["excerpts"].as_array().unwrap().iter();
    let texts: Vec<_> = excerpts.map(|it| it["text"].as_str().unwrap()).collect();
    let added = texts.iter().position(|it| it.starts_with("열림")).unwrap();
    assert_eq!(added, 25, "{texts:?}");
    assert!((26..35).contains(&texts.len()), "{}", texts.len());
    assert!(texts[added..].iter().all(|it| it.starts_with("열림")));
}

/// 열린 프로젝트의 토막을 다 빼면 그 프로젝트의 이름도 남지 않는다. 남으면 그만큼 찾은 토막이 더 빠진다.
#[test]
fn an_input_that_was_full_keeps_every_excerpt_it_had() {
    // 말의 길이로 두 번째 입력을 꼭 채운다.
    let size = |input: &Value| input.to_string().chars().count();
    let closed: Find = |_, request| Ok(many(&request, 26));
    let room = 16_000 - size(&second_input(&["물음"], closed));
    let turn = format!("물음{}", "?".repeat(room));
    let full = second_input(&[&turn], closed);
    assert_eq!(size(&full), 16_000);
    let mut open = second_input(&[&turn], |_, request| {
        let mut found = many(&request, 26);
        found.from_current = five(&request);
        Ok(found)
    });
    assert_eq!(open["records"]["omitted"], 5);
    open["records"]["omitted"] = json!(0);
    assert_eq!(open, full);
}

/// 결정에 답한 말은 검색어를 내도 다시 찾지 않는다.
#[test]
fn an_answer_to_a_decision_is_not_searched_again() {
    setup(|db, bot| {
        db.save(&mut work(), WorkChange::default()).unwrap();
        let past = knows(found(&[HERE], vec![], vec![]));
        say(&db, "누구나 쓰게 하자");
        let mut decide = told(&[1], "decide", &[], "", json!([]));
        decide["workId"] = json!("w-1");
        decide["answers"] = json!([{"decisionId":"d-who","answer":"누구나"}]);
        *bot.outputs.lock().unwrap() = vec![json!({"turns": [decide],
            "search": [{"number": 1, "terms": ["각인"]}]})];
        hear(&db, &bot, past.clone()).unwrap();
        assert_eq!(calls(&bot), 1);
        assert_eq!(past.state.lock().unwrap().finds.len(), 1);
        assert_eq!(akra(&db).0[0].work_id.as_deref(), Some("w-1"));
    });
}

/// 꺼져 있거나 자리가 비었으면 검색어를 묻지 않고, 내더라도 쓰지 않는다. 보내는 바이트는
/// `without_the_past_every_byte_that_is_sent_is_the_same` 이 본다.
#[test]
fn without_the_past_no_words_are_asked_and_given_words_do_nothing() {
    for past in [None, Some(Arc::new(FakeProjectContext::from_fixture()))] {
        setup(|db, bot| {
            say(&db, QUESTION);
            let mut answer = unknown(&[1], &["각인"]);
            answer["turns"] = json!([turn(&[1], "talk")]);
            *bot.outputs.lock().unwrap() = vec![answer];
            match &past {
                Some(past) => hear(&db, &bot, past.clone()).unwrap(),
                None => run(&db, &bot).unwrap(),
            }
            assert_eq!(calls(&bot), 1);
            assert!(!bot.requests.lock().unwrap()[0].contains("search"));
        });
    }
}

#[test]
fn the_words_are_bounded_and_only_change_the_search() {
    setup(|db, bot| {
        let past = knows(found(&[HERE, KEYCAP], vec![], vec![]));
        say(&db, QUESTION);
        let long = "가".repeat(41);
        let mut words = vec![long.as_str(), " 각인 ", "각인", ""];
        words.extend(["b", "c", "d", "e", "f", "g", "h", "i", "j"]);
        *bot.outputs.lock().unwrap() = vec![unknown(&[1], &words), talk(&[1])];
        hear(&db, &bot, past.clone()).unwrap();
        let finds = &past.state.lock().unwrap().finds;
        let first = FindRequest {
            query: QUESTION.into(),
            terms: vec![],
            current_project: Some(HERE.into()),
            granted_projects: vec![],
        };
        let terms = ["각인", "b", "c", "d", "e", "f", "g", "h"].map(String::from);
        let second = FindRequest {
            terms: terms.to_vec(),
            ..first.clone()
        };
        assert_eq!(*finds, [first, second]);
        // 마지막 부름은 검색어를 묻지 않는다. 앞의 답과 검색어를 봇에게 돌려주지도 않는다.
        let sent = bot.requests.lock().unwrap();
        assert!(sent[0].contains("search:") && !sent[1].contains("search"));
        assert!(!sent[1].contains(UNKNOWN));
        assert!(!bot.inputs.lock().unwrap()[1].to_string().contains("각인"));
    });
}

/// 첫 답은 사실이라고 하지 않고 적지도 않는다. 말은 남고, 다시 시도하면 처음부터 듣는다.
#[test]
fn a_second_call_that_fails_keeps_the_speech_and_not_the_first_answer() {
    setup(|db, bot| {
        let read = piece("piece-1", KEYCAP, ENGRAVING);
        let past = knows(found(&[KEYCAP], vec![], vec![]));
        db.save(&mut work(), WorkChange::default()).unwrap();
        say(&db, QUESTION);
        // 출처 없이 답하면서 검색어를 냈다.
        let mut claim = unknown(&[1], &["각인"]);
        claim["turns"][0]["action"] = json!("reply");
        claim["turns"][0]["reply"] = json!("레이저가 싸서 그렇습니다");
        *bot.outputs.lock().unwrap() = vec![
            claim,
            Value::Null,
            unknown(&[1], &["각인"]),
            json!([told(&[1], "reply", &["k1"], "p1", json!([]))]),
        ];
        let service = ListenService::new(db.clone(), bot.clone(), bot.clone());
        let listen = || {
            let wait = Duration::from_millis(300);
            let quiet = AtomicBool::new(false);
            service.drain(&context(Some(past.clone())), &quiet, wait, || 2, || ())
        };
        let before = db.works().unwrap();
        assert!(listen().is_err());
        let said = db.said(0).unwrap();
        assert_eq!((calls(&bot), said.len()), (2, 1));
        assert_eq!(service.owed().unwrap(), said);
        // 듣기는 보낸 수와 시도를 쓰지 않는다.
        assert_eq!(db.works().unwrap(), before);
        assert!(db.attempts(None).unwrap().is_empty());

        past.state.lock().unwrap().found.pieces = vec![read.clone()];
        listen().unwrap();
        assert_eq!(calls(&bot), 4);
        let (answers, _) = akra(&db);
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].read_pieces, [read]);
        assert!(service.owed().unwrap().is_empty());
        assert!(!json!(db.said(0).unwrap()).to_string().contains("레이저"));
    });
}

/// 함께 온 말 가운데 모자란 말만 다시 듣는다. 차례는 그대로이다.
#[test]
fn only_the_speech_that_lacks_records_is_heard_again_and_the_order_stays() {
    setup(|db, bot| {
        let read = piece("piece-1", KEYCAP, "상자는 종이로 한다");
        let past = knows(found(&[KEYCAP], vec![read], vec![]));
        for text in ["안녕", QUESTION, "상자는?"] {
            say(&db, text);
        }
        let mut first = unknown(&[2], &["각인"]);
        let turns = first["turns"].as_array_mut().unwrap();
        turns.insert(0, told(&[1], "talk", &[], "", json!([])));
        turns.push(told(&[3], "reply", &["k1"], "p1", json!([])));
        *bot.outputs.lock().unwrap() = vec![first, talk(&[2])];
        let wider = past.clone();
        *bot.during.lock().unwrap() = Some(Box::new(move || {
            let more = piece("piece-2", KEYCAP, ENGRAVING);
            wider.state.lock().unwrap().found.pieces = vec![more];
        }));
        hear(&db, &bot, past).unwrap();
        let inputs = bot.inputs.lock().unwrap();
        let heard: Vec<_> = inputs.iter().map(numbers).collect();
        assert_eq!(heard, [vec![1, 2, 3], vec![2]]);
        let (answers, notes) = akra(&db);
        let order: Vec<_> = answers.iter().map(|it| it.answers[0]).collect();
        assert_eq!(order, [1, 2, 3]);
        // 앞의 부름이 준 기록으로 답한 말은 그 기록을 출처로 남긴다.
        assert_eq!(answers[2].read_pieces[0].piece_id, "piece-1");
        // 새로 찾은 것은 답보다 먼저 보인다.
        let shown: Vec<_> = notes.iter().map(|it| &it.read_pieces[0].piece_id).collect();
        assert_eq!(shown, ["piece-1", "piece-2"]);
        assert!(notes[1].number < answers[1].number);
    });
}

/// 한 답이 주제가 다른 두 물음을 함께 들었다. 물음마다 자신의 검색어로 찾는다: 앞의 것이 여덟 개를 다 써도 뒤의 것이 남는다.
#[test]
fn questions_that_are_heard_together_keep_their_own_words() {
    setup(|db, bot| {
        let home = home("together");
        let box_talk = "상자는 재생 종이로 하기로 했다";
        let talks = [
            (KEYCAP, "talk-1", ENGRAVING.to_owned()),
            (KEYCAP, "talk-2", box_talk.to_owned()),
        ];
        let past = real(&home, projects, talks);
        say(&db, QUESTION);
        say(&db, "포장은 무엇으로 하지?");
        let words = ["각인", "b1", "b2", "b3", "b4", "b5", "b6", "b7"];
        let mut first = unknown(&[1, 2], &words);
        let second = json!({"number": 2, "terms": ["재생"]});
        first["search"].as_array_mut().unwrap().push(second);
        *bot.outputs.lock().unwrap() = vec![first, talk(&[1, 2])];
        hear_real(&db, &bot, past.clone()).unwrap();
        let inputs = bot.inputs.lock().unwrap();
        assert_eq!(inputs.len(), 2);
        let texts = |input: &Value| -> Vec<Value> {
            let excerpts = input["records"]["excerpts"].as_array().unwrap().iter();
            excerpts.map(|it| it["text"].clone()).collect()
        };
        assert!(texts(&inputs[0]).is_empty());
        assert_eq!(texts(&inputs[1]), [json!(ENGRAVING), json!(box_talk)]);
        drop(past);
        std::fs::remove_dir_all(home).unwrap();
    });
}

/// 다시 부르는 까닭이 겹쳐도 한 말은 많아야 두 번이다: 빠뜨림, 모자란 기록, 그 사이에 바뀐 일.
#[test]
fn no_speech_is_called_three_times() {
    let missed = "아직 듣지 못함";
    let two = |first: &str, second: &str| {
        json!([
            told(&[1], first, &[], "", json!([])),
            told(&[2], second, &[], "", json!([]))
        ])
    };
    for (outputs, answers) in [
        // 두 번째에도 모자라다고 하거나, 답을 빠뜨렸다.
        (
            [unknown(&[1, 2], &["각인"]), unknown(&[1, 2], &["승화"])],
            vec![NO_EVIDENCE],
        ),
        (
            [unknown(&[1, 2], &["각인"]), json!([])],
            vec![missed, missed],
        ),
        // 빠뜨려서 다시 부른 말은 더 찾지 않는다.
        ([json!([]), unknown(&[1, 2], &["각인"])], vec![NO_EVIDENCE]),
        // 앞의 말 때문에 함께 다시 부른 말을 이번에는 빠뜨렸다.
        (
            [talk(&[2]), json!([two("talk", "talk")[0]])],
            vec!["들었습니다", missed],
        ),
    ] {
        setup(|db, bot| {
            let past = knows(found(&[KEYCAP], vec![], vec![]));
            say(&db, QUESTION);
            say(&db, "그리고 색은?");
            *bot.outputs.lock().unwrap() = outputs.to_vec();
            hear(&db, &bot, past).unwrap();
            assert_eq!(calls(&bot), 2);
            let said = akra(&db).0;
            let texts: Vec<_> = said.iter().map(|it| it.text.as_str()).collect();
            assert_eq!(texts, answers);
        });
    }
    // 답하는 동안 일이 두 번 바뀌었다. 말은 남는다. 맥락이 없으면 전처럼 한 번 더 부른다.
    for on in [true, false] {
        setup(|db, bot| {
            db.save(&mut work(), WorkChange::default()).unwrap();
            say(&db, "누구나 쓰게 하자");
            let mut decide = turn(&[1], "decide");
            if on {
                decide = told(&[1], "decide", &[], "", json!([]));
            }
            decide["workId"] = json!("w-1");
            decide["answers"] = json!([{"decisionId":"d-who","answer":"누구나"}]);
            *bot.outputs.lock().unwrap() = vec![json!([decide]); 3];
            *bot.revise.lock().unwrap() = Some(db.clone());
            let (again, ledger) = (bot.clone(), db.clone());
            *bot.during.lock().unwrap() = Some(Box::new(move || {
                *again.revise.lock().unwrap() = Some(ledger);
            }));
            let heard = if on {
                hear(&db, &bot, knows(found(&[HERE], vec![], vec![])))
            } else {
                run(&db, &bot)
            };
            assert_eq!(heard.is_err(), on);
            let answers = akra(&db).0.len();
            assert_eq!((calls(&bot), answers), if on { (2, 0) } else { (3, 1) });
        });
    }
}

/// 첫 답과 두 번째 부름 사이에도 끄거나 멈출 수 있다.
#[test]
fn turning_off_or_stopping_between_the_calls_leaves_the_speech() {
    for off in [false, true] {
        setup(|db, bot| {
            let past = knows(found(&[KEYCAP], vec![], vec![]));
            say(&db, QUESTION);
            say(&db, "안녕");
            let mut first = unknown(&[1], &["각인"]);
            let hello = told(&[2], "talk", &[], "", json!([]));
            first["turns"].as_array_mut().unwrap().push(hello);
            *bot.outputs.lock().unwrap() = vec![first, talk(&[1])];
            let stop = Arc::new(AtomicBool::new(false));
            let (next, stopped) = (bot.clone(), stop.clone());
            *bot.during.lock().unwrap() = Some(Box::new(move || {
                let stop = move || stopped.store(true, std::sync::atomic::Ordering::Relaxed);
                if off {
                    next.settings.lock().unwrap().on.clear();
                    stop();
                } else {
                    // 두 번째 부름이 시작한 뒤, 그 답을 기다리는 동안 멈춘다.
                    *next.during.lock().unwrap() = Some(Box::new(stop));
                }
            }));
            let service = ListenService::new(db.clone(), bot.clone(), bot.clone());
            let wait = Duration::from_millis(300);
            let context = context(Some(past));
            service.drain(&context, &stop, wait, || 2, || ()).unwrap();
            assert!(stop.load(std::sync::atomic::Ordering::Relaxed));
            assert_eq!(calls(&bot), if off { 1 } else { 2 });
            assert!(akra(&db).0.is_empty());
            assert_eq!(service.owed().unwrap().len(), 2);
        });
    }
}

/// 첫 답을 기다리는 동안 맥락을 껐다. 두 번째 글은 맥락이 없을 때와 같은 바이트이고 답은 사실을 말하지 않는다.
#[test]
fn turning_the_past_off_between_the_calls_sends_no_records() {
    let mut plain = String::new();
    setup(|db, bot| {
        say(&db, QUESTION);
        *bot.outputs.lock().unwrap() = vec![json!([turn(&[1], "talk")])];
        run(&db, &bot).unwrap();
        plain = bot.requests.lock().unwrap()[0].clone();
    });
    setup(|db, bot| {
        let past = knows(found(&[KEYCAP], vec![], vec![excerpt(KEYCAP, "파란 샘플")]));
        say(&db, QUESTION);
        *bot.outputs.lock().unwrap() = vec![unknown(&[1], &["각인"]), json!([turn(&[1], "talk")])];
        let off = past.clone();
        *bot.during.lock().unwrap() = Some(Box::new(move || {
            off.state.lock().unwrap().status.enabled = false;
        }));
        hear(&db, &bot, past).unwrap();
        assert_eq!(calls(&bot), 2);
        assert_eq!(bot.requests.lock().unwrap()[1], plain);
        assert_eq!(akra(&db).0[0].text, "들었습니다");
    });
}

/// 단추로 고른 말도 다시 찾는다. 찾는 말은 처음의 물음이고, 고른 프로젝트의 기록만 준다.
#[test]
fn a_chosen_project_stays_chosen_in_the_second_call() {
    setup(|db, bot| {
        let past = knows(found(&[HERE, KEYCAP], vec![], vec![]));
        say(&db, QUESTION);
        *bot.outputs.lock().unwrap() = vec![
            json!([told(&[1], "ask", &[], "", json!([]))]),
            unknown(&[3], &["각인"]),
            json!([told(&[3], "reply", &["k1"], "p1", json!([]))]),
        ];
        hear(&db, &bot, past.clone()).unwrap();
        pick(&db, "키캡", KEYCAP);
        let wider = past.clone();
        *bot.during.lock().unwrap() = Some(Box::new(move || {
            wider.state.lock().unwrap().found.pieces = vec![
                piece("piece-1", HERE, "글자는 작게 한다"),
                piece("piece-2", KEYCAP, ENGRAVING),
            ];
        }));
        hear(&db, &bot, past.clone()).unwrap();
        let finds = &past.state.lock().unwrap().finds;
        assert!(finds.iter().all(|it| it.query == QUESTION));
        assert_eq!(finds[2].terms, ["각인"]);
        let inputs = bot.inputs.lock().unwrap();
        let records = &inputs[2]["records"];
        assert_eq!(inputs[2]["messages"], inputs[1]["messages"]);
        assert_eq!(records["projects"].as_array().unwrap().len(), 1);
        assert_eq!(records["pieces"].as_array().unwrap().len(), 1);
        assert_eq!(akra(&db).0[1].read_pieces[0].piece_id, "piece-2");
    });
}
