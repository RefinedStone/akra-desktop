use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, Sender, channel};

use anyhow::ensure;

use super::*;
use crate::application::port::outbound::project_context_store_port::StoreResult;
use crate::application::port::outbound::talk_index_port::TalkText;

/// 글마다 지어낸 벡터를 준다. 모델도 색인도 메모리에만 있다.
#[derive(Default)]
struct Fake {
    talks: Mutex<Vec<TalkText>>,
    made: Mutex<BTreeMap<i64, Vec<TalkWindow>>>,
    mark: Mutex<String>,
    /// 모델이 받은 글이다.
    passages: Mutex<Vec<String>>,
    /// 있으면 모델이 글을 받을 때마다 알리고 기다린다.
    pause: Mutex<Option<(Sender<()>, Receiver<()>)>>,
    /// 이만큼 받은 뒤에는 한가하지 않다.
    busy_after: Mutex<Option<usize>>,
    /// 이만큼 받은 뒤에는 맥락이 꺼져 있다.
    off_after: Mutex<Option<usize>>,
    absent: AtomicBool,
    fails: AtomicBool,
    released: Mutex<usize>,
}

impl Fake {
    fn reached(&self, limit: &Mutex<Option<usize>>) -> bool {
        let read = self.passages.lock().unwrap().len();
        limit.lock().unwrap().is_some_and(|limit| read >= limit)
    }

    fn made(&self) -> usize {
        self.made.lock().unwrap().len()
    }
}

impl TalkVectorPort for Fake {
    fn without_vectors(&self, limit: usize) -> StoreResult<Vec<TalkText>> {
        let made = self.made.lock().unwrap();
        let talks = self.talks.lock().unwrap();
        let left = talks.iter().filter(|talk| !made.contains_key(&talk.id));
        Ok(left.take(limit).cloned().collect())
    }

    fn put_vectors(&self, talks: &[TalkVectors]) -> StoreResult<()> {
        let mut made = self.made.lock().unwrap();
        made.extend(talks.iter().map(|it| (it.talk.id, it.windows.clone())));
        Ok(())
    }

    fn keep_vectors_of(&self, mark: &str) -> StoreResult<()> {
        if std::mem::replace(&mut *self.mark.lock().unwrap(), mark.to_owned()) != mark {
            self.made.lock().unwrap().clear();
        }
        Ok(())
    }

    fn count_vectors(&self) -> StoreResult<(u64, u64)> {
        Ok((self.made() as u64, self.talks.lock().unwrap().len() as u64))
    }

    fn clear_vectors(&self) -> StoreResult<()> {
        self.made.lock().unwrap().clear();
        Ok(())
    }
}

impl TextEmbedderPort for Fake {
    fn mark(&self) -> &str {
        "the model of now"
    }

    fn has_model(&self) -> bool {
        !self.absent.load(Ordering::SeqCst)
    }

    fn question(&self, _text: &str) -> anyhow::Result<Option<Vec<f32>>> {
        ensure!(!self.fails.load(Ordering::SeqCst), "the files are wrong");
        Ok(Some(vec![self.made() as f32]))
    }

    fn passage(&self, text: &str) -> anyhow::Result<Option<Vec<f32>>> {
        self.passages.lock().unwrap().push(text.to_owned());
        if let Some((started, go_on)) = &*self.pause.lock().unwrap() {
            started.send(()).unwrap();
            go_on.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        ensure!(!self.fails.load(Ordering::SeqCst), "the files are wrong");
        Ok(self.has_model().then(|| vec![text.chars().count() as f32]))
    }

    fn release(&self) {
        *self.released.lock().unwrap() += 1;
    }
}

fn world(texts: impl IntoIterator<Item = String>) -> (Arc<Fake>, Arc<TalkMeaningService>) {
    let talks = (1..).zip(texts).map(|(id, text)| TalkText { id, text });
    let fake = Arc::new(Fake {
        talks: Mutex::new(talks.collect()),
        ..Default::default()
    });
    let (idle, enabled) = (fake.clone(), fake.clone());
    let service = TalkMeaningService::new(
        fake.clone(),
        fake.clone(),
        Box::new(move || !idle.reached(&idle.busy_after)),
        Box::new(move || Ok(!enabled.reached(&enabled.off_after))),
    );
    (fake, Arc::new(service))
}

fn short(count: usize) -> impl Iterator<Item = String> {
    (0..count).map(|at| format!("말 {at}"))
}

fn status(service: &TalkMeaningService) -> (ModelState, u64, u64) {
    let ModelStatus { state, made, total } = service.status().unwrap();
    (state, made, total)
}

#[test]
fn every_message_gets_its_windows_one_batch_at_a_time() {
    let (fake, service) = world(["가".repeat(900)].into_iter().chain(short(BATCH + 2)));
    assert_eq!(status(&service), (ModelState::Making, 0, 35));
    assert!(service.step().unwrap());
    assert_eq!(status(&service), (ModelState::Making, 32, 35));
    let starts = |id| {
        let made = fake.made.lock().unwrap();
        let windows = made[&id].iter().map(|it| (it.start, it.vector[0]));
        windows.collect::<Vec<_>>()
    };
    let whole = [(0, 400.0), (200, 400.0), (400, 400.0), (500, 400.0)];
    assert_eq!(starts(1), whole);
    assert_eq!(starts(2), [(0, 3.0)]);
    assert!(!service.step().unwrap());
    assert_eq!(status(&service), (ModelState::Ready, 35, 35));
    // 새 말이 없으면 모델을 부르지 않는다.
    let read = fake.passages.lock().unwrap().len();
    assert!(!service.step().unwrap());
    assert_eq!(fake.passages.lock().unwrap().len(), read);
}

/// 창 하나마다 다시 본다. 다 만들지 못한 말은 넣지 않으므로 다음에 처음부터 만든다.
#[test]
fn a_turn_of_the_user_stops_it_within_a_message() {
    let (fake, service) = world(["하나".into(), "둘".into(), "가".repeat(900)]);
    *fake.busy_after.lock().unwrap() = Some(0);
    assert!(!service.step().unwrap());
    assert!(fake.passages.lock().unwrap().is_empty());
    *fake.busy_after.lock().unwrap() = Some(4);
    assert!(!service.step().unwrap());
    assert_eq!(fake.passages.lock().unwrap().len(), 4);
    assert_eq!(status(&service), (ModelState::Making, 2, 3));
    *fake.busy_after.lock().unwrap() = None;
    assert!(!service.step().unwrap());
    assert_eq!(status(&service), (ModelState::Ready, 3, 3));
}

#[test]
fn turning_the_context_off_writes_nothing_more() {
    let (fake, service) = world(short(3));
    *fake.off_after.lock().unwrap() = Some(2);
    assert!(!service.step().unwrap());
    assert_eq!((fake.passages.lock().unwrap().len(), fake.made()), (2, 0));
}

/// 만들던 묶음이 늦게 넣은 벡터가 남으면 모델을 지운 뒤에도 벡터가 남는다.
#[test]
fn letting_go_waits_for_the_batch_and_leaves_no_vector() {
    let (fake, service) = world(short(3));
    let (started, starts) = channel();
    let (go_on, goes_on) = channel();
    *fake.pause.lock().unwrap() = Some((started, goes_on));
    let long = Duration::from_secs(10);
    let working = std::thread::spawn({
        let service = service.clone();
        move || service.step().unwrap()
    });
    starts.recv_timeout(long).unwrap();
    go_on.send(()).unwrap();
    starts.recv_timeout(long).unwrap();
    let letting_go = std::thread::spawn({
        let service = service.clone();
        move || service.use_model(false).unwrap()
    });
    while !service.stopped.load(Ordering::SeqCst) {
        std::thread::yield_now();
    }
    std::thread::sleep(Duration::from_millis(50));
    assert!(!letting_go.is_finished());
    go_on.send(()).unwrap();
    assert!(!working.join().unwrap());
    letting_go.join().unwrap();
    // 세 번째 말은 시작하지 않았다.
    assert_eq!(fake.passages.lock().unwrap().len(), 2);
    assert_eq!((fake.made(), *fake.released.lock().unwrap()), (0, 1));
    assert_eq!(status(&service), (ModelState::Absent, 0, 0));
    assert!(!service.step().unwrap());

    *fake.pause.lock().unwrap() = None;
    service.use_model(true).unwrap();
    assert!(!service.step().unwrap());
    assert_eq!(status(&service), (ModelState::Ready, 3, 3));
}

#[test]
fn a_model_that_fails_is_tried_again_and_a_new_download_is_read_again() {
    let (fake, service) = world(short(2));
    fake.fails.store(true, Ordering::SeqCst);
    assert!(!service.step().unwrap());
    assert_eq!(status(&service), (ModelState::Broken, 0, 2));
    // 한 번 부를 때 한 번만 해 본다.
    assert!(!service.step().unwrap());
    assert_eq!(fake.passages.lock().unwrap().len(), 2);
    fake.fails.store(false, Ordering::SeqCst);
    service.use_model(true).unwrap();
    // 접속할 때마다 온다. 쓰는 중인 모델은 메모리에서 내리지 않는다.
    service.use_model(true).unwrap();
    assert_eq!(*fake.released.lock().unwrap(), 1);
    assert!(!service.step().unwrap());
    assert_eq!(status(&service), (ModelState::Ready, 2, 2));
}

/// 다 만든 뒤에는 물음만 모델을 부른다.
#[test]
fn a_question_that_fails_also_says_that_the_model_is_broken() {
    let (fake, service) = world(short(2));
    service.step().unwrap();
    fake.fails.store(true, Ordering::SeqCst);
    assert!(service.question("말").is_err());
    assert_eq!(status(&service), (ModelState::Broken, 2, 2));
    fake.fails.store(false, Ordering::SeqCst);
    service.use_model(true).unwrap();
    assert_eq!(*fake.released.lock().unwrap(), 1);
    assert_eq!(service.question("말").unwrap(), Some(vec![2.0]));
    assert_eq!(status(&service), (ModelState::Ready, 2, 2));
}

/// Akra 를 고친 판이 다른 모델을 쓴다. 앞 모델의 벡터는 물음과 견주기 전에 없어지고, 처음부터 다시 만든다.
#[test]
fn the_vectors_of_another_model_are_made_again() {
    let old = || {
        let (fake, service) = world(short(2));
        service.step().unwrap();
        *fake.mark.lock().unwrap() = "the model before".into();
        assert_eq!(fake.made(), 2);
        (fake, service)
    };
    let (_, service) = old();
    assert_eq!(service.question("말").unwrap(), Some(vec![0.0]));
    let (_, service) = old();
    assert_eq!(status(&service), (ModelState::Making, 0, 2));
    let (fake, service) = old();
    assert!(!service.step().unwrap());
    assert_eq!((fake.made(), fake.passages.lock().unwrap().len()), (2, 4));
    assert_eq!(service.question("말").unwrap(), Some(vec![2.0]));
}

#[test]
fn without_a_model_nothing_is_read() {
    let (fake, service) = world(short(2));
    fake.absent.store(true, Ordering::SeqCst);
    assert!(!service.step().unwrap());
    assert!(fake.passages.lock().unwrap().is_empty());
    assert_eq!(service.question("말").unwrap(), None);
    assert_eq!(status(&service), (ModelState::Absent, 0, 0));
}
