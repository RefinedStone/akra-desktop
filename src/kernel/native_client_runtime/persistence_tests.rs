mod history;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use super::tests::{recording_runtime_for_test, recording_runtime_with_steers_for_test};
use super::{AppCommand, CoreInput, NativeClientRuntime};
use crate::application::port::outbound::kernel_event_log_port::KernelEventLogPort;
use crate::domain::kernel_event::{
    KernelEvent, KernelEventPage, OperationEnd, QueuedThreadPrompt, RecordedKernelEvent,
};
use crate::domain::planning::ManualPromptMainSessionHandoff;

struct PanicGate {
    entered: mpsc::Sender<Vec<KernelEvent>>,
    release: mpsc::Receiver<()>,
}

#[derive(Default)]
struct FaultLog {
    records: Mutex<Vec<RecordedKernelEvent>>,
    fail_settlement_once: AtomicBool,
    fail_command_once: AtomicBool,
    commit_before_error: bool,
    fail_every_append: bool,
    pause_once: Mutex<Option<mpsc::Receiver<()>>>,
    panic_once: Mutex<Option<PanicGate>>,
    unsupported_sequence: Option<i64>,
    after_page_read: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl KernelEventLogPort for FaultLog {
    fn append_kernel_events(&self, _: &str, records: &[RecordedKernelEvent]) -> anyhow::Result<()> {
        if let Some(receiver) = self.pause_once.lock().unwrap().take() {
            receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        let panic_gate = self.panic_once.lock().unwrap().take();
        if let Some(gate) = panic_gate {
            gate.entered
                .send(records.iter().map(|record| record.event.clone()).collect())
                .unwrap();
            gate.release.recv_timeout(Duration::from_secs(10)).unwrap();
            panic!("injected kernel writer panic");
        }
        let fail = self.fail_every_append
            || records
                .iter()
                .any(|record| matches!(record.event, KernelEvent::ThreadPromptSettled { .. }))
                && self.fail_settlement_once.swap(false, Ordering::SeqCst)
            || records
                .iter()
                .any(|record| matches!(record.event, KernelEvent::CommandReceived { .. }))
                && self.fail_command_once.swap(false, Ordering::SeqCst);
        if !fail || self.commit_before_error {
            self.records.lock().unwrap().extend_from_slice(records);
        }
        anyhow::ensure!(!fail, "injected settlement append failure");
        Ok(())
    }

    fn last_kernel_event_sequence(&self, _: &str) -> anyhow::Result<i64> {
        Ok(self
            .records
            .lock()
            .unwrap()
            .last()
            .map_or(0, |r| r.sequence))
    }

    fn load_kernel_events(&self, _: &str, kinds: &[&str]) -> anyhow::Result<Vec<KernelEvent>> {
        Ok(self
            .records
            .lock()
            .unwrap()
            .iter()
            .filter(|r| kinds.contains(&r.event.kind()))
            .map(|r| r.event.clone())
            .collect())
    }

    fn load_kernel_events_after(
        &self,
        _: &str,
        after: i64,
        limit: usize,
    ) -> anyhow::Result<KernelEventPage> {
        let records: Vec<_> = self
            .records
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.sequence > after)
            .take(limit)
            .cloned()
            .collect();
        if let Some(after_read) = self.after_page_read.lock().unwrap().take() {
            after_read();
        }
        Ok(KernelEventPage {
            // SQLite advances past a row even when this binary cannot decode it.
            next_after: records.last().map_or(after, |r| r.sequence),
            records: records
                .into_iter()
                .filter(|r| Some(r.sequence) != self.unsupported_sequence)
                .collect(),
            recorder: None,
            stream: None,
        })
    }
}

fn queued(task: &str, thread: &str) -> QueuedThreadPrompt {
    QueuedThreadPrompt {
        thread_id: thread.into(),
        workspace_directory: "/workspace".into(),
        task_id: task.into(),
        op_id: None,
        handoff: ManualPromptMainSessionHandoff {
            prompt: task.into(),
            transcript_text: task.into(),
            task: None,
        },
    }
}

fn log_with_queue(fail: bool, commit_before_error: bool) -> Arc<FaultLog> {
    Arc::new(FaultLog {
        records: Mutex::new(vec![RecordedKernelEvent {
            sequence: 1,
            recorded_at: "fixture".into(),
            event: KernelEvent::ThreadPromptQueued(queued("logical-request", "thread-1")),
        }]),
        fail_settlement_once: AtomicBool::new(fail),
        commit_before_error,
        ..FaultLog::default()
    })
}

fn pump_until(runtime: &mut NativeClientRuntime, ready: impl Fn(&NativeClientRuntime) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready(runtime) {
        assert!(
            Instant::now() < deadline,
            "isolated kernel should make progress"
        );
        runtime.run_host_cycle(Instant::now(), Duration::from_millis(5), 16);
    }
}

#[test]
fn audit_failed_settlement_must_not_dispatch_the_same_prompt_twice() {
    let log = log_with_queue(true, false);
    let (mut first, first_turns) = recording_runtime_for_test();
    first.attach_kernel_event_log(log.clone(), "/workspace");
    pump_until(&mut first, |runtime| {
        runtime
            .journal
            .history(0, 100)
            .unwrap()
            .recorder
            .unwrap()
            .failed_events
            == 2
            && runtime.effects_awaiting_write.is_empty()
    });
    assert!(
        first_turns.lock().unwrap().is_empty(),
        "failed settlement never reaches executor"
    );
    // A later successful append is not a receipt for the missing settlement.
    first
        .journal
        .record(vec![KernelEvent::AutoFollowConfigured {
            max_auto_turns: 0,
            continuation_paused: false,
        }]);
    first.wait_for_written_records_for_test();
    first.run_host_cycle(Instant::now(), Duration::ZERO, 16);
    assert!(first_turns.lock().unwrap().is_empty());
    assert!(
        first.kernel_event_history(0, 100).is_ok(),
        "read-only history remains available"
    );

    // An independent queued prompt still proceeds despite sticky recorder.degraded.
    first.dispatch_core_input(CoreInput::Command(AppCommand::RestoreQueuedThreadPrompts(
        vec![queued("independent", "thread-2")],
    )));
    pump_until(&mut first, |_| !first_turns.lock().unwrap().is_empty());
    assert_eq!(
        first_turns.lock().unwrap().as_slice(),
        [("thread-2".into(), "independent".into())]
    );
    drop(first);

    let (mut second, second_turns) = recording_runtime_for_test();
    second.attach_kernel_event_log(log.clone(), "/workspace");
    assert!(
        log.records.lock().unwrap().iter().any(|record| matches!(
            record.event,
            KernelEvent::ThreadPromptSettled {
                settlement: crate::domain::kernel_event::ThreadPromptSettlement::RejectedAgain,
                op_id: None,
                ..
            }
        )),
        "legacy requests retain a durable refusal, not a false submission success"
    );
    for _ in 0..10 {
        second.run_host_cycle(Instant::now(), Duration::from_millis(2), 16);
    }
    assert!(
        second_turns.lock().unwrap().is_empty(),
        "persisted failure closure is not automatically revived"
    );
    drop(second);
    let calls = first_turns
        .lock()
        .unwrap()
        .iter()
        .chain(second_turns.lock().unwrap().iter())
        .filter(|(_, prompt)| prompt == "logical-request")
        .count();
    assert_eq!(
        calls, 0,
        "both kernels withhold the failed logical request until explicit recovery"
    );
}

#[test]
fn normal_settlement_dispatches_once_across_restart() {
    let log = log_with_queue(false, false);
    let (mut first, first_turns) = recording_runtime_for_test();
    first.attach_kernel_event_log(log.clone(), "/workspace");
    pump_until(&mut first, |_| !first_turns.lock().unwrap().is_empty());
    drop(first);
    let (mut second, second_turns) = recording_runtime_for_test();
    second.attach_kernel_event_log(log, "/workspace");
    for _ in 0..10 {
        second.run_host_cycle(Instant::now(), Duration::from_millis(2), 16);
    }
    assert_eq!(first_turns.lock().unwrap().len(), 1);
    assert!(second_turns.lock().unwrap().is_empty());
}

#[test]
fn append_error_after_commit_does_not_authorize_dispatch_or_replay() {
    let log = log_with_queue(true, true);
    let (mut first, first_turns) = recording_runtime_for_test();
    first.attach_kernel_event_log(log.clone(), "/workspace");
    pump_until(&mut first, |runtime| {
        runtime
            .journal
            .history(0, 100)
            .unwrap()
            .recorder
            .unwrap()
            .failed_events
            == 2
            && runtime.effects_awaiting_write.is_empty()
    });
    drop(first);
    let (mut second, second_turns) = recording_runtime_for_test();
    second.attach_kernel_event_log(log, "/workspace");
    for _ in 0..10 {
        second.run_host_cycle(Instant::now(), Duration::from_millis(2), 16);
    }
    assert!(first_turns.lock().unwrap().is_empty());
    assert!(
        second_turns.lock().unwrap().is_empty(),
        "durable settlement remains closed even after ambiguous append error"
    );
}

#[test]
fn saturated_settlement_is_not_released_by_the_next_successful_batch() {
    let log = log_with_queue(false, false);
    let (permit, receiver) = mpsc::channel();
    *log.pause_once.lock().unwrap() = Some(receiver);
    let (mut first, first_turns) = recording_runtime_for_test();
    first.attach_kernel_event_log(log.clone(), "/workspace");
    first.journal.set_pending_limit_for_test(1);
    first
        .journal
        .record(vec![KernelEvent::AutoFollowConfigured {
            max_auto_turns: 0,
            continuation_paused: false,
        }]);
    pump_until(&mut first, |runtime| {
        runtime
            .journal
            .history(0, 100)
            .unwrap()
            .recorder
            .unwrap()
            .dropped_events
            >= 2
            && runtime.effects_awaiting_write.is_empty()
    });
    assert!(first_turns.lock().unwrap().is_empty());
    assert!(first.kernel_event_history(0, 100).is_ok());
    permit.send(()).unwrap();
    first.wait_for_written_records_for_test();
    first
        .journal
        .record(vec![KernelEvent::AutoFollowConfigured {
            max_auto_turns: 0,
            continuation_paused: false,
        }]);
    first.wait_for_written_records_for_test();
    first.run_host_cycle(Instant::now(), Duration::ZERO, 16);
    assert!(first_turns.lock().unwrap().is_empty());
    drop(first);
    let (mut second, second_turns) = recording_runtime_for_test();
    second.attach_kernel_event_log(log, "/workspace");
    pump_until(&mut second, |_| !second_turns.lock().unwrap().is_empty());
    assert_eq!(second_turns.lock().unwrap().len(), 1);
}

fn command_received() -> KernelEvent {
    KernelEvent::CommandReceived {
        op_id: 1,
        command: "submit_prompt".into(),
        thread_id: "thread-1".into(),
        fingerprint: "fixture-prompt".into(),
        idempotency_key: Some("fixture-key".into()),
        completion: Some(crate::domain::kernel_spec::CommandCompletion::Records),
        caller: None,
    }
}

#[test]
fn failed_settlement_keeps_operation_reason_and_recovery_in_history() {
    let log = log_with_queue(true, false);
    {
        let mut records = log.records.lock().unwrap();
        records[0].sequence = 2;
        if let KernelEvent::ThreadPromptQueued(prompt) = &mut records[0].event {
            prompt.op_id = Some(1);
        }
        records.insert(
            0,
            RecordedKernelEvent {
                sequence: 1,
                recorded_at: "fixture".into(),
                event: command_received(),
            },
        );
    }
    let (mut runtime, turns) = recording_runtime_for_test();
    runtime.attach_kernel_event_log(log.clone(), "/workspace");
    pump_until(&mut runtime, |runtime| {
        runtime.journal.recent().iter().any(|r| matches!(&r.event,
        KernelEvent::CommandCompleted { op_id: 1, detail: Some(detail), .. } if detail.contains("kernel_record_write_failed")))
    });
    assert!(turns.lock().unwrap().is_empty());
    drop(runtime);
    assert!(log.records.lock().unwrap().iter().any(|record| matches!(&record.event,
        KernelEvent::CommandCompleted { op_id: 1, detail: Some(detail), .. }
        if detail.contains("kernel_record_write_failed") && detail.contains("inspect operation/history")
    )), "later working storage durably preserves the failure and recovery instruction");
    let (mut restarted, restarted_turns) = recording_runtime_for_test();
    restarted.attach_kernel_event_log(log.clone(), "/workspace");
    for _ in 0..10 {
        restarted.run_host_cycle(Instant::now(), Duration::from_millis(2), 16);
    }
    assert!(
        restarted_turns.lock().unwrap().is_empty(),
        "a durably failed operation must stay terminal"
    );
    let status = restarted.kernel_operation(1).unwrap();
    assert_eq!(
        status.state,
        crate::domain::kernel_spec::OperationState::Failed
    );
}

#[test]
fn successful_settlement_cannot_replace_a_failed_command_identity_receipt() {
    let log = Arc::new(FaultLog {
        fail_command_once: AtomicBool::new(true),
        ..FaultLog::default()
    });
    let (mut runtime, turns) = recording_runtime_for_test();
    runtime.attach_kernel_event_log(log.clone(), "/workspace");
    runtime.journal.record(vec![command_received()]);
    let mut prompt = queued("logical-request", "thread-1");
    prompt.op_id = Some(1);
    runtime
        .journal
        .record(vec![KernelEvent::ThreadPromptQueued(prompt.clone())]);
    runtime.dispatch_core_input(CoreInput::Command(AppCommand::RestoreQueuedThreadPrompts(
        vec![prompt],
    )));
    pump_until(&mut runtime, |runtime| {
        runtime.journal.recent().iter().any(|r| matches!(&r.event,
        KernelEvent::CommandCompleted { op_id: 1, detail: Some(detail), .. } if detail.contains("kernel_record_write_failed")))
    });
    assert!(turns.lock().unwrap().is_empty());
    drop(runtime);
    assert!(
        log.records
            .lock()
            .unwrap()
            .iter()
            .any(|record| matches!(record.event, KernelEvent::ThreadPromptSettled { .. })),
        "the settlement itself was durably written but is not sufficient"
    );
}

#[test]
fn delayed_preparation_uses_its_command_receipt_not_an_unrelated_later_write() {
    use crate::core::app::ThreadPromptSubmission;
    use crate::domain::kernel_event::KernelCommandDescriptor;
    use crate::domain::kernel_spec::KernelCommandKind;
    let log = Arc::new(FaultLog {
        fail_command_once: AtomicBool::new(true),
        ..FaultLog::default()
    });
    let (mut runtime, turns) = recording_runtime_for_test();
    runtime.attach_kernel_event_log(log.clone(), "/workspace");
    runtime.dispatch_client_command(
        super::KernelClientCommand::Core(AppCommand::SubmitThreadPrompt(Box::new(
            ThreadPromptSubmission {
                turn_overrides: None,
                workspace_directory: "/workspace".into(),
                thread_id: "thread-2".into(),
                prompt: "fixture delayed prompt".into(),
                op_id: None,
            },
        ))),
        Some(&KernelCommandDescriptor {
            command: KernelCommandKind::SubmitPrompt,
            thread_id: "thread-2".into(),
            fingerprint: "delayed-fixture".into(),
            idempotency_key: Some("delayed-fixture".into()),
            caller: None,
            confirmed: false,
        }),
    );
    assert!(
        runtime.effects_awaiting_write.is_empty(),
        "session lookup defers preparation"
    );
    runtime
        .journal
        .record(vec![KernelEvent::AutoFollowConfigured {
            max_auto_turns: 0,
            continuation_paused: false,
        }]);
    runtime.wait_for_written_records_for_test();
    pump_until(&mut runtime, |runtime| {
        runtime.journal.recent().iter().any(|r| matches!(&r.event,
        KernelEvent::CommandCompleted { op_id: 1, detail: Some(detail), .. } if detail.contains("kernel_record_write_failed")))
    });
    assert!(turns.lock().unwrap().is_empty());
    drop(runtime);
    assert_eq!(
        log.records
            .lock()
            .unwrap()
            .iter()
            .filter(|r| matches!(r.event, KernelEvent::CommandCompleted { op_id: 1, .. }))
            .count(),
        1,
        "preparation has one terminal fact"
    );
}

#[test]
fn failed_accepted_commands_do_not_accumulate_effect_receipts() {
    let log = Arc::new(FaultLog {
        fail_every_append: true,
        ..FaultLog::default()
    });
    let (mut runtime, _) = recording_runtime_for_test();
    runtime.attach_kernel_event_log(log, "/workspace");
    for op_id in 1..=128 {
        let mut record = command_received();
        if let KernelEvent::CommandReceived {
            op_id: id,
            command,
            completion,
            ..
        } = &mut record
        {
            *id = op_id;
            *command = "set_auto_follow_max_turns".into();
            *completion = Some(crate::domain::kernel_spec::CommandCompletion::Accepted);
        }
        runtime.journal.record(vec![record]);
    }
    runtime.wait_for_written_records_for_test();
    assert_eq!(runtime.journal.command_receipts_for_test(), 0);
}

#[test]
fn blocked_steer_records_one_failure_without_reaching_the_provider() {
    verify_steer_receipt(true);
}

#[test]
fn written_steer_is_dispatched_exactly_once_after_its_receipt() {
    verify_steer_receipt(false);
}

fn verify_steer_receipt(fail: bool) {
    use crate::core::app::TurnStreamEvent;
    use crate::domain::conversation::ConversationTurnSteerRequest;
    use crate::domain::conversation_runtime_envelope::{
        ConversationRuntimeConfigurationRequest, ConversationRuntimeEnvelope,
    };
    use crate::domain::kernel_event::KernelCommandDescriptor;
    use crate::domain::kernel_spec::KernelCommandKind;
    let (permit, receiver) = mpsc::channel();
    let log = Arc::new(FaultLog {
        fail_command_once: AtomicBool::new(fail),
        pause_once: Mutex::new(Some(receiver)),
        ..FaultLog::default()
    });
    let (mut runtime, turns, steers) = recording_runtime_with_steers_for_test();
    let correlation = runtime.begin_test_turn_submission();
    for event in [
        TurnStreamEvent::ThreadPrepared {
            thread_id: "thread-1".into(),
            title: "fixture".into(),
            cwd: "/workspace".into(),
            runtime_envelope: Box::<ConversationRuntimeEnvelope>::default(),
        },
        TurnStreamEvent::TurnStarted {
            turn_id: "turn-1".into(),
            runtime_request: Box::<ConversationRuntimeConfigurationRequest>::default(),
        },
    ] {
        runtime.dispatch_core_input(CoreInput::ConversationStreamUpdated { correlation, event });
    }
    runtime.attach_kernel_event_log(log.clone(), "/workspace");
    let request = ConversationTurnSteerRequest {
        thread_id: "thread-1".into(),
        expected_turn_id: "turn-1".into(),
        prompt: "fixture steer".into(),
    };
    runtime.dispatch_client_command(
        super::KernelClientCommand::Core(AppCommand::SteerTurn(request.clone())),
        Some(&KernelCommandDescriptor {
            command: KernelCommandKind::SteerTurn,
            thread_id: "thread-1".into(),
            fingerprint: "fixture-steer".into(),
            idempotency_key: Some("fixture-steer".into()),
            caller: None,
            confirmed: false,
        }),
    );
    assert_eq!(
        runtime.effects_awaiting_write.len(),
        1,
        "steer must await its admission receipt"
    );
    runtime.run_host_cycle(Instant::now(), Duration::ZERO, 16);
    assert_eq!(runtime.effects_awaiting_write.len(), 1);
    assert!(
        steers.lock().unwrap().is_empty(),
        "no steer before durable admission"
    );
    permit.send(()).unwrap();
    pump_until(&mut runtime, |runtime| {
        runtime
            .journal
            .recent()
            .iter()
            .any(|r| matches!(&r.event, KernelEvent::CommandCompleted { op_id: 1, .. }))
    });
    for _ in 0..10 {
        runtime.run_host_cycle(Instant::now(), Duration::from_millis(2), 16);
    }
    assert!(runtime.effects_awaiting_write.is_empty());
    assert!(turns.lock().unwrap().is_empty());
    if fail {
        assert!(
            steers.lock().unwrap().is_empty(),
            "failed admission must not reach steer provider"
        );
    } else {
        assert_eq!(steers.lock().unwrap().as_slice(), [request]);
    }
    drop(runtime);
    let stored = log.records.lock().unwrap();
    let completed: Vec<_> = stored
        .iter()
        .filter_map(|r| match &r.event {
            KernelEvent::CommandCompleted {
                op_id: 1,
                result,
                detail,
                ..
            } => Some((result, detail)),
            _ => None,
        })
        .collect();
    assert_eq!(completed.len(), 1, "steer has one terminal fact");
    if fail {
        assert_eq!(completed[0].0, &OperationEnd::Failed);
        assert!(
            completed[0]
                .1
                .as_deref()
                .unwrap()
                .contains("kernel_record_write_failed")
        );
    } else {
        assert_eq!(completed[0].0, &OperationEnd::Done);
    }
}

#[test]
fn writer_panic_withholds_a_queued_submit_and_releases_the_local_effect() {
    use crate::core::app::CoreEffect;
    use crate::domain::kernel_event::ThreadPromptSettlement;
    use crate::domain::kernel_spec::OperationState;
    use crate::kernel::kernel_event_recorder::WriteOutcome;

    let log = Arc::new(FaultLog::default());
    let mut prompt = queued("panic-request", "thread-1");
    prompt.op_id = Some(1);
    log.records.lock().unwrap().extend([
        RecordedKernelEvent {
            sequence: 1,
            recorded_at: "fixture".into(),
            event: command_received(),
        },
        RecordedKernelEvent {
            sequence: 2,
            recorded_at: "fixture".into(),
            event: KernelEvent::ThreadPromptQueued(prompt),
        },
    ]);
    let (entered, in_append) = mpsc::channel();
    let (release, permit) = mpsc::channel();
    *log.panic_once.lock().unwrap() = Some(PanicGate {
        entered,
        release: permit,
    });
    let (mut runtime, turns) = recording_runtime_for_test();
    runtime.attach_kernel_event_log(log.clone(), "/workspace");
    runtime
        .journal
        .record(vec![KernelEvent::AutoFollowConfigured {
            max_auto_turns: 0,
            continuation_paused: false,
        }]);
    assert!(matches!(
        in_append
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .as_slice(),
        [KernelEvent::AutoFollowConfigured { .. }]
    ));
    // The writer is blocked in the unrelated append; the restored submission must be queued behind it.
    pump_until(&mut runtime, |runtime| {
        runtime
            .effects_awaiting_write
            .iter()
            .any(|pending| matches!(&pending.effect, CoreEffect::SubmitTurn { .. }))
    });
    assert!(runtime.release_written_effects().is_empty());
    let pending = runtime.effects_awaiting_write.front().unwrap();
    assert_eq!(
        pending.barrier.poll(&runtime.host_waker()),
        WriteOutcome::Pending
    );
    assert!(turns.lock().unwrap().is_empty());
    release.send(()).unwrap();
    pump_until(&mut runtime, |runtime| {
        runtime.effects_awaiting_write.is_empty()
            && runtime.journal.recent().iter().any(|r| matches!(&r.event,
                KernelEvent::CommandCompleted { op_id: 1, result: OperationEnd::Failed, detail: Some(detail), .. }
                if detail.contains("kernel_record_writer_stopped")))
    });
    assert!(turns.lock().unwrap().is_empty());
    assert_eq!(
        runtime.kernel_operation(1).unwrap().state,
        OperationState::Failed
    );
    assert!(runtime.journal.recent().iter().any(|r| matches!(
        &r.event,
        KernelEvent::ThreadPromptSettled {
            settlement: ThreadPromptSettlement::RejectedAgain,
            op_id: Some(1),
            ..
        }
    )));
    assert!(
        runtime
            .kernel_event_history(0, 100)
            .unwrap()
            .recorder
            .unwrap()
            .degraded
    );
    drop(runtime);
    // The stopped writer could not save the failure closure. Only the original open queue is restored.
    assert_eq!(log.records.lock().unwrap().len(), 2);
    let (mut restarted, restarted_turns) = recording_runtime_for_test();
    restarted.attach_kernel_event_log(log, "/workspace");
    pump_until(&mut restarted, |_| {
        !restarted_turns.lock().unwrap().is_empty()
    });
    for _ in 0..10 {
        restarted.run_host_cycle(Instant::now(), Duration::from_millis(2), 16);
    }
    assert!(restarted.effects_awaiting_write.is_empty());
    assert_eq!(
        restarted_turns.lock().unwrap().as_slice(),
        [("thread-1".into(), "panic-request".into())]
    );
    assert!(turns.lock().unwrap().is_empty());
}
