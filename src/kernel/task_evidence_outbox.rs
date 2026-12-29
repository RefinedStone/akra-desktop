//! live와 command-only 커널이 같은 sequence 공간에서 증거 outbox를 전달한다.
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::application::service::task_evidence::TaskEvidenceService;
use crate::domain::kernel_event::KernelEvent;
use crate::kernel::native_client_runtime::feature::KernelFeature;
use crate::kernel::native_client_runtime::journal::KernelJournal;

pub(crate) const TASK_EVIDENCE_OUTBOX_BATCH: usize = 64;

/// live 커널이 증거 outbox 를 전달한다. 남은 사실이 없으면 저장소를 읽지 않는다.
pub(crate) struct TaskEvidenceFeature {
    service: Arc<TaskEvidenceService>,
    drain_at: Option<Instant>,
}

impl TaskEvidenceFeature {
    pub(crate) fn new(service: Arc<TaskEvidenceService>) -> Self {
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
        if !journal.is_attached() {
            self.drain_at = None;
            return;
        }
        if !journal.is_caught_up() {
            self.drain_at = now.checked_add(Duration::from_secs(1));
            return;
        }
        let result = drain(&self.service, journal);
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
pub(crate) struct TaskEvidenceOutboxDrain {
    pub retry: bool,
    pub more: bool,
}

pub(crate) fn drain(
    service: &TaskEvidenceService,
    journal: &mut KernelJournal,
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
            journal.commit_fact(KernelEvent::task_evidence(&event))?;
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
