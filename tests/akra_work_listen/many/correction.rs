//! #4773. 합성 측정의 두 가지 응답을 실제 장부에서 다시 듣는다.
use super::*;

fn correction(actions: [&'static str; 2], count: usize) {
    setup(|db, _| {
        let (repos, ctx) = (Repos::default(), catalog());
        {
            let mut state = ctx.state.lock().unwrap();
            state.listed.projects[0].project.places = vec![ProjectPlace::Folder {
                path: "/work/sample-booking".into(),
            }];
            state.listed.projects[2].project.locked = false;
            state
                .listed
                .projects
                .extend((4..=count).map(|n| project(n, &format!("가게{n}"), false)));
        }
        let env = env(&repos, &ctx);
        let bot = Splitter::new(move |input, n| {
            if n == 1 {
                return script(input, n);
            }
            let m = &input["messages"];
            assert_eq!(m[0]["text"], "아니,");
            assert_eq!(m[1]["text"], "그건 다른 프로젝트.");
            let mut first = turn(&m[0], "", actions[0]);
            first["reply"] = json!("어떤 내용을 바로잡으시는지 알려 주세요.");
            let mut second = turn(&m[1], "", actions[1]);
            second["reply"] = json!("어느 프로젝트인가요?");
            json!({"turns":[first, second, turn(&m[2], "p1", "plan")], "search":[]})
        });
        say(&db, "노랑에 달력을 넣어 줘.");
        assert!(hear(&db, &bot, &env).unwrap());
        let old = db.many().unwrap().snapshot(0).unwrap();
        let next = "파랑은 적설량 그래프를 고쳐 줘.";
        say(&db, "아니, 그건 다른 프로젝트.");
        say(&db, next);
        assert!(hear(&db, &bot, &env).unwrap());
        assert!(!hear(&db, &bot, &env).unwrap());
        let view = db.many().unwrap().snapshot(0).unwrap();
        let answer = view.said.last().unwrap();
        assert_eq!(
            answer.text.matches("고쳐 맡기기").count(),
            1,
            "{}",
            answer.text
        );
        assert_eq!(answer.text.lines().count(), 2, "{}", answer.text);
        assert_eq!(answer.answers, [3, 4]);
        assert!(answer.read_pieces.is_empty() && answer.project_candidates.is_empty());
        assert_eq!(view.parts.len(), 4);
        assert_eq!(view.works.len(), 2);
        assert!(db.many().unwrap().pending_pieces().unwrap().is_empty());
        assert_eq!(view.parts[0], old.parts[0]);
        assert_eq!(view.works[0], old.works[0]);
        for (order, word) in [(1, "아니,"), (2, "그건 다른 프로젝트.")] {
            let part = &view.parts[order];
            assert_eq!((part.id.number, part.id.order), (3, order as u32));
            assert_eq!(part.text, word);
            assert_eq!(part.state, PartState::Answered);
            assert!(part.work_id.is_none() && part.candidates.is_empty());
        }
        assert_eq!(view.works[1].goal, next);
        assert_eq!(view.parts[3].work_id.as_ref(), Some(&view.works[1].id));
        assert_eq!(&*repos.reads.lock().unwrap(), &["p2", "p1"]);
        assert_eq!(bot.calls.lock().unwrap().len(), 2);
        assert!(view.attempts.is_empty() && ctx.state.lock().unwrap().puts.is_empty());
    });
}

#[test]
fn a_correction_is_not_a_request_to_look_up_records() {
    correction(["talk", "ask"], 3);
}

#[test]
fn one_correction_split_by_a_comma_only_needs_one_notice() {
    correction(["correct", "correct"], 300);
}

#[test]
fn even_a_spurious_plan_for_the_correction_cannot_create_or_move_work() {
    correction(["plan", "plan"], 3);
}

#[test]
fn a_quote_a_restriction_and_a_question_are_not_a_correction() {
    for (text, action) in [
        ("“아니, 그건 다른 프로젝트.”라고 했어요.", "skip"),
        ("그건 다른 프로젝트로 옮기지 마.", "skip"),
        ("그건 다른 프로젝트인가요?", "ask"),
        ("“아니, 그건 다른 프로젝트.”라고 했어요.", "correct"),
        ("그건 다른 프로젝트로 옮기지 마.", "correct"),
    ] {
        setup(|db, _| {
            let (repos, ctx) = (Repos::default(), catalog());
            let bot = Splitter::new(move |input, _| {
                let m = &input["messages"];
                json!({"turns":[turn(&m[0],"",action),turn(&m[1],"p1","plan")], "search":[]})
            });
            let env = env(&repos, &ctx);
            say(&db, text);
            say(&db, "파랑에 그래프를 넣어 줘.");
            assert!(hear(&db, &bot, &env).unwrap());
            let view = db.many().unwrap().snapshot(0).unwrap();
            let answer = view.said.last().unwrap();
            assert!(!answer.text.contains("고쳐 맡기기"), "{}", answer.text);
            assert_eq!(&*repos.reads.lock().unwrap(), &["p1"]);
            assert_eq!(view.works.len(), 1);
            assert_eq!(view.works[0].goal, "파랑에 그래프를 넣어 줘.");
        });
    }
}

#[test]
fn a_no_in_a_separate_message_is_still_its_own_reply() {
    setup(|db, _| {
        let (repos, ctx) = (Repos::default(), catalog());
        let bot = Splitter::new(|input, _| {
            let m = &input["messages"];
            let mut no = turn(&m[0], "", "talk");
            no["reply"] = json!("취소했습니다.");
            json!({"turns":[no,turn(&m[1],"","ask")],"search":[]})
        });
        let env = env(&repos, &ctx);
        say(&db, "아니,");
        say(&db, "그건 다른 프로젝트입니다.");
        assert!(hear(&db, &bot, &env).unwrap());
        let view = db.many().unwrap().snapshot(0).unwrap();
        let answer = view.said.last().unwrap();
        assert!(answer.text.starts_with("취소했습니다."));
        assert_eq!(answer.text.matches("고쳐 맡기기").count(), 1);
        assert!(view.works.is_empty() && repos.reads.lock().unwrap().is_empty());
    });
}
