//! 열려 있을 때 빌려준 프로젝트를 뒤에 잊거나, 잠그고 맥락을 껐다 (#4732). 만든 변경에 그 글이 있는지 확인할 수 없으므로 검토하는
//! 봇에게 보내지 않고 사람에게 묻는다.
use super::*;

const TEXT: &str = "키캡처럼 하루 전에 알린다";
const OTHER: &str = "p-other";
const STOPPED: &str = "들어 있는지 확인할 수 없어";

impl World {
    /// 이 저장소의 조각 하나와, 열려 있는 다른 프로젝트의 조각 하나를 빌려준다.
    fn lends(engine: Engine) -> (Self, Arc<FakeProjectContext>) {
        let mut world = Self::one();
        world.build_with(engine);
        let (context, _) = world.context(true);
        let mut state = context.state.lock().unwrap();
        let own = &mut state.listed.projects[0].project;
        own.locked = false;
        let mut other = state.listed.projects[0].clone();
        (other.project.id, other.project.places) = (OTHER.into(), Vec::new());
        state.listed.projects.push(other);
        let piece = &mut state.listed.pieces[1].piece;
        (piece.project_id, piece.text) = (OTHER.into(), TEXT.into());
        let pieces = state.listed.pieces.iter();
        state.found.pieces = pieces.map(|it| ReadPiece::from(&it.piece)).collect();
        drop(state);
        (world, context)
    }

    /// 만들지 않은 봇이 받은 글이다.
    fn reviewed(&self) -> Vec<String> {
        self.bot.asked.lock().unwrap().clone()
    }
}

fn set_locked(context: &FakeProjectContext, id: &str, locked: bool) {
    let mut state = context.state.lock().unwrap();
    let mut projects = state.listed.projects.iter_mut();
    let project = projects.find(|it| it.project.id == id).unwrap();
    project.project.locked = locked;
    // 제품의 찾기는 잠긴 프로젝트의 조각을 주지 않는다.
    if locked {
        state.found.pieces.retain(|it| it.project_id != id);
    }
}

fn forget(context: &FakeProjectContext, id: &str) {
    let request = ForgetRequest {
        project_id: id.into(),
        expected_generation: 0,
    };
    context.forget(request).unwrap();
    let mut state = context.state.lock().unwrap();
    state.found.pieces.retain(|it| it.project_id != id);
}

fn set_enabled(context: &FakeProjectContext, enabled: bool) {
    context.state.lock().unwrap().status.enabled = enabled;
}

/// PR 의 검토와 합친 것의 검토이다.
#[test]
fn a_change_that_may_hold_a_text_that_cannot_be_read_now_is_not_sent_to_a_reviewer() {
    for engine in [Engine::Dot, Engine::Codex] {
        for merged in [false, true] {
            for forgotten in [false, true] {
                let name = format!("{engine:?} merged {merged} forgotten {forgotten}");
                let (world, context) = World::lends(engine);
                world.run();
                assert!(world.sent_by(engine)[0].contains(TEXT), "{name}");
                world.done(engine, 40);
                while merged && world.merges().is_empty() {
                    assert_eq!(world.step(), Step::Moved, "{name}");
                }
                if forgotten {
                    forget(&context, OTHER);
                } else {
                    set_locked(&context, OTHER, true);
                    set_enabled(&context, false);
                }
                let before = (world.reviewed(), world.work().budget.sends_left);
                assert_eq!(world.run(), Step::AskPerson, "{name}");
                assert_eq!(world.merges().len(), usize::from(merged), "{name}");
                let after = (world.reviewed(), world.work().budget.sends_left);
                assert_eq!(after, before, "{name}");
                let question = world.questions().remove(0);
                assert!(question.contains(STOPPED), "{name}: {question}");
                for secret in [TEXT, OTHER] {
                    assert!(!question.contains(secret), "{name}: {question}");
                }
                if !forgotten {
                    // 껐어도 풀면 이어 간다.
                    set_locked(&context, OTHER, false);
                    world.run();
                    assert_eq!(world.work().stage, WorkStage::Done, "{name}");
                    assert_eq!(world.reviewed().len(), 2, "{name}");
                }
            }
        }
    }
}

/// 끄기만 한 사람의 일은 멈추지 않는다. 검토하는 봇이 받는 글도 한 글자도 다르지 않다.
#[test]
fn turning_the_context_off_does_not_stop_the_review_while_the_lent_project_is_open() {
    for engine in [Engine::Dot, Engine::Codex] {
        let reviewed = [true, false].map(|enabled| {
            let (world, context) = World::lends(engine);
            world.run();
            world.done(engine, 40);
            set_enabled(&context, enabled);
            world.run();
            assert_eq!(world.work().stage, WorkStage::Done, "{engine:?} {enabled}");
            assert_eq!(world.merges(), [40]);
            world.reviewed()
        });
        assert_eq!(reviewed[0].len(), 2);
        assert_eq!(reviewed[0], reviewed[1]);
    }
}

/// 잠그기만 했으면 기록에서 그 글을 읽어 변경에 있는지 본다. 없으면 검토한다.
#[test]
fn a_locked_text_that_can_be_read_stops_only_the_change_that_holds_it() {
    for engine in [Engine::Dot, Engine::Codex] {
        for held in [false, true] {
            let (world, context) = World::lends(engine);
            world.run();
            world.done(engine, 40);
            if held {
                world.github.edit(40, |read| {
                    let file = &mut read.changed_files.as_mut().unwrap()[0];
                    file.patch = Some(format!("@@ -1 +1 @@\n-old\n+{TEXT}"));
                });
            }
            set_locked(&context, OTHER, true);
            assert_eq!(world.run() == Step::AskPerson, held, "{engine:?}");
            assert_eq!(world.merges().is_empty(), held);
            assert_eq!(world.asked() == 0, held);
        }
    }
}

/// 이 저장소의 조각이지만 다른 프로젝트를 본 봇이 썼다. 그 프로젝트를 잊어도 조각의 기록은 남으므로, 껐을 때만 확인할 수 없다.
#[test]
fn a_piece_whose_writer_saw_the_project_is_checked_as_long_as_its_record_can_be_read() {
    for engine in [Engine::Dot, Engine::Codex] {
        for enabled in [true, false] {
            for forgotten in [true, false] {
                let name = format!("{engine:?} enabled {enabled} forgotten {forgotten}");
                let (world, context) = World::lends(engine);
                {
                    let mut state = context.state.lock().unwrap();
                    let own = state.listed.projects[0].project.id.clone();
                    let piece = &mut state.listed.pieces[1].piece;
                    piece.id = format!("piece-state/saw/{OTHER}");
                    piece.project_id = own;
                    let pieces = state.listed.pieces.iter();
                    state.found.pieces = pieces.map(|it| ReadPiece::from(&it.piece)).collect();
                }
                world.run();
                assert!(world.sent_by(engine)[0].contains(TEXT), "{name}");
                world.done(engine, 40);
                if forgotten {
                    forget(&context, OTHER);
                } else {
                    set_locked(&context, OTHER, true);
                }
                set_enabled(&context, enabled);
                assert_eq!(world.run() == Step::AskPerson, !enabled, "{name}");
                assert_eq!(world.merges().is_empty(), !enabled, "{name}");
            }
        }
    }
}

/// 이 PC 의 Codex 는 자기 프로젝트의 글을 볼 수 있다. 그 프로젝트를 잊거나, 잠그고 꺼도 멈추지 않는다.
#[test]
fn the_own_project_of_codex_does_not_stop_its_review() {
    for forgotten in [false, true] {
        let (world, context) = World::lends(Engine::Codex);
        let own = {
            let mut state = context.state.lock().unwrap();
            state.found.pieces.retain(|it| it.project_id != OTHER);
            state.listed.projects[0].project.id.clone()
        };
        world.run();
        world.done(Engine::Codex, 40);
        if forgotten {
            forget(&context, &own);
        } else {
            set_locked(&context, &own, true);
            set_enabled(&context, false);
        }
        world.run();
        assert_eq!(world.merges(), [40]);
    }
}

/// 맡긴 것이 갔는지 모르는 사이에 잊었다. 다시 맡길 때는 빼지만, 앞의 것을 받아 만들었을 수 있다.
#[test]
fn a_text_that_may_have_arrived_before_it_was_forgotten_still_stops_the_review() {
    let (world, context) = World::lends(Engine::Codex);
    world.kernel.unknown.store(true, SeqCst);
    world.step();
    assert!(world.jobs().is_empty());
    let kept = |world: &World| {
        let findings = world.builder("c-1").findings;
        assert!(!json!(findings).to_string().contains(TEXT));
        findings
    };
    let first = kept(&world);
    forget(&context, OTHER);
    world.run();
    let sent = world.sent_by(Engine::Codex);
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].contains(TEXT));
    assert_eq!(kept(&world), first);
    world.codex_done("c-1", 40);
    assert_eq!(world.run(), Step::AskPerson);
    assert_eq!((world.asked(), world.merges().len()), (0, 0));
}

/// slot 을 기다리는 사이에 잊어 시작하지 않은 시도는 만든 것이 없다. 그 자료를 빼고 다시 맡긴 것은 검토하고 합친다.
#[tokio::test]
async fn an_attempt_that_never_started_does_not_stop_the_review_of_the_next_one() {
    for granted in [false, true] {
        let (mut world, context) = World::lends(Engine::Codex);
        if granted {
            // 잠긴 프로젝트의 것을 이번 한 번 허락했다.
            let mut state = context.state.lock().unwrap();
            state.listed.projects[1].project.locked = true;
            drop(state);
            let host = world.connect(context.clone());
            assert_eq!(world.run(), Step::AskPerson);
            world.choose(&host, true).await;
        }
        world.run();
        assert!(world.sent_by(Engine::Codex)[0].contains(TEXT));
        forget(&context, OTHER);
        *world.kernel.work.lock().unwrap() = KernelWork::Failed(HandedWorkFailure::ProjectLocked);
        world.step();
        *world.kernel.work.lock().unwrap() = KernelWork::Running;
        world.run();
        let sent = world.sent_by(Engine::Codex);
        assert_eq!(sent.len(), 2);
        assert!(!sent[1].contains(TEXT));
        world.codex_done("c-1", 40);
        world.run();
        assert_eq!(world.merges(), [40], "{granted} {:?}", world.questions());
    }
}

/// dot 에게 보내기 앞에 잊어 보내지 않은 시도도 같다.
#[test]
fn a_dot_that_was_never_told_does_not_stop_the_review_of_codex() {
    let (world, context) = World::lends(Engine::Dot);
    *world.crash.between.lock().unwrap() = Some(Between {
        role: Role::Build,
        skip: 0,
        context: context.clone(),
        change: |state| {
            state.listed.projects.retain(|it| it.project.id != OTHER);
            state
                .listed
                .pieces
                .retain(|it| it.piece.project_id != OTHER);
            state.found.pieces.retain(|it| it.project_id != OTHER);
            state.lends.retain(|it| it.piece.project_id != OTHER);
        },
    });
    world.run();
    world.run();
    assert!(world.said().is_empty());
    assert!(!world.sent_by(Engine::Codex)[0].contains(TEXT));
    world.codex_done("c-1", 40);
    world.run();
    assert_eq!(world.merges(), [40], "{:?}", world.questions());
}

/// 잊은 프로젝트를 본 봇이 쓴 다른 조각의 기록이 남아 있어도, 잊은 프로젝트에서 직접 준 글은 알 수 없다.
#[test]
fn the_mark_on_another_piece_is_not_the_record_of_the_forgotten_text() {
    for engine in [Engine::Dot, Engine::Codex] {
        let (world, context) = World::lends(engine);
        {
            let mut state = context.state.lock().unwrap();
            state.listed.pieces[0].piece.id = format!("piece-1/saw/{OTHER}");
            let pieces = state.listed.pieces.iter();
            state.found.pieces = pieces.map(|it| ReadPiece::from(&it.piece)).collect();
        }
        world.run();
        world.done(engine, 40);
        forget(&context, OTHER);
        assert_eq!(context.state.lock().unwrap().lends.len(), 1);
        assert_eq!(world.run(), Step::AskPerson, "{engine:?}");
        assert_eq!((world.asked(), world.merges().len()), (0, 0));
    }
}

/// 멈추는 것은 변경을 넘기는 검토뿐이다. 그 글을 받지 않은 다른 dot 의 물음은 그대로 읽는다.
#[test]
fn the_question_of_another_dot_is_still_read_after_the_project_was_forgotten() {
    let (world, context) = World::lends(Engine::Dot);
    world.edit(|work| work.chunks.push(chunk("c-2", &["c-1"])));
    world.run();
    world.dot_done("c-1", 40);
    while world.merges().is_empty() {
        assert_eq!(world.step(), Step::Moved);
    }
    forget(&context, OTHER);
    world.run();
    let said = world.said();
    assert!(said[0].contains(TEXT) && !said[1].contains(TEXT));
    world.dot_says("dot-1", "언제 알리나요?", Some("msg-2"));
    world.sees_words("c-2", 1);
    world.run();
    let attempts = world.attempts();
    let read = attempts.iter().find(|it| it.role == Role::Read).unwrap();
    assert_eq!(read.state, AttemptState::Passed);
    world.dot_done("c-2", 41);
    assert_eq!(world.run(), Step::AskPerson);
    assert_eq!(world.merges(), [40]);
}

/// 껐어도, 검토를 적은 뒤 보내기 바로 앞에 잠근 것을 본다. PR 의 검토와 합친 것의 검토이다.
#[test]
fn a_lock_right_before_a_review_is_sent_stops_it_while_the_context_is_off() {
    for skip in [0, 1] {
        let (world, context) = World::lends(Engine::Codex);
        world.run();
        world.codex_done("c-1", 40);
        set_enabled(&context, false);
        *world.crash.between.lock().unwrap() = Some(Between {
            role: Role::Review,
            skip,
            context,
            change: |state| state.listed.projects[1].project.locked = true,
        });
        assert_eq!(world.run(), Step::AskPerson);
        assert_eq!(world.asked(), skip);
        assert!(world.questions()[0].contains(STOPPED));
    }
}
