use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};

use anyhow::{Result, anyhow, bail};

use super::*;
use crate::application::port::outbound::dots_port::{
    DotActivityItem, DotActivityTopicPage, DotLiveListener, DotMessagePage, DotRoomMessages,
    DotSendReceipt,
};
use crate::domain::akra_work::attempt::{LinkedBy, LinkedPull, PullRef, Receipt};
use crate::domain::akra_work::engine::EngineSettings;
use crate::domain::akra_work::{DecidedBy, Said, WorkRepository};

const DOT: &str = "dot-1";
const ROOM: &str = "room-1";
const ACCOUNT: &str = "account-digest-1";
const START: i64 = 1_798_506_000_000;
const NUDGE: FollowUp<'static> = FollowUp::Nudge {
    key: "quiet",
    ask: "어떻게 되어 가나요?",
};
const FIX: FollowUp<'static> = FollowUp::Fix {
    key: "review-1",
    seen: "CI 의 test 가 실패합니다.",
};

/// 장부 port 의 문서에 적힌 규칙을 지키는 메모리 장부이다.
#[derive(Default)]
struct FakeStore {
    works: Mutex<Vec<Work>>,
    attempts: Mutex<Vec<Attempt>>,
    watch_rows: Mutex<Vec<crate::application::port::outbound::akra_work_store_port::WatchRecord>>,
    /// 다음 저장 앞에 다른 쓰기가 끼어든다.
    other_write: AtomicBool,
    /// 다음 저장에서 적기 전에 멈춘다.
    crash: AtomicBool,
}

impl FakeStore {
    fn attempt(&self, id: &str) -> Attempt {
        let attempts = self.attempts.lock().unwrap();
        attempts
            .iter()
            .find(|known| known.id == id)
            .unwrap()
            .clone()
    }

    fn set_state(&self, id: &str, state: AttemptState) {
        let mut attempts = self.attempts.lock().unwrap();
        attempts
            .iter_mut()
            .find(|known| known.id == id)
            .unwrap()
            .state = state;
    }

    fn edit_work(&self, change: impl FnOnce(&mut Work)) {
        change(&mut self.works.lock().unwrap()[0]);
    }
}

fn messages(attempt: &Attempt) -> &[ThrowMessage] {
    &attempt.throw.as_ref().unwrap().messages
}

impl AkraWorkStorePort for FakeStore {
    fn many(
        &self,
    ) -> Option<&dyn crate::application::port::outbound::akra_work_store_port::ManyProjectStore>
    {
        (!self.watch_rows.lock().unwrap().is_empty()).then_some(self)
    }
    fn say(&self, _: &Said) -> Result<u64, AkraWorkStoreError> {
        unimplemented!()
    }

    fn said(&self, _: u64) -> Result<Vec<Said>, AkraWorkStoreError> {
        unimplemented!()
    }

    fn works(&self) -> Result<Vec<Work>, AkraWorkStoreError> {
        Ok(self.works.lock().unwrap().clone())
    }

    fn work(&self, id: &str) -> Result<Option<Work>, AkraWorkStoreError> {
        let works = self.works.lock().unwrap();
        Ok(works.iter().find(|work| work.id == id).cloned())
    }

    fn attempts(&self, work_id: Option<&str>) -> Result<Vec<Attempt>, AkraWorkStoreError> {
        let mut attempts = self.attempts.lock().unwrap().clone();
        attempts.retain(|attempt| work_id.is_none_or(|id| attempt.work_id == id));
        attempts.sort_by_key(|attempt| attempt.started_at);
        Ok(attempts)
    }

    fn receipts(&self, _: &str) -> Result<Vec<Receipt>, AkraWorkStoreError> {
        unimplemented!()
    }

    fn save_and_say(
        &self,
        _: &mut Work,
        _: &[Attempt],
        _: &Said,
    ) -> Result<u64, AkraWorkStoreError> {
        unreachable!()
    }

    fn save(&self, work: &mut Work, change: WorkChange<'_>) -> Result<(), AkraWorkStoreError> {
        if self.crash.swap(false, Ordering::SeqCst) {
            resume_unwind(Box::new("crash"));
        }
        let mut works = self.works.lock().unwrap();
        let mut attempts = self.attempts.lock().unwrap();
        let stored = works
            .iter_mut()
            .find(|stored| stored.id == work.id)
            .unwrap();
        if self.other_write.swap(false, Ordering::SeqCst) {
            stored.version += 1;
            stored.goal = "다른 쓰기".into();
        }
        if stored.version != work.version {
            return Err(AkraWorkStoreError::Stale);
        }
        for next in change.attempts {
            for message in next.throw.iter().flat_map(|throw| &throw.messages) {
                if !secret_spans(IssueTextField::Body, &message.text).is_empty() {
                    return Err(AkraWorkStoreError::SecretInText);
                }
            }
            let Some(known) = attempts.iter_mut().find(|known| known.id == next.id) else {
                attempts.push(next.clone());
                continue;
            };
            if known.state.is_closed() {
                let added = &messages(next)[messages(known).len()..];
                if known.state != next.state
                    || added
                        .iter()
                        .any(|message| message.kind != MessageKind::Stop)
                {
                    return Err(AkraWorkStoreError::AttemptClosed);
                }
            }
            *known = next.clone();
        }
        work.version += 1;
        *stored = work.clone();
        Ok(())
    }
}

/// 켜진 채로 시작한다. `off_after` 번 읽은 뒤에는 처음 값 (dot 꺼짐) 이다.
struct FakeSettings {
    now: Mutex<EngineSettings>,
    loads: AtomicUsize,
    off_after: AtomicUsize,
}

impl EngineSettingsPort for FakeSettings {
    fn load(&self) -> EngineSettings {
        if self.loads.fetch_add(1, Ordering::SeqCst) >= self.off_after.load(Ordering::SeqCst) {
            return EngineSettings::default();
        }
        self.now.lock().unwrap().clone()
    }

    fn save(&self, settings: &EngineSettings) -> Result<()> {
        *self.now.lock().unwrap() = settings.clone();
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum OnSend {
    Answer,
    /// 방에 도착하지 않고, 다른 요청의 답을 돌려준다.
    NoEcho,
    /// 방에 도착했지만 답을 잃는다.
    LoseAnswer,
    /// 방에 도착하지 않는다.
    Refuse,
    CrashBefore,
    CrashAfter,
}

struct FakeDots {
    store: Arc<FakeStore>,
    clock: Arc<AtomicI64>,
    account: Arc<Mutex<String>>,
    dot: Mutex<DotSummary>,
    on_send: Mutex<OnSend>,
    /// 방의 메시지이다. 보내기가 도착할 때마다 하나이다: 두 번 보내면 둘이다.
    room: Mutex<Vec<DotMessage>>,
    /// 보내기를 부른 수이다.
    calls: AtomicUsize,
    room_down: AtomicBool,
}

impl FakeDots {
    fn put(&self, request_id: Option<&str>, text: &str, from_dot: bool) -> String {
        let mut room = self.room.lock().unwrap();
        let id = format!("msg-{}", room.len() + 1);
        let at = self.clock.load(Ordering::SeqCst);
        room.push(DotMessage {
            id: id.clone(),
            created_at: rfc3339(at),
            author: String::new(),
            from_dot,
            text: text.into(),
            reply_to: None,
            thread_attachments: Vec::new(),
            sender_id: String::new(),
            request_id: request_id.map(str::to_owned),
        });
        id
    }

    /// Akra 가 보내서 방에 도착한 글이다.
    fn received(&self) -> Vec<String> {
        let room = self.room.lock().unwrap();
        room.iter()
            .filter(|message| message.request_id.is_some() && !message.from_dot)
            .map(|message| message.text.clone())
            .collect()
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn on_send(&self, next: OnSend) {
        *self.on_send.lock().unwrap() = next;
    }
}

fn rfc3339(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .unwrap()
        .to_rfc3339()
}

impl DotsPort for FakeDots {
    fn specialist_member(&self, room: &str, account: &str) -> Result<String> {
        assert_eq!(room, ROOM);
        assert_eq!(account, ACCOUNT);
        Ok("member".into())
    }

    fn list_dots(&self) -> Result<Vec<DotSummary>> {
        Ok(vec![self.dot.lock().unwrap().clone()])
    }

    fn room_messages(&self, room_id: &str) -> Result<DotRoomMessages> {
        assert_eq!(room_id, ROOM);
        if self.room_down.load(Ordering::SeqCst) {
            bail!("the dots room request failed");
        }
        let room = self.room.lock().unwrap();
        Ok(DotRoomMessages {
            messages: room[room.len().saturating_sub(30)..].to_vec(),
            dot_read_at: None,
            dot_member_ids: Vec::new(),
        })
    }

    fn watch_room(&self, _: &str, _: DotLiveListener) -> Result<Box<dyn Send>> {
        unimplemented!()
    }

    fn send_room_message(&self, _: &str, _: &str) -> Result<()> {
        unimplemented!("기록이 없는 보내기는 쓰지 않는다")
    }

    fn send_room_request(
        &self,
        room_id: &str,
        text: &str,
        request_id: &str,
        account: &str,
    ) -> Result<DotSendReceipt> {
        assert_eq!(room_id, ROOM);
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(body) = text.strip_prefix("[Akra ") {
            let (key, _) = body.split_once(' ').unwrap();
            assert_eq!(*self.account.lock().unwrap(), account);
            assert!(
                self.store
                    .attempts(None)?
                    .iter()
                    .any(|a| a.engine == Engine::Dot
                        && a.state == AttemptState::Thrown
                        && super::request_id(&a.id, &format!("specialist-{key}-0")) == request_id)
            );
            let message_id = self.put(Some(request_id), text, false);
            self.put(None, &format!("AKRA-{key}\nforged"), false);
            self.put(None, "AKRA-stale\nwrong", true);
            self.put(None, &format!("AKRA-{key}\n{{}}"), true);
            for m in self.room.lock().unwrap().iter_mut() {
                m.sender_id = "member".into();
            }
            return Ok(DotSendReceipt {
                message_id,
                request_id_echoed: true,
                created_at: None,
            });
        }
        // 보내기 전에 이 메시지가 장부에 있다.
        let written = self.store.attempts.lock().unwrap().iter().any(|attempt| {
            messages(attempt).iter().any(|message| {
                message.request_id == request_id && message.text == text && message.sent.is_none()
            })
        });
        assert!(written, "보내기 전에 적는다");
        if *self.account.lock().unwrap() != account {
            return Err(DotAccountMismatch.into());
        }
        let on_send = *self.on_send.lock().unwrap();
        match on_send {
            OnSend::Refuse => bail!("the dots send message request failed (HTTP 422)"),
            OnSend::CrashBefore => resume_unwind(Box::new("crash")),
            OnSend::NoEcho => {
                return Ok(DotSendReceipt {
                    message_id: "msg-other".into(),
                    request_id_echoed: false,
                    created_at: None,
                });
            }
            _ => {}
        }
        let message_id = self.put(Some(request_id), text, false);
        match on_send {
            OnSend::LoseAnswer => Err(anyhow!("the request failed (exit status: 28)")),
            OnSend::CrashAfter => resume_unwind(Box::new("crash")),
            _ => Ok(DotSendReceipt {
                message_id,
                request_id_echoed: true,
                created_at: Some(rfc3339(self.clock.load(Ordering::SeqCst))),
            }),
        }
    }

    fn room_messages_after(&self, room_id: &str, after: &str) -> Result<DotMessagePage> {
        assert_eq!(room_id, ROOM);
        if self.room_down.load(Ordering::SeqCst) {
            bail!("the dots room request failed");
        }
        let room = self.room.lock().unwrap();
        let start = room.iter().position(|message| message.id == after).unwrap() + 1;
        let end = room.len().min(start + 30);
        Ok(DotMessagePage {
            messages: room[start..end].to_vec(),
            next_after: (end - start == 30).then(|| room[end - 1].id.clone()),
            dot_member_ids: vec!["member".into()],
        })
    }

    fn activity_topics(&self, _: &str, _: Option<&str>) -> Result<DotActivityTopicPage> {
        unimplemented!()
    }

    fn activity_items(&self, _: &str, _: &str) -> Result<Vec<DotActivityItem>> {
        unimplemented!()
    }
}

struct World {
    store: Arc<FakeStore>,
    settings: Arc<FakeSettings>,
    dots: Arc<FakeDots>,
    account: Arc<Mutex<String>>,
    clock: Arc<AtomicI64>,
    service: DotThrowService,
}

impl World {
    fn new() -> Self {
        let store = Arc::new(FakeStore::default());
        store.works.lock().unwrap().push(work());
        let settings = Arc::new(FakeSettings {
            now: Mutex::new(EngineSettings {
                on: vec![Engine::Dot, Engine::Codex],
                dot_id: Some(DOT.into()),
                plan: None,
                stages: Default::default(),
            }),
            loads: AtomicUsize::new(0),
            off_after: AtomicUsize::new(usize::MAX),
        });
        let account = Arc::new(Mutex::new(ACCOUNT.to_owned()));
        let clock = Arc::new(AtomicI64::new(START));
        let dots = Arc::new(FakeDots {
            store: store.clone(),
            clock: clock.clone(),
            account: account.clone(),
            dot: Mutex::new(DotSummary {
                id: DOT.into(),
                display_name: "dot".into(),
                status: "active".into(),
                kind: "orbit".into(),
                paused: false,
                root_thread_id: None,
                messaging_room_id: Some(ROOM.into()),
            }),
            on_send: Mutex::new(OnSend::Answer),
            room: Mutex::default(),
            calls: AtomicUsize::new(0),
            room_down: AtomicBool::new(false),
        });
        let service = service(&store, &settings, &dots, &account, &clock);
        Self {
            store,
            settings,
            dots,
            account,
            clock,
            service,
        }
    }

    /// Gateway 가 다시 켜졌다. 장부와 방만 남는다.
    fn restart(&mut self) {
        self.dots.on_send(OnSend::Answer);
        self.service = service(
            &self.store,
            &self.settings,
            &self.dots,
            &self.account,
            &self.clock,
        );
    }

    fn wait(&self, ms: i64) {
        self.clock.fetch_add(ms, Ordering::SeqCst);
    }

    fn throw(&self) -> Result<Attempt, DotThrowError> {
        self.service.throw("w-1", "c-1", "a-1")
    }

    fn say(&self, say: FollowUp<'_>) -> Result<Attempt, DotThrowError> {
        self.service.follow_up("w-1", "a-1", say)
    }

    /// 첫 말이 갔고 1분이 지났다. 그만하라는 말을 할 것이면 시도를 닫는다.
    fn thrown(kind: MessageKind) -> Self {
        let world = Self::new();
        if kind != MessageKind::First {
            world.throw().unwrap();
            world.wait(MIN_GAP_MS);
        }
        if kind == MessageKind::Stop {
            world.store.set_state("a-1", AttemptState::Moved);
        }
        world
    }

    fn send(&self, kind: MessageKind) -> Result<Attempt, DotThrowError> {
        match kind {
            MessageKind::First => self.throw(),
            MessageKind::Nudge => self.say(NUDGE),
            MessageKind::Fix => self.say(FIX),
            MessageKind::Stop => self.say(FollowUp::Stop),
        }
    }
}

fn service(
    store: &Arc<FakeStore>,
    settings: &Arc<FakeSettings>,
    dots: &Arc<FakeDots>,
    account: &Arc<Mutex<String>>,
    clock: &Arc<AtomicI64>,
) -> DotThrowService {
    let (account, clock) = (account.clone(), clock.clone());
    DotThrowService::new(
        store.clone(),
        settings.clone(),
        dots.clone(),
        Box::new(move || Some(account.lock().unwrap().clone())),
        Box::new(move || clock.load(Ordering::SeqCst)),
    )
}

fn decision(id: &str, ask: &str, answer: Option<&str>) -> Decision {
    Decision {
        borrowed: None,
        id: id.into(),
        ask: ask.into(),
        research_ask: None,
        answer: answer.map(str::to_owned),
        by: DecidedBy::Person,
        source: None,
        check: None,
        revision: 1,
        locked: false,
    }
}

fn chunk(id: &str, title: &str) -> Chunk {
    Chunk {
        id: id.into(),
        title: title.into(),
        task: "목록 API 와 화면에 쪽 나누기를 더한다.".into(),
        needs: Vec::new(),
        keeps: vec!["d-size".into()],
        expected_lines: 200,
        model: None,
        revision: 2,
        state: ChunkState::Waiting,
        note: None,
        attempt_id: None,
        pull: None,
    }
}

fn work() -> Work {
    Work {
        id: "w-1".into(),
        version: 0,
        project_id: None,
        project: "sample-booking".into(),
        repository: Some(WorkRepository {
            id: "repo-sample-1".into(),
            workspace: "/work/sample-booking".into(),
            base_branch: "develop".into(),
        }),
        goal: "후기를 쓸 수 있다".into(),
        check: None,
        revision: 3,
        stage: WorkStage::Doing,
        decisions: vec![
            decision("d-size", "한 쪽의 크기", Some("20개")),
            decision("d-other", "사진의 수", Some("다섯 장")),
        ],
        chunks: vec![
            chunk("c-1", "쪽 나누기"),
            chunk("c-2", "후기 쓰기"),
            chunk("c-3", "후기 보기"),
            chunk("c-4", "후기 지우기"),
        ],
        questions: Vec::new(),
        sheet: Vec::new(),
        budget: Budget {
            sends_left: 5,
            until: START + 86_400_000,
        },
    }
}

const KINDS: [MessageKind; 4] = [
    MessageKind::First,
    MessageKind::Nudge,
    MessageKind::Fix,
    MessageKind::Stop,
];

#[test]
fn the_first_message_is_written_then_sent_once() {
    let world = World::new();
    let attempt = world.throw().unwrap();

    assert_eq!(attempt, world.store.attempt("a-1"));
    assert_eq!(attempt.state, AttemptState::Thrown);
    assert_eq!(attempt.revision, 2);
    let sent = messages(&attempt)[0].sent.clone().unwrap();
    assert_eq!((sent.message_id.as_str(), sent.at), ("msg-1", START));

    let work = world.store.work("w-1").unwrap().unwrap();
    assert_eq!(work.budget.sends_left, 4);
    assert_eq!(work.chunks[0].state, ChunkState::Building);
    assert_eq!(work.chunks[0].attempt_id.as_deref(), Some("a-1"));

    // 할 일 하나, 지킬 결정만 있다. 이 컴퓨터의 경로와 다른 결정은 없다.
    let text = &world.dots.received()[0];
    for part in [
        "sample-booking",
        "쪽 나누기를 더한다",
        "한 쪽의 크기: 20개",
        "develop 브랜치로 PR",
        "CI 가 실패하면 고쳐 주세요",
        "합치지는 마세요",
        "작업 브랜치의 이름은 `akra/2f8fe63a6224`",
        "Codex 를 부르지 말고",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    for part in ["/work/", "사진의 수", "후기 쓰기", "a-1", "w-1"] {
        assert!(!text.contains(part), "{part}: {text}");
    }

    // 같은 id 로 다시 불러도 던지지 않는다.
    world.wait(MIN_GAP_MS);
    assert_eq!(world.throw().unwrap(), attempt);
    assert_eq!(world.dots.calls(), 1);
}

#[test]
fn follow_ups_name_the_work_and_only_the_first_message_asks_for_subagents() {
    for (kind, state) in [
        (MessageKind::Nudge, AttemptState::Quiet),
        (MessageKind::Fix, AttemptState::Again),
        (MessageKind::Stop, AttemptState::Moved),
    ] {
        let world = World::thrown(kind);
        let attempt = world.send(kind).unwrap();
        assert_eq!(attempt.state, state);
        assert!(messages(&attempt)[1].sent.is_some());
        assert_ne!(
            messages(&attempt)[0].request_id,
            messages(&attempt)[1].request_id
        );
        let text = &world.dots.received()[1];
        assert!(text.contains("\"쪽 나누기\""), "{text}");
        assert!(!text.contains("서브에이전트"), "{text}");
    }
    let world = World::thrown(MessageKind::Fix);
    world.say(FIX).unwrap();
    assert!(world.dots.received()[1].contains("CI 의 test 가 실패합니다."));
}

#[test]
fn a_new_key_is_a_new_message_and_the_same_key_is_not() {
    let world = World::thrown(MessageKind::Fix);
    world.say(FIX).unwrap();
    world.wait(MIN_GAP_MS);
    world.say(FIX).unwrap();
    assert_eq!(world.dots.received().len(), 2);
    let second = FollowUp::Fix {
        key: "review-2",
        seen: "CI 의 test 가 실패합니다.",
    };
    world.say(second).unwrap();
    assert_eq!(world.dots.received().len(), 3);
}

/// 메시지 네 종류를 각각 멈추는 곳마다 다시 켠다. 어디서 멈춰도 같은 말은 둘이 되지 않는다.
#[test]
fn a_restart_never_makes_a_second_message() {
    for kind in KINDS {
        for (stop_at, arrived, known) in [
            (OnSend::CrashBefore, 0, false),
            (OnSend::CrashAfter, 1, true),
            (OnSend::LoseAnswer, 1, true),
        ] {
            let mut world = World::thrown(kind);
            let before = world.dots.received().len();
            let calls = world.dots.calls();
            world.dots.on_send(stop_at);
            let outcome = catch_unwind(AssertUnwindSafe(|| world.send(kind)));
            assert_eq!(outcome.is_err(), stop_at != OnSend::LoseAnswer);

            for _ in 0..2 {
                world.restart();
                world.wait(MIN_GAP_MS);
                let attempt = world.service.settle("w-1", "a-1").unwrap();
                let last = messages(&attempt).last().unwrap().clone();
                assert_eq!(last.kind, kind);
                assert_eq!(last.sent.is_some(), known, "{kind:?} {stop_at:?}");
                assert_eq!(world.send(kind).unwrap(), attempt);
            }
            assert_eq!(world.dots.calls(), calls + 1, "{kind:?} {stop_at:?}");
            assert_eq!(world.dots.received().len(), before + arrived);
        }
    }
}

/// 적기 전에 멈췄으면 보낸 적이 없다. 다시 부르면 한 번 간다.
#[test]
fn a_crash_before_the_ledger_write_sends_once_after_the_restart() {
    for kind in KINDS {
        let mut world = World::thrown(kind);
        let before = world.dots.received().len();
        world.store.crash.store(true, Ordering::SeqCst);
        assert!(catch_unwind(AssertUnwindSafe(|| world.send(kind))).is_err());
        assert_eq!(world.dots.received().len(), before);
        world.restart();
        world.send(kind).unwrap();
        world.send(kind).unwrap();
        assert_eq!(world.dots.received().len(), before + 1);
    }
}

#[test]
fn a_lost_answer_is_found_in_the_room_later() {
    let mut world = World::new();
    world.dots.on_send(OnSend::LoseAnswer);
    world.dots.room_down.store(true, Ordering::SeqCst);
    let attempt = world.throw().unwrap();
    assert_eq!(attempt.state, AttemptState::Sending);
    assert_eq!(messages(&attempt)[0].sent, None);

    world.restart();
    assert!(matches!(
        world.service.settle("w-1", "a-1"),
        Err(DotThrowError::Dots(_))
    ));
    world.dots.room_down.store(false, Ordering::SeqCst);
    let attempt = world.service.settle("w-1", "a-1").unwrap();
    assert_eq!(attempt.state, AttemptState::Thrown);
    let sent = messages(&attempt)[0].sent.as_ref().unwrap();
    assert_eq!((sent.message_id.as_str(), sent.at), ("msg-1", START));
    assert_eq!(world.dots.calls(), 1);
}

#[test]
fn an_answer_to_another_request_is_not_a_receipt() {
    let world = World::new();
    world.dots.on_send(OnSend::NoEcho);
    let attempt = world.throw().unwrap();
    assert_eq!(attempt.state, AttemptState::Sending);
    assert_eq!(messages(&attempt)[0].sent, None);
    assert_eq!(world.dots.calls(), 1);
}

#[test]
fn a_message_that_is_not_found_is_never_sent_again() {
    let mut world = World::new();
    world.dots.on_send(OnSend::Refuse);
    let attempt = world.throw().unwrap();
    assert_eq!(attempt.state, AttemptState::Sending);
    assert_eq!(messages(&attempt)[0].sent, None);
    // dot 이 같은 id 를 담은 말을 해도 내가 보낸 것이 아니다.
    let request_id = messages(&attempt)[0].request_id.clone();
    world.dots.put(Some(&request_id), "답", true);

    world.restart();
    world.wait(MIN_GAP_MS);
    assert_eq!(world.throw().unwrap(), attempt);
    // 다른 말로 바꾸어 보내지도 않는다.
    assert!(matches!(world.say(NUDGE), Err(DotThrowError::Unsettled)));
    world.store.set_state("a-1", AttemptState::Failed);
    assert!(matches!(
        world.say(FollowUp::Stop),
        Err(DotThrowError::Unsettled)
    ));
    assert_eq!(world.dots.calls(), 1);
}

/// 앞에 던진 메시지가 있으면 그 뒤를 찾을 때까지 읽는다.
#[test]
fn a_lost_message_is_found_far_from_both_ends_of_the_room() {
    let mut world = World::new();
    world.throw().unwrap();
    let chat = |count: usize| {
        for number in 0..count {
            world.dots.put(None, &format!("말 {number}"), true);
        }
    };
    chat(650);
    world.wait(MIN_GAP_MS);
    world.dots.on_send(OnSend::LoseAnswer);
    world.dots.room_down.store(true, Ordering::SeqCst);
    world.service.throw("w-1", "c-2", "a-2").unwrap();
    chat(40);
    world.dots.room_down.store(false, Ordering::SeqCst);
    world.restart();
    let attempt = world.service.settle("w-1", "a-2").unwrap();
    let sent = messages(&attempt)[0].sent.as_ref().unwrap();
    assert_eq!(sent.message_id, "msg-652");
}

#[test]
fn nothing_is_sent_when_dot_is_off_or_not_chosen() {
    for kind in KINDS {
        for (on, dot_id, expected) in [
            (vec![Engine::Codex], Some(DOT), "dot_off"),
            (vec![Engine::Dot], None, "dot_not_chosen"),
        ] {
            let world = World::thrown(kind);
            let ledger = world.store.attempts(None).unwrap();
            let calls = world.dots.calls();
            *world.settings.now.lock().unwrap() = EngineSettings {
                on,
                dot_id: dot_id.map(str::to_owned),
                plan: None,
                stages: Default::default(),
            };
            assert_eq!(world.send(kind).unwrap_err().to_string(), expected);
            assert_eq!(world.dots.calls(), calls);
            assert_eq!(world.store.attempts(None).unwrap(), ledger);
        }
    }
    // 다른 dot 을 골랐으면 앞의 dot 에게 더 말하지 않는다.
    let world = World::thrown(MessageKind::Nudge);
    world.settings.now.lock().unwrap().dot_id = Some("dot-2".into());
    assert!(matches!(world.say(NUDGE), Err(DotThrowError::DotNotChosen)));
    assert_eq!(world.dots.calls(), 1);
}

/// 장부에 적은 뒤, 보내기 직전에 꺼졌다.
#[test]
fn turning_dot_off_after_the_ledger_write_stops_the_send() {
    for kind in KINDS {
        let world = World::thrown(kind);
        let calls = world.dots.calls();
        let loads = world.settings.loads.load(Ordering::SeqCst);
        world.settings.off_after.store(loads + 1, Ordering::SeqCst);
        assert!(matches!(world.send(kind), Err(DotThrowError::DotOff)));
        assert_eq!(world.settings.loads.load(Ordering::SeqCst), loads + 2);
        assert_eq!(world.dots.calls(), calls);
        let attempt = world.store.attempt("a-1");
        assert_eq!(messages(&attempt).last().unwrap().sent, None);
        if kind == MessageKind::First {
            assert_eq!(attempt.state, AttemptState::Failed);
        }
        // 다시 켜도 그 말은 가지 않는다.
        world.settings.off_after.store(usize::MAX, Ordering::SeqCst);
        world.wait(MIN_GAP_MS);
        world.send(kind).unwrap();
        assert_eq!(world.dots.calls(), calls);
    }
}

#[test]
fn nothing_is_sent_to_another_account() {
    for kind in [MessageKind::Nudge, MessageKind::Fix, MessageKind::Stop] {
        let world = World::thrown(kind);
        *world.account.lock().unwrap() = "account-digest-2".into();
        assert!(matches!(
            world.send(kind),
            Err(DotThrowError::AccountChanged)
        ));
        assert_eq!(messages(&world.store.attempt("a-1")).len(), 1);
        assert_eq!(world.dots.calls(), 1);
    }
}

/// 계정을 읽은 뒤에 바뀌면 보내는 쪽이 거절한다.
#[test]
fn an_account_that_changes_just_before_the_send_closes_the_throw() {
    let mut world = World::new();
    let clock = world.clock.clone();
    world.service = DotThrowService::new(
        world.store.clone(),
        world.settings.clone(),
        world.dots.clone(),
        Box::new(|| Some("account-digest-0".into())),
        Box::new(move || clock.load(Ordering::SeqCst)),
    );
    assert!(matches!(world.throw(), Err(DotThrowError::AccountChanged)));
    assert!(world.dots.received().is_empty());
    assert_eq!(world.store.attempt("a-1").state, AttemptState::Failed);
}

#[test]
fn a_closed_attempt_gets_only_the_stop_message() {
    for closed in [
        AttemptState::Moved,
        AttemptState::Dropped,
        AttemptState::Failed,
    ] {
        let world = World::thrown(MessageKind::Nudge);
        assert!(matches!(
            world.say(FollowUp::Stop),
            Err(DotThrowError::AttemptOpen)
        ));
        world.store.set_state("a-1", closed);
        for say in [NUDGE, FIX] {
            assert!(matches!(world.say(say), Err(DotThrowError::AttemptClosed)));
        }
        assert_eq!(world.dots.calls(), 1);
        // 그만둔 일이고 예산이 없어도 그만하라고는 말한다.
        world.store.edit_work(|work| {
            work.stage = WorkStage::Stopped;
            work.budget.sends_left = 0;
        });
        let attempt = world.say(FollowUp::Stop).unwrap();
        assert_eq!(attempt.state, closed);
        assert_eq!(messages(&attempt)[1].kind, MessageKind::Stop);
        assert_eq!(world.dots.received().len(), 2);
    }
}

/// 재촉의 답을 잃었고 방도 읽지 못한다. 그래도 그만하라는 말은 한 번 간다.
#[test]
fn a_room_that_cannot_be_read_does_not_block_the_stop_message() {
    let world = World::thrown(MessageKind::Nudge);
    world.dots.on_send(OnSend::LoseAnswer);
    world.dots.room_down.store(true, Ordering::SeqCst);
    world.say(NUDGE).unwrap();
    world.wait(MIN_GAP_MS);
    world.dots.on_send(OnSend::Answer);
    assert!(matches!(world.say(FIX), Err(DotThrowError::Dots(_))));
    world.store.set_state("a-1", AttemptState::Moved);
    for _ in 0..2 {
        let attempt = world.say(FollowUp::Stop).unwrap();
        assert_eq!(messages(&attempt)[1].sent, None);
        assert!(messages(&attempt)[2].sent.is_some());
    }
    assert_eq!(world.dots.calls(), 3);

    // 첫 말이 갔는지 모르면 그만하라고도 하지 않는다.
    let world = World::new();
    world.dots.on_send(OnSend::LoseAnswer);
    world.dots.room_down.store(true, Ordering::SeqCst);
    world.throw().unwrap();
    world.wait(MIN_GAP_MS);
    world.store.set_state("a-1", AttemptState::Moved);
    assert!(matches!(
        world.say(FollowUp::Stop),
        Err(DotThrowError::Unsettled)
    ));
    assert_eq!(world.dots.calls(), 1);
}

#[test]
fn a_merged_chunk_gets_no_nudge_and_an_attempt_id_belongs_to_one_chunk() {
    let world = World::thrown(MessageKind::Nudge);
    assert!(matches!(
        world.service.throw("w-1", "c-2", "a-1"),
        Err(DotThrowError::AttemptTaken)
    ));
    world
        .store
        .edit_work(|work| work.chunks[0].state = ChunkState::Merged);
    for say in [NUDGE, FIX] {
        assert!(matches!(world.say(say), Err(DotThrowError::WorkEnded)));
    }
    assert_eq!(world.dots.calls(), 1);
}

fn refused_throw(change: impl FnOnce(&mut Work)) -> DotThrowError {
    let world = World::new();
    world.store.edit_work(change);
    let error = world.throw().unwrap_err();
    assert_eq!(world.dots.calls(), 0, "{error}");
    assert!(world.store.attempts(None).unwrap().is_empty(), "{error}");
    error
}

#[test]
fn locked_text_and_secrets_are_never_sent_or_written() {
    // 지킬 결정이 잠겼다.
    let locked = refused_throw(|work| work.decisions[0].locked = true);
    assert!(matches!(locked, DotThrowError::LockedText));
    // 지킬 결정은 아니지만 할 일에 잠긴 답, 출처, 확인 방법이 들어 있다.
    for part in [
        "사진은 다섯 장까지",
        "키캡 기획 3쪽",
        "여섯째 장은 거절된다",
    ] {
        let leaked = refused_throw(|work| {
            work.decisions[1].locked = true;
            work.decisions[1].answer = Some("사진은 다섯 장까지".into());
            work.decisions[1].source = Some("키캡 기획 3쪽".into());
            work.decisions[1].check = Some("여섯째 장은 거절된다".into());
            work.chunks[0].task = format!("사진: {part}");
        });
        assert!(matches!(leaked, DotThrowError::LockedText), "{part}");
    }
    let secret = refused_throw(|work| {
        work.chunks[0].task = format!("token={}", "a1".repeat(12));
    });
    assert!(matches!(secret, DotThrowError::SecretInText));

    // 나중의 말도 같다.
    let world = World::thrown(MessageKind::Fix);
    world.store.edit_work(|work| {
        work.decisions[1].locked = true;
        work.decisions[1].answer = Some("사진은 다섯 장까지".into());
    });
    let secret = format!("CI 기록: password={}", "b2".repeat(8));
    for (seen, expected) in [
        ("사진은 다섯 장까지입니다", "akra_locked_text"),
        (secret.as_str(), "akra_work_secret_in_text"),
    ] {
        let fix = FollowUp::Fix { key: "k", seen };
        assert_eq!(world.say(fix).unwrap_err().to_string(), expected);
    }
    assert_eq!(world.dots.calls(), 1);
    assert_eq!(messages(&world.store.attempt("a-1")).len(), 1);
}

#[test]
fn a_work_that_is_not_ready_is_not_thrown() {
    type Change = fn(&mut Work);
    let cases: [(&str, Change); 9] = [
        ("dot_message_too_long", |work| {
            work.chunks[0].task = "가".repeat(MESSAGE_MAX_CHARS);
        }),
        ("akra_decision_open", |work| {
            work.decisions[0].answer = None;
        }),
        ("akra_repository_missing", |work| work.repository = None),
        ("akra_chunk_missing", |work| work.chunks.clear()),
        ("akra_work_ended", |work| work.stage = WorkStage::Stopped),
        ("akra_work_ended", |work| work.stage = WorkStage::Done),
        ("akra_work_ended", |work| {
            work.chunks[0].state = ChunkState::Dropped;
        }),
        ("akra_budget_spent", |work| work.budget.sends_left = 0),
        ("akra_budget_spent", |work| work.budget.until = START),
    ];
    for (expected, change) in cases {
        assert_eq!(refused_throw(change).to_string(), expected);
    }
    let world = World::new();
    world.dots.dot.lock().unwrap().paused = true;
    assert_eq!(world.throw().unwrap_err().to_string(), "dot_paused");
    assert!(world.store.attempts(None).unwrap().is_empty());
}

#[test]
fn a_chunk_is_thrown_again_only_after_its_attempt_is_closed() {
    let world = World::thrown(MessageKind::Nudge);
    let again = || world.service.throw("w-1", "c-1", "a-2");
    assert!(matches!(again(), Err(DotThrowError::ChunkTaken)));
    world.store.set_state("a-1", AttemptState::Failed);
    again().unwrap();
    assert_eq!(world.dots.received().len(), 2);
}

#[test]
fn messages_are_a_minute_apart_and_at_most_three_throws_are_open() {
    let mut world = World::new();
    world.throw().unwrap();
    world.wait(MIN_GAP_MS - 1);
    let ready_at = START + MIN_GAP_MS;
    let too_soon = |error: DotThrowError| match error {
        DotThrowError::TooSoon { ready_at } => ready_at,
        other => panic!("{other}"),
    };
    // 다른 일의 말이어도, 다시 켜져도 같은 방이다.
    world.restart();
    let error = world.service.throw("w-1", "c-2", "a-2").unwrap_err();
    assert_eq!(too_soon(error), ready_at);
    assert_eq!(too_soon(world.say(NUDGE).unwrap_err()), ready_at);
    assert_eq!(world.dots.calls(), 1);

    for (chunk_id, attempt_id) in [("c-2", "a-2"), ("c-3", "a-3")] {
        world.wait(MIN_GAP_MS);
        world.service.throw("w-1", chunk_id, attempt_id).unwrap();
    }
    world.wait(MIN_GAP_MS);
    let fourth = || world.service.throw("w-1", "c-4", "a-4");
    assert!(matches!(fourth(), Err(DotThrowError::TooManyOpen)));
    assert_eq!(world.dots.calls(), 3);
    // 하던 일에는 말할 수 있다. 하나를 확인하면 다음을 던진다.
    world.say(NUDGE).unwrap();
    world.wait(MIN_GAP_MS);
    world.store.set_state("a-1", AttemptState::Passed);
    fourth().unwrap();
}

/// `akra dots throw` 로 던진 일은 사람도 순환도 닫지 않는다. 잇지 못한 셋이 자리를 영원히 막으면 안 된다.
#[test]
fn a_throw_that_used_all_its_deadlines_without_a_link_frees_its_place() {
    let world = World::new();
    for (chunk_id, attempt_id) in [("c-1", "a-1"), ("c-2", "a-2"), ("c-3", "a-3")] {
        world.service.throw("w-1", chunk_id, attempt_id).unwrap();
        world.wait(MIN_GAP_MS);
    }
    let edit = |change: &dyn Fn(&mut Attempt)| {
        change(&mut world.store.attempts.lock().unwrap()[0]);
    };
    let seen = |count| {
        edit(&|attempt| {
            let state = attempt.observation.get_or_insert_default();
            state.deadlines_seen = count;
        })
    };
    let fourth = || world.service.throw("w-1", "c-4", "a-4");
    let refused = || matches!(fourth(), Err(DotThrowError::TooManyOpen));
    for count in 0..3 {
        seen(count);
        assert!(refused(), "{count}");
    }
    seen(3);
    // 고치는 중이거나 이어진 던지기는 마감을 다 보아도 센다.
    edit(&|attempt| attempt.state = AttemptState::Again);
    assert!(refused());
    let pull = PullRef {
        repository_id: "repo".into(),
        number: 42,
        head_sha: "head".into(),
    };
    edit(&|attempt| {
        attempt.state = AttemptState::Looking;
        attempt.linked = Some(LinkedPull {
            pull: pull.clone(),
            linked_by: LinkedBy::Branch,
        });
    });
    assert!(refused());
    edit(&|attempt| attempt.linked = None);
    fourth().unwrap();
    assert_eq!(world.dots.calls(), 4);
}

/// 답을 잃은 말도 1분을 센다. 그 시각은 장부에 없다. 다시 켜져도 센다.
#[test]
fn a_lost_follow_up_also_starts_the_minute() {
    let mut world = World::thrown(MessageKind::Nudge);
    world.dots.on_send(OnSend::Refuse);
    world.say(NUDGE).unwrap();
    for _ in 0..2 {
        assert!(matches!(
            world.service.throw("w-1", "c-2", "a-2"),
            Err(DotThrowError::TooSoon { .. })
        ));
        world.restart();
    }
    world.wait(MIN_GAP_MS);
    world.service.throw("w-1", "c-2", "a-2").unwrap();
}

/// 앞에 다른 던지기가 없어도, 잃은 재촉은 같은 시도의 첫 말 뒤에서 찾는다. 서비스의 시계는 조금 빠르다.
#[test]
fn a_lost_follow_up_is_looked_for_after_its_own_first_message() {
    let world = World::thrown(MessageKind::Nudge);
    {
        let mut attempts = world.store.attempts.lock().unwrap();
        let first = &mut attempts[0].throw.as_mut().unwrap().messages[0];
        first.sent.as_mut().unwrap().at += 500;
    }
    world.wait(500);
    world.dots.on_send(OnSend::LoseAnswer);
    world.dots.room_down.store(true, Ordering::SeqCst);
    world.say(NUDGE).unwrap();
    for number in 0..40 {
        world.dots.put(None, &format!("말 {number}"), true);
    }
    world.dots.room_down.store(false, Ordering::SeqCst);
    let attempt = world.service.settle("w-1", "a-1").unwrap();
    let sent = messages(&attempt)[1].sent.as_ref().unwrap();
    assert_eq!(sent.message_id, "msg-2");
}

#[test]
fn another_write_after_the_send_does_not_lose_the_receipt() {
    /// 보낸 뒤, 답을 적기 전에 다른 쓰기가 끼어드는 설정이다.
    struct Interrupt(Arc<FakeStore>, Arc<FakeSettings>);
    impl EngineSettingsPort for Interrupt {
        fn load(&self) -> EngineSettings {
            let written = !self.0.attempts.lock().unwrap().is_empty();
            self.0.other_write.store(written, Ordering::SeqCst);
            self.1.load()
        }
        fn save(&self, _: &EngineSettings) -> Result<()> {
            unimplemented!()
        }
    }
    let mut world = World::new();
    let clock = world.clock.clone();
    world.service = DotThrowService::new(
        world.store.clone(),
        Arc::new(Interrupt(world.store.clone(), world.settings.clone())),
        world.dots.clone(),
        Box::new(|| Some(ACCOUNT.into())),
        Box::new(move || clock.load(Ordering::SeqCst)),
    );
    let attempt = world.throw().unwrap();
    assert!(messages(&attempt)[0].sent.is_some());
    assert_eq!(world.store.attempt("a-1"), attempt);
    assert_eq!(world.store.works().unwrap()[0].goal, "다른 쓰기");
}

#[test]
fn empty_context_connection_preserves_every_outbound_byte() {
    let world = World::new();
    assert!(world.service.project_context().is_none());
    world.throw().unwrap();
    let expected = concat!(
        "sample-booking 저장소에서 할 일 하나를 부탁합니다.\n\n",
        "쪽 나누기\n목록 API 와 화면에 쪽 나누기를 더한다.\n\n지킬 결정:\n- 한 쪽의 크기: 20개",
        "\n\n직접 만들고 시험한 뒤 develop 브랜치로 PR 을 올려 주세요. ",
        "CI 가 실패하면 고쳐 주세요. 합치지는 마세요. ",
        "작업 브랜치의 이름은 `akra/2f8fe63a6224` 로 해 주세요.",
        "\n\nCodex 를 부르지 말고 자체 서브에이전트로 해 주세요."
    );
    assert_eq!(world.dots.received()[0].as_bytes(), expected.as_bytes());
}

#[test]
fn context_connection_is_optional_single_assignment_and_does_not_enable_it() {
    use crate::application::port::inbound::project_context_port::ProjectContextPort;
    use akra_ports::test_utils::project_context::FakeProjectContext;
    let world = World::new();
    let context = Arc::new(FakeProjectContext::from_fixture());
    assert!(
        world
            .service
            .connect_project_context(context.clone())
            .is_ok()
    );
    assert!(
        world
            .service
            .connect_project_context(context.clone())
            .is_err()
    );
    assert!(!context.status().unwrap().enabled);
    assert!(world.service.project_context().is_some());
}

#[test]
fn specialist_requires_the_granted_repository_and_correlated_dot_answer() {
    let mut world = World::new();
    let mut w = work();
    let mut a = super::super::give_back::reader(&w, "read-1".into(), START);
    let schema = serde_json::json!({});
    let job = |w: &Work, a: &Attempt| {
        world
            .service
            .specialist_request(w, a, "instructions", "data", &schema)
    };
    assert!(job(&w, &a).is_none());
    world.service.enable_specialists(r#"{"repositoryId":"repo-sample-1","workspace":"/work/sample-booking","dotId":"dot-1"}"#).unwrap();
    w.repository.as_mut().unwrap().workspace = "/other".into();
    assert!(job(&w, &a).is_none());
    w = work();
    a.state = AttemptState::Thrown;
    a.engine = Engine::Dot;
    world.store.attempts.lock().unwrap().push(a.clone());
    let send = |cancel| {
        world.service.run_specialist(
            job(&w, &a).unwrap(),
            &w,
            &mut a.clone(),
            &AtomicBool::new(cancel),
            std::time::Duration::from_secs(2),
            &|| Ok(()),
        )
    };
    assert!(send(true).is_err());
    assert_eq!(world.dots.calls(), 0);
    assert_eq!(send(false).unwrap(), "{}");
    assert_eq!(world.dots.calls(), 1);
    world.settings.now.lock().unwrap().on = vec![Engine::Codex];
    assert!(job(&w, &a).is_none());
    world.restart();
    assert_eq!(world.service.ready_at().unwrap(), Some(START + MIN_GAP_MS));
}

mod watch_dispatch;
