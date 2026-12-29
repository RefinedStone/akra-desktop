//! 커널의 판단 사건을 전용 스레드에서 차례로 기록한다 (plan 19 Q3-1). 커널 스레드는 SQLite 잠금을 기다리지 않는다.
//! 쓰기가 실패해도 커널은 멈추지 않는다. 기록기를 버리면 남은 사건을 모두 쓴 뒤에 끝난다.
//! 밀린 기록에는 바이트 한도가 있다 (#2301). 쓰지 못한 사건은 `history` 조회의 `recorder` 로 보인다 (#2300).

mod receipt;
use receipt::WriteAttempt;
pub(crate) use receipt::{WriteBarrier, WriteOutcome, WriteReceipt};

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use crate::application::port::outbound::kernel_event_log_port::KernelEventLogPort;
use crate::core::runtime::CoreInputWaker;
use crate::domain::kernel_event::{KernelRecorderHealth, RecordedKernelEvent};
use crate::kernel::core_effect_worker::spawn_worker_with_panic_fallback;

/// 아직 쓰지 않은 묶음의 바이트 한도이다. 기록이 비어 있으면 이보다 큰 묶음 하나도 받는다.
const MAX_PENDING_BYTES: u64 = 8 * 1024 * 1024;

pub(crate) struct KernelEventRecorder {
    batches: Option<Sender<(Vec<RecordedKernelEvent>, u64, WriteAttempt)>>,
    writer: Option<JoinHandle<()>>,
    max_pending_bytes: u64,
    pending_batches: Arc<AtomicUsize>,
    progress: Arc<Mutex<WriteProgress>>,
}

/// 쓰기를 끝낸 (성공 또는 실패) 마지막 sequence 와, 다음 쓰기가 끝나면 깨울 커널이다 (#3934).
#[derive(Default)]
struct WriteProgress {
    // History needs a single snapshot of the completed prefix and the backlog.
    health: KernelRecorderHealth,
    finished_through: i64,
    waiting: Option<CoreInputWaker>,
}

impl KernelEventRecorder {
    /// 그 커널의 작업 공간에 쓴다 (plan 19 Q3-2). 커널은 저장소 하나의 것이므로 모든 사건이 같은 기록에 간다. 복구도
    /// 같은 작업 공간에서 읽는다.
    pub(crate) fn start(log: Arc<dyn KernelEventLogPort>, workspace_dir: String) -> Self {
        Self::start_with_limit(log, workspace_dir, MAX_PENDING_BYTES)
    }

    fn start_with_limit(
        log: Arc<dyn KernelEventLogPort>,
        workspace_dir: String,
        max_pending_bytes: u64,
    ) -> Self {
        let pending_batches = Arc::new(AtomicUsize::new(0));
        let (batches, received) = mpsc::channel::<(Vec<RecordedKernelEvent>, u64, WriteAttempt)>();
        let progress = Arc::new(Mutex::new(WriteProgress::default()));
        let writer_progress = progress.clone();
        let panic_progress = progress.clone();
        let writer_pending = pending_batches.clone();
        let panic_pending = pending_batches.clone();
        let writer = spawn_worker_with_panic_fallback(
            move || {
                for (batch, bytes, attempt) in received {
                    let written = write_batch(log.as_ref(), &workspace_dir, &batch);
                    let last = batch.last().map_or(0, |record| record.sequence);
                    attempt.finish(if written {
                        WriteOutcome::Written
                    } else {
                        WriteOutcome::Failed
                    });
                    // Caught-up is published only after the exact receipt is terminal.
                    report_progress(&writer_progress, |progress| {
                        let health = &mut progress.health;
                        health.pending_bytes = health.pending_bytes.saturating_sub(bytes);
                        if !written {
                            health.failed_events += batch.len() as u64;
                            health.degraded = true;
                        }
                        if health.pending_bytes == 0 {
                            health.saturated = false;
                        }
                        progress.finished_through = progress.finished_through.max(last);
                        finish_batch(&writer_pending);
                    });
                }
            },
            move || {
                report_progress(&panic_progress, |progress| {
                    progress.health.degraded = true;
                    // receiver가 unwind되면 남은 batch도 더는 쓰지 않는다.
                    panic_pending.store(0, Ordering::Release);
                });
                tracing::warn!("kernel event recorder stopped after a panic");
            },
        );
        Self {
            batches: Some(batches),
            writer: Some(writer),
            max_pending_bytes,
            pending_batches,
            progress,
        }
    }

    /// 커널 스레드는 기다리지 않는다. 밀린 기록이 한도를 넘으면 묶음을 버리고 그 사실을 상태에 남긴다.
    pub(crate) fn record(&self, records: Vec<RecordedKernelEvent>) -> WriteReceipt {
        if records.is_empty() {
            return WriteReceipt::new(WriteOutcome::Written);
        }
        let Some(batches) = &self.batches else {
            return WriteReceipt::new(WriteOutcome::WriterStopped);
        };
        let bytes = serde_json::to_vec(&records).map_or(0, |json| json.len() as u64);
        let events = records.len() as u64;
        {
            let mut progress = locked(&self.progress);
            // Starting a new backlog: the previous one drained, including any
            // discarded tail that never reached the writer. Never advance this
            // boundary on a drop while an earlier write can still land.
            if self.is_caught_up() {
                progress.finished_through = progress
                    .finished_through
                    .max(records[0].sequence.saturating_sub(1));
            }
            let health = &mut progress.health;
            if health.pending_bytes > 0
                && health.pending_bytes.saturating_add(bytes) > self.max_pending_bytes
            {
                health.saturated = true;
                drop_events(health, events);
                return WriteReceipt::new(WriteOutcome::Dropped);
            }
            health.pending_bytes += bytes;
            // An accepted batch ends the dropping, even while the writer still has a backlog.
            health.saturated = false;
            self.pending_batches.fetch_add(1, Ordering::AcqRel);
        }
        let receipt = WriteReceipt::new(WriteOutcome::Pending);
        if let Err(error) = batches.send((records, bytes, WriteAttempt(receipt.clone()))) {
            error.0.2.finish(WriteOutcome::WriterStopped);
            let health = &mut locked(&self.progress).health;
            health.pending_bytes = health.pending_bytes.saturating_sub(bytes);
            drop_events(health, events);
            finish_batch(&self.pending_batches);
        }
        receipt
    }

    #[cfg(test)]
    pub(crate) fn set_pending_limit_for_test(&mut self, limit: u64) {
        self.max_pending_bytes = limit;
    }

    pub(crate) fn health(&self) -> KernelRecorderHealth {
        locked(&self.progress).health.clone()
    }

    /// Read only. Never replace a wakeup registered by the kernel.
    pub(super) fn pending_through(&self, sequence: i64) -> Option<KernelRecorderHealth> {
        let progress = locked(&self.progress);
        (progress.finished_through < sequence && !self.is_caught_up())
            .then(|| progress.health.clone())
    }

    /// 새 writer나 blocking flush 없이 앞서 받은 batch가 모두 종료됐는지 확인한다.
    pub(crate) fn is_caught_up(&self) -> bool {
        self.pending_batches.load(Ordering::Acquire) == 0
    }

    /*
     * `sequence` 까지 쓰기가 끝났는지 본다 (#3934). 기다리지 않는다. 아직이면 다음 쓰기가 끝날 때 `waker` 를 깨운다.
     * 실패하거나 버린 쓰기도 끝난 것으로 답한다: 기록기가 고장 나도 커널은 멈추지 않고 `recorder.degraded` 로 알린다.
     */
    pub(crate) fn has_finished(&self, sequence: i64, waker: &CoreInputWaker) -> bool {
        let mut progress = locked(&self.progress);
        if progress.finished_through >= sequence || self.is_caught_up() {
            return true;
        }
        progress.waiting = Some(waker.clone());
        false
    }
}

fn report_progress(progress: &Mutex<WriteProgress>, update: impl FnOnce(&mut WriteProgress)) {
    let waiting = {
        let mut progress = locked(progress);
        update(&mut progress);
        progress.waiting.take()
    };
    if let Some(waker) = waiting {
        waker.wake();
    }
}

fn finish_batch(pending: &AtomicUsize) {
    // writer panic과 send 실패가 겹쳐도 카운터를 되감지 않는다.
    let _ = pending.fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
        Some(count.saturating_sub(1))
    });
}

fn drop_events(health: &mut KernelRecorderHealth, events: u64) {
    health.dropped_events += events;
    health.degraded = true;
    tracing::warn!(
        events,
        pending_bytes = health.pending_bytes,
        "kernel event recorder dropped a batch"
    );
}

fn locked<T>(state: &Mutex<T>) -> MutexGuard<'_, T> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 한 dispatch 의 사건을 한 transaction 으로 쓴다. 실패하면 그 묶음을 버리고 다음 묶음을 쓴다.
fn write_batch(
    log: &dyn KernelEventLogPort,
    workspace_dir: &str,
    batch: &[RecordedKernelEvent],
) -> bool {
    let Err(error) = log.append_kernel_events(workspace_dir, batch) else {
        return true;
    };
    tracing::warn!(
        events = batch.len(),
        error_chars = error.to_string().chars().count(),
        "kernel event append failed"
    );
    false
}

/// 버릴 때 남은 사건을 다 쓰고 끝낸다. 커널은 런타임을 버린 뒤 저장소 잠금을 풀므로 다음 커널이 쓴 사건을 읽는다.
impl Drop for KernelEventRecorder {
    fn drop(&mut self) {
        drop(self.batches.take());
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::Receiver;

    use super::*;
    use crate::domain::kernel_event::KernelEvent;

    /// 처음 쓰기 한 번은 실패한다.
    #[derive(Default)]
    struct FlakyLog {
        stored: Mutex<Vec<(String, RecordedKernelEvent)>>,
        failed_once: Mutex<bool>,
    }

    impl KernelEventLogPort for FlakyLog {
        fn append_kernel_events(
            &self,
            workspace_dir: &str,
            events: &[RecordedKernelEvent],
        ) -> anyhow::Result<()> {
            let mut failed_once = self.failed_once.lock().expect("flag should lock");
            if !*failed_once {
                *failed_once = true;
                anyhow::bail!("the store is busy");
            }
            let mut stored = self.stored.lock().expect("log should lock");
            stored.extend(
                events
                    .iter()
                    .map(|event| (workspace_dir.to_string(), event.clone())),
            );
            Ok(())
        }

        fn load_kernel_events(
            &self,
            _workspace_dir: &str,
            _kinds: &[&str],
        ) -> anyhow::Result<Vec<KernelEvent>> {
            Ok(Vec::new())
        }
    }

    /// 쓰기 하나마다 시험이 허락할 때까지 기다리는 느린 기록이다.
    struct SlowLog {
        permits: Mutex<Receiver<()>>,
        stored: Mutex<Vec<RecordedKernelEvent>>,
    }

    impl KernelEventLogPort for SlowLog {
        fn append_kernel_events(
            &self,
            _workspace_dir: &str,
            events: &[RecordedKernelEvent],
        ) -> anyhow::Result<()> {
            let _ = self.permits.lock().expect("permits should lock").recv();
            self.stored
                .lock()
                .expect("log should lock")
                .extend_from_slice(events);
            Ok(())
        }

        fn load_kernel_events(
            &self,
            _workspace_dir: &str,
            _kinds: &[&str],
        ) -> anyhow::Result<Vec<KernelEvent>> {
            Ok(Vec::new())
        }
    }

    fn started(turn_id: &str) -> RecordedKernelEvent {
        RecordedKernelEvent {
            sequence: turn_id.len() as i64,
            recorded_at: "now".to_string(),
            event: KernelEvent::TurnStarted {
                thread_id: "thread-1".to_string(),
                turn_id: turn_id.to_string(),
                op_id: None,
            },
        }
    }

    #[test]
    fn dropping_the_recorder_writes_every_later_batch_in_order_past_a_failure() {
        let log = Arc::new(FlakyLog::default());
        let recorder = KernelEventRecorder::start(log.clone(), "/repo".to_string());
        let progress = recorder.progress.clone();
        recorder.record(vec![started("turn-1")]);
        recorder.record(vec![started("turn-2"), started("turn-3")]);
        drop(recorder);
        let stored = log.stored.lock().expect("log should lock");
        assert_eq!(
            stored.as_slice(),
            [
                ("/repo".to_string(), started("turn-2")),
                ("/repo".to_string(), started("turn-3")),
            ]
        );
        // #2300: the lost batch is visible as state, not only as a log line.
        assert_eq!(
            locked(&progress).health,
            KernelRecorderHealth {
                degraded: true,
                failed_events: 1,
                ..KernelRecorderHealth::default()
            }
        );
    }

    #[test]
    fn a_slow_log_saturates_the_bounded_backlog_without_blocking_the_kernel() {
        let (permit, permits) = mpsc::channel();
        let log = Arc::new(SlowLog {
            permits: Mutex::new(permits),
            stored: Mutex::new(Vec::new()),
        });
        let one_batch = serde_json::to_vec(&vec![started("turn-1")]).unwrap().len() as u64;
        // The limit holds two batches. The writer waits on the first batch.
        let recorder =
            KernelEventRecorder::start_with_limit(log.clone(), "/repo".to_string(), one_batch * 2);
        let progress = recorder.progress.clone();
        recorder.record(vec![started("turn-1")]);
        recorder.record(vec![started("turn-2")]);
        recorder.record(vec![started("turn-3")]);
        assert_eq!(
            recorder.health(),
            KernelRecorderHealth {
                degraded: true,
                saturated: true,
                pending_bytes: one_batch * 2,
                failed_events: 0,
                dropped_events: 1,
            }
        );
        // The writer finishes one batch. A new batch fits again although the backlog is not empty.
        permit.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while recorder.health().pending_bytes > one_batch {
            assert!(
                std::time::Instant::now() < deadline,
                "the writer should finish a batch"
            );
            std::thread::yield_now();
        }
        recorder.record(vec![started("turn-4")]);
        assert_eq!(
            recorder.health(),
            KernelRecorderHealth {
                degraded: true,
                saturated: false,
                pending_bytes: one_batch * 2,
                failed_events: 0,
                dropped_events: 1,
            }
        );
        permit.send(()).unwrap();
        permit.send(()).unwrap();
        drop(recorder);
        assert_eq!(
            log.stored.lock().expect("log should lock").as_slice(),
            [started("turn-1"), started("turn-2"), started("turn-4")]
        );
        // The drained backlog is no longer saturated. The lost batch keeps recovery degraded.
        assert_eq!(
            locked(&progress).health,
            KernelRecorderHealth {
                degraded: true,
                dropped_events: 1,
                ..KernelRecorderHealth::default()
            }
        );
    }

    #[test]
    fn an_effect_waits_for_its_own_batch_and_a_dropped_batch_never_blocks_it() {
        struct NoEffects;
        impl crate::core::runtime::CoreEffectExecutor for NoEffects {
            fn run_effect(
                &self,
                _: crate::core::app::CoreEffect,
            ) -> Option<crate::core::app::CoreInput> {
                None
            }
        }
        let (_inputs, receiver) = crate::core::runtime::core_input_channel();
        let waker = crate::core::runtime::CoreRuntime::new(NoEffects, receiver).input_waker();
        let record = |sequence| {
            vec![RecordedKernelEvent {
                sequence,
                ..started("turn")
            }]
        };
        let wait_for = |recorder: &KernelEventRecorder, sequence| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !recorder.has_finished(sequence, &waker) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "the write should finish"
                );
                std::thread::yield_now();
            }
        };
        let (permit, permits) = mpsc::channel();
        let log = Arc::new(SlowLog {
            permits: Mutex::new(permits),
            stored: Mutex::new(Vec::new()),
        });
        let one_batch = serde_json::to_vec(&record(1)).unwrap().len() as u64;
        let recorder =
            KernelEventRecorder::start_with_limit(log.clone(), "/repo".to_string(), one_batch * 2);
        recorder.record(record(1));
        recorder.record(record(2));
        // The backlog is full: this batch is dropped.
        recorder.record(record(3));
        assert!(!recorder.has_finished(1, &waker));

        permit.send(()).unwrap();
        wait_for(&recorder, 1);
        assert!(!recorder.has_finished(2, &waker));
        assert!(!recorder.has_finished(3, &waker));

        permit.send(()).unwrap();
        wait_for(&recorder, 3);
        assert!(recorder.health().degraded);
        assert_eq!(log.stored.lock().expect("log should lock").len(), 2);
    }
    #[test]
    fn exact_receipts_keep_failed_dropped_and_later_written_batches_distinct() {
        let log = Arc::new(FlakyLog::default());
        let recorder = KernelEventRecorder::start(log, "/repo".into());
        let failed = recorder.record(vec![started("failed")]);
        let written = recorder.record(vec![started("written")]);
        drop(recorder);
        assert_eq!(failed.outcome(), WriteOutcome::Failed);
        assert_eq!(written.outcome(), WriteOutcome::Written);

        let (permit, permits) = mpsc::channel();
        let recorder = KernelEventRecorder::start_with_limit(
            Arc::new(SlowLog {
                permits: Mutex::new(permits),
                stored: Mutex::new(Vec::new()),
            }),
            "/repo".into(),
            1,
        );
        let pending = recorder.record(vec![started("pending")]);
        let dropped = recorder.record(vec![started("dropped")]);
        assert_eq!(pending.outcome(), WriteOutcome::Pending);
        assert_eq!(dropped.outcome(), WriteOutcome::Dropped);
        permit.send(()).unwrap();
        drop(recorder);
        assert_eq!(pending.outcome(), WriteOutcome::Written);
        assert_eq!(dropped.outcome(), WriteOutcome::Dropped);
    }

    #[test]
    fn writer_panic_settles_inflight_and_queued_receipts_without_dispatch_permission() {
        use crate::core::runtime::{
            CoreEffectExecutor, CoreRuntime, MailboxWaitReason, core_input_channel,
        };
        use std::time::Duration;

        struct NoEffects;
        impl CoreEffectExecutor for NoEffects {
            fn run_effect(
                &self,
                _: crate::core::app::CoreEffect,
            ) -> Option<crate::core::app::CoreInput> {
                None
            }
        }
        struct PanicLog {
            entered: mpsc::Sender<()>,
            permit: Mutex<Receiver<()>>,
        }
        impl KernelEventLogPort for PanicLog {
            fn append_kernel_events(
                &self,
                _: &str,
                _: &[RecordedKernelEvent],
            ) -> anyhow::Result<()> {
                self.entered.send(()).unwrap();
                self.permit
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap();
                panic!("injected writer panic");
            }
            fn load_kernel_events(&self, _: &str, _: &[&str]) -> anyhow::Result<Vec<KernelEvent>> {
                Ok(Vec::new())
            }
        }
        let (entered, in_append) = mpsc::channel();
        let (release, permit) = mpsc::channel();
        let recorder = KernelEventRecorder::start(
            Arc::new(PanicLog {
                entered,
                permit: Mutex::new(permit),
            }),
            "/repo".into(),
        );

        let first = recorder.record(vec![started("first")]);
        in_append.recv_timeout(Duration::from_secs(10)).unwrap();
        // The first append cannot unwind yet; the second is actually queued, not a failed send.
        let second = recorder.record(vec![started("second")]);
        let (_first_sender, first_receiver) = core_input_channel();
        let (_second_sender, second_receiver) = core_input_channel();
        let mut first_waiter = CoreRuntime::new(NoEffects, first_receiver);
        let mut second_waiter = CoreRuntime::new(NoEffects, second_receiver);
        let first_waker = first_waiter.input_waker();
        let second_waker = second_waiter.input_waker();
        assert_eq!(first.poll(&first_waker), WriteOutcome::Pending);
        assert_eq!(second.poll(&second_waker), WriteOutcome::Pending);
        // Independent mailboxes prove both receipts wake their own registered waiter.
        release.send(()).unwrap();
        assert!(
            first_waiter
                .wait_pending_input(Duration::from_secs(10))
                .is_none()
        );
        assert_eq!(
            first_waker.last_wait_reason(),
            Some(MailboxWaitReason::Wake)
        );
        assert!(
            second_waiter
                .wait_pending_input(Duration::from_secs(10))
                .is_none()
        );
        assert_eq!(
            second_waker.last_wait_reason(),
            Some(MailboxWaitReason::Wake)
        );
        drop(recorder);
        assert_eq!(first.outcome(), WriteOutcome::WriterStopped);
        assert_eq!(second.outcome(), WriteOutcome::WriterStopped);
    }
}
