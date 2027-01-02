//! 꽂은 것이 함께 움직이는지 본다. 장부, 색인, 폴더, 턴의 기록, Claude 의 기록을 읽는 것은 진짜이고 대화만 지어낸
//! 것이다. 모델을 부르지 않는다.
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use futures_util::StreamExt;

use super::*;
use crate::application::port::outbound::thread_transcript_port::{
    Talk, TalkPage, ThreadTextFragment,
};

mod claude;
mod gone_worktrees;
mod meaning;
mod moved;
mod new_folders;
mod ranking;
mod sources;
mod watch_forget;

const LONG: Duration = Duration::from_secs(20);
/// 읽기가 멈춰 있어도 답해야 하는 요청의 시간이다.
const PROMPT: Duration = Duration::from_secs(5);
/// 지어낸 대화를 한 때이다.
const SAID: i64 = 1_700_000_000_000;
const SECRET: &str = "ghp_abcdefghijklmnopqrstuvwxyz012345";
const REFUND: &str = "체험 사흘 전까지 전액 환불로 정했습니다";

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + LONG;
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Recorded {
    talk: Talk,
    /// 아이템의 id, 말한 쪽, 글이다.
    items: Vec<[String; 3]>,
}

type Gate = Mutex<Option<(Sender<()>, Receiver<()>)>>;

/// 다음 한 번을 붙잡는다. 앞의 것은 붙잡혔을 때 알리고, 뒤의 것을 버리면 풀린다.
pub(crate) fn hold(gate: &Gate) -> (Receiver<()>, Sender<()>) {
    let (started, held) = channel();
    let (release, wait) = channel();
    *gate.lock().unwrap() = Some((started, wait));
    (held, release)
}

fn pass(gate: &Gate) {
    let held = gate.lock().unwrap().take();
    if let Some((started, wait)) = held {
        let _ = started.send(());
        let _ = wait.recv_timeout(LONG);
    }
}

pub(crate) struct Codex {
    /// 뜨기 전에는 진짜처럼 거절한다.
    pub(crate) readiness: watch::Sender<GatewayUpstreamReadiness>,
    talks: Mutex<Vec<Recorded>>,
    pub(crate) listing: Gate,
    pub(crate) reading: Gate,
    lists: AtomicUsize,
    /// 본문을 읽은 대화이다. 읽은 순서대로이다.
    reads: Mutex<Vec<String>>,
    down: AtomicBool,
}

impl Default for Codex {
    fn default() -> Self {
        Self {
            readiness: watch::Sender::new(GatewayUpstreamReadiness::Ready),
            talks: Mutex::default(),
            listing: Gate::default(),
            reading: Gate::default(),
            lists: AtomicUsize::default(),
            reads: Mutex::default(),
            down: AtomicBool::default(),
        }
    }
}

impl Codex {
    /// 목록 하나가 기다린다. 기다리는 쪽은 신호를 받는 자리를 하나 더 가진다.
    pub(crate) fn a_list_waits(&self) -> bool {
        self.readiness.receiver_count() > 1
    }
}

impl TalkSourcePort for Codex {
    fn talks(&self, _go_on: &dyn Fn() -> bool) -> Result<Vec<Talk>> {
        self.lists.fetch_add(1, Ordering::SeqCst);
        pass(&self.listing);
        let ready = *self.readiness.borrow() == GatewayUpstreamReadiness::Ready;
        anyhow::ensure!(
            ready && !self.down.load(Ordering::SeqCst),
            "the source is down"
        );
        let talks = self.talks.lock().unwrap();
        Ok(talks.iter().map(|it| it.talk.clone()).collect())
    }

    /// 한 쪽에 두 아이템이다. 자리는 읽은 수이다.
    fn talk_after(&self, talk_id: &str, position: Option<&str>) -> Result<TalkPage> {
        self.reads.lock().unwrap().push(talk_id.to_owned());
        pass(&self.reading);
        anyhow::ensure!(!self.down.load(Ordering::SeqCst), "the source is down");
        let talks = self.talks.lock().unwrap();
        let items = &talks.iter().find(|it| it.talk.id == talk_id).unwrap().items;
        let from: usize = position.map_or(0, |it| it.parse().unwrap());
        let to = items.len().min(from + 2);
        let fragments = items[from..to].iter().map(|[item_id, source, text]| {
            let (item_id, source, text) = (item_id.clone(), source.clone(), text.clone());
            ThreadTextFragment {
                item_id,
                source,
                text,
                said_at: Some(SAID),
            }
        });
        Ok(TalkPage {
            fragments: fragments.collect(),
            position: Some(to.to_string()),
            more: to < items.len(),
        })
    }
}

pub(crate) struct World {
    context: Option<Arc<ProjectContext>>,
    pub(crate) codex: Arc<Codex>,
    claude: Arc<claude::Claude>,
    model: Arc<meaning::Model>,
    turns: Arc<TurnActivityRegistry>,
    home: Home,
}

impl World {
    /// 예약 앱의 대화 둘과 메모의 대화 하나가 있다.
    pub(crate) fn new() -> Self {
        Self::with_home(|_| {})
    }

    fn with_home(initialize: impl FnOnce(&Path)) -> Self {
        let name = format!("akra-context-{:032x}", rand::random::<u128>());
        let home = Home(crate::test_utils::platform_safe_temp_dir().join(name));
        std::fs::create_dir(&home.0).unwrap();
        initialize(&home.0);
        let mut world = Self {
            context: None,
            codex: Arc::default(),
            claude: Arc::new(claude::Claude::new(&home.0)),
            model: Arc::default(),
            turns: Arc::default(),
            home,
        };
        let refund = ["환불 규정은 어떻게 정했지?", REFUND, "좋습니다"];
        world.say("talk-refund", "sample-booking", &refund);
        world.say("talk-seat", "sample-booking", &["좌석은 여덟 개로 합니다"]);
        world.say(
            "talk-memo",
            "sample-memo",
            &["화분에 물 주기는 월요일입니다"],
        );
        world.start();
        world
    }

    pub(crate) fn folder(&self, project: &str) -> String {
        let folder = self.home.0.join("work").join(project);
        std::fs::create_dir_all(&folder).unwrap();
        folder.to_str().unwrap().to_owned()
    }

    /// 파일로 정한 답을 대화와 같은 프로젝트에서 다시 찾는다.
    pub(crate) fn commit_decisions(&self, project: &str, text: &str) -> String {
        let folder = self.folder(project);
        std::fs::write(Path::new(&folder).join("choices.md"), text).unwrap();
        sources::git(&folder, &["init", "--quiet"]);
        sources::git(
            &folder,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/acme/widgets.git",
            ],
        );
        sources::git(&folder, &["add", "choices.md"]);
        sources::git(&folder, &["commit", "--quiet", "-m", "choices"]);
        sources::git(&folder, &["update-ref", "refs/remotes/origin/dev", "HEAD"]);
        crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(&folder).unwrap();
        sources::git(&folder, &["rev-parse", "HEAD"])
    }

    /// 사람과 AI 가 번갈아 말한다.
    pub(crate) fn say(&self, talk_id: &str, project: &str, texts: &[&str]) {
        let cwd = self.folder(project);
        let mut talks = self.codex.talks.lock().unwrap();
        let updated_at = talks.len() as i64;
        let index = talks.iter().position(|it| it.talk.id == talk_id);
        let index = index.unwrap_or_else(|| {
            let id = talk_id.to_owned();
            let talk = Talk {
                id,
                cwd,
                repository: None,
                updated_at,
            };
            let items = Vec::new();
            talks.push(Recorded { talk, items });
            talks.len() - 1
        });
        let items = &mut talks[index].items;
        for text in texts {
            let who = ["user", "agent"][items.len() % 2];
            items.push([item(items.len()), who.into(), text.to_string()]);
        }
    }

    /// Gateway 가 켜졌다. 파일과 원본만 남는다.
    fn start(&mut self) {
        let turns = self.turns.clone();
        self.context = Some(ProjectContext::new(
            &self.home.0,
            self.model.clone(),
            self.codex.clone(),
            Some(self.claude.clone()),
            self.codex.readiness.subscribe(),
            Arc::new(move || turns.running_folders().is_empty()),
        ));
    }

    fn stop(&mut self) {
        self.context.take().unwrap().shutdown();
    }

    /// Gateway 만 다시 켜졌다. Codex 는 아직 뜨는 중이다.
    pub(crate) fn restart_before_codex(&mut self) {
        self.stop();
        self.codex
            .readiness
            .send_replace(GatewayUpstreamReadiness::Starting);
        self.start();
        assert!(!self.codex.a_list_waits());
    }

    pub(crate) fn restart(&mut self) {
        self.stop();
        self.start();
    }

    pub(crate) fn context(&self) -> Arc<ProjectContext> {
        self.context.clone().unwrap()
    }

    /// Codex 가 뜨기를 기다리기 시작한 요청이다.
    fn waiting<T: Send + 'static>(
        &self,
        ask: impl FnOnce(&ProjectContext) -> ContextResult<T> + Send + 'static,
    ) -> std::thread::JoinHandle<ContextResult<T>> {
        let context = self.context();
        let asking = std::thread::spawn(move || ask(&context));
        let deadline = Instant::now() + LONG;
        while !self.codex.a_list_waits() {
            assert!(Instant::now() < deadline && !asking.is_finished());
            std::thread::sleep(Duration::from_millis(1));
        }
        asking
    }

    pub(crate) fn turn_on(&self) {
        let status = self.context().configure(configure(true)).unwrap();
        assert!(status.enabled);
    }

    /// 읽을 수 있는 것을 모두 읽었다. 바쁜 PC 에서는 오래 걸린다. 그래서 더 읽지 않은 지 오래일 때만 멈춘 것으로 본다. 같은
    /// 것을 끝없이 다시 읽는 것은 읽은 수로 안다.
    pub(crate) fn collected(&self, talks: u64) {
        let reads = || self.codex.reads.lock().unwrap().len();
        let most = reads() + 1_000;
        let mut last = (0, ReadProgress::default());
        let mut since = Instant::now();
        loop {
            let progress = self.context().status().unwrap().progress;
            if progress.state == ReadState::Done && progress.read_talks == talks {
                return;
            }
            let now = (reads(), progress);
            if now != last {
                (last, since) = (now, Instant::now());
            }
            let is_reading = since.elapsed() < LONG && last.0 < most;
            assert!(is_reading, "not collected: {last:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 다 읽은 대화에 더한 말은 이 일이 일어난 뒤에 읽는다.
    fn reads_after(&self, added: &str, happens: impl FnOnce()) {
        self.say("talk-refund", "sample-booking", &[added]);
        std::thread::sleep(Duration::from_millis(100));
        assert!(self.texts(added).iter().all(|it| it != added));
        happens();
        let deadline = Instant::now() + LONG;
        while !self.texts(added).iter().any(|it| it == added) {
            assert!(Instant::now() < deadline, "{added}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub(crate) fn project(&self, name: &str) -> Project {
        let projects = self.context().list().unwrap().projects;
        let listed = projects.into_iter().find(|it| it.project.name == name);
        listed.unwrap().project
    }

    fn texts(&self, query: &str) -> Vec<String> {
        let found = self.context().find(find(query)).unwrap();
        found.excerpts.into_iter().map(|it| it.text).collect()
    }

    fn reads(&self, talk_id: &str) -> usize {
        let reads = self.codex.reads.lock().unwrap();
        reads.iter().filter(|it| *it == talk_id).count()
    }

    pub(crate) fn files(&self) -> PathBuf {
        self.home.0.join("context")
    }

    /// 장부와 색인의 모든 파일에 이 글이 있는지이다.
    fn stored(&self, text: &str) -> bool {
        std::fs::read_dir(self.files()).unwrap().any(|file| {
            match std::fs::read(file.unwrap().path()) {
                // 모으는 스레드가 적는 동안만 있는 저널이다. 목록을 읽은 뒤에 사라졌다.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                bytes => {
                    let bytes = bytes.unwrap();
                    bytes.windows(text.len()).any(|it| it == text.as_bytes())
                }
            }
        })
    }
}

/// 원본의 아이템 id 는 `["turn","item"]` 이고 그 안에도 `:` 이 있을 수 있다.
fn item(number: usize) -> String {
    format!(r#"["turn:{number}","item-{number}"]"#)
}

/// 듣기 (`listen/records.rs`) 가 조각에 적는 출처의 모양이다.
pub(crate) fn talk_item(talk_id: &str, number: usize) -> String {
    format!("codex:{talk_id}:{}", item(number))
}

fn configure(enabled: bool) -> ConfigureRequest {
    ConfigureRequest {
        enabled,
        locked_projects: Vec::new(),
    }
}

fn find(query: &str) -> FindRequest {
    FindRequest {
        query: query.to_owned(),
        terms: Vec::new(),
        current_project: None,
        granted_projects: Vec::new(),
    }
}

pub(crate) fn piece(
    project: &Project,
    kind: SourceKind,
    source_ref: &str,
    text: &str,
) -> PutPieceRequest {
    PutPieceRequest {
        piece: Piece {
            id: format!("piece-{:032x}", rand::random::<u128>()),
            project_id: project.id.clone(),
            kind: PieceKind::Decision,
            ask: Some("환불 규정".to_owned()),
            text: text.to_owned(),
            source_kind: kind,
            source_ref: source_ref.to_owned(),
            source_version: None,
            seen_at: now_ms(),
            said_at: None,
            author: PieceAuthor::Akra {},
            covered_by: None,
            pinned: false,
        },
        covers: None,
        current_project: None,
        expected_generation: project.generation,
    }
}

fn list_unavailable<T: std::fmt::Debug>(answer: ContextResult<T>) {
    let refused = ProjectContextError::Refused(PROJECT_LIST_UNAVAILABLE_CODE.into());
    assert_eq!(answer.unwrap_err(), refused);
}

fn storage_error<T: std::fmt::Debug>(answer: ContextResult<T>) {
    let error = answer.unwrap_err();
    assert!(matches!(error, ProjectContextError::Storage(_)), "{error}");
}

#[test]
fn from_turning_on_to_forgetting_and_turning_off() {
    let mut world = World::new();
    world.turn_on();
    world.collected(3);
    assert!(world.texts("환불").iter().any(|it| it == REFUND));

    let booking = world.project("sample-booking");
    let request = piece(
        &booking,
        SourceKind::Talk,
        &talk_item("talk-refund", 1),
        REFUND,
    );
    world.context().put_piece(request).unwrap();
    // 조각이 답이면 대화의 토막은 붙이지 않는다. 좌석은 조각이 없다.
    assert_eq!(world.context().find(find("환불")).unwrap().pieces.len(), 1);
    assert_eq!(world.texts("좌석").len(), 1);

    let lock = |locked| LockRequest {
        project_id: booking.id.clone(),
        locked,
        expected_generation: booking.generation,
    };
    world.context().lock(lock(true)).unwrap();
    for query in ["환불", "좌석"] {
        let locked = world.context().find(find(query)).unwrap();
        assert!(locked.has_locked && locked.pieces.is_empty() && locked.excerpts.is_empty());
    }
    world.context().lock(lock(false)).unwrap();
    assert_eq!(world.texts("좌석").len(), 1);

    let request = ForgetRequest {
        project_id: booking.id.clone(),
        expected_generation: booking.generation,
    };
    let forgotten = world.context().forget(request).unwrap();
    assert_eq!(
        forgotten.source_ids,
        ["codex:talk-refund", "codex:talk-seat"]
    );
    let found = world.context().find(find("환불 좌석")).unwrap();
    assert!(found.pieces.is_empty() && found.excerpts.is_empty() && !found.has_locked);
    assert!(!world.stored(REFUND));
    let reads = world.reads("talk-refund");

    // 껐다 켜고, 잊은 대화에서 말하고, Gateway 를 다시 켜도 돌아오지 않는다.
    let off = world.context().configure(configure(false)).unwrap();
    assert!(!off.enabled);
    assert_eq!(
        world.context().find(find("환불")),
        Err(ProjectContextError::Disabled)
    );
    world.say("talk-refund", "sample-booking", &["환불을 다시 말합니다"]);
    world.stop();
    world.start();
    assert!(!world.context().status().unwrap().enabled);
    world.turn_on();
    world.collected(1);
    assert!(world.texts("환불").is_empty());
    assert_eq!(world.texts("화분").len(), 1);
    assert_eq!(world.reads("talk-refund"), reads);
    assert!(!world.stored(REFUND) && !world.stored("환불을 다시 말합니다"));
}

fn initialize_new_home(home: &Path) {
    crate::adapter::inbound::gateway::start_instance(home, true, enable_initial_context).unwrap();
}

#[test]
fn only_the_gateway_owner_initializes_context_before_the_first_status_and_off() {
    use crate::adapter::inbound::gateway::start_instance;
    use crate::application::port::outbound::project_context_store_port::ProjectContextStorePort;
    use std::sync::mpsc::channel;

    let mut owner = None;
    let mut world = World::with_home(|home| {
        let (writing, ready) = channel();
        let (resume, proceed) = channel();
        std::thread::scope(|scope| {
            let first = scope.spawn(move || {
                start_instance(home, true, |path| {
                    writing.send(()).unwrap();
                    proceed.recv_timeout(LONG).unwrap();
                    enable_initial_context(path);
                })
            });
            ready.recv_timeout(LONG).unwrap();
            let mut ran = false;
            let other = start_instance(home, true, |_| ran = true);
            resume.send(()).unwrap();
            assert!(
                !ran && other.is_err(),
                "a competing Gateway reached initialization"
            );
            owner = Some(first.join().unwrap().unwrap());
        });
    });
    let store = SqliteProjectContextStore::new(&world.home.0);
    let context = world.context();
    assert!(context.status().unwrap().enabled && store.status().unwrap().enabled);
    world.collected(3);
    assert!(world.reads("talk-refund") > 0);
    context.configure(configure(false)).unwrap();
    assert!(!context.status().unwrap().enabled && !store.status().unwrap().enabled);
    let seen = world.codex.reads.lock().unwrap().len();
    world.say(
        "after-off",
        "sample-booking",
        &["이 대화는 읽으면 안 됩니다."],
    );
    assert!(start_instance(&world.home.0, true, enable_initial_context).is_err());
    world.stop();
    drop(owner);
    let _next = start_instance(&world.home.0, true, enable_initial_context).unwrap();
    world.start();
    assert!(!world.context().status().unwrap().enabled && !store.status().unwrap().enabled);
    world.stop();
    assert_eq!(world.codex.reads.lock().unwrap().len(), seen);
}

#[test]
fn a_new_home_reads_codex_at_startup_and_an_explicit_off_survives_restart() {
    let mut world = World::with_home(initialize_new_home);
    world.collected(3);
    let status = world.context().status().unwrap();
    assert!(status.enabled && !status.claude_talks);
    assert!(world.stored(REFUND));
    world.context().configure(configure(false)).unwrap();
    world.stop();
    let reads = world.reads("talk-refund");
    assert!(reads > 0);
    world.say("talk-late", "sample-booking", &["끄고 나서 한 말입니다"]);
    initialize_new_home(&world.home.0);
    world.start();
    assert!(!world.context().status().unwrap().enabled);
    world.stop();
    assert_eq!(world.reads("talk-refund"), reads);
    assert_eq!(world.reads("talk-late"), 0);
}

#[test]
fn a_cleared_index_stays_stopped_and_keeps_locks_and_forgotten_projects_on_restart() {
    let mut world = World::with_home(initialize_new_home);
    world.collected(3);
    let booking = world.project("sample-booking");
    let memo = world.project("sample-memo");
    world
        .context()
        .lock(LockRequest {
            project_id: memo.id.clone(),
            expected_generation: memo.generation,
            locked: true,
        })
        .unwrap();
    world
        .context()
        .forget(ForgetRequest {
            project_id: booking.id.clone(),
            expected_generation: booking.generation,
        })
        .unwrap();
    world
        .context()
        .clear_index(ClearIndexRequest { project_id: None })
        .unwrap();
    world.stop();

    initialize_new_home(&world.home.0);
    world.start();
    let status = world.context().status().unwrap();
    assert!(status.enabled && !status.claude_talks);
    assert_eq!(status.progress.state, ReadState::Stopped);
    assert_eq!(status.progress.read_talks, 0);
    let projects = world.context().list().unwrap().projects;
    assert!(
        projects
            .iter()
            .any(|p| p.project.id == memo.id && p.project.locked)
    );
    assert!(!projects.iter().any(|p| p.project.id == booking.id));
    assert!(!world.stored(REFUND));
    assert!(!world.stored("화분에 물 주기는 월요일입니다"));
}

#[test]
fn a_missing_home_or_any_trace_of_an_older_install_is_not_a_new_home() {
    let name = format!("akra-legacy-{:032x}", rand::random::<u128>());
    let home = Home(crate::test_utils::platform_safe_temp_dir().join(name));
    initialize_new_home(&home.0);
    assert!(!home.0.join("context").exists());
    std::fs::remove_dir_all(home.0.join("run")).unwrap();
    crate::adapter::inbound::gateway::start_instance(&home.0, false, enable_initial_context)
        .unwrap();
    assert!(!home.0.join("context").exists());
    std::fs::remove_dir_all(home.0.join("run")).unwrap();
    for file in ["config.toml", ".existing"] {
        std::fs::write(home.0.join(file), "").unwrap();
        initialize_new_home(&home.0);
        assert!(!home.0.join("context").exists());
        std::fs::remove_dir_all(home.0.join("run")).unwrap();
        std::fs::remove_file(home.0.join(file)).unwrap();
    }
    std::fs::create_dir(home.0.join("run")).unwrap();
    initialize_new_home(&home.0);
    assert!(!home.0.join("context").exists());
}

#[cfg(unix)]
#[test]
fn a_link_to_an_empty_home_does_not_opt_in() {
    let name = format!("akra-link-{:032x}", rand::random::<u128>());
    let home = Home(crate::test_utils::platform_safe_temp_dir().join(name));
    let real = home.0.join("real");
    std::fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(&real, home.0.join("link")).unwrap();
    initialize_new_home(&home.0.join("link"));
    assert!(!real.join("context").exists());
}

#[test]
fn turned_off_it_lists_folders_but_writes_no_file_and_reads_no_talk() {
    let world = World::new();
    let context = world.context();
    let watched = context.observe_turns(world.turns.clone());
    let watched = watched.observe_connection();
    watched.thread_snapshot("talk-refund", &world.folder("sample-booking"), Some(true));
    watched.turn_running("talk-refund", false);
    drop(watched);
    let listed = context.list().unwrap();
    let names = listed
        .projects
        .iter()
        .map(|it| (&*it.project.name, it.talks));
    assert_eq!(
        names.collect::<Vec<_>>(),
        [("sample-memo", 1), ("sample-booking", 2)]
    );
    assert_eq!(context.status().unwrap(), ContextStatus::default());
    assert!(!context.configure(configure(false)).unwrap().enabled);
    assert_eq!(
        context.set_reading(true),
        Err(ProjectContextError::Disabled)
    );
    // 던지기와 관찰은 켜짐을 묻지 않고 찾는다.
    assert_eq!(
        context.find(find("환불")),
        Err(ProjectContextError::Disabled)
    );
    std::thread::sleep(Duration::from_millis(100));
    assert!(!world.files().exists());
    assert!(world.codex.reads.lock().unwrap().is_empty());
}

#[test]
fn secrets_reach_neither_file_and_a_rebuilt_index_gives_the_same_answers() {
    let mut world = World::new();
    let said = format!("배포 token={SECRET} 은 금요일에 바꿉니다");
    world.say("talk-refund", "sample-booking", &["배포는요?", &said]);
    world.turn_on();
    world.collected(3);
    let booking = world.project("sample-booking");
    let request = piece(
        &booking,
        SourceKind::Talk,
        &talk_item("talk-refund", 1),
        REFUND,
    );
    world.context().put_piece(request).unwrap();
    let request = piece(
        &booking,
        SourceKind::Talk,
        &talk_item("talk-refund", 4),
        &said,
    );
    let refused = world.context().put_piece(request);
    assert_eq!(
        refused,
        Err(ProjectContextError::Refused("secret_in_text".into()))
    );
    let answers = |world: &World| {
        ["환불", "배포 금요일", "좌석", "화분"].map(|query| {
            let mut found = world.context().find(find(query)).unwrap();
            // 다시 읽은 때이다.
            found.excerpts.iter_mut().for_each(|it| it.seen_at = 0);
            found
        })
    };
    let before = answers(&world);
    assert!(before[1].excerpts[0].text.contains("금요일"));
    assert_eq!(before[0].pieces.len(), 1);
    assert!(!world.stored(SECRET));

    world.stop();
    for file in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(world.files().join(format!("talk-index.sqlite{file}")));
    }
    world.start();
    let deadline = Instant::now() + LONG;
    while answers(&world) != before {
        assert!(Instant::now() < deadline, "{:?}", answers(&world));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!world.stored(SECRET));
}

/// 장부만 잊고 색인을 지우기 전에 Gateway 가 멈췄다. 색인만 다시 만든 때에도 같은 표식을 쓴다.
#[test]
fn the_next_start_finishes_a_forget_that_stopped_before_the_index() {
    let mut world = World::new();
    world.turn_on();
    world.collected(3);
    let booking = world.project("sample-booking");
    world.stop();
    let sources = ["codex:talk-refund".to_owned(), "codex:talk-seat".to_owned()];
    SqliteProjectContextStore::new(&world.home.0)
        .forget(&booking.id, booking.generation, &sources)
        .unwrap();
    assert!(world.stored(REFUND));
    world.start();
    assert!(world.texts("환불").is_empty());
    assert!(!world.stored(REFUND));
}

/// 화면은 알림을 받으면 상태와 목록을 읽는다. 그 읽기가 다시 알림을 만들면 끝나지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn every_change_is_announced_and_reading_the_list_is_not() {
    let world = World::new();
    let context = world.context();
    let mut changes = context.changes();
    context.list().unwrap();
    quiet(&mut changes).await;
    world.turn_on();
    assert_eq!(changed(&mut changes).await, 1);
    world.collected(3);
    settled(&mut changes).await;

    let booking = world.project("sample-booking");
    let source = talk_item("talk-refund", 1);
    let request = piece(&booking, SourceKind::Talk, &source, REFUND);
    let kept = context.put_piece(request).unwrap();
    assert_eq!(changed(&mut changes).await, 1);
    let reference = PieceRef {
        piece_id: kept.id,
        project_id: booking.id.clone(),
    };
    let expected_generation = booking.generation;
    let pin = |expected_generation| {
        context.pin_piece(PinPieceRequest {
            piece: reference.clone(),
            pinned: true,
            expected_generation,
        })
    };
    pin(expected_generation).unwrap();
    assert_eq!(changed(&mut changes).await, 1);
    // 거절된 요청과 읽기만 하는 요청이다.
    pin(expected_generation + 1).unwrap_err();
    context.status().unwrap();
    context.list().unwrap();
    context.find(find("환불")).unwrap();
    quiet(&mut changes).await;
    context
        .edit_piece(EditPieceRequest {
            piece: reference.clone(),
            ask: Some("환불 규정".into()),
            text: "환불은 이틀 전까지".into(),
            expected_generation,
        })
        .unwrap();
    changed(&mut changes).await;
    // 고친 조각은 새 이름을 받을 수 있다.
    for listed in context.list().unwrap().pieces {
        let deleted = DeletePieceRequest {
            piece: PieceRef {
                piece_id: listed.piece.id,
                project_id: listed.piece.project_id,
            },
            expected_generation,
        };
        context.delete_piece(deleted).unwrap();
        assert_eq!(changed(&mut changes).await, 1);
    }
    let project_id = booking.id;
    context
        .lock(LockRequest {
            project_id: project_id.clone(),
            locked: true,
            expected_generation,
        })
        .unwrap();
    assert_eq!(changed(&mut changes).await, 2);
    context
        .forget(ForgetRequest {
            project_id,
            expected_generation,
        })
        .unwrap();
    assert_eq!(changed(&mut changes).await, 3);
    for reading in [false, true] {
        context.set_reading(reading).unwrap();
        assert_eq!(changed(&mut changes).await, 3);
        settled(&mut changes).await;
    }
    let project_id = None;
    context
        .clear_index(ClearIndexRequest { project_id })
        .unwrap();
    assert_eq!(changed(&mut changes).await, 3);
    // 나중에 접속한 화면은 그때부터 센다.
    let mut late = context.changes();
    context.configure(configure(false)).unwrap();
    assert_eq!(changed(&mut changes).await, 4);
    assert_eq!(changed(&mut late).await, 1);
}

/// 듣는 쪽이 늦으면 여러 알림이 하나로 합쳐진다. 그 사이에 잠근 것과 잊은 것은 수로 남는다.
#[tokio::test(flavor = "multi_thread")]
async fn a_lock_among_other_changes_is_not_lost_in_one_notice() {
    let world = World::new();
    world.turn_on();
    world.collected(3);
    let context = world.context();
    let mut changes = context.changes();
    settled(&mut changes).await;
    let Project { id, generation, .. } = world.project("sample-booking");
    context
        .lock(LockRequest {
            project_id: id.clone(),
            locked: true,
            expected_generation: generation,
        })
        .unwrap();
    context.set_reading(false).unwrap();
    context
        .forget(ForgetRequest {
            project_id: id,
            expected_generation: generation,
        })
        .unwrap();
    context.set_reading(true).unwrap();
    assert_eq!(changed(&mut changes).await, 2);
    settled(&mut changes).await;
    context.set_claude(true).unwrap();
    assert_eq!(changed(&mut changes).await, 3);
}

/// 새 말을 읽은 것도 알린다. 여러 쪽을 이어 읽는 동안에는 쪽마다 알리지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn pages_that_are_read_together_are_announced_together() {
    let world = World::new();
    for talk in 0..30 {
        world.say(&format!("talk-{talk}"), "sample-booking", &["말"; 5]);
    }
    let context = world.context();
    let mut changes = context.changes();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    // 읽는 동안 받는다. 뒤에 한꺼번에 받으면 여러 알림이 하나로 보인다.
    let listening = tokio::spawn(async move {
        while changes.next().await.is_some() {
            let progress = context.status().unwrap().progress;
            log.lock().unwrap().push(progress);
        }
    });
    let started = Instant::now();
    world.turn_on();
    world.collected(33);
    // 켠 것, 간격마다 하나, 다 읽은 것이다.
    let most = 3 + started.elapsed().as_secs() / READING_NOTICE_GAP.as_secs();
    // 다 읽은 것까지 받은 뒤에 센다. 그 뒤의 알림은 늘지 않는다.
    let is_last = |it: &ReadProgress| (it.state, it.read_talks) == (ReadState::Done, 33);
    until("the last notice", || {
        seen.lock().unwrap().last().is_some_and(is_last)
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    listening.abort();
    assert!(world.codex.reads.lock().unwrap().len() > 90);
    let seen = seen.lock().unwrap();
    assert!(seen.len() as u64 <= most, "{} > {most}", seen.len());
    let last = seen.last().unwrap();
    assert_eq!((last.state, last.read_talks), (ReadState::Done, 33));
}

/// 장부에서는 잊었고 색인에서는 지우지 못했다. 화면의 목록은 이미 낡았다.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_fails_after_a_part_of_it_is_announced() {
    let world = World::new();
    let context = world.context();
    let (mut one, mut other) = (context.changes(), context.changes());
    world.turn_on();
    world.collected(3);
    let booking = world.project("sample-booking");
    for changes in [&mut one, &mut other] {
        settled(changes).await;
    }
    let index = rusqlite::Connection::open(world.files().join("talk-index.sqlite")).unwrap();
    let broken = "CREATE TRIGGER broken BEFORE DELETE ON talks
                  BEGIN SELECT RAISE(ABORT, 'broken'); END";
    index.execute_batch(broken).unwrap();
    let request = ForgetRequest {
        project_id: booking.id.clone(),
        expected_generation: booking.generation,
    };
    let failed = context.forget(request).unwrap_err();
    assert!(matches!(failed, ProjectContextError::Storage(_)));
    for changes in [&mut one, &mut other] {
        changed(changes).await;
    }
    let mut listed = context.list().unwrap().projects.into_iter();
    assert!(listed.all(|it| it.project.id != booking.id));
}

/// 사본은 지웠고 목록은 읽지 못했다. 바꾸지 않았다고 답하지 않고, 화면에 알린다.
#[tokio::test(flavor = "multi_thread")]
async fn clearing_without_codex_does_not_say_that_nothing_changed() {
    let mut world = World::new();
    world.turn_on();
    world.collected(3);
    world.restart_before_codex();
    let unavailable = GatewayUpstreamReadiness::Unavailable;
    world.codex.readiness.send_replace(unavailable);
    assert!(!world.texts("환불").is_empty());
    let mut changes = world.context().changes();
    settled(&mut changes).await;
    let project_id = None;
    storage_error(
        world
            .context()
            .clear_index(ClearIndexRequest { project_id }),
    );
    changed(&mut changes).await;
    assert!(world.texts("환불").is_empty());
}

/// 다시 들을 때의 찾기가 조립한 제품에서 끝까지 이어진다. 잇지 않으면 `find` 와 같은 답이 온다.
#[test]
fn the_wider_search_of_the_product_gives_more_and_keeps_the_lock() {
    let world = World::new();
    for at in 0..20 {
        let booking = format!("예약 앱의 영수증 {at}번은 나중에 정합니다");
        world.say(&format!("talk-more-{at}"), "sample-booking", &[&booking]);
        // 짧은 말이 앞선다.
        let memo = format!("영수증 {at}번");
        world.say(&format!("talk-memo-{at}"), "sample-memo", &[&memo]);
    }
    world.turn_on();
    world.collected(43);
    let context = world.context();
    let memo = world.project("sample-memo");
    let first = context.find(find("영수증")).unwrap().excerpts;
    let more = context.find_more(find("영수증")).unwrap().excerpts;
    assert_eq!(first.len(), 10);
    // 대화마다 말이 하나라 찾은 대화 안에서는 더 나올 것이 없다.
    assert_eq!((more.len(), &more[..10]), (20, &first[..]));
    assert!(more.iter().any(|it| it.project_id == memo.id));

    context
        .lock(LockRequest {
            project_id: memo.id.clone(),
            locked: true,
            expected_generation: memo.generation,
        })
        .unwrap();
    let more = context.find_more(find("영수증")).unwrap();
    assert!(more.has_locked);
    assert_eq!(more.excerpts.len(), 20);
    assert!(more.excerpts.iter().all(|it| it.project_id != memo.id));
    assert!(more.candidates.iter().all(|it| it.project_id != memo.id));
}

/// 듣기 시작한 뒤에 잠금, 잊기, 켜고 끄기가 바뀐 수를 돌려준다.
async fn changed(changes: &mut BoxStream<'static, ProjectChanged>) -> u64 {
    let change = tokio::time::timeout(LONG, changes.next());
    let changed = change.await.expect("a change is announced").unwrap();
    changed.lock_changes
}

/// 모으기가 뒤따라 알리는 것까지 받는다.
async fn settled(changes: &mut BoxStream<'static, ProjectChanged>) {
    let gap = Duration::from_millis(300);
    while tokio::time::timeout(gap, changes.next()).await.is_ok() {}
}

async fn quiet(changes: &mut BoxStream<'static, ProjectChanged>) {
    let gap = Duration::from_millis(300);
    let change = tokio::time::timeout(gap, changes.next()).await;
    assert!(change.is_err(), "nothing changed");
}

/// 말한 때가 없던 판의 색인이다. 다시 켜면 다 읽은 대화를 처음부터 한 번 더 읽어 때를 채운다. 새 말이 없어도 읽는다.
#[test]
fn an_index_from_before_talk_dates_learns_them_after_a_restart() {
    let mut world = World::new();
    world.turn_on();
    world.collected(3);
    let dates = |world: &World| -> Vec<_> {
        let found = world.context().find(find("환불")).unwrap().excerpts;
        found.iter().map(|it| it.said_at).collect()
    };
    let known = dates(&world);
    assert!(!known.is_empty() && known.iter().all(|it| *it == Some(SAID)));

    world.stop();
    let index = rusqlite::Connection::open(world.files().join("talk-index.sqlite")).unwrap();
    index
        .execute_batch("ALTER TABLE talks DROP COLUMN said_at; PRAGMA user_version=1;")
        .unwrap();
    drop(index);
    let (held, release) = hold(&world.codex.reading);
    world.start();
    held.recv_timeout(LONG).unwrap();
    // 다시 읽는 동안에도 찾을 수 있다.
    assert_eq!(dates(&world), vec![None; known.len()]);
    drop(release);
    let deadline = Instant::now() + LONG;
    while dates(&world) != known {
        assert!(Instant::now() < deadline, "{:?}", dates(&world));
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_slow_page_blocks_no_request_and_is_thrown_away_after_turning_off() {
    let world = World::new();
    let (held, release) = hold(&world.codex.reading);
    world.turn_on();
    held.recv_timeout(LONG).unwrap();
    let context = world.context();
    let started = Instant::now();
    assert!(context.status().unwrap().enabled);
    assert!(context.find(find("환불")).unwrap().excerpts.is_empty());
    assert_eq!(context.list().unwrap().projects.len(), 2);
    assert!(!context.configure(configure(false)).unwrap().enabled);
    context.shutdown();
    assert!(started.elapsed() < PROMPT, "{:?}", started.elapsed());
    drop(release);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(world.codex.reads.lock().unwrap().len(), 1);
    assert!(!world.stored("화분에") && !world.stored(REFUND));
}

#[test]
fn a_list_waits_for_codex_to_start_and_no_other_request_waits_for_the_list() {
    let mut world = World::new();
    world.turn_on();
    world.collected(3);
    let booking = world.project("sample-booking");
    world.restart_before_codex();
    let context = world.context();
    let readiness = &world.codex.readiness;
    let listing = world.waiting(|context| context.list());
    let started = Instant::now();
    assert!(context.status().unwrap().enabled);
    assert_eq!(context.find(find("좌석")).unwrap().excerpts.len(), 1);
    let lock = LockRequest {
        project_id: booking.id.clone(),
        locked: true,
        expected_generation: booking.generation,
    };
    context.lock(lock).unwrap();
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(!listing.is_finished());
    readiness.send_replace(GatewayUpstreamReadiness::Ready);
    // 기다리는 동안 잠근 것까지 담은 목록이다.
    let projects = listing.join().unwrap().unwrap().projects;
    assert_eq!(projects.len(), 2);
    let listed = projects.iter().find(|it| it.project.id == booking.id);
    assert!(listed.unwrap().project.locked);

    // 뜨지 못하면 기다리던 목록이 바로 끝나고, 그 뒤의 목록은 기다리지 않는다.
    readiness.send_replace(GatewayUpstreamReadiness::Starting);
    let listing = world.waiting(|context| context.list());
    let started = Instant::now();
    readiness.send_replace(GatewayUpstreamReadiness::Unavailable);
    list_unavailable(listing.join().unwrap());
    assert!(started.elapsed() < Duration::from_secs(1));
    let started = Instant::now();
    list_unavailable(context.list());
    assert!(started.elapsed() < Duration::from_secs(1));
}

/// 켜기도 목록을 읽는다. 끄기는 읽지 않으므로 Codex 가 없어도 곧바로 된다.
#[test]
fn turning_on_waits_for_codex_to_start_and_turning_off_never_does() {
    let mut world = World::new();
    world.restart_before_codex();
    let context = world.context();
    let readiness = &world.codex.readiness;
    let turning = world.waiting(|context| context.configure(configure(true)));
    assert!(!context.status().unwrap().enabled);
    readiness.send_replace(GatewayUpstreamReadiness::Ready);
    assert!(turning.join().unwrap().unwrap().enabled);

    readiness.send_replace(GatewayUpstreamReadiness::Starting);
    let started = Instant::now();
    assert!(!context.configure(configure(false)).unwrap().enabled);
    assert!(started.elapsed() < Duration::from_secs(1));

    // 뜨지 못하면 기다리던 켜기가 곧바로 거절되고 꺼진 채로 있다. 그 뒤에는 기다리지 않는다.
    let turning = world.waiting(|context| context.configure(configure(true)));
    let started = Instant::now();
    readiness.send_replace(GatewayUpstreamReadiness::Unavailable);
    list_unavailable(turning.join().unwrap());
    list_unavailable(context.configure(configure(true)));
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(!context.status().unwrap().enabled);
}

/// 끈 뒤에도 앞의 답은 화면에 있다. 가릴 이름은 장부에 남아 있다 (#4705).
#[test]
fn a_locked_name_is_still_known_after_context_is_turned_off() {
    let world = World::new();
    world.turn_on();
    world.collected(3);
    let booking = world.project("sample-booking");
    let lock = LockRequest {
        project_id: booking.id,
        locked: true,
        expected_generation: booking.generation,
    };
    world.context().lock(lock).unwrap();
    world.context().configure(configure(false)).unwrap();
    let names = world.context().locked_names().unwrap();
    assert_eq!(names.mask("sample-booking 의 일"), "(잠긴 프로젝트) 의 일");
}

/// 물음이 부르는 것이다. 장부만 읽어 바로 답하고, 밖에서 생긴 대화는 그 뒤에 찾는다. 턴이 도는 동안에도 찾는다.
#[test]
fn a_question_does_not_wait_for_the_sources_and_new_talks_from_outside_are_found_after_it() {
    let world = World::new();
    world.turn_on();
    world.collected(3);
    let context = world.context();
    let named = |name: &str| {
        let known = context.known().unwrap();
        known.into_iter().any(|it| it.name == name)
    };
    let found = |name: &str| {
        let deadline = Instant::now() + LONG;
        while !context
            .sources
            .store
            .projects()
            .unwrap()
            .iter()
            .any(|it| it.name == name)
        {
            assert!(Instant::now() < deadline, "{name}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let (listing, release) = hold(&world.codex.listing);
    world.say("talk-tea", "sample-tea", &["녹차는 따뜻하게 우립니다"]);
    let started = Instant::now();
    assert!(!named("sample-tea"));
    listing.recv_timeout(LONG).unwrap();
    // 원본의 목록이 아직 답하지 않았다.
    assert!(named("sample-booking") && !named("sample-tea"));
    assert!(started.elapsed() < Duration::from_secs(1));
    drop(release);
    found("sample-tea");
    world.collected(4);
    assert_eq!(world.texts("녹차"), ["녹차는 따뜻하게 우립니다"]);

    let watched = context.observe_turns(world.turns.clone());
    let turn = watched.observe_connection();
    turn.thread_snapshot("talk-seat", &world.folder("sample-booking"), Some(true));
    world.say("talk-cake", "sample-cake", &["케이크는 화요일에 굽습니다"]);
    assert!(!named("sample-cake"));
    found("sample-cake");
    assert!(world.texts("케이크").is_empty());
}

#[test]
fn a_running_turn_holds_reading_until_it_ends_or_its_connection_does() {
    let world = World::new();
    let watched = world.context().observe_turns(world.turns.clone());
    let folder = world.folder("sample-booking");
    let first = watched.clone().observe_connection();
    first.thread_snapshot("talk-refund", &folder, Some(true));
    world.turn_on();
    std::thread::sleep(Duration::from_millis(100));
    assert!(world.codex.reads.lock().unwrap().is_empty());
    first.turn_running("talk-refund", false);
    world.collected(3);

    // 끝까지 읽은 대화에 말이 더해졌다. 턴의 끝이 그 뒤만 읽게 한다.
    first.turn_running("talk-refund", true);
    world.reads_after("단체 환불은 따로 정합니다", || {
        first.turn_running("talk-refund", false);
    });

    // 끝을 보지 못하고 접속이 사라지거나 구독을 멈춰도, 다 읽은 대화의 새 말을 읽는다.
    first.turn_running("talk-refund", true);
    world.reads_after("쿠폰은 받지 않습니다", || {
        first.forget_thread("talk-refund")
    });
    let second = watched.clone().observe_connection();
    second.thread_snapshot("talk-refund", &folder, Some(true));
    world.reads_after("영수증은 문자로 보냅니다", || drop(second));

    // 접속이 없는 사이에 턴이 끝났다. 그 대화를 다시 열 때 읽는다.
    let third = watched.observe_connection();
    world.reads_after("주차는 두 시간입니다", || {
        third.thread_snapshot("talk-refund", &folder, Some(false));
    });
}

#[test]
fn a_failing_source_is_not_retried_until_something_happens() {
    let world = World::new();
    world.turn_on();
    world.collected(3);
    world.codex.down.store(true, Ordering::SeqCst);
    let watched = world.context().observe_turns(world.turns.clone());
    let watched = watched.observe_connection();
    let lists = world.codex.lists.load(Ordering::SeqCst);
    world.say("talk-seat", "sample-booking", &["좌석을 열 개로 늘립니다"]);
    watched.turn_running("talk-seat", false);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(world.codex.lists.load(Ordering::SeqCst), lists + 1);
    list_unavailable(world.context().list());
    assert!(world.context().status().unwrap().enabled);
    world.codex.down.store(false, Ordering::SeqCst);
    watched.turn_running("talk-refund", false);
    let deadline = Instant::now() + LONG;
    while !world.texts("열 개로").iter().any(|it| it.contains("열 개")) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn an_unreadable_ledger_or_index_is_an_error_and_not_off_or_empty() {
    let mut world = World::new();
    world.turn_on();
    world.collected(3);
    world.stop();
    // 파일의 표식만 제자리에서 덮는다. `fs::write` 는 파일을 먼저 비우고, 0바이트 파일은 새 장부이다: 그 틈에 읽은
    // 모으는 스레드가 꺼진 장부를 적는다.
    let files = world.files();
    let mark = |name: &str, mark: [u8; 16]| {
        let mut file = std::fs::OpenOptions::new();
        let mut file = file.write(true).open(files.join(name)).unwrap();
        file.write_all(&mark).unwrap();
    };
    const GOOD: [u8; 16] = *b"SQLite format 3\0";
    mark("talk-index.sqlite", [7; 16]);
    mark("context.sqlite", [7; 16]);
    world.start();
    storage_error(world.context().status());
    storage_error(world.context().list());
    storage_error(world.context().configure(configure(true)));
    storage_error(world.context().configure(configure(false)));
    // 장부를 고치면 다시 켜지 않아도 답한다. 색인은 아직 열지 못한다.
    mark("context.sqlite", GOOD);
    assert!(world.context().status().unwrap().enabled);
    storage_error(world.context().list());
    storage_error(world.context().find(find("환불")));
    mark("talk-index.sqlite", GOOD);
    assert_eq!(world.context().list().unwrap().projects.len(), 2);
}

#[test]
fn a_quote_is_checked_in_the_one_original_item_of_its_project() {
    let world = World::new();
    world.turn_on();
    world.collected(3);
    let booking = world.project("sample-booking");
    let memo = world.project("sample-memo");
    let put = |project: &Project, source_ref: &str, text: &str| {
        let request = piece(project, SourceKind::Talk, source_ref, text);
        world.context().put_piece(request).map(|_| ())
    };
    let refused = |reason: &str| Err(ProjectContextError::Refused(reason.into()));
    let right = &*talk_item("talk-refund", 1);
    assert_eq!(put(&booking, right, "전액 환불"), Ok(()));
    assert_eq!(
        put(&booking, &talk_item("talk-refund", 0), "전액 환불"),
        refused("quote_missing")
    );
    for (project, source_ref) in [
        (&booking, talk_item("talk-refund", 9)),
        (&booking, talk_item("talk-unknown", 1)),
        (&booking, right.replace("codex", "claude")),
        (&booking, "talk-refund".to_owned()),
        (&memo, right.to_owned()),
    ] {
        assert_eq!(
            put(project, &source_ref, "사흘 전까지"),
            refused("source_missing"),
            "{source_ref}"
        );
    }
    let request = piece(&booking, SourceKind::File, "README.md", "전액 환불");
    assert_eq!(
        world.context().put_piece(request).map(|_| ()),
        refused("source_missing")
    );
    world.codex.down.store(true, Ordering::SeqCst);
    assert_eq!(
        put(&booking, right, "사흘 전까지"),
        refused("source_missing")
    );
    world.codex.down.store(false, Ordering::SeqCst);
    let request = ClearIndexRequest { project_id: None };
    world.context().clear_index(request).unwrap();
    assert_eq!(put(&booking, right, "사흘 전까지"), Ok(()));
    assert_eq!(put(&memo, right, "사흘 전까지"), refused("source_missing"));
}

/// 긴 대화에서 인용을 확인하는 동안에도 찾기와 잠그기가 답한다. 그 사이에 잠그거나 잊거나 끈 프로젝트에는 적지 않는다.
#[test]
fn a_quote_that_is_being_checked_holds_nothing_and_is_checked_again_before_it_is_kept() {
    type Change = fn(&ProjectContext, &Project);
    let changes: [(Change, Option<ProjectContextError>); 4] = [
        (|_, _| (), None),
        (
            |context, project| {
                let locked = context.lock(LockRequest {
                    project_id: project.id.clone(),
                    locked: true,
                    expected_generation: project.generation,
                });
                assert!(locked.unwrap().locked);
            },
            Some(ProjectContextError::Stale),
        ),
        (
            |context, project| {
                let forgotten = context.forget(ForgetRequest {
                    project_id: project.id.clone(),
                    expected_generation: project.generation,
                });
                forgotten.unwrap();
            },
            Some(ProjectContextError::Stale),
        ),
        (
            |context, _| assert!(!context.configure(configure(false)).unwrap().enabled),
            Some(ProjectContextError::Disabled),
        ),
    ];
    for (change, refused) in changes {
        let world = World::new();
        world.turn_on();
        world.collected(3);
        let booking = world.project("sample-booking");
        let quote = talk_item("talk-refund", 1);
        let request = piece(&booking, SourceKind::Talk, &quote, REFUND);
        let (reading, release) = hold(&world.codex.reading);
        let context = world.context();
        let putting = std::thread::spawn(move || context.put_piece(request));
        reading.recv_timeout(LONG).unwrap();
        let asked = Instant::now();
        assert_eq!(world.texts("좌석").len(), 1);
        change(&world.context(), &booking);
        assert!(asked.elapsed() < PROMPT);
        drop(release);
        assert_eq!(putting.join().unwrap().err(), refused);
        let kept = if refused.is_some() { 0 } else { 1 };
        world.turn_on();
        assert_eq!(world.context().list().unwrap().pieces.len(), kept);
    }
}

/// 찾기의 잠금과 모으기의 잠금을 거꾸로 잡는 길이 있으면 여기서 멈춘다.
#[test]
fn requests_turns_and_collection_together_never_deadlock() {
    let world = World::new();
    world.turn_on();
    let booking = world.project("sample-booking");
    let memo = world.project("sample-memo");
    let (done, finished) = channel::<()>();
    type Work = Box<dyn Fn(&ProjectContext, usize) + Send>;
    let run = |work: Work| {
        let (context, done) = (world.context(), done.clone());
        std::thread::spawn(move || {
            (0..40).for_each(|turn| work(&context, turn));
            drop(done);
        });
    };
    run(Box::new(|context, turn| {
        let _ = context.configure(configure(turn % 4 != 0));
    }));
    run(Box::new(|context, _| {
        let _ = (context.list(), context.status());
    }));
    run(Box::new(move |context, turn| {
        let _ = context.find(find("환불"));
        let quote = &talk_item("talk-refund", 1);
        let _ = context.put_piece(piece(&booking, SourceKind::Talk, quote, REFUND));
        let _ = context.set_reading(turn % 3 != 0);
    }));
    run(Box::new(move |context, turn| {
        let project_id = memo.id.clone();
        if turn == 20 {
            let expected_generation = memo.generation;
            let _ = context.forget(ForgetRequest {
                project_id,
                expected_generation,
            });
        } else if turn % 10 == 0 {
            let project_id = Some(project_id);
            let _ = context.clear_index(ClearIndexRequest { project_id });
        }
        std::thread::sleep(Duration::from_millis(2));
    }));
    let turns = world.turns.clone();
    run(Box::new(move |context, turn| {
        let watched = context.observe_turns(turns.clone()).observe_connection();
        watched.thread_snapshot("talk-seat", "/work/sample", Some(turn % 2 == 0));
        watched.turn_running("talk-refund", false);
    }));
    drop(done);
    let ended = finished.recv_timeout(Duration::from_secs(60));
    assert_eq!(ended, Err(RecvTimeoutError::Disconnected), "deadlock");
    world.turn_on();
    world.context().set_reading(true).unwrap();
    let deadline = Instant::now() + LONG;
    // 환불은 조각이 답한다.
    while world.texts("좌석").is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
}
