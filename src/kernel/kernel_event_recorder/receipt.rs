//! A receipt belongs to one append attempt, never to a later sequence high-water mark.
use std::sync::{Arc, Mutex};

use crate::core::runtime::CoreInputWaker;

use super::locked;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WriteOutcome {
    Pending,
    Written,
    Failed,
    Dropped,
    WriterStopped,
}

#[derive(Clone)]
pub(crate) struct WriteReceipt(Arc<Mutex<ReceiptState>>);

struct ReceiptState {
    outcome: WriteOutcome,
    waiting: Option<CoreInputWaker>,
}

impl WriteReceipt {
    pub(super) fn new(outcome: WriteOutcome) -> Self {
        Self(Arc::new(Mutex::new(ReceiptState {
            outcome,
            waiting: None,
        })))
    }

    pub(crate) fn outcome(&self) -> WriteOutcome {
        locked(&self.0).outcome
    }

    pub(crate) fn poll(&self, waker: &CoreInputWaker) -> WriteOutcome {
        let mut state = locked(&self.0);
        if state.outcome == WriteOutcome::Pending {
            state.waiting = Some(waker.clone());
        }
        state.outcome
    }

    fn finish(&self, outcome: WriteOutcome) {
        let waiting = {
            let mut state = locked(&self.0);
            if state.outcome != WriteOutcome::Pending {
                return;
            }
            state.outcome = outcome;
            state.waiting.take()
        };
        if let Some(waker) = waiting {
            waker.wake();
        }
    }
}

/// Dropping a queued/in-flight attempt during writer unwind fails closed and wakes its waiter.
pub(super) struct WriteAttempt(pub(super) WriteReceipt);

impl WriteAttempt {
    pub(super) fn finish(self, outcome: WriteOutcome) {
        self.0.finish(outcome);
    }
}

impl Drop for WriteAttempt {
    fn drop(&mut self) {
        self.0.finish(WriteOutcome::WriterStopped);
    }
}

#[derive(Clone, Default)]
pub(crate) struct WriteBarrier(pub(crate) Vec<WriteReceipt>);

impl WriteBarrier {
    pub(in crate::kernel) fn failed() -> Self {
        Self(vec![WriteReceipt::new(WriteOutcome::Failed)])
    }

    pub(crate) fn poll(&self, waker: &CoreInputWaker) -> WriteOutcome {
        let mut result = WriteOutcome::Written;
        for receipt in &self.0 {
            match receipt.poll(waker) {
                WriteOutcome::Written => {}
                WriteOutcome::Pending => result = WriteOutcome::Pending,
                failure => return failure,
            }
        }
        result
    }
}
