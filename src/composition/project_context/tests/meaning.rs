//! 받은 검색 모델을 쓰고 놓는 것이다 (#4664). 모델은 지어낸 것이고, 장부와 색인과 모으는 스레드는 진짜이다.
use super::*;

/// 환불을 말하는 글만 방향이 같다. 영어로 물어도 같다.
#[derive(Default)]
pub(super) struct Model {
    here: AtomicBool,
    read: AtomicUsize,
}

impl Model {
    fn vector(&self, text: &str) -> Option<Vec<f32>> {
        let refund = ["환불", "refund"].iter().any(|word| text.contains(word));
        let vector = if refund { [1.0, 0.1] } else { [0.1, 1.0] };
        self.here.load(Ordering::SeqCst).then(|| vector.to_vec())
    }
}

impl TextEmbedderPort for Model {
    fn mark(&self) -> &str {
        "made up"
    }

    fn has_model(&self) -> bool {
        self.here.load(Ordering::SeqCst)
    }

    fn question(&self, text: &str) -> Result<Option<Vec<f32>>> {
        Ok(self.vector(text))
    }

    fn passage(&self, text: &str) -> Result<Option<Vec<f32>>> {
        self.read.fetch_add(1, Ordering::SeqCst);
        Ok(self.vector(text))
    }

    fn release(&self) {}
}

fn model(world: &World, used: Option<bool>) -> ModelStatus {
    world.context().model(ModelRequest { used }).unwrap()
}

/// 말은 다섯이다.
const READY: ModelStatus = ModelStatus {
    state: ModelState::Ready,
    made: 5,
    total: 5,
};

fn ready(world: &World) {
    let deadline = Instant::now() + LONG;
    while model(world, None) != READY {
        assert!(Instant::now() < deadline, "{:?}", model(world, None));
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 글자에는 두 번째 낱말만 맞고 첫 물음에는 뜻으로만 맞는다.
#[tokio::test(flavor = "multi_thread")]
async fn wider_words_and_the_original_meaning_supply_different_evidence() {
    let world = World::new();
    world.turn_on();
    world.collected(3);
    let request = FindRequest {
        terms: vec!["좌석".into()],
        ..find("refund")
    };
    let search = || world.context().find_more(request.clone()).unwrap().excerpts;
    assert!(world.texts("refund").is_empty());
    let letters = search();
    assert_eq!(letters.len(), 1);
    assert!(letters[0].text.contains("좌석"));
    world.model.here.store(true, Ordering::SeqCst);
    model(&world, Some(true));
    ready(&world);
    let both = search();
    assert!(both.contains(&letters[0]));
    assert_eq!(both.iter().filter(|it| it.text == REFUND).count(), 1);
    model(&world, Some(false));
    assert_eq!(search(), letters);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_downloaded_model_finds_other_words_until_it_is_let_go() {
    let world = World::new();
    world.turn_on();
    world.collected(3);
    assert_eq!(model(&world, Some(true)), ModelStatus::default());
    assert!(world.texts("refund").is_empty());
    let mut changes = world.context().changes();
    settled(&mut changes).await;

    world.model.here.store(true, Ordering::SeqCst);
    model(&world, Some(true));
    ready(&world);
    // 모델이 쓸 수 있게 된 것은 잠금이 바뀐 것이 아니다.
    assert_eq!(changed(&mut changes).await, 0);
    assert!(world.texts("refund").contains(&REFUND.to_owned()));
    settled(&mut changes).await;

    // 접속할 때마다 온다. 바뀐 것이 없으면 다시 만들지도 알리지도 않는다.
    assert_eq!(model(&world, Some(true)), READY);
    quiet(&mut changes).await;
    assert_eq!(world.model.read.load(Ordering::SeqCst), 5);

    assert_eq!(model(&world, Some(false)), ModelStatus::default());
    assert_eq!(changed(&mut changes).await, 0);
    let index = rusqlite::Connection::open(world.files().join("talk-index.sqlite")).unwrap();
    let left: i64 = index
        .query_row("SELECT count(*) FROM talk_vectors", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
    assert!(world.texts("refund").is_empty());
}

/// 켜기 전에는 파일을 만들지 않고 모델을 부르지 않는다. 켠 뒤에는 요청이 없어도 폴더를 보고 만든다.
#[test]
fn the_model_waits_for_the_context_the_turn_and_the_reading_of_the_user() {
    let world = World::new();
    world.model.here.store(true, Ordering::SeqCst);
    let empty = ModelStatus {
        state: ModelState::Ready,
        ..Default::default()
    };
    for used in [Some(true), None] {
        assert_eq!(model(&world, used), empty);
    }
    assert!(!world.files().exists());
    world.turn_on();
    world.collected(3);
    ready(&world);

    let watched = world.context().observe_turns(world.turns.clone());
    let turn = watched.observe_connection();
    turn.thread_snapshot("talk-seat", &world.folder("sample-booking"), Some(true));
    model(&world, Some(false));
    let held = ModelStatus {
        state: ModelState::Making,
        made: 0,
        total: 5,
    };
    assert_eq!(model(&world, Some(true)), held);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(model(&world, None), held);
    turn.turn_running("talk-seat", false);
    ready(&world);

    // 사람이 읽기를 멈추면 모으기가 쉬는 틈에 시작하지 않는다.
    model(&world, Some(false));
    world.context().set_reading(false).unwrap();
    assert_eq!(model(&world, Some(true)), held);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(model(&world, None), held);
    world.context().set_reading(true).unwrap();
    ready(&world);
}

/// 끈 뒤에도 받은 모델을 지울 수 있어야 하므로 답은 한다. 그동안 벡터를 만들지 않는다.
#[test]
fn a_context_that_is_off_makes_no_vector_and_still_lets_the_model_go() {
    let world = World::new();
    world.turn_on();
    world.collected(3);
    world.context().configure(configure(false)).unwrap();
    world.model.here.store(true, Ordering::SeqCst);
    let none = ModelStatus {
        state: ModelState::Making,
        made: 0,
        total: 5,
    };
    assert_eq!(model(&world, Some(true)), none);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(model(&world, None), none);
    assert_eq!(world.model.read.load(Ordering::SeqCst), 0);

    world.turn_on();
    ready(&world);
    world.context().configure(configure(false)).unwrap();
    assert_eq!(model(&world, Some(false)), ModelStatus::default());
    assert_eq!(model(&world, Some(true)), none);
}
