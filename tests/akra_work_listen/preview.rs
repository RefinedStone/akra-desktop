//! 맥락이 바뀐 동안 찾은 기록을 미리 보이거나 다음 봇에 넘기지 않는다 (#4786).
use super::*;
use akra_ports::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, StoreResult,
};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

const REQUEST: &str = "결제 저장은 어떻게 하지?";

fn with_order() -> Arc<FakeProjectContext> {
    let other = piece("piece-1", KEYCAP, "주문서를 먼저 저장한다");
    knows(found(&[KEYCAP], vec![other], vec![]))
}

/// 찾으면서 끄면 찾은 글을 미리 보이지도 않는다. 찾았다는 안내를 받고 끄면 그 글을 봇에게 보내지 않는다.
#[test]
fn switching_off_before_or_after_the_preview_keeps_the_records_out_of_the_call() {
    for after_preview in [false, true] {
        setup(|db, bot| {
            let past = with_order();
            if !after_preview {
                past.state.lock().unwrap().after = Some(("find", |s| s.status.enabled = false));
            }
            say(&db, REQUEST);
            *bot.outputs.lock().unwrap() = vec![json!([turn(&[1], "talk")])];
            ListenService::new(db.clone(), bot.clone(), bot.clone())
                .drain(
                    &context(Some(past.clone())),
                    &AtomicBool::new(false),
                    Duration::from_secs(5),
                    || 2,
                    || past.state.lock().unwrap().status.enabled = false,
                )
                .unwrap();
            let (_, notes) = akra(&db);
            assert_eq!(notes.len(), usize::from(after_preview));
            let inputs = bot.inputs.lock().unwrap();
            assert_eq!(inputs.len(), 1);
            assert!(inputs[0].get("records").is_none());
            assert!(!inputs[0].to_string().contains("주문서"));
        });
    }
}

/// 다른 창이 안내를 받고 맥락을 끈 뒤 말을 보낸다. 두 번째 듣기도 같은 장부를 다시 읽는다.
#[test]
fn another_wake_during_the_preview_keeps_both_messages_and_calls_once() {
    setup(|db, bot| {
        let past = with_order();
        let listener = ListenService::new(db.clone(), bot.clone(), bot.clone());
        let ctx = context(Some(past.clone()));
        let wait = Duration::from_secs(5);
        let drain = |notify: &dyn Fn()| {
            listener
                .drain(&ctx, &AtomicBool::new(false), wait, || 2, notify)
                .unwrap();
        };
        let next = "화면도 볼 수 있어?";
        say(&db, REQUEST);
        // 첫 말 1, 찾은 기록 안내 2, 다음 말 3이다.
        *bot.outputs.lock().unwrap() = vec![json!([turn(&[1, 3], "talk")])];
        let (show, preview) = channel();
        let (wake, arrival) = channel();
        let notifications = AtomicUsize::new(0);
        std::thread::scope(|threads| {
            let store = &db;
            threads.spawn(move || {
                preview.recv_timeout(wait).unwrap();
                past.state.lock().unwrap().status.enabled = false;
                say(store, next);
                wake.send(()).unwrap();
                drain(&|| panic!("already answered"));
            });
            drain(&|| {
                if notifications.fetch_add(1, SeqCst) == 0 {
                    show.send(()).unwrap();
                    arrival.recv_timeout(wait).unwrap();
                }
            });
        });
        assert_eq!(notifications.load(SeqCst), 2);
        let (answers, notes) = akra(&db);
        assert_eq!((answers.len(), notes.len()), (1, 1));
        assert_eq!(answers[0].answers, [1, 3]);
        let inputs = bot.inputs.lock().unwrap();
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0]["messages"][0]["text"], REQUEST);
        assert_eq!(inputs[0]["messages"][1]["text"], next);
        assert!(inputs[0].get("records").is_none());
        assert!(!inputs[0].to_string().contains("주문서"));
    });
}

#[derive(Clone, Copy, Debug)]
enum Change {
    None,
    Off,
    Lock,
}

/// 찾았다는 안내를 쓰려고 할 때만 설정이 바뀌고 적기가 실패한다. 다른 읽기와 쓰기는 실제 장부다.
struct FailedPreview {
    db: Arc<SqliteAkraWorkStore>,
    past: Arc<FakeProjectContext>,
    change: Change,
    failed: AtomicUsize,
}

impl AkraWorkStorePort for FailedPreview {
    fn say(&self, said: &Said) -> StoreResult<u64> {
        if said.answers.is_empty() && !said.read_pieces.is_empty() {
            self.failed.fetch_add(1, SeqCst);
            let mut state = self.past.state.lock().unwrap();
            match self.change {
                Change::None => (),
                Change::Off => state.status.enabled = false,
                Change::Lock => {
                    state.listed.projects[1].project.locked = true;
                    state.found = FindResponse {
                        has_locked: true,
                        ..Default::default()
                    };
                }
            }
            return Err(AkraWorkStoreError::Storage(anyhow::anyhow!(
                "preview failed"
            )));
        }
        self.db.say(said)
    }

    fn said(&self, after: u64) -> StoreResult<Vec<Said>> {
        self.db.said(after)
    }
    fn works(&self) -> StoreResult<Vec<Work>> {
        self.db.works()
    }
    fn work(&self, id: &str) -> StoreResult<Option<Work>> {
        self.db.work(id)
    }
    fn attempts(&self, work_id: Option<&str>) -> StoreResult<Vec<Attempt>> {
        self.db.attempts(work_id)
    }
    fn receipts(&self, work_id: &str) -> StoreResult<Vec<Receipt>> {
        self.db.receipts(work_id)
    }
    fn save(&self, work: &mut Work, change: WorkChange<'_>) -> StoreResult<()> {
        self.db.save(work, change)
    }
    fn save_and_say(&self, work: &mut Work, attempts: &[Attempt], said: &Said) -> StoreResult<u64> {
        self.db.save_and_say(work, attempts, said)
    }
}

#[test]
fn a_failed_preview_also_rechecks_the_sources_before_the_call() {
    for change in [Change::Lock, Change::Off, Change::None] {
        setup(|db, bot| {
            let past = with_order();
            let ledger = Arc::new(FailedPreview {
                db: db.clone(),
                past: past.clone(),
                change,
                failed: AtomicUsize::new(0),
            });
            say(&db, REQUEST);
            // 실제로 보낸 입력에 맞는 형태로 한 번만 대답한다.
            let hearing = bot.clone();
            *bot.during.lock().unwrap() = Some(Box::new(move || {
                let records = hearing.inputs.lock().unwrap()[0].get("records").is_some();
                let answer = if records {
                    told(&[1], "talk", &[], "", json!([]))
                } else {
                    turn(&[1], "talk")
                };
                hearing.outputs.lock().unwrap().push(json!([answer]));
            }));
            let notifications = AtomicUsize::new(0);
            ListenService::new(ledger.clone(), bot.clone(), bot.clone())
                .drain(
                    &context(Some(past)),
                    &AtomicBool::new(false),
                    Duration::from_secs(5),
                    || 2,
                    || {
                        notifications.fetch_add(1, SeqCst);
                    },
                )
                .unwrap();
            assert_eq!(ledger.failed.load(SeqCst), 1);
            assert_eq!(notifications.load(SeqCst), 1);
            let (answers, notes) = akra(&db);
            assert!(notes.is_empty());
            assert_eq!(answers.len(), 1);
            assert_eq!(answers[0].answers, [1]);
            let inputs = bot.inputs.lock().unwrap();
            assert_eq!(inputs.len(), 1);
            assert_eq!(inputs[0]["messages"][0]["text"], REQUEST);
            assert_eq!(
                inputs[0].get("records").is_none(),
                matches!(change, Change::Off)
            );
            assert_eq!(
                inputs[0].to_string().contains("주문서"),
                matches!(change, Change::None),
                "{change:?}"
            );
        });
    }
}
