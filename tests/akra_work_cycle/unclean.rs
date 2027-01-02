//! 지난 답을 본 기획이 쓴 글은, 그 답의 프로젝트를 잠그거나 잊은 뒤에 만들고 검토하는 봇에게 가지 않는다 (#4569).
use super::*;
use akra_domain::domain::project_context::rules;

const CHUNK: &str = "plan-1/chunk/0";
const PAST: &str = "plan-1/decision/0";
/// 맥락을 보기 전의 기획이 물었고 사람이 답했다.
const WHO: &str = "plan-0/decision/0";
/// 짧은 것, 마침표가 다른 것, 문장에 섞인 것, 풀어 쓴 것이다. 답, 봇이 옮긴 글, 보낸 글에 없어야 하는 말이다.
const COPIES: [(&str, &str, &str); 4] = [
    ("하루 전", "하루 전에 알린다", "하루 전"),
    ("샘플은 로컬에 둔다.", "샘플은 로컬에 둔다", "로컬에"),
    (
        "둘까지만 받는다.",
        "취소를 둘까지만 받게 만든다",
        "둘까지만",
    ),
    ("샘플은 로컬에 둔다.", "내 컴퓨터에만 남긴다", "내 컴퓨터"),
];

/// 지난 답을 받은 기획이면 `seen` 이 있다.
pub(super) fn planner(work: &Work, id: &str, seen: Option<&PieceRef>) -> Attempt {
    let past = seen.map(|piece| Finding {
        id: format!("{id}/past/0"),
        text: "관련 없음".into(),
        source: serde_json::to_string(&[piece]).unwrap(),
    });
    Attempt {
        id: id.into(),
        work_id: work.id.clone(),
        chunk_id: None,
        role: Role::Plan,
        engine: Engine::Codex,
        model: None,
        revision: work.revision,
        started_at: NOW,
        state: AttemptState::Passed,
        throw: None,
        candidates: Vec::new(),
        granted_projects: None,
        model_failure: None,
        linked: None,
        findings: past.into_iter().collect(),
        observation: None,
    }
}

impl World {
    /// 기획이 지난 답을 보고 조각 하나와 확인 방법을 썼다. 프로젝트는 아직 잠기지 않았다.
    fn planned(engine: Engine, answer: &str, copy: &str) -> (Self, Arc<FakeProjectContext>) {
        let mut world = Self::new(vec![Chunk {
            title: copy.into(),
            task: copy.into(),
            keeps: vec![WHO.into()],
            ..chunk(CHUNK, &[])
        }]);
        world.build_with(engine);
        let mut work = world.work();
        work.check = Some(copy.into());
        let piece = PieceRef {
            project_id: "p-example".into(),
            piece_id: "piece-1".into(),
        };
        work.decisions.push(Decision {
            id: PAST.into(),
            ask: "언제".into(),
            answer: Some(answer.into()),
            borrowed: Some(piece.clone()),
            ..work.decisions[0].clone()
        });
        // 조각이 지키는 이 결정은 사람이 답했다.
        work.decisions[0].by = DecidedBy::Person;
        work.decisions[0].id = WHO.into();
        let plans = [
            planner(&work, "plan-0", None),
            planner(&work, "plan-1", Some(&piece)),
        ];
        let change = WorkChange {
            attempts: &plans,
            ..WorkChange::default()
        };
        world.ledger.db.save(&mut work, change).unwrap();
        let (context, _) = world.context(false);
        {
            let mut state = context.state.lock().unwrap();
            state.listed.projects[0].project.locked = false;
            state.listed.pieces[0].piece.text = answer.into();
            state.found = FindResponse::default();
        }
        (world, context)
    }

    fn between(
        &self,
        role: Role,
        skip: usize,
        context: &Arc<FakeProjectContext>,
        change: fn(&mut FakeContextState),
    ) {
        *self.crash.between.lock().unwrap() = Some(Between {
            role,
            skip,
            context: context.clone(),
            change,
        });
    }

    /// 만든 PR 을 합치고 일을 끝낼 때까지, 만들지 않는 봇이 받은 글이다: dot 의 물음 읽기, PR 검토, 합친 것의 검토, dot 의 답
    /// 읽기이다. 부르지 않았으면 비어 있다.
    fn read_and_reviewed(
        copy: &str,
        role: Role,
        skip: usize,
        change: fn(&mut FakeContextState),
    ) -> Vec<String> {
        let (world, context) = Self::planned(Engine::Dot, COPIES[3].0, copy);
        *world.bot.facts.lock().unwrap() = json!([]);
        context.state.lock().unwrap().listed.projects[0]
            .project
            .places = vec![ProjectPlace::Folder {
            path: world.work().repository.unwrap().workspace.0,
        }];
        world.run();
        world.between(role, skip, &context, change);
        world.dot_says("dot-1", &format!("{copy} (src/write.rs:7)"), Some("msg-1"));
        world.sees_words(CHUNK, 1);
        world.run();
        world.dot_done(CHUNK, 40);
        assert_eq!(world.run(), Step::Idle);
        assert_eq!(world.work().stage, WorkStage::Done);
        assert_eq!(world.merges(), [40]);
        assert!(world.crash.between.lock().unwrap().is_none());
        let mut sent = vec![world.reads().iter().map(|it| it.to_string()).collect()];
        sent.extend(world.bot.asked.lock().unwrap().iter().cloned());
        sent.push(world.bot.extracted.lock().unwrap().concat());
        sent
    }
}

/// 만들지 않는 봇이 글을 받는 차례이다.
const READERS: [(Role, usize); 4] = [
    (Role::Read, 0),
    (Role::Review, 0),
    (Role::Review, 1),
    (Role::Read, 1),
];

fn lock(state: &mut FakeContextState) {
    state.listed.projects[0].project.locked = true;
}

fn hide(context: &FakeProjectContext, forgotten: bool) {
    let mut state = context.state.lock().unwrap();
    if forgotten {
        state.listed.projects.clear();
        state.listed.pieces.clear();
        state.lends.clear();
    } else {
        state.listed.projects[0].project.locked = true;
    }
}

/// dot 의 물음 읽기, PR 검토, 합친 것의 검토, dot 의 답 읽기이다.
#[test]
fn no_reader_or_reviewer_gets_what_was_written_with_an_answer_that_is_hidden_now() {
    for (answer, copy, secret) in COPIES {
        // 잠그지 않음, 잠금, 잊음이다.
        for hidden in [None, Some(false), Some(true)] {
            let name = format!("{copy} {hidden:?}");
            let (world, context) = World::planned(Engine::Dot, answer, copy);
            *world.bot.facts.lock().unwrap() = json!([]);
            context.state.lock().unwrap().listed.projects[0]
                .project
                .places = vec![ProjectPlace::Folder {
                path: world.work().repository.unwrap().workspace.0,
            }];
            world.run();
            assert!(world.said()[0].contains(secret), "{name}");
            if let Some(forgotten) = hidden {
                hide(&context, forgotten);
            }
            let told = format!("{copy} (src/write.rs:7)");
            world.dot_says("dot-1", &told, Some("msg-1"));
            world.sees_words(CHUNK, 1);
            world.run();
            world.dot_done(CHUNK, 40);
            assert_eq!(world.run(), Step::Idle, "{name}");
            let work = world.work();
            assert_eq!((work.stage, world.merges()), (WorkStage::Done, vec![40]));
            let asked = world.bot.asked.lock().unwrap().clone();
            assert_eq!(asked.len(), 2, "{name}");
            assert!(asked[0].contains("체험을 마친 사람만"), "{name}");
            let extracted = world.bot.extracted.lock().unwrap().concat();
            let reads = format!("{:?}{extracted}", world.reads());
            for sent in [&asked[0], &asked[1], &reads] {
                assert_eq!(sent.contains(secret), hidden.is_none(), "{name}: {sent}");
            }
            assert_eq!(reads.len() == "[]".len(), hidden.is_some(), "{name}");
        }
    }
}

/// dot 과 Codex 만들기이다. 맥락을 껐거나 목록을 읽지 못해도 같다.
#[test]
fn neither_builder_gets_a_task_written_with_an_answer_that_is_hidden_now() {
    for engine in [Engine::Dot, Engine::Codex] {
        for (answer, copy, secret) in COPIES {
            for (forgotten, enabled) in [(false, true), (true, true), (false, false)] {
                let name = format!("{engine:?} {copy} {forgotten} {enabled}");
                let (world, context) = World::planned(engine, answer, copy);
                context.state.lock().unwrap().fails = Some("known");
                assert_eq!(world.run(), Step::AskPerson, "{name}");
                assert!(world.sent_by(engine).is_empty(), "{name}");
                assert!(!world.questions()[0].contains(secret), "{name}");
                hide(&context, forgotten);
                {
                    let mut state = context.state.lock().unwrap();
                    state.fails = None;
                    state.status.enabled = enabled;
                }
                assert_eq!(world.run(), Step::AskPerson, "{name}");
                assert!(world.sent_by(engine).is_empty(), "{name}");
                let question = world.questions().remove(0);
                assert!(question.contains("잠긴 프로젝트의 글이"), "{question}");
                assert!(!question.contains(secret), "{question}");
                if !forgotten {
                    // 풀면 그대로 이어 간다.
                    context.state.lock().unwrap().listed.projects[0]
                        .project
                        .locked = false;
                    world.run();
                    assert!(world.sent_by(engine)[0].contains(secret), "{name}");
                }
            }
        }
    }
}

/// 다시 기획해 나눈 조각도, 앞의 봇이 답을 보고 적은 결정을 지키면 같다. 사람이 답했어도 물음은 그 봇의 글이다.
#[test]
fn a_new_chunk_does_not_take_a_decision_of_a_bot_that_saw_the_hidden_answer() {
    for engine in [Engine::Dot, Engine::Codex] {
        for by in [DecidedBy::Research, DecidedBy::Person] {
            for locked in [false, true] {
                let (answer, copy, secret) = COPIES[3];
                let (world, context) = World::planned(engine, answer, copy);
                world.edit(|work| {
                    let id = "plan-1/decision/1";
                    let kept = Decision {
                        id: id.into(),
                        ask: copy.into(),
                        by,
                        ..work.decisions[0].clone()
                    };
                    work.decisions.push(kept);
                    let chunk = &mut work.chunks[0];
                    chunk.id = "plan-0/chunk/0".into();
                    chunk.title = "알림".into();
                    chunk.task = "알림을 만든다".into();
                    chunk.keeps = vec![id.into()];
                });
                if locked {
                    hide(&context, false);
                }
                assert_eq!(world.run() == Step::AskPerson, locked);
                let sent = world.sent_by(engine);
                assert_eq!(sent.len(), usize::from(!locked), "{engine:?} {by:?}");
                assert!(sent.iter().all(|it| it.contains(secret)));
            }
        }
    }
}

/// 듣는 봇이 지난 기록에서 옮긴 답도 허락 없이는 가지 않는다. 사람이 다시 답하면 앞의 글은 결정에 없으므로 간다 (#4637).
#[test]
fn an_answer_that_the_listening_bot_took_from_the_past_is_sent_to_no_builder_after_the_lock() {
    for engine in [Engine::Dot, Engine::Codex] {
        for (locked, again) in [(false, false), (true, false), (true, true)] {
            let (answer, copy, _) = COPIES[0];
            let (world, context) = World::planned(engine, answer, copy);
            world.edit(|work| {
                work.revision += 1;
                work.decisions[0].answer = Some(answer.into());
                work.decisions[0].revision = work.revision;
                let chunk = &mut work.chunks[0];
                chunk.id = "plan-0/chunk/0".into();
                chunk.title = "알림".into();
                chunk.task = "알림을 만든다".into();
            });
            let mut work = world.work();
            let piece = work.decisions.iter().find_map(|it| it.borrowed.clone());
            let mut heard = planner(&work, "heard/7", Some(&piece.unwrap()));
            heard.role = Role::Read;
            heard.findings.push(Finding {
                id: format!("heard/7/wrote/{WHO}"),
                text: String::new(),
                source: WHO.into(),
            });
            if again {
                work.revision += 1;
                work.decisions[0].revision = work.revision;
            }
            let change = WorkChange {
                attempts: &[heard],
                ..WorkChange::default()
            };
            world.ledger.db.save(&mut work, change).unwrap();
            if locked {
                hide(&context, false);
            }
            let sent = !locked || again;
            let name = format!("{engine:?} {locked} {again}");
            assert_eq!(world.run() == Step::AskPerson, !sent, "{name}");
            assert_eq!(world.sent_by(engine).len(), usize::from(sent), "{name}");
        }
    }
}

/// 조각은 맥락을 보기 전에 나눴지만, 검토하는 봇은 지난 답을 보고 쓴 확인 방법을 받고 걸린 까닭을 적었다.
#[test]
fn the_reason_of_a_review_that_got_the_hidden_answer_does_not_follow_the_chunk() {
    for locked in [false, true] {
        let (answer, copy, _) = COPIES[0];
        let (world, context) = World::planned(Engine::Dot, answer, copy);
        let id = "plan-0/chunk/0";
        world.edit(|work| {
            work.chunks[0].id = id.into();
            work.chunks[0].title = "알림".into();
            work.chunks[0].task = "알림을 만든다".into();
        });
        world.bot.answers.lock().unwrap().push_back("fix");
        world.run();
        world.dot_done(id, 40);
        assert_eq!(world.run(), Step::Idle);
        let reason = "취소한 사람도 쓴다";
        assert!(world.said()[1].contains(reason));
        if locked {
            hide(&context, false);
        }
        // dot 이 고치지 않아 Codex 에게 넘긴다.
        world.sees_nothing(id, ReceiptResult::Quiet, 3);
        assert_eq!(world.run() == Step::AskPerson, locked);
        let jobs = world.kernel.jobs.lock().unwrap();
        assert_eq!(jobs.len(), usize::from(!locked));
        assert!(jobs.iter().all(|(_, task, _)| task.contains(reason)));
    }
}

/// 보기만 하고 빌리지 않았어도, 그 뒤에 껐어도 만든 봇의 PR 설명은 검토하는 봇에게 가지 않는다.
#[test]
fn a_review_does_not_get_the_pull_text_of_a_work_that_only_saw_the_context() {
    for (saw, enabled) in [(true, true), (true, false), (false, false)] {
        let (answer, copy, _) = COPIES[0];
        let (world, context) = World::planned(Engine::Dot, answer, copy);
        world.edit(|work| work.decisions.truncate(1));
        if !saw {
            let mut plan = world.attempts().remove(1);
            plan.findings.clear();
            let change = WorkChange {
                attempts: &[plan],
                ..WorkChange::default()
            };
            world.ledger.db.save(&mut world.work(), change).unwrap();
        }
        context.state.lock().unwrap().status.enabled = enabled;
        world.run();
        world.dot_done(CHUNK, 40);
        world.run();
        let asked = world.bot.asked.lock().unwrap();
        assert_eq!(asked[0].contains("본문"), !saw, "{enabled}: {}", asked[0]);
    }
}

/// 맡긴 것이 갔는지 모르는 사이에 잠갔다. 맥락을 꺼서 자료 없이 맡긴 시도도 다시 보내지 않는다.
#[test]
fn an_unknown_hand_over_is_not_sent_again_after_the_lock() {
    for locked in [false, true] {
        let (answer, copy, secret) = COPIES[0];
        let (world, context) = World::planned(Engine::Codex, answer, copy);
        context.state.lock().unwrap().status.enabled = false;
        world.kernel.unknown.store(true, SeqCst);
        world.step();
        assert_eq!(world.builder(CHUNK).state, AttemptState::Sending);
        assert!(world.jobs().is_empty());
        if locked {
            hide(&context, false);
        }
        assert_eq!(world.run() == Step::AskPerson, locked);
        let sent = world.sent_by(Engine::Codex);
        assert_eq!(sent.len(), usize::from(!locked));
        assert!(sent.iter().all(|it| it.contains(secret)));
    }
}

/// 할 일의 글은 그 프로젝트의 자료를 함께 보내도 된다고 사람이 이번에 허락한 때에만 간다.
#[tokio::test]
async fn a_task_written_with_a_locked_answer_is_sent_only_after_the_choice() {
    for engine in [Engine::Dot, Engine::Codex] {
        for allow in [true, false] {
            let (answer, copy, secret) = COPIES[3];
            let (mut world, context) = World::planned(engine, answer, copy);
            world.edit(|work| work.chunks[0].keeps.push(PAST.into()));
            hide(&context, false);
            let host = world.connect(context);
            assert_eq!(world.run(), Step::AskPerson);
            assert!(world.sent_by(engine).is_empty());
            assert!(!world.questions()[0].contains(secret));
            world.choose(&host, allow).await;
            world.run();
            let sent = world.sent_by(engine);
            assert_eq!(sent.len(), usize::from(allow), "{engine:?}");
            assert!(sent.iter().all(|it| it.contains(secret)));
            // 기다리는 사이에 잊을 수 있으므로 kernel 도 허락한 것을 안다.
            let granted = world.kernel.granted.lock().unwrap().concat();
            let known = allow && engine == Engine::Codex;
            assert_eq!(granted, ["p-example"][..usize::from(known)]);
        }
    }
}

/// 합친 것을 고치는 조각이다. 잠그기 전의 검토는 답을 보고 까닭을 썼을 수 있고, 잠근 뒤의 검토는 보지 못했다.
#[test]
fn a_repair_is_built_only_from_a_review_that_did_not_get_the_hidden_answer() {
    // 가짜 검토 봇이 걸렸다고 할 때 쓰는 글이다.
    let copy = "취소한 사람도 쓴다";
    // 합친 것을 검토하기 전, 검토한 뒤, 고칠 조각을 적은 뒤에 잠근다.
    for (locked_at, asked, sent) in [(1, 2, 2), (2, 3, 2), (3, 2, 1)] {
        let (world, context) = World::planned(Engine::Dot, "하루 전", copy);
        let mut answers = world.bot.answers.lock().unwrap();
        answers.extend(["pass", "fix"]);
        // 다시 검토해도 같은 것이 걸린다.
        answers.extend((locked_at == 2).then_some("fix"));
        drop(answers);
        world.run();
        world.dot_done(CHUNK, 40);
        let reached = |world: &World| match locked_at {
            1 => !world.merges().is_empty(),
            2 => world.asked() == 2,
            _ => world.work().chunks.len() == 2,
        };
        while !reached(&world) {
            world.step();
        }
        hide(&context, false);
        let last = world.run();
        assert_eq!((world.asked(), world.said().len()), (asked, sent));
        assert_eq!(last == Step::AskPerson, locked_at == 3, "{last:?}");
        for later in world.bot.asked.lock().unwrap().iter().skip(locked_at) {
            assert!(!later.contains(copy), "{later}");
        }
    }
}

/// dot 에게 이어 말하기이다. 고치라고 하지 못하면 Codex 에게 넘기지도 않고 사람에게 묻는다.
#[test]
fn a_dot_is_not_told_more_after_the_lock_except_to_stop() {
    for (answer, copy, secret) in COPIES {
        let (world, context) = World::planned(Engine::Dot, answer, copy);
        world.run();
        let builder = world.builder(CHUNK).id;
        hide(&context, false);
        world.dot_done(CHUNK, 40);
        world.bot.answers.lock().unwrap().push_back("fix");
        assert_eq!(world.run(), Step::AskPerson, "{copy}");
        assert!(world.jobs().is_empty() && world.merges().is_empty());
        assert!(!world.questions()[0].contains(secret), "{copy}");
        let throws = world.connected.clone().unwrap();
        world.clock.fetch_add(10 * MINUTE, SeqCst);
        world.edit(|work| work.stage = WorkStage::Stopped);
        let mut attempt = world.builder(CHUNK);
        attempt.state = AttemptState::Dropped;
        let change = WorkChange {
            attempts: &[attempt],
            ..WorkChange::default()
        };
        world.ledger.db.save(&mut world.work(), change).unwrap();
        context.state.lock().unwrap().fails = Some("known");
        throws.follow_up("w-1", &builder, FollowUp::Stop).unwrap();
        let said = world.said();
        assert!(said.last().unwrap().contains("그만"), "{said:?}");
        for later in &said[1..] {
            assert!(!later.contains(secret), "{later}");
        }
    }
}

/// 보낼 글을 만들어 시도를 적은 뒤에 잠갔다 (#4704). 빌린 자료가 없어도 할 일은 그 프로젝트를 본 봇의 글이다.
#[test]
fn a_lock_between_the_writing_and_the_sending_keeps_the_task_from_both_builders() {
    for engine in [Engine::Dot, Engine::Codex] {
        for enabled in [true, false] {
            let name = format!("{engine:?} {enabled}");
            let (answer, copy, secret) = COPIES[3];
            let (world, context) = World::planned(engine, answer, copy);
            context.state.lock().unwrap().status.enabled = enabled;
            world.between(Role::Build, 0, &context, lock);
            assert_eq!(world.run(), Step::AskPerson, "{name}");
            assert!(world.sent_by(engine).is_empty(), "{name}");
            let question = world.questions().remove(0);
            assert!(question.contains("잠긴 프로젝트의 글이"), "{question}");
            assert!(!question.contains(secret), "{question}");
        }
    }
}

/// 읽고 검토하는 봇도 같다. 다시 준비해, 지금 보일 수 있는 것만 받는다 (#4704).
#[test]
fn a_lock_between_the_writing_and_the_sending_keeps_the_text_from_every_reader() {
    let (_, copy, secret) = COPIES[3];
    for (at, (role, skip)) in READERS.into_iter().enumerate() {
        let sent = World::read_and_reviewed(copy, role, skip, lock);
        // 합친 것을 검토한 뒤에 잠갔으면, 그 글을 빼고 한 번 더 검토한다.
        assert_eq!(sent.len(), 4 + usize::from(at == 3));
        for (index, sent) in sent.iter().enumerate() {
            assert_eq!(sent.contains(secret), index < at, "{at} {index}: {sent}");
        }
    }
}

/// 보내기 앞에서 다시 읽은 잠금이 이 일과 상관없으면 보내는 글은 한 글자도 다르지 않다.
#[test]
fn a_lock_of_another_project_changes_nothing_that_the_readers_get() {
    let other = |state: &mut FakeContextState| {
        let mut other = state.listed.projects[0].clone();
        other.project.id = "p-other".into();
        other.project.locked = true;
        other.project.places = Vec::new();
        state.listed.projects.push(other);
    };
    let copy = COPIES[3].1;
    let plain = World::read_and_reviewed(copy, Role::Build, 0, |_| ());
    for (role, skip) in READERS {
        assert_eq!(World::read_and_reviewed(copy, role, skip, other), plain);
    }
}

/// 보내기 앞에서 잠금을 읽지 못하면 보내지 않고, 다시 읽을 때까지 되풀이해 준비하지도 않는다.
#[test]
fn locks_that_cannot_be_read_before_the_sending_stop_the_step_until_they_can() {
    for (role, skip) in &READERS[..2] {
        let (answer, copy, secret) = COPIES[3];
        let (world, context) = World::planned(Engine::Dot, answer, copy);
        world.run();
        world.between(*role, *skip, &context, |state| state.fails = Some("known"));
        world.dot_says("dot-1", copy, Some("msg-1"));
        world.sees_words(CHUNK, 1);
        if *role == Role::Review {
            world.run();
            world.dot_done(CHUNK, 40);
        }
        let read = world.reads().len();
        // 거절된 차례의 다음은 오류이다. 호스트가 쉬었다가 다시 부르고 사람에게 알린다.
        let steps: Vec<_> = (0..12).map(|_| world.step_of("w-1", false).ok()).collect();
        let stopped = steps.iter().position(Option::is_none).expect("it stops");
        assert!(steps[stopped..].iter().all(Option::is_none), "{steps:?}");
        assert_eq!((world.reads().len(), world.asked()), (read, 0));
        let left = world.work().budget.sends_left;
        world.step_of("w-1", false).unwrap_err();
        assert_eq!(world.work().budget.sends_left, left);

        context.state.lock().unwrap().fails = None;
        world.run();
        let asked = world.bot.asked.lock().unwrap().concat();
        let sent = format!("{:?}{asked}", world.reads());
        assert!(sent.contains(secret), "{sent}");
    }
}

/// 빌려준 것의 장부를 한 번 읽지 못했으면 빌려준 것이 없다고 보지 않는다. 읽을 때까지 검토를 부르지 않는다.
#[test]
fn lends_that_cannot_be_read_once_stop_the_review_until_they_can() {
    let (answer, copy, _) = COPIES[3];
    let (world, context) = World::planned(Engine::Dot, answer, copy);
    world.run();
    world.dot_says("dot-1", copy, Some("msg-1"));
    world.sees_words(CHUNK, 1);
    world.run();
    world.dot_done(CHUNK, 40);
    for _ in 0..12 {
        {
            let mut state = context.state.lock().unwrap();
            state.fails = Some("lends");
            state.after = Some(("lends", |state| state.fails = None));
        }
        let _ = world.step_of("w-1", false);
    }
    assert_eq!(world.asked(), 0);
    {
        let mut state = context.state.lock().unwrap();
        (state.fails, state.after) = (None, None);
    }
    world.run();
    assert!(world.asked() > 0);
}

/// 이번 한 번 허락한 뒤에 잊었다. 잊은 것은 허락보다 뒤의 뜻이므로 더 보내지 않는다.
#[tokio::test]
async fn a_project_that_was_granted_and_then_forgotten_is_not_sent_again() {
    let (answer, copy, _) = COPIES[3];
    let (mut world, context) = World::planned(Engine::Dot, answer, copy);
    world.edit(|work| work.chunks[0].keeps.push(PAST.into()));
    hide(&context, false);
    let host = world.connect(context.clone());
    world.run();
    world.choose(&host, true).await;
    world.run();
    world.sees_nothing(CHUNK, ReceiptResult::Quiet, 1);
    let builder = world.builder(CHUNK).id;
    let throws = world.connected.clone().unwrap();
    for (key, forgotten) in [("k-1", false), ("k-2", true)] {
        if forgotten {
            hide(&context, true);
        }
        world.clock.fetch_add(10 * MINUTE, SeqCst);
        let say = FollowUp::Fix { key, seen: copy };
        let told = throws.follow_up("w-1", &builder, say);
        assert_eq!(told.is_err(), forgotten, "{told:?}");
        assert_eq!(world.said().len(), 2);
    }
}

/// 첫 말 뒤에 dot 에게 이어 말하는 때도 같다.
#[test]
fn a_lock_between_the_writing_and_the_sending_keeps_the_next_words_from_the_dot() {
    for locked in [false, true] {
        let (answer, copy, secret) = COPIES[3];
        let (world, context) = World::planned(Engine::Dot, answer, copy);
        world.run();
        world.sees_nothing(CHUNK, ReceiptResult::Quiet, 1);
        world.clock.fetch_add(10 * MINUTE, SeqCst);
        let builder = world.builder(CHUNK).id;
        if locked {
            world.between(Role::Build, 0, &context, lock);
        }
        let throws = world.connected.clone().unwrap();
        let say = FollowUp::Fix {
            key: "k",
            seen: copy,
        };
        assert_eq!(throws.follow_up("w-1", &builder, say).is_err(), locked);
        let said = world.said();
        assert_eq!(said.len(), 1 + usize::from(!locked));
        assert!(said.last().unwrap().contains(secret));
    }
}

/// 이번 한 번 허락한 프로젝트는 줄인 id 의 표시로도 알아본다 (#4705). 허락은 긴 id 로 적는다.
#[tokio::test]
async fn a_project_that_was_granted_once_is_known_by_its_short_mark_too() {
    let (answer, copy, secret) = COPIES[3];
    let (mut world, context) = World::planned(Engine::Dot, answer, copy);
    {
        // 기획은 다른 프로젝트의 조각을 보았고, 그 조각을 쓴 봇이 이 프로젝트를 보았다.
        let mut state = context.state.lock().unwrap();
        let mut other = state.listed.projects[0].clone();
        (other.project.id, other.project.places) = ("p-other".into(), Vec::new());
        state.listed.projects.push(other);
        state.found.pieces = vec![ReadPiece::from(&state.listed.pieces[0].piece)];
    }
    let marked = PieceRef {
        project_id: "p-other".into(),
        piece_id: format!("piece-9/saw/{}", rules::short_id("p-example")),
    };
    let mut work = world.work();
    work.decisions.retain(|it| it.id != PAST);
    let change = WorkChange {
        attempts: &[planner(&work, "plan-1", Some(&marked))],
        ..WorkChange::default()
    };
    world.ledger.db.save(&mut work, change).unwrap();
    hide(&context, false);
    let host = world.connect(context.clone());
    assert_eq!(world.run(), Step::AskPerson);
    assert!(world.said().is_empty());
    world.choose(&host, true).await;
    world.run();
    let builder = world.builder(CHUNK);
    assert_eq!(builder.granted_projects.unwrap(), ["p-example"]);
    world.sees_nothing(CHUNK, ReceiptResult::Quiet, 1);
    world.clock.fetch_add(10 * MINUTE, SeqCst);
    let say = FollowUp::Fix {
        key: "k",
        seen: copy,
    };
    let throws = world.connected.clone().unwrap();
    throws.follow_up("w-1", &builder.id, say).unwrap();
    let said = world.said();
    assert_eq!(said.len(), 2);
    assert!(said.iter().all(|it| it.contains(secret)));

    // 그 표시가 다른 프로젝트도 가리키고 그것이 잠겼으면, 하나를 허락한 것으로 보내지 않는다.
    {
        let mut state = context.state.lock().unwrap();
        let mut twin = state.listed.projects[0].clone();
        twin.project.id = "p-twin-p-example".into();
        assert_eq!(
            rules::short_id(&twin.project.id),
            rules::short_id("p-example")
        );
        twin.project.places = Vec::new();
        state.listed.projects.push(twin);
    }
    world.clock.fetch_add(10 * MINUTE, SeqCst);
    let say = FollowUp::Fix {
        key: "k-2",
        seen: copy,
    };
    throws.follow_up("w-1", &builder.id, say).unwrap_err();
    assert_eq!(world.said().len(), 2);
}

/// 맡긴 일이 slot 을 기다리는 사이에 잠가 kernel 이 시작하지 않았다. 그 자료를 빼고 새 시도로 다시 맡긴다.
#[test]
fn work_that_waited_until_the_lock_is_prepared_again_without_the_text() {
    let mut world = World::one();
    world.build_with(Engine::Codex);
    let (context, _) = world.context(false);
    let lent = "키캡처럼 하루 전에 알린다";
    let set = |locked: bool| {
        let mut state = context.state.lock().unwrap();
        state.listed.projects[0].project.locked = locked;
        state.listed.pieces[0].piece.text = lent.into();
        let piece = ReadPiece::from(&state.listed.pieces[0].piece);
        // 제품의 찾기는 잠긴 프로젝트의 조각을 주지 않는다.
        state.found.pieces = (!locked).then_some(piece).into_iter().collect();
    };
    set(false);
    world.run();
    assert!(world.sent_by(Engine::Codex)[0].contains(lent));
    assert_eq!(world.kernel.seen.lock().unwrap()[0], ["p-example"]);
    let first = world.builder("c-1");

    set(true);
    let refused = KernelWork::Failed(HandedWorkFailure::ProjectLocked);
    *world.kernel.work.lock().unwrap() = refused.clone();
    // 잠금을 읽지 못하는 동안에는 한 번 묻고 기다린다. 시도와 예산을 쓰지 않는다.
    context.state.lock().unwrap().fails = Some("list");
    let before = (world.attempts(), world.work().budget);
    assert_eq!(world.run(), Step::AskPerson);
    // 이미 물었다.
    assert_eq!(world.run(), Step::Idle);
    assert_eq!(world.questions().len(), 1);
    assert_eq!((world.attempts(), world.work().budget), before);
    context.state.lock().unwrap().fails = None;

    world.step();
    *world.kernel.work.lock().unwrap() = KernelWork::Running;
    world.run();
    let sent = world.sent_by(Engine::Codex);
    assert_eq!(sent.len(), 2);
    assert!(!sent[1].contains(lent), "{}", sent[1]);
    assert_eq!(world.kernel.seen.lock().unwrap()[1], Vec::<String>::new());
    let told = world.ledger.said(0).unwrap();
    let told = told.iter().filter(|it| it.text.contains("다시 맡깁니다"));
    assert_eq!(told.count(), 1);
    let second = world.builder("c-1");
    assert_ne!(second.id, first.id);
    let states = world.attempts();
    let state = |id: &str| states.iter().find(|it| it.id == id).unwrap().state;
    assert_eq!(state(&first.id), AttemptState::Moved);
    assert!(world.questions().is_empty());
    // 거둔 시도는 고친 횟수가 아니다. 두 번까지 고치게 한다.
    for number in [40, 41] {
        world.bot.answers.lock().unwrap().push_back("fix");
        world.codex_done("c-1", number);
        assert_ne!(world.run(), Step::AskPerson, "{:?}", world.questions());
    }
    world.codex_done("c-1", 42);
    world.run();
    assert_eq!(world.merges(), [42]);
}

/// 고치게 한 일을 거두어도 앞의 PR 의 끝에서, 걸린 까닭과 함께 다시 시작한다.
#[test]
fn a_fix_that_was_not_started_begins_again_at_the_same_commit() {
    let mut world = World::one();
    world.build_with(Engine::Codex);
    let (context, _) = world.context(false);
    context.state.lock().unwrap().found.pieces.clear();
    world.run();
    world.bot.answers.lock().unwrap().push_back("fix");
    world.codex_done("c-1", 40);
    world.run();
    let refused = KernelWork::Failed(HandedWorkFailure::ProjectLocked);
    *world.kernel.work.lock().unwrap() = refused;
    world.step();
    *world.kernel.work.lock().unwrap() = KernelWork::Running;
    world.run();
    let jobs = world.kernel.jobs.lock().unwrap();
    assert_eq!(jobs.len(), 3);
    assert_eq!(jobs[1].2, Some(head(40, 0)));
    assert_eq!((&jobs[1].1, &jobs[1].2), (&jobs[2].1, &jobs[2].2));
    assert_eq!(world.chunk("c-1").state, ChunkState::Fixing);
}

/// 할 일을 쓴 봇이 이 저장소의 프로젝트를 보았다. 빌려준 조각이 없거나 맥락이 꺼졌어도, 기다리는 사이에 잊었는지는 kernel 이
/// 본다 (#4740).
#[test]
fn a_task_whose_writer_saw_its_own_project_names_it_too() {
    for enabled in [true, false] {
        let (answer, copy, _) = COPIES[3];
        let (world, context) = World::planned(Engine::Codex, answer, copy);
        let path = world.work().repository.unwrap().workspace.0;
        {
            let mut state = context.state.lock().unwrap();
            state.listed.projects[0].project.places = vec![ProjectPlace::Folder { path }];
            state.status.enabled = enabled;
        }
        world.run();
        assert!(world.kernel.seen.lock().unwrap()[0].is_empty());
        assert_eq!(world.kernel.granted.lock().unwrap()[0], ["p-example"]);
    }
}

/// 할 일의 글이 잠긴 프로젝트에서 나왔으면 사람에게 묻고, 풀면 새 시도로 이어 간다.
#[test]
fn work_whose_own_text_was_locked_while_it_waited_asks_and_goes_on_after_unlocking() {
    let (answer, copy, secret) = COPIES[3];
    let (world, context) = World::planned(Engine::Codex, answer, copy);
    world.run();
    assert_eq!(world.kernel.seen.lock().unwrap()[0], ["p-example"]);
    hide(&context, false);
    let refused = KernelWork::Failed(HandedWorkFailure::ProjectLocked);
    *world.kernel.work.lock().unwrap() = refused;
    assert_eq!(world.run(), Step::AskPerson);
    assert!(world.questions()[0].contains("잠긴 프로젝트의 글이"));
    assert_eq!(world.jobs().len(), 1);
    context.state.lock().unwrap().listed.projects[0]
        .project
        .locked = false;
    world.step();
    *world.kernel.work.lock().unwrap() = KernelWork::Running;
    world.run();
    let sent = world.sent_by(Engine::Codex);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], sent[1]);
    assert!(sent[1].contains(secret));
}
