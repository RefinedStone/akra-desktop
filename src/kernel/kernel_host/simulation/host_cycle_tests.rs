//! The real host step, mailbox and controller. Only elapsed time, arrivals and effects are scripted.
use super::*;
use crate::core::app::ThreadPromptAdmission;
use crate::core::runtime::{CoreRuntime, MailboxWaitReason, core_input_channel};
use crate::domain::kernel_event::ReasonCode;
use crate::kernel::kernel_host::{HOST_IDLE_WAIT, KernelInbox, STORED_COMMAND_REFRESH_WAIT};
use std::sync::atomic::{AtomicBool, Ordering};

fn prompt() -> CoreInput {
    CoreInput::Command(AppCommand::SubmitThreadPrompt(Box::new(
        ThreadPromptSubmission {
            turn_overrides: None,
            workspace_directory: WORKSPACE.to_owned(),
            thread_id: CATALOG_THREADS[0].to_owned(),
            prompt: "once".to_owned(),
            op_id: None,
        },
    )))
}

#[test]
fn first_input_after_wait_and_following_poll_use_the_new_mode_once() {
    let SimKernel {
        mut host,
        inbox,
        effects,
        core_inputs,
    } = build_sim_kernel();
    let (reply, attached) = mpsc::channel();
    inbox.send(KernelHostInput::Attach { reply }).unwrap();
    let set_mode = host.runtime.parallel_mode_writer_for_test();
    let waker = host.runtime.host_waker();
    let arrivals = core_inputs.clone();
    host.runtime.on_next_wait(move |wait| {
        assert_eq!(wait, HOST_IDLE_WAIT);
        set_mode(WORKSPACE, true);
        waker.wake();
        arrivals.send(prompt()).unwrap();
        waker.wake();
        arrivals.send(prompt()).unwrap();
    });
    assert!(host.run_once());
    let (_, events) = attached.try_recv().unwrap();
    let denied = events
        .try_iter()
        .filter(|event| {
            let KernelHostEvent::Core(event) = event else {
                return false;
            };
            matches!(
                event.as_ref(),
                AppEvent::ThreadPromptAdmissionResolved {
                    admission: ThreadPromptAdmission::RejectedParallelMode,
                    ..
                }
            )
        })
        .count();
    assert_eq!(
        denied, 2,
        "wait and poll both reject before even a catalog read"
    );
    assert!(host.parallel.enabled);
    assert!(effects.take().is_empty());

    let set_mode = host.runtime.parallel_mode_writer_for_test();
    host.runtime.on_next_wait(move |_| {
        set_mode(WORKSPACE, false);
        core_inputs.send(prompt()).unwrap();
    });
    assert!(host.run_once());
    assert!(!host.parallel.enabled);
    assert!(matches!(
        effects.take().as_slice(),
        [CoreEffect::LoadSessionCatalog { .. }]
    ));
    host.runtime.on_next_wait(|_| {});
    assert!(host.run_once());
    assert!(
        effects.take().is_empty(),
        "no extra work for the previous wake"
    );
}

#[test]
fn wake_only_ends_one_wait_without_creating_an_input_or_effect() {
    let SimKernel {
        mut host,
        inbox: _inbox,
        effects,
        core_inputs: _core_inputs,
    } = build_sim_kernel();
    let waker = host.runtime.host_waker();
    let wake = waker.clone();
    let set_mode = host.runtime.parallel_mode_writer_for_test();
    host.runtime.on_next_wait(move |wait| {
        assert_eq!(wait, HOST_IDLE_WAIT);
        set_mode(WORKSPACE, true);
        wake.wake();
        wake.wake();
    });
    assert_eq!(waker.last_wait_reason(), None);
    assert!(host.run_once());
    assert_eq!(waker.last_wait_reason(), Some(MailboxWaitReason::Wake));
    assert!(host.parallel.enabled);
    assert!(effects.take().is_empty());

    // No new wake or core input: the next receive hits the simulated zero-length timeout.
    host.runtime
        .on_next_wait(|wait| assert_eq!(wait, HOST_IDLE_WAIT));
    assert!(host.run_once());
    assert_eq!(waker.last_wait_reason(), Some(MailboxWaitReason::Timeout));
    assert!(host.parallel.enabled);
    assert!(effects.take().is_empty());
}

#[test]
fn shutdown_queued_while_waiting_is_drained_in_the_next_step() {
    let SimKernel {
        mut host,
        inbox,
        effects,
        core_inputs: _core_inputs,
    } = build_sim_kernel();
    let waker = host.runtime.host_waker();
    let client = KernelInbox {
        inputs: inbox.clone(),
        waker: waker.clone(),
    };
    host.runtime
        .on_next_wait(move |_| client.send(KernelHostInput::Shutdown).unwrap());

    assert!(host.run_once(), "the waking step still finishes");
    assert_eq!(waker.last_wait_reason(), Some(MailboxWaitReason::Wake));
    host.clock = Box::new(|| panic!("a dequeued shutdown must not reach the tick"));
    // The original sender stays connected, so disconnect cannot masquerade as Shutdown.
    assert!(!host.run_once());
    drop(inbox);
    assert!(effects.take().is_empty());
}

#[test]
fn same_prepared_task_starts_once_or_yields_to_the_epoch_opened_while_waiting() {
    for switched in [false, true] {
        let mut sim = Simulation::new(0, 1);
        sim.open_client_session();
        sim.run_host_cycle(Duration::ZERO).unwrap();
        sim.deliver_completion();
        sim.run_host_cycle(Duration::ZERO).unwrap();
        sim.submit_thread_prompt();
        sim.run_host_cycle(Duration::ZERO).unwrap();
        assert!(matches!(
            sim.pending.as_slice(),
            [PendingCompletion::PromptPreparation { .. }]
        ));
        sim.deliver_completion();

        let set_mode = sim.host.runtime.parallel_mode_writer_for_test();
        sim.host.runtime.on_next_wait(move |_| {
            if switched {
                set_mode(WORKSPACE, true);
            }
        });
        assert!(sim.host.run_once());
        // 턴 제출은 기록이 저장된 뒤에 나간다 (#3934).
        sim.finish_writes();
        let effects = sim.effects.take();
        if switched {
            assert!(
                effects.is_empty(),
                "a parallel task must not also start a main turn"
            );
            let (_, events) = sim.client.as_ref().expect("client still attached");
            assert!(events.try_iter().any(|event| {
                let KernelHostEvent::Core(event) = event else {
                    return false;
                };
                matches!(
                    *event,
                    AppEvent::ThreadPromptSubmitted {
                        outcome: crate::core::app::ThreadPromptOutcome::ParallelModeStarted { .. },
                        ..
                    }
                )
            }));
        } else {
            assert!(matches!(
                effects.as_slice(),
                [CoreEffect::SubmitTurn { .. }]
            ));
        }
        sim.host.runtime.on_next_wait(|_| {});
        assert!(sim.host.run_once());
        assert!(sim.effects.take().is_empty());
    }
}

#[test]
fn immediate_catalog_completion_cannot_start_preparation_after_mode_changed() {
    struct ImmediateCatalog(Arc<AtomicBool>);
    impl CoreEffectExecutor for ImmediateCatalog {
        fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
            let CoreEffect::LoadSessionCatalog { correlation } = effect else {
                panic!("a refused prompt must not reach the planner or engine");
            };
            self.0.store(true, Ordering::SeqCst);
            Some(CoreInput::EffectCompleted(
                CoreEffectCompletion::SessionCatalogLoaded {
                    correlation,
                    result: Ok(SessionCatalogReadySnapshot::from_catalog(
                        RecentSessions {
                            items: CATALOG_THREADS.map(catalog_session).to_vec(),
                            warnings: Vec::new(),
                            next_cursor: None,
                        }
                        .into(),
                    )),
                },
            ))
        }
    }
    let enabled = Arc::new(AtomicBool::new(false));
    let (_tx, rx) = core_input_channel();
    let mut runtime = CoreRuntime::new(ImmediateCatalog(enabled.clone()), rx);
    runtime.bind_parallel_mode_source(move || enabled.load(Ordering::SeqCst));
    let outcome = runtime.dispatch_input(prompt());
    assert!(matches!(
        outcome.effects.as_slice(),
        [CoreEffect::LoadSessionCatalog { .. }]
    ));
    assert!(outcome.events.iter().any(|event| matches!(
        event,
        AppEvent::ThreadPromptAdmissionResolved {
            admission: ThreadPromptAdmission::RejectedParallelMode,
            ..
        }
    )));
}

#[test]
fn held_answer_deadline_and_idle_reconnect_share_the_host_clock() {
    let SimKernel {
        mut host,
        inbox,
        effects,
        ..
    } = build_sim_kernel();
    let start = Instant::now() + FAKE_CLOCK_OFFSET;
    let now = Arc::new(Mutex::new(start));
    let clock = now.clone();
    host.clock = Box::new(move || *clock.lock().unwrap());
    let (reply, answer) = mpsc::channel();
    host.hold_stored_answer(reply, KernelCommandOutcome::KeyReused, i64::MAX);
    let last = Duration::from_millis(1);
    let early = now.clone();
    host.runtime.on_next_wait(move |wait| {
        assert_eq!(wait, STORED_COMMAND_REFRESH_WAIT);
        *early.lock().unwrap() += wait - last;
    });
    assert!(host.run_once());
    assert_eq!(host.idle.idle_since(), Some(start));
    assert!(matches!(answer.try_recv(), Err(mpsc::TryRecvError::Empty)));
    host.runtime.on_next_wait(move |wait| {
        assert_eq!(wait, last);
        *now.lock().unwrap() += wait;
    });
    assert!(host.run_once());
    assert_eq!(answer.try_recv(), Ok(KernelCommandOutcome::KeyReused));
    assert!(host.held_stored_answers.is_empty());

    let client = KernelInbox {
        inputs: inbox,
        waker: host.runtime.host_waker(),
    };
    for _ in 0..2 {
        let (reply, attached) = mpsc::channel();
        client.send(KernelHostInput::Attach { reply }).unwrap();
        assert!(host.run_once());
        let (client_id, _events) = attached.try_recv().unwrap();
        assert_eq!(host.idle.idle_since(), None);
        client.send(KernelHostInput::Detach { client_id }).unwrap();
        assert!(host.run_once());
        assert_eq!(
            host.idle.idle_since(),
            Some(start + STORED_COMMAND_REFRESH_WAIT)
        );
    }
    assert_eq!(answer.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    assert!(effects.take().is_empty());
}

#[test]
fn shutdown_preempts_another_wake_and_a_restarted_kernel_replays_the_refusal() {
    let mut sim = Simulation::new(0, 1);
    sim.reopen_client_after_restart = false;
    sim.host
        .runtime
        .force_parallel_mode_for_test(WORKSPACE, true);
    let KernelCommandOutcome::Handled {
        operation: Some(first),
        ..
    } = sim.send_thread_prompt(CATALOG_THREADS[0], "once")
    else {
        panic!("missing receipt")
    };
    assert_eq!(first.rejection, Some(ReasonCode::ParallelMode));
    sim.host
        .runtime
        .force_parallel_mode_for_test(WORKSPACE, false);
    sim.core_inputs.send(prompt()).unwrap();
    sim.host.runtime.host_waker().wake();
    sim.inbox.send(KernelHostInput::Shutdown).unwrap();
    assert!(!sim.host.run_once());
    assert!(sim.effects.take().is_empty());
    sim.restart_kernel().unwrap();
    assert!(!sim.host.runtime.parallel_mode_enabled());
    let KernelCommandOutcome::Replayed(replay) = sim.send_thread_prompt(CATALOG_THREADS[0], "once")
    else {
        panic!("a rejected command must not run on retry")
    };
    assert!(replay.replayed);
    assert_eq!(
        (replay.op_id, replay.rejection),
        (first.op_id, first.rejection)
    );
    assert!(sim.effects.take().is_empty());
}

#[test]
fn a_finished_write_wakes_the_kernel_to_send_the_effect_it_held() {
    // 디스크가 멈춘 동안 커널은 기다리지 않고 주기를 돈다. 쓰기가 끝나면 기록기가 커널을 깨우고, 커널이 효과를 낸다 (#3934).
    run_script(|simulation| {
        let cycle = Duration::from_millis(10);
        start_scripted_session(simulation, cycle)?;
        simulation.stall_disk(true);
        simulation.submit_thread_prompt();
        simulation.run_host_cycle(cycle)?;
        assert!(simulation.pending.is_empty(), "the preparation left early");
        assert!(simulation.host.runtime.has_remaining_work());

        let log = simulation.kernel_log.clone();
        let disk = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            log.1.set(false);
        });
        let started = Instant::now();
        let effect = loop {
            simulation
                .host
                .run_cycle(simulation.started_at, Duration::from_secs(30));
            if let Some(effect) = simulation.effects.take().pop() {
                break effect;
            }
        };
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "nothing woke the kernel"
        );
        disk.join().expect("the disk thread should end");
        simulation.disk_stalled = false;
        assert!(matches!(effect, CoreEffect::PrepareManualPrompt(_)));
        simulation.accept_effect(effect)?;
        simulation.settle()
    });
}
