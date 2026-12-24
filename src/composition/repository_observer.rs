//! 작업 공간의 git 상태를 전용 스레드에서 주기적으로 읽는다 (plan 20 §4.1). 커널 스레드는 git 을 기다리지 않는다.
//! 커널은 주기마다 마지막으로 읽은 상태만 본다. 읽기가 실패하면 지난 상태를 그대로 둔다.

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::application::port::outbound::repository_state_port::RepositoryStatePort;
use crate::composition::core_effect_worker::spawn_worker_with_panic_fallback;
use crate::composition::native_client_runtime::feature::KernelFeature;
use crate::composition::native_client_runtime::journal::KernelJournal;
use crate::domain::kernel_event::{REPOSITORY_KINDS, RepositoryState, last_repository_state};

/// 커널 호스트가 한가할 때 깨는 간격과 같다. 더 자주 읽어도 커널이 보지 않는다.
const OBSERVATION_INTERVAL: Duration = Duration::from_secs(30);

/*
 * 관찰한 상태가 지난 기록과 다르면 사건을 남기는 커널 기능이다. 기록이 없는 커널은 관찰하지 않는다. 기록의 마지막
 * 상태에서 시작하므로 커널이 꺼진 동안의 변화도 사건 하나가 된다. 그 기록을 읽지 못하면 첫 관찰로 시작한다.
 */
pub(in crate::composition) struct RepositoryObservation {
    port: Arc<dyn RepositoryStatePort>,
    observer: Option<RepositoryObserver>,
    recorded: Option<RepositoryState>,
}

impl RepositoryObservation {
    pub(in crate::composition) fn new(port: Arc<dyn RepositoryStatePort>) -> Self {
        Self {
            port,
            observer: None,
            recorded: None,
        }
    }

    /// 같은 상태는 기록하지 않는다.
    fn record(&mut self, current: RepositoryState, journal: &mut KernelJournal) {
        if let Some(event) = current.change_from(self.recorded.as_ref()) {
            self.recorded = Some(current);
            journal.record(vec![event]);
        }
    }
}

impl KernelFeature for RepositoryObservation {
    fn name(&self) -> &'static str {
        "repository_observation"
    }

    fn catch_up(&mut self, _now: Instant, journal: &mut KernelJournal) {
        if self.observer.is_some() {
            return;
        }
        let Some((log, workspace_dir)) = journal.log() else {
            return;
        };
        self.recorded = log
            .load_kernel_events(workspace_dir, &REPOSITORY_KINDS)
            .ok()
            .and_then(last_repository_state);
        self.observer = Some(RepositoryObserver::start(
            self.port.clone(),
            workspace_dir.to_string(),
        ));
    }

    fn run(&mut self, _now: Instant, journal: &mut KernelJournal) -> bool {
        if let Some(current) = self.observer.as_ref().and_then(RepositoryObserver::latest) {
            self.record(current, journal);
        }
        false
    }
}

struct RepositoryObserver {
    latest: Arc<Mutex<Option<RepositoryState>>>,
    // 버리면 관찰 스레드가 다음 대기에서 끝난다. 읽는 중인 git 을 기다리지 않는다.
    _stop: Sender<()>,
}

impl RepositoryObserver {
    fn start(port: Arc<dyn RepositoryStatePort>, workspace_dir: String) -> Self {
        Self::start_with_interval(port, workspace_dir, OBSERVATION_INTERVAL)
    }

    fn start_with_interval(
        port: Arc<dyn RepositoryStatePort>,
        workspace_dir: String,
        interval: Duration,
    ) -> Self {
        let latest = Arc::new(Mutex::new(None));
        let (stop, stopped) = mpsc::channel::<()>();
        let seen = latest.clone();
        // 스레드를 기다리지 않으므로 handle 을 버린다.
        let _ = spawn_worker_with_panic_fallback(
            move || {
                loop {
                    match port.repository_state(&workspace_dir) {
                        Ok(Some(state)) => {
                            *seen.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
                                Some(state);
                        }
                        // 상태가 없는 폴더는 사건을 내지 않는다.
                        Ok(None) => {}
                        Err(error) => tracing::warn!(
                            error_chars = error.to_string().chars().count(),
                            "repository state read failed"
                        ),
                    }
                    if stopped.recv_timeout(interval) != Err(RecvTimeoutError::Timeout) {
                        return;
                    }
                }
            },
            || tracing::warn!("repository observer stopped after a panic"),
        );
        Self {
            latest,
            _stop: stop,
        }
    }

    /// 마지막으로 읽은 상태이다. 아직 읽지 못했으면 `None` 이다.
    fn latest(&self) -> Option<RepositoryState> {
        self.latest
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Each read is held at its entry until the test explicitly releases it.
    /// This prevents a fast observer from skipping the intermediate snapshot
    /// before the test thread has an opportunity to inspect it.
    struct ControlledPort {
        next_read: AtomicUsize,
        read_entered: Sender<usize>,
        allow_read: Mutex<mpsc::Receiver<()>>,
        exited: Sender<()>,
    }

    impl RepositoryStatePort for ControlledPort {
        fn repository_state(
            &self,
            _workspace_dir: &str,
        ) -> anyhow::Result<Option<RepositoryState>> {
            let read = self.next_read.fetch_add(1, Ordering::SeqCst);
            self.read_entered
                .send(read)
                .expect("test read entry receiver");
            self.allow_read
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .expect("test must release each observer read");
            if read == 1 {
                anyhow::bail!("git is busy")
            }
            Ok(Some(RepositoryState {
                head: format!("commit-{read}"),
                branch: None,
            }))
        }
    }

    impl Drop for ControlledPort {
        fn drop(&mut self) {
            let _ = self.exited.send(());
        }
    }

    #[test]
    fn the_observer_keeps_reading_after_a_failed_read_and_stops_when_dropped() {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (allow_tx, allow_rx) = mpsc::channel();
        let (exited_tx, exited_rx) = mpsc::channel();
        let port = Arc::new(ControlledPort {
            next_read: AtomicUsize::new(0),
            read_entered: entered_tx,
            allow_read: Mutex::new(allow_rx),
            exited: exited_tx,
        });

        // Move our only Arc into the worker. ControlledPort::drop then becomes an
        // exact worker-exit acknowledgement, not a timed guess after two sleeps.
        let observer = RepositoryObserver::start_with_interval(
            port,
            "/workspace".to_owned(),
            Duration::from_millis(20),
        );
        let read_started = |expected: usize| {
            assert_eq!(
                entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
                expected,
                "observer read order is controlled by explicit channel releases",
            );
        };

        read_started(0);
        assert!(observer.latest().is_none(), "the first read is held");
        allow_tx.send(()).unwrap();
        read_started(1);
        assert_eq!(observer.latest().unwrap().head, "commit-0");

        // Fail the second read. The previous successful snapshot must survive.
        allow_tx.send(()).unwrap();
        read_started(2);
        assert_eq!(observer.latest().unwrap().head, "commit-0");

        allow_tx.send(()).unwrap();
        read_started(3);
        assert_eq!(observer.latest().unwrap().head, "commit-2");

        // Drop while the fourth read is held; then release it so the worker
        // can reach its stop-channel check and terminate deterministically.
        drop(observer);
        allow_tx.send(()).unwrap();
        exited_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("worker must drop its port after observer shutdown");
        assert!(
            matches!(
                entered_rx.recv_timeout(Duration::from_secs(5)),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ),
            "no additional read may be started after the observer stops",
        );
    }

    #[test]
    fn a_repository_change_is_recorded_once_and_a_restart_continues_from_the_log() {
        use crate::domain::kernel_event::KernelEvent;
        // plan 20 §4.1: the observer thread only reads. This test gives the feature the states directly.
        struct NoRepository;
        impl RepositoryStatePort for NoRepository {
            fn repository_state(&self, _: &str) -> anyhow::Result<Option<RepositoryState>> {
                Ok(None)
            }
        }
        let state = |head: &str| RepositoryState {
            head: head.to_string(),
            branch: Some("main".to_string()),
        };
        let changes = |journal: &mut KernelJournal| {
            journal
                .take_published()
                .into_iter()
                .map(|record| match record.event {
                    KernelEvent::RepositoryChanged {
                        head,
                        previous_head,
                        ..
                    } => (record.sequence, head, previous_head),
                    other => panic!("unexpected record {other:?}"),
                })
                .collect::<Vec<_>>()
        };
        let log = Arc::new(crate::composition::task_evidence_outbox::tests::Log::default());
        let mut journal = KernelJournal::default();
        let mut feature = RepositoryObservation::new(Arc::new(NoRepository));
        feature.catch_up(Instant::now(), &mut journal);
        assert!(
            feature.observer.is_none(),
            "a kernel without a log does not observe"
        );
        journal.attach(log.clone(), "/workspace", 0);
        feature.catch_up(Instant::now(), &mut journal);
        assert!(feature.observer.is_some());
        feature.record(state("a"), &mut journal);
        feature.record(state("a"), &mut journal);
        feature.record(state("b"), &mut journal);
        assert_eq!(
            changes(&mut journal),
            [
                (1, "a".to_string(), None),
                (2, "b".to_string(), Some("a".to_string())),
            ]
        );
        drop((feature, journal));

        // The next kernel starts from the last recorded state. A change made while no kernel ran is one record.
        let mut journal = KernelJournal::default();
        journal.attach(log, "/workspace", 2);
        let mut restarted = RepositoryObservation::new(Arc::new(NoRepository));
        restarted.catch_up(Instant::now(), &mut journal);
        restarted.record(state("b"), &mut journal);
        restarted.record(state("c"), &mut journal);
        assert_eq!(
            changes(&mut journal),
            [(3, "c".to_string(), Some("b".to_string()))]
        );
    }
}
