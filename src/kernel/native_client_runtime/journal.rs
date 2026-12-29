//! 커널의 판단 사건 기록이다 (plan 19 Q3, #3932). 번호 매기기, 저장, 방금 낸 기록, 클라이언트에 보낼 기록을 한 곳에서
//! 가진다. 커널 본체와 커널 기능(`KernelFeature`)이 같은 객체에 쓰므로 sequence 를 정하는 곳은 하나이다.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use crate::application::port::outbound::kernel_event_log_port::KernelEventLogPort;
use crate::core::runtime::CoreInputWaker;
use crate::domain::kernel_event::{
    KernelEvent, KernelEventPage, KernelEventStream, MAX_KERNEL_EVENT_PAGE, OperationStatus,
    RecordedKernelEvent,
};
use crate::kernel::kernel_event_recorder::{
    KernelEventRecorder, WriteBarrier, WriteOutcome, WriteReceipt,
};

/// 조회가 저장소 뒤에 잇는 최근 기록의 수이다. 기록기는 바이트 한도라서 이보다 많은 사건이 대기할 수 있다.
const RECENT_RECORDS: usize = 2048;

/// 저장소 커널만 저장소를 붙인다. 붙이지 않은 기록은 사건을 버린다.
#[derive(Default)]
pub(crate) struct KernelJournal {
    store: Option<JournalStore>,
    // 마지막으로 정한 sequence 이다 (plan 19 Q3-3b). 저장소 커널은 잠금으로 하나뿐이라 커널이 정한다.
    last_sequence: i64,
    // 클라이언트에 아직 보내지 않은 기록이다 (plan 19 Q3-3b). 커널 호스트가 꺼내 `recorded` 이벤트로 보낸다.
    published: Vec<RecordedKernelEvent>,
    /*
     * 방금 낸 기록이다 (plan 18 K4-4). 기록기는 따로 쓰므로 방금 낸 사건은 아직 저장소에 없을 수 있다. 조회는
     * 저장소에서 읽은 기록 뒤에 이 값을 잇는다. 그래서 명령의 답을 받자마자 조회해도 그 명령이 보인다.
     */
    recent: VecDeque<RecordedKernelEvent>,
    last_write: WriteBarrier,
    command_writes: HashMap<i64, WriteReceipt>,
}

struct JournalStore {
    log: Arc<dyn KernelEventLogPort>,
    workspace_dir: String,
    recorder: KernelEventRecorder,
    /// 기록을 붙인 이 커널 실행의 cursor 범위이다 (#3738).
    stream: KernelEventStream,
}

impl KernelJournal {
    /// `last_sequence` 는 저장된 기록의 끝이다. 새 기록은 그 뒤의 번호를 받는다.
    pub(in crate::kernel) fn attach(
        &mut self,
        log: Arc<dyn KernelEventLogPort>,
        workspace_dir: &str,
        last_sequence: i64,
    ) {
        self.last_sequence = last_sequence;
        self.store = Some(JournalStore {
            recorder: KernelEventRecorder::start(log.clone(), workspace_dir.to_string()),
            log,
            workspace_dir: workspace_dir.to_string(),
            stream: KernelEventStream {
                id: format!("{:032x}", rand::random::<u128>()),
                base: last_sequence,
            },
        });
    }

    #[cfg(test)]
    pub(super) fn set_pending_limit_for_test(&mut self, limit: u64) {
        self.store
            .as_mut()
            .unwrap()
            .recorder
            .set_pending_limit_for_test(limit);
    }

    #[cfg(test)]
    pub(super) fn command_receipts_for_test(&self) -> usize {
        self.command_writes.len()
    }

    pub(super) fn is_attached(&self) -> bool {
        self.store.is_some()
    }

    /// 붙인 저장소와 그 작업 공간이다.
    pub(in crate::kernel) fn log(&self) -> Option<(&Arc<dyn KernelEventLogPort>, &str)> {
        self.store
            .as_ref()
            .map(|store| (&store.log, store.workspace_dir.as_str()))
    }

    pub(super) fn last_sequence(&self) -> i64 {
        self.last_sequence
    }

    pub(super) fn recent(&self) -> &VecDeque<RecordedKernelEvent> {
        &self.recent
    }

    /// 사건에 번호를 붙여 기록기에 넘기고, 클라이언트에 보낼 자리에 둔다. 기록기는 따로 쓴다.
    pub(crate) fn record(&mut self, events: Vec<KernelEvent>) {
        if self.store.is_none() || events.is_empty() {
            return;
        }
        let recorded_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
        let records: Vec<_> = events
            .into_iter()
            .map(|event| {
                self.last_sequence += 1;
                RecordedKernelEvent {
                    sequence: self.last_sequence,
                    recorded_at: recorded_at.clone(),
                    event,
                }
            })
            .collect();
        if let Some(store) = &self.store {
            // A submit also depends on its command identity, not just its own settlement.
            // Successful command receipts can be forgotten; active barriers own their clones.
            self.command_writes
                .retain(|_, receipt| receipt.outcome() != WriteOutcome::Written);
            let receipt = store.recorder.record(records.clone());
            for record in &records {
                match record.event {
                    KernelEvent::CommandReceived {
                        op_id, ref command, ..
                    } if command
                        == crate::domain::kernel_spec::KernelCommandKind::SubmitPrompt.name()
                        || command
                            == crate::domain::kernel_spec::KernelCommandKind::SteerTurn.name() =>
                    {
                        self.command_writes.insert(op_id, receipt.clone());
                    }
                    KernelEvent::CommandCompleted { op_id, .. }
                    | KernelEvent::CommandRejected { op_id, .. }
                    | KernelEvent::TurnEnded {
                        op_id: Some(op_id), ..
                    } => {
                        self.command_writes.remove(&op_id);
                    }
                    _ => {}
                }
            }
            self.last_write = WriteBarrier(vec![receipt]);
        }
        self.publish(records);
    }

    /// Exact append receipts required by the effects emitted in this dispatch.
    pub(super) fn effect_barrier(&self, recorded: bool, op_id: Option<i64>) -> WriteBarrier {
        let mut barrier = if recorded {
            self.last_write.clone()
        } else {
            WriteBarrier::default()
        };
        if let Some(receipt) = op_id.and_then(|id| self.command_writes.get(&id)) {
            barrier.0.push(receipt.clone());
        }
        barrier
    }

    /*
     * 사건 하나를 바로 저장한다. 돌아오면 저장되어 있다. outbox 사실은 저장된 뒤에만 ack 하므로 이 길을 쓴다. 앞선
     * sequence 가 뒤늦게 저장되면 안 되므로, 부르는 쪽이 먼저 `is_caught_up` 을 본다. 실패한 번호는 다시 쓰지 않는다.
     */
    pub(super) fn append_now(&mut self, event: KernelEvent) -> anyhow::Result<()> {
        let store = self
            .store
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("the kernel event log is not attached"))?;
        self.last_sequence = self
            .last_sequence
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("kernel event sequence exhausted"))?;
        let record = RecordedKernelEvent {
            sequence: self.last_sequence,
            recorded_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
            event,
        };
        store
            .log
            .append_kernel_events(&store.workspace_dir, std::slice::from_ref(&record))?;
        self.publish(vec![record]);
        Ok(())
    }

    /// 다른 함수가 직접 저장할 때 쓰는 저장소, 작업 공간, 마지막 번호이다. 그 함수는 번호를 올리며 저장하고, 부르는
    /// 쪽은 저장된 기록을 `publish` 에 넘긴다.
    pub(in crate::kernel) fn direct_append(
        &mut self,
    ) -> Option<(&dyn KernelEventLogPort, &str, &mut i64)> {
        let store = self.store.as_ref()?;
        Some((
            store.log.as_ref(),
            &store.workspace_dir,
            &mut self.last_sequence,
        ))
    }

    /// 기록기가 받은 사건을 모두 썼다. 기다리지 않는다.
    pub(in crate::kernel) fn is_caught_up(&self) -> bool {
        self.store
            .as_ref()
            .is_none_or(|store| store.recorder.is_caught_up())
    }

    /// `sequence` 까지 쓰기가 끝났다 (#3934). 아직이면 끝날 때 `waker` 를 깨운다. 저장소가 없으면 기다릴 것이 없다.
    pub(super) fn has_written(&self, sequence: i64, waker: &CoreInputWaker) -> bool {
        self.store
            .as_ref()
            .is_none_or(|store| store.recorder.has_finished(sequence, Some(waker)))
    }

    /// 저장했거나 기록기에 넘긴 기록을 조회와 클라이언트에 보이게 한다.
    pub(in crate::kernel) fn publish(&mut self, records: Vec<RecordedKernelEvent>) {
        self.recent.extend(records.iter().cloned());
        while self.recent.len() > RECENT_RECORDS {
            self.recent.pop_front();
        }
        self.published.extend(records);
    }

    pub(in crate::kernel) fn take_published(&mut self) -> Vec<RecordedKernelEvent> {
        std::mem::take(&mut self.published)
    }

    /*
     * `after` 뒤의 판단 사건을 읽는다 (plan 19 Q3-3). 저장소가 없으면 빈 쪽을 돌려준다.
     * 방금 발행한 사건은 기록기보다 먼저 보일 수 있으므로 연산 조회와 같은 최근 기록을 합친다.
     */
    pub(super) fn history(&self, after: i64, limit: usize) -> anyhow::Result<KernelEventPage> {
        let Some(store) = &self.store else {
            return Ok(KernelEventPage {
                records: Vec::new(),
                next_after: after,
                recorder: None,
                stream: None,
            });
        };
        let limit = limit.clamp(1, MAX_KERNEL_EVENT_PAGE);
        // Snapshot progress before both reads. Finishing a write after the page was
        // read does not mean the page includes it. A finished gap (e.g. a failed
        // append) cannot be filled by waiting for a later batch.
        let recent_after = self.recent.front().map_or(0, |record| record.sequence - 1);
        let pending_prefix = (after < recent_after
            && !store.recorder.has_finished(recent_after, None))
        .then(|| store.recorder.health());
        let stored_end = store.log.last_kernel_event_sequence(&store.workspace_dir)?;
        let mut page = store
            .log
            .load_kernel_events_after(&store.workspace_dir, after, limit)?;
        // Keep the store's cursor, including skipped unknown rows. A reader short
        // of a still-pending prefix must retry here instead of jumping to recent.
        if page.next_after >= stored_end
            && (pending_prefix.is_none() || page.next_after >= recent_after)
        {
            for record in &self.recent {
                if page.records.len() == limit {
                    break;
                }
                if record.sequence > page.next_after {
                    page.next_after = record.sequence;
                    page.records.push(record.clone());
                }
            }
        }
        // An empty retry page must still explain the delay if the writer just drained.
        page.recorder = pending_prefix
            .filter(|_| page.next_after == after)
            .or_else(|| Some(store.recorder.health()));
        page.stream = Some(store.stream.clone());
        Ok(page)
    }

    /*
     * 연산 하나의 상태와 기록을 읽는다 (plan 18 K4-4). 상태는 저장하지 않고 그 연산의 기록에서 계산한다. 저장소가
     * 없으면 `unknown` 을 답한다.
     *
     * shortcut: 연산 id 뒤의 기록을 모두 읽어 거른다 (보존 한도는 10,000개, 한 쪽은 500개). 연산 조회가 잦아지면
     * 저장소에 연산 id 로 읽는 조회를 더한다.
     */
    pub(super) fn operation(&self, op_id: i64) -> anyhow::Result<OperationStatus> {
        // 연산 id 는 기록의 sequence 이고 1 부터이다. 그보다 작은 값은 기록을 읽지 않고 답한다.
        if op_id < 1 {
            return Ok(OperationStatus::from_records(op_id, Vec::new()));
        }
        let mut records = Vec::new();
        if let Some(store) = &self.store {
            let mut after = op_id - 1;
            loop {
                let page = store.log.load_kernel_events_after(
                    &store.workspace_dir,
                    after,
                    MAX_KERNEL_EVENT_PAGE,
                )?;
                let read_to_the_end = page.next_after == after;
                after = page.next_after;
                records.extend(page.records);
                if read_to_the_end {
                    break;
                }
            }
        }
        let stored_to = records.last().map_or(op_id - 1, |record| record.sequence);
        records.extend(
            self.recent
                .iter()
                .filter(|record| record.sequence > stored_to)
                .cloned(),
        );
        Ok(OperationStatus::from_records(op_id, records))
    }
}
