//! live와 command-only 커널이 같은 sequence 공간에서 증거 outbox를 전달한다.
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::application::port::outbound::kernel_event_log_port::KernelEventLogPort;
use crate::application::service::task_evidence::TaskEvidenceService;
use crate::composition::native_client_runtime::feature::KernelFeature;
use crate::composition::native_client_runtime::journal::KernelJournal;
use crate::domain::kernel_event::{KernelEvent, RecordedKernelEvent};

pub(super) const TASK_EVIDENCE_OUTBOX_BATCH: usize = 64;

/// live 커널이 증거 outbox 를 전달한다. 남은 사실이 없으면 저장소를 읽지 않는다.
pub(in crate::composition) struct TaskEvidenceFeature {
    service: Arc<TaskEvidenceService>,
    drain_at: Option<Instant>,
}

impl TaskEvidenceFeature {
    pub(in crate::composition) fn new(service: Arc<TaskEvidenceService>) -> Self {
        Self {
            service,
            drain_at: None,
        }
    }
}

impl KernelFeature for TaskEvidenceFeature {
    fn name(&self) -> &'static str {
        "task_evidence"
    }

    fn catch_up(&mut self, now: Instant, journal: &mut KernelJournal) {
        // 이 메서드와 recorder enqueue는 같은 kernel thread가 호출한다. 이 검사부터 직접 append까지
        // 앞선 sequence의 새 enqueue는 없다. 기존 writer를 기다리거나 별도 스레드를 만들지 않는다.
        let caught_up = journal.is_caught_up();
        let Some((log, workspace, last_sequence)) = journal.direct_append() else {
            self.drain_at = None;
            return;
        };
        if !caught_up {
            self.drain_at = now.checked_add(Duration::from_secs(1));
            return;
        }
        let result = drain(&self.service, log, workspace, last_sequence);
        journal.publish(result.records);
        self.drain_at = if result.retry {
            tracing::warn!("task evidence remains in the durable outbox");
            now.checked_add(Duration::from_secs(1))
        } else if result.more {
            Some(now)
        } else {
            None
        };
    }

    fn run(&mut self, now: Instant, journal: &mut KernelJournal) -> bool {
        if self.drain_at.is_some_and(|deadline| deadline <= now) {
            self.catch_up(now, journal);
        }
        false
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.drain_at
    }

    fn has_pending(&self) -> bool {
        self.drain_at.is_some()
    }
}

#[derive(Default)]
pub(super) struct TaskEvidenceOutboxDrain {
    /// append가 확정된 새 사건만 공개한다. ACK 실패 시에도 다음 재시도에서 다시 공개하지 않는다.
    pub records: Vec<RecordedKernelEvent>,
    pub retry: bool,
    pub more: bool,
}

pub(super) fn drain(
    service: &TaskEvidenceService,
    log: &dyn KernelEventLogPort,
    workspace: &str,
    last_sequence: &mut i64,
) -> TaskEvidenceOutboxDrain {
    let mut result = TaskEvidenceOutboxDrain::default();
    let pending = match service.pending_events(TASK_EVIDENCE_OUTBOX_BATCH) {
        Ok(pending) => pending,
        Err(_) => {
            result.retry = true;
            return result;
        }
    };
    let full_page = pending.len() >= TASK_EVIDENCE_OUTBOX_BATCH;
    for event in pending.into_iter().take(TASK_EVIDENCE_OUTBOX_BATCH) {
        let attempt = (|| -> anyhow::Result<()> {
            event.validate()?;
            let record_event = KernelEvent::task_evidence(&event);
            if !log.has_task_evidence_event(workspace, &record_event)? {
                let sequence = last_sequence
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("kernel event sequence exhausted"))?;
                // 실패한 sequence는 재사용하지 않는다. 다른 커널 기록과 같은 allocator다.
                *last_sequence = sequence;
                let record = RecordedKernelEvent {
                    sequence,
                    recorded_at: chrono::Utc::now()
                        .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
                    event: record_event,
                };
                log.append_kernel_events(workspace, std::slice::from_ref(&record))?;
                result.records.push(record);
            }
            service.acknowledge_event(event.event_id())?;
            Ok(())
        })();
        if attempt.is_err() {
            result.retry = true;
            return result;
        }
    }
    result.more = full_page;
    result
}

#[cfg(test)]
pub(crate) mod tests;
