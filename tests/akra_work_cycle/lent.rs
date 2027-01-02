//! 열려 있을 때 빌려준 프로젝트를 뒤에 잊거나, 잠그고 맥락을 껐다 (#4732). 만든 변경에 그 글이 있는지 확인할 수 없으므로 검토하는
//! 봇에게 보내지 않고 사람에게 묻는다.
use super::*;
use akra_domain::domain::akra_work::WorkRepository;
use akra_ports::application::port::outbound::akra_work_project_port::{
    AkraWorkProjectPort, RepositoryIssue,
};

const TEXT: &str = "키캡처럼 하루 전에 알린다";
const OTHER: &str = "p-other";
const STOPPED: &str = "들어 있는지 확인할 수 없어";

impl World {
    /// 이 저장소의 조각 하나와, 열려 있는 다른 프로젝트의 조각 하나를 빌려준다.
    fn lends(engine: Engine) -> (Self, Arc<FakeProjectContext>) {
        Self::lends_for(engine, None)
    }

    fn lends_for(engine: Engine, key: Option<ProjectKey>) -> (Self, Arc<FakeProjectContext>) {
        let mut world = Self::with_project(vec![chunk("c-1", &[])], key);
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
            context.state.lock().unwrap().listed.projects[1]
                .project
                .locked = true;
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

/// slot 을 기다리는 일의 할 일에 이 저장소의 프로젝트의 글이 있다. 잠겨도 시작하지만, 잊으면 시작하지 않는다 (#4740).
#[test]
fn work_that_waits_names_its_own_project_so_that_the_kernel_stops_it_once_forgotten() {
    for locked in [false, true] {
        let (world, context) = World::lends(Engine::Codex);
        let (own, text) = {
            let state = context.state.lock().unwrap();
            let piece = &state.listed.pieces[0].piece;
            (piece.project_id.clone(), piece.text.clone())
        };
        if locked {
            // 이 저장소의 것은 잠겨 있어도 찾는다.
            let mut state = context.state.lock().unwrap();
            state.listed.projects[0].project.locked = true;
        }
        world.run();
        assert!(world.sent_by(Engine::Codex)[0].contains(&text));
        assert_eq!(world.kernel.seen.lock().unwrap()[0], [OTHER]);
        assert_eq!(world.kernel.granted.lock().unwrap()[0], [own.as_str()]);
        // 사람이 허락한 것은 아니다.
        assert_eq!(
            world.builder("c-1").granted_projects,
            Some(Vec::<String>::new())
        );
        forget(&context, &own);
        *world.kernel.work.lock().unwrap() = KernelWork::Failed(HandedWorkFailure::ProjectLocked);
        world.step();
        *world.kernel.work.lock().unwrap() = KernelWork::Running;
        world.run();
        let sent = world.sent_by(Engine::Codex);
        assert_eq!(sent.len(), 2);
        assert!(!sent[1].contains(&text), "{}", sent[1]);
        assert!(world.kernel.granted.lock().unwrap()[1].is_empty());
    }
}

/// 빌려준 글이 없으면 보내는 것도 앞과 같다.
#[test]
fn work_without_a_text_of_its_own_project_names_nothing() {
    let (world, context) = World::lends(Engine::Codex);
    context.state.lock().unwrap().found.pieces.clear();
    world.run();
    assert!(world.kernel.seen.lock().unwrap().concat().is_empty());
    assert!(world.kernel.granted.lock().unwrap().concat().is_empty());
}

/// 빌려준 글이 말하는 다른 프로젝트를 기다리는 사이에 잠그면, 이름을 가려 다시 맡긴다. 할 일에만 있는 이름으로는 멈추지 않는다:
/// 사람이 한 말이라 다시 준비해도 남는다 (#4743).
#[test]
fn work_that_waits_names_the_projects_that_its_pieces_mention() {
    let (world, context) = World::lends(Engine::Codex);
    {
        let mut state = context.state.lock().unwrap();
        for (id, name) in [("p-named", "sample-named"), ("p-told", "sample-told")] {
            let mut project = state.listed.projects[1].clone();
            (project.project.id, project.project.name) = (id.into(), name.into());
            project.project.aliases.clear();
            state.listed.projects.push(project);
        }
        state.listed.pieces[1].piece.text = "sample-named 처럼 알린다".into();
    }
    world.edit(|work| work.chunks[0].task += " sample-told 와 같다.");
    world.run();
    assert!(world.sent_by(Engine::Codex)[0].contains("sample-named 처럼 알린다"));
    assert_eq!(world.kernel.seen.lock().unwrap()[0], ["p-named", OTHER]);

    set_locked(&context, "p-named", true);
    *world.kernel.work.lock().unwrap() = KernelWork::Failed(HandedWorkFailure::ProjectLocked);
    world.step();
    *world.kernel.work.lock().unwrap() = KernelWork::Running;
    world.run();
    let sent = world.sent_by(Engine::Codex);
    assert_eq!(sent.len(), 2);
    assert!(
        sent[1].contains("(잠긴 프로젝트) 처럼 알린다"),
        "{}",
        sent[1]
    );
    assert!(!sent[1].contains("sample-named"));
    assert_eq!(world.kernel.seen.lock().unwrap()[1], [OTHER]);
}

/// 닫는 두 가지이다. 어느 쪽이든 빌려준 글을 기록에서 읽을 수 없다.
fn close(context: &FakeProjectContext, forgotten: bool) {
    if forgotten {
        forget(context, OTHER);
    } else {
        set_locked(context, OTHER, true);
        set_enabled(context, false);
    }
}

/// 검토한 봇이 걸린 까닭에 변경의 글을 옮겨 적었다. 고치라고 맡긴 Codex 가 slot 을 기다리는 사이에 닫으면, 다시 맡기지 않고
/// 사람에게 묻는다. 열려 있으면 앞과 같이 받는다 (#4740).
#[test]
fn the_reason_that_quotes_a_lent_text_is_not_handed_over_after_it_was_closed() {
    for forgotten in [false, true] {
        let (world, context) = World::lends(Engine::Codex);
        world.run();
        // 고칠 때의 찾기는 그 조각을 주지 않는다. 그 글은 걸린 까닭에만 있다.
        let mut state = context.state.lock().unwrap();
        state.found.pieces.retain(|it| it.project_id != OTHER);
        drop(state);
        *world.bot.quote.lock().unwrap() = Some(TEXT);
        world.bot.answers.lock().unwrap().push_back("fix");
        world.codex_done("c-1", 40);
        world.run();
        assert_eq!(world.jobs().len(), 2);
        assert!(world.sent_by(Engine::Codex)[1].contains(TEXT));
        assert_eq!(world.kernel.seen.lock().unwrap()[1], [OTHER]);

        close(&context, forgotten);
        *world.kernel.work.lock().unwrap() = KernelWork::Failed(HandedWorkFailure::ProjectLocked);
        assert_eq!(world.run(), Step::AskPerson, "{forgotten}");
        assert_eq!(world.jobs().len(), 2);
        let question = world.questions().remove(0);
        assert!(question.contains("맡기지 않았으니"), "{question}");
        assert!(!question.contains(TEXT) && !question.contains(OTHER));
        if !forgotten {
            // 껐어도 풀면 이어 간다.
            set_locked(&context, OTHER, false);
            world.step();
            assert_eq!(world.jobs().len(), 3);
        }
    }
}

/// 고치라고 맡긴 것이 갔는지 모르는 사이에 닫았다. 자료 없이 맡긴 것도 다시 보내지 않는다.
#[test]
fn the_reason_that_quotes_a_lent_text_is_not_sent_again_after_it_was_closed() {
    for closed in [None, Some(false), Some(true)] {
        let (world, context) = World::lends(Engine::Codex);
        world.run();
        context.state.lock().unwrap().found.pieces.clear();
        *world.bot.quote.lock().unwrap() = Some(TEXT);
        world.bot.answers.lock().unwrap().push_back("fix");
        world.codex_done("c-1", 40);
        world.kernel.unknown.store(true, SeqCst);
        while world.chunk("c-1").state != ChunkState::Fixing {
            world.step();
        }
        assert_eq!(world.jobs().len(), 1);
        if let Some(forgotten) = closed {
            close(&context, forgotten);
        }
        world.clock.fetch_add(10 * MINUTE, SeqCst);
        assert_eq!(world.run() == Step::AskPerson, closed.is_some());
        assert_eq!(world.jobs().len(), 1 + usize::from(closed.is_none()));
    }
}

/// 맡길 것을 준비하면서 목록을 여러 번 읽는다. 어느 읽기 뒤에 잊어도, 보내지 않거나 그 프로젝트를 kernel 에 알린다.
#[test]
fn a_project_forgotten_while_the_reason_is_prepared_is_always_noticed() {
    static LEFT: AtomicUsize = AtomicUsize::new(0);
    fn forget_later(state: &mut FakeContextState) {
        if LEFT.load(SeqCst) == 0 {
            state.listed.projects.retain(|it| it.project.id != OTHER);
            state.lends.retain(|it| it.piece.project_id != OTHER);
        } else {
            LEFT.fetch_sub(1, SeqCst);
            state.after = Some(("list", forget_later));
        }
    }
    for resend in [false, true] {
        let mut sent = 0;
        for reads in 0..16 {
            let (world, context) = World::lends(Engine::Codex);
            world.run();
            context.state.lock().unwrap().found.pieces.clear();
            *world.bot.quote.lock().unwrap() = Some(TEXT);
            world.bot.answers.lock().unwrap().push_back("fix");
            world.codex_done("c-1", 40);
            world.kernel.unknown.store(resend, SeqCst);
            let next = [ChunkState::Checking, ChunkState::Fixing][usize::from(resend)];
            while world.chunk("c-1").state != next {
                world.step();
            }
            LEFT.store(reads, SeqCst);
            context.state.lock().unwrap().after = Some(("list", forget_later));
            world.clock.fetch_add(10 * MINUTE, SeqCst);
            world.step();
            if world.jobs().len() == 2 {
                assert_eq!(world.kernel.seen.lock().unwrap()[1], [OTHER], "{reads}");
                sent += 1;
            }
        }
        assert!((1..16).contains(&sent), "{sent}");
    }
}

/// dot 이 고치지 않아 Codex 가 이어받을 때도 같다. 잠그기만 했으면 기록의 글과 견주므로, 옮겨 적지 않은 까닭은 그대로 간다.
#[test]
fn codex_that_takes_over_from_a_dot_gets_the_reason_only_without_a_closed_text() {
    let lock: fn(&FakeProjectContext) = |context| set_locked(context, OTHER, true);
    let edited: fn(&FakeProjectContext) = |context| {
        // 빌려준 뒤에 조각을 고쳤다. 기록에는 준 그대로 있다.
        context.state.lock().unwrap().listed.pieces[1].piece.text = "다시 정했다".into();
        set_locked(context, OTHER, true);
    };
    // dot 에게는 이 저장소의 조각도 주었다. 이 PC 의 Codex 는 잠긴 것도 볼 수 있다.
    let own: fn(&FakeProjectContext) = |context| {
        let id = context.state.lock().unwrap().listed.projects[0]
            .project
            .id
            .clone();
        set_locked(context, &id, true);
        set_enabled(context, false);
    };
    for (change, quoted, asks) in [
        ((|_| {}) as fn(&FakeProjectContext), true, false),
        (|context| close(context, true), true, true),
        (|context| close(context, false), true, true),
        (lock, true, true),
        (edited, true, true),
        (lock, false, false),
        (own, true, false),
    ] {
        let (world, context) = World::lends(Engine::Dot);
        world.run();
        *world.bot.quote.lock().unwrap() = quoted.then_some(TEXT);
        world.bot.answers.lock().unwrap().push_back("fix");
        world.dot_done("c-1", 40);
        assert_eq!(world.run(), Step::Idle);
        assert_eq!(world.said().len(), 2);
        change(&context);
        world.sees_nothing("c-1", ReceiptResult::Quiet, 3);
        assert_eq!(world.run() == Step::AskPerson, asks);
        assert_eq!(world.jobs().len(), usize::from(!asks));
        for job in world.sent_by(Engine::Codex) {
            assert!(
                job.contains(
                    world
                        .bot
                        .quote
                        .lock()
                        .unwrap()
                        .unwrap_or("취소한 사람도 쓴다")
                )
            );
        }
    }
}

/// 합친 것을 고치는 조각의 할 일에도 옮겨 적은 글이 있다. 맡기기 앞에 닫으면 맡기지 않는다 (#4740).
#[test]
fn a_repair_that_quotes_a_lent_text_is_not_thrown_after_it_was_closed() {
    for engine in [Engine::Dot, Engine::Codex] {
        for closed in [None, Some(false), Some(true)] {
            let (world, context) = World::lends(engine);
            world.run();
            *world.bot.quote.lock().unwrap() = Some(TEXT);
            world.bot.answers.lock().unwrap().extend(["pass", "fix"]);
            world.done(engine, 40);
            while world.work().chunks.len() == 1 {
                world.step();
            }
            if let Some(forgotten) = closed {
                close(&context, forgotten);
            }
            let step = world.run();
            assert_eq!(step == Step::AskPerson, closed.is_some(), "{engine:?}");
            let sent = world.sent_by(engine);
            assert_eq!(sent.len(), 1 + usize::from(closed.is_none()));
            assert!(sent.iter().skip(1).all(|it| it.contains(TEXT)));
        }
    }
}

/// 그 조각을 맡은 dot 의 말을 읽는 봇도 할 일을 받는다.
#[test]
fn the_bot_that_reads_the_dot_does_not_get_a_repair_that_quotes_a_closed_text() {
    for closed in [None, Some(false), Some(true)] {
        let (world, context) = World::lends(Engine::Dot);
        world.run();
        // 고치는 dot 에게는 그 조각을 주지 않는다. 그 글은 할 일에만 있다.
        context.state.lock().unwrap().found.pieces.clear();
        *world.bot.quote.lock().unwrap() = Some(TEXT);
        world.bot.answers.lock().unwrap().extend(["pass", "fix"]);
        world.dot_done("c-1", 40);
        world.run();
        let repair = world.work().chunks[1].id.clone();
        assert!(world.said()[1].contains(TEXT));
        if let Some(forgotten) = closed {
            close(&context, forgotten);
        }
        world.dot_says("dot-1", "어디까지 고치나요?", Some("msg-2"));
        world.sees_words(&repair, 1);
        world.run();
        let reads = json!(world.reads()).to_string();
        assert_eq!(reads.contains(TEXT), closed.is_none(), "{reads}");
    }
}

struct Repository(WorkRepository);

impl AkraWorkProjectPort for Repository {
    fn lock_changes(&self) -> u64 {
        0
    }

    fn resolve(
        &self,
        key: &ProjectKey,
        expected: Option<&WorkRepository>,
    ) -> Result<(String, WorkRepository), RepositoryIssue> {
        assert_eq!(key.id, "p-example");
        assert_eq!(key.generation, 0);
        assert_eq!(expected, Some(&self.0));
        Ok(("acme/widgets".into(), self.0.clone()))
    }
}

fn assigned(engine: Engine) -> (World, Arc<FakeProjectContext>) {
    let (world, context) = World::lends_for(
        engine,
        Some(ProjectKey {
            id: "p-example".into(),
            generation: 0,
        }),
    );
    let host = test_host(&world, world.connected.clone().unwrap());
    assert!(host.connect_project_context(context.clone()).is_ok());
    let repository = Repository(world.work().repository.unwrap());
    host.connect_many_projects(true, Some(Arc::new(repository)))
        .unwrap();
    (world, context)
}

/// 다른 두 프로젝트가 먼저 끝나면서 결정이 쌓였다. 찾기에 나와도 이 일에 쓴 적이 없다.
#[test]
fn a_separate_project_build_omits_unrelated_search_hits() {
    for engine in [Engine::Dot, Engine::Codex] {
        let (world, context) = assigned(engine);
        let own = {
            let mut state = context.state.lock().unwrap();
            let mut third = state.listed.projects[1].clone();
            third.project.id = "p-third".into();
            state.listed.projects.push(third);
            let mut piece = state.listed.pieces[1].clone();
            piece.piece.id = "third-answer".into();
            piece.piece.project_id = "p-third".into();
            piece.piece.text = "프로젝트의 개발 안내를 한 줄로 적는다".into();
            state.found.pieces.insert(0, ReadPiece::from(&piece.piece));
            state.listed.pieces.push(piece);
            // 자기 프로젝트에 남은 기록이라도 다른 프로젝트를 읽고 쓴 사본은 자동으로 보내지 않는다.
            let mut copy = state.listed.pieces[0].clone();
            copy.piece.id = "copied/saw/p-other".into();
            copy.piece.text = "다른 프로젝트에서 가져온 기록".into();
            state.found.pieces.push(ReadPiece::from(&copy.piece));
            state.listed.pieces.push(copy);
            state.listed.pieces[0].piece.text.clone()
        };
        world.run();
        let sent = world.sent_by(engine);
        assert_eq!(sent.len(), 1, "{engine:?}: {:?}", world.questions());
        assert!(sent[0].contains(&own));
        for other in [
            TEXT,
            OTHER,
            "p-third",
            "third-answer",
            "프로젝트의 개발 안내",
            "다른 프로젝트에서 가져온 기록",
        ] {
            assert!(!sent[0].contains(other), "{engine:?}: {other}");
        }
        let state = context.state.lock().unwrap();
        assert_eq!(state.lends.len(), 1);
        assert_eq!(state.lends[0].piece.project_id, "p-example");
    }
}

fn adopted(engine: Engine) -> (World, Arc<FakeProjectContext>) {
    let (world, context) = assigned(engine);
    let id = context.state.lock().unwrap().listed.pieces[1]
        .piece
        .id
        .clone();
    world.edit(|work| {
        let decision = &mut work.decisions[0];
        decision.by = DecidedBy::Past;
        decision.borrowed = Some(PieceRef {
            project_id: OTHER.into(),
            piece_id: id,
        });
        decision.answer = Some(TEXT.into());
    });
    (world, context)
}

#[test]
fn a_separate_project_build_keeps_a_decision_it_adopted() {
    for engine in [Engine::Dot, Engine::Codex] {
        let (world, context) = adopted(engine);
        world.run();
        let sent = world.sent_by(engine);
        assert_eq!(sent.len(), 1, "{engine:?}: {:?}", world.questions());
        assert!(sent[0].contains(TEXT));
        let state = context.state.lock().unwrap();
        assert_eq!(state.lends.len(), 2);
        assert_eq!(
            state
                .lends
                .iter()
                .filter(|l| l.piece.project_id == OTHER)
                .count(),
            1
        );
    }
}

#[test]
fn a_separate_project_build_waits_if_the_decision_was_locked() {
    for engine in [Engine::Dot, Engine::Codex] {
        let (world, context) = adopted(engine);
        set_locked(&context, OTHER, true);
        assert_eq!(world.run(), Step::AskPerson);
        assert!(world.sent_by(engine).is_empty());
        assert!(context.state.lock().unwrap().lends.is_empty());
    }
}

#[test]
fn a_separate_project_build_never_replays_a_foreign_lend_from_an_older_version() {
    let (world, context) = assigned(Engine::Codex);
    world.kernel.unknown.store(true, SeqCst);
    world.step();
    assert!(world.jobs().is_empty());
    {
        let mut state = context.state.lock().unwrap();
        let mut prior = state.lends[0].clone();
        prior.piece = ReadPiece::from(&state.listed.pieces[1].piece);
        state.lends.push(prior);
    }
    assert_eq!(world.run(), Step::AskPerson);
    assert!(world.jobs().is_empty());
    assert_eq!(context.state.lock().unwrap().lends.len(), 2);
}

/// 보낸 것인지 모르는 사이 출처가 새 결정으로 바뀌었다. 같은 시도에는 그때 채택한 답만 보낸다.
#[test]
fn a_separate_project_build_retries_the_adopted_snapshot_after_replacement() {
    for (locked, mismatch) in [(false, false), (true, false), (false, true)] {
        let (world, context) = adopted(Engine::Codex);
        world.kernel.unknown.store(true, SeqCst);
        world.step();
        assert!(world.jobs().is_empty());
        let first = world.builder("c-1").id;
        {
            let mut state = context.state.lock().unwrap();
            if !mismatch {
                state.listed.pieces[1].piece.text = "이번에는 이틀 전에 알린다".into();
            }
            state.found.pieces.clear();
            let saved = state
                .lends
                .iter_mut()
                .find(|l| l.piece.project_id == OTHER)
                .unwrap();
            assert_eq!(saved.attempt_id, first);
            assert_eq!(saved.piece.text, TEXT);
            if mismatch {
                saved.piece.text = "채택하지 않은 답".into();
            }
        }
        set_locked(&context, OTHER, locked);
        let step = world.run();
        let sent = world.sent_by(Engine::Codex);
        if locked || mismatch {
            assert_eq!(step, Step::AskPerson);
            assert!(sent.is_empty());
        } else {
            assert_eq!(sent.len(), 1, "{:?}", world.questions());
            assert_eq!(world.builder("c-1").id, first);
            assert!(sent[0].contains(TEXT));
            assert!(!sent[0].contains("이틀 전에"));
        }
    }
}

/// 이전 버전에서 자료를 빌린 직후 시도를 저장하기 전에 꺼졌다.
#[test]
fn a_separate_project_build_checks_old_lends_before_the_first_send() {
    for engine in [Engine::Dot, Engine::Codex] {
        for foreign in [false, true] {
            let (world, context) = assigned(engine);
            let next = world.crash.seen.load(SeqCst);
            *world.crash.at.lock().unwrap() = Some((next, false));
            assert!(catch_unwind(AssertUnwindSafe(|| world.step())).is_err());
            assert!(world.attempts().is_empty());
            assert!(world.sent_by(engine).is_empty());
            {
                let mut state = context.state.lock().unwrap();
                assert_eq!(state.lends.len(), 1, "{engine:?}");
                if foreign {
                    let mut prior = state.lends[0].clone();
                    prior.piece = ReadPiece::from(&state.listed.pieces[1].piece);
                    state.lends.push(prior);
                }
            }
            let step = world.run();
            assert_eq!(step == Step::AskPerson, foreign, "{engine:?}");
            assert_eq!(world.sent_by(engine).len(), usize::from(!foreign));
        }
    }
}
