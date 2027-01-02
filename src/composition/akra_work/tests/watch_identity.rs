//! A completed work may later adopt a different check. Old execution history
//! must never become authority for the new repair.
use super::*;
use crate::application::port::inbound::akra_work_host_port::WORK_WATCH_METHOD;
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotRequest;
use crate::application::port::outbound::akra_work_code_port::{
    AkraWorkCodePort, CodeFile, PinnedFile,
};
use crate::application::port::outbound::akra_work_project_port::{
    AkraWorkProjectPort, RepositoryIssue,
};
use crate::application::port::outbound::akra_work_store_port::{WatchRecord, WorkChange};
use crate::composition::project_context::tests::World as ContextWorld;
use crate::domain::akra_work::attempt::{
    Attempt, MessageKind, Receipt, ReceiptTarget, Role, SentMessage, Throw, ThrowMessage,
};
use crate::domain::akra_work::speech::ProjectKey;
use crate::domain::akra_work::watch::{
    CheckOutcome, RecheckResult, RepairMode, Watch, WatchAccess, WatchEvent, WatchPolicy,
    WatchState,
};
use crate::domain::akra_work::{ChunkState, Work, WorkStage};
use std::time::Duration;

const ID: &str = "identity-work";
const PATH: &str = "preferences.json";

struct Paused;
impl AkraWorkBotPort for Paused {
    fn old_codex(&self) -> Option<String> {
        Some("fixture-paused".into())
    }
    fn read(&self, _: AkraWorkBotRequest<'_>, _: &AtomicBool, _: Duration) -> Result<String> {
        panic!("identity verification must never call a model")
    }
}

#[derive(Default)]
struct Code {
    healthy: AtomicBool,
    head_reads: AtomicUsize,
    read_head: tokio::sync::Notify,
}

impl Code {
    async fn wait_for_head_read(&self, previous: usize) {
        tokio::time::timeout(Duration::from_secs(20), async {
            while self.head_reads.load(Ordering::SeqCst) <= previous {
                self.read_head.notified().await;
            }
        })
        .await
        .expect("the actual background watch scanner must begin");
    }
}
impl AkraWorkCodePort for Code {
    fn paths(&self, _: &WorkRepository) -> Result<Vec<String>> {
        unreachable!()
    }
    fn read(&self, _: &WorkRepository, _: &[String]) -> Result<Vec<CodeFile>> {
        unreachable!()
    }
    fn read_at(&self, _: &str, revision: &str, path: &str) -> Result<Option<PinnedFile>> {
        if path != PATH {
            return Ok(None);
        }
        let baseline = "a".repeat(40);
        let failed = "b".repeat(40);
        let healthy = "c".repeat(40);
        let sha = if revision == "origin/dev" {
            self.head_reads.fetch_add(1, Ordering::SeqCst);
            self.read_head.notify_one();
            if self.healthy.load(Ordering::SeqCst) {
                healthy.clone()
            } else {
                failed.clone()
            }
        } else {
            revision.into()
        };
        let value = match sha.as_str() {
            x if x == baseline || x == healthy => true,
            x if x == failed => false,
            _ => return Ok(None),
        };
        Ok(Some(PinnedFile {
            commit: sha,
            text: json!({"flag":value,"other":value,"stable":true}).to_string(),
        }))
    }
}

struct Projects {
    key: ProjectKey,
    name: String,
    repo: WorkRepository,
}
impl AkraWorkProjectPort for Projects {
    fn lock_changes(&self) -> u64 {
        0
    }
    fn local(&self, key: &ProjectKey) -> Result<(String, String, String), RepositoryIssue> {
        if key != &self.key {
            return Err(RepositoryIssue::Changed);
        }
        Ok((
            self.name.clone(),
            self.repo.workspace.0.clone(),
            self.repo.base_branch.0.clone(),
        ))
    }
    fn resolve(
        &self,
        key: &ProjectKey,
        expected: Option<&WorkRepository>,
    ) -> Result<(String, WorkRepository), RepositoryIssue> {
        if key != &self.key || expected.is_some_and(|repo| repo != &self.repo) {
            return Err(RepositoryIssue::Changed);
        }
        Ok((self.name.clone(), self.repo.clone()))
    }
}

fn open(world: &mut World, context: Arc<ProjectContext>, projects: Arc<Projects>, code: Arc<Code>) {
    let bot = Arc::new(Paused);
    let account = Arc::new(|| Some(ACCOUNT.into()));
    let github = world.github.clone();
    let clock = world.clock.clone();
    let repo = projects.repo.clone();
    let name = projects.name.clone();
    let host = open_host(
        &world.home.0,
        world.dots.clone(),
        world.settings.clone(),
        account,
        PullConnections {
            reader: Box::new(move |_| Ok(github.clone())),
            cycle: Some(bot.clone()),
            kernel: world.kernel.clone(),
        },
        Box::new(move |_| Ok((name.clone(), repo.clone()))),
        Arc::new(move || clock.load(Ordering::SeqCst)),
        Some(context),
        false,
    )
    .unwrap();
    host.connect_many_projects(true, Some(projects)).unwrap();
    host.start_planning(bot, world.settings.clone(), code);
    world.host = Some(host);
}

fn integrated(attempt: &Attempt, sha: String, result: ReceiptResult) -> Receipt {
    Receipt {
        attempt_id: attempt.id.clone(),
        result,
        line: "fixture integrated proof".into(),
        refs: vec![],
        touches: attempt.chunk_id.iter().cloned().collect(),
        target: Some(ReceiptTarget::Integrated {
            sha,
            repair_proof: None,
        }),
        revision: attempt.revision,
    }
}

fn live_work(world: &World) -> Work {
    world.ledger().work(ID).unwrap().unwrap()
}

fn watched(world: &World) -> crate::application::port::outbound::akra_work_store_port::WatchRecord {
    world
        .ledger()
        .many()
        .unwrap()
        .watches()
        .unwrap()
        .into_iter()
        .find(|row| row.work_id == ID)
        .unwrap()
}

/// Write the previous release's row shape only after the test host has been
/// stopped. This is synthetic fixture data, not a product migration shortcut.
fn omit_legacy_adoption(world: &World) {
    let mut value = serde_json::to_value(watched(world)).unwrap();
    write_legacy_row(world, &mut value);
}

fn write_legacy_row(world: &World, value: &mut Value) {
    value
        .as_object_mut()
        .unwrap()
        .remove("adoptionVersion")
        .unwrap();
    let database = work_directory(&world.home.0).join("akra-work.db");
    let fixture = rusqlite::Connection::open(database).unwrap();
    assert_eq!(
        fixture
            .execute(
                "UPDATE work_watch SET payload=?1 WHERE work_id=?2",
                rusqlite::params![serde_json::to_string(&value).unwrap(), ID]
            )
            .unwrap(),
        1
    );
}

fn request(world: &World, action: &str, pointer: Option<&str>) -> Value {
    let work = live_work(world);
    let row = world
        .ledger()
        .many()
        .unwrap()
        .watches()
        .unwrap()
        .into_iter()
        .find(|r| r.work_id == work.id);
    let mut request = json!({"action":action,"workId":work.id,"version":row.map_or(0,|r|r.version),"workVersion":work.version});
    if let Some(pointer) = pointer {
        request["path"] = json!(PATH);
        request["pointer"] = json!(pointer);
    }
    request
}

async fn action(world: &World, name: &str, pointer: Option<&str>) -> Value {
    ask(
        world.host(),
        WORK_WATCH_METHOD,
        request(world, name, pointer),
    )
    .await
    .unwrap()
}

fn reject_adoption_rewrite(world: &World) {
    use crate::application::port::outbound::akra_work_store_port::AkraWorkStoreError;
    let old = watched(world);
    let mut forged = old.clone();
    let current = live_work(world);
    forged.version += 1;
    forged.adoption_version = Some(
        old.adoption_version
            .map_or(current.version, |version| version + 1),
    );
    assert!(matches!(
        world
            .ledger()
            .many()
            .unwrap()
            .set_watch(&current, old.version, Some(&forged), false),
        Err(AkraWorkStoreError::Stale)
    ));
    assert_eq!(watched(world), old);
}

async fn reject_historical_collision(world: &World) {
    use sha2::{Digest, Sha256};
    let row = watched(world);
    let adoption = row.adoption_version.unwrap();
    let problem = row.watch.problem().unwrap().id;
    let digest = Sha256::digest(
        serde_json::to_vec(&(row.watch.target(), row.watch.check(), adoption)).unwrap(),
    );
    let id = format!("{ID}/watch/{adoption}-{digest:x}-{}-{problem}", row.version);
    let mut work = live_work(world);
    let mut historical = work.chunks[0].clone();
    historical.id = id.clone();
    historical.state = ChunkState::Dropped;
    historical.attempt_id = None;
    historical.pull = None;
    work.chunks.push(historical);
    world
        .ledger()
        .save(&mut work, WorkChange::default())
        .unwrap();
    let before = live_work(world);
    assert!(
        ask::<Value>(
            world.host(),
            WORK_WATCH_METHOD,
            request(world, "once", None)
        )
        .await
        .unwrap_err()
        .contains("repair identity already used")
    );
    assert_eq!(live_work(world), before);
    assert_eq!(watched(world), row);
    // Remove only the synthetic test-injected historical collision before
    // retrying the ordinary new repair. Product code never erases history.
    work.chunks.retain(|chunk| chunk.id != id);
    world
        .ledger()
        .save(&mut work, WorkChange::default())
        .unwrap();
}

/// Persist the prior repair as completed using synthetic receipts. The cycle
/// is deliberately paused, so the fixture neither dispatches nor merges.
fn complete_fixture(world: &World, chunk_id: &str, number: u64) -> String {
    let mut work = live_work(world);
    let revision = work.revision;
    let chunk = work
        .chunks
        .iter_mut()
        .find(|chunk| chunk.id == chunk_id)
        .unwrap();
    let attempt_id = format!("{chunk_id}/fixture-{number}");
    let message_id = format!("old-message-{number}");
    let pull = PullRef {
        repository_id: work.repository.as_ref().unwrap().id.0.clone(),
        number,
        head_sha: "c".repeat(40),
    };
    let attempt = Attempt {
        id: attempt_id.clone(),
        work_id: work.id.clone(),
        chunk_id: Some(chunk_id.into()),
        role: Role::Build,
        engine: Engine::Dot,
        revision,
        throw: Some(Throw {
            dot_id: "dot-1".into(),
            room_id: "room-1".into(),
            account: ACCOUNT.into(),
            messages: vec![ThrowMessage {
                request_id: format!("{attempt_id}/first"),
                kind: MessageKind::First,
                text: "old fixture request".into(),
                sent: Some(SentMessage {
                    message_id: message_id.clone(),
                    at: START,
                    service_time: true,
                }),
                not_sent: false,
            }],
        }),
        ..cycle::attempt()
    };
    chunk.state = ChunkState::Merged;
    chunk.attempt_id = Some(attempt_id);
    chunk.pull = Some(pull);
    work.stage = WorkStage::Done;
    let receipt = integrated(&attempt, "c".repeat(40), ReceiptResult::Done);
    world
        .ledger()
        .save(
            &mut work,
            WorkChange {
                attempts: &[attempt],
                receipt: Some(&receipt),
                ..Default::default()
            },
        )
        .unwrap();
    message_id
}

async fn setup() -> (World, ContextWorld, Arc<Projects>, Arc<Code>) {
    let context = ContextWorld::new();
    context.turn_on();
    context.collected(3);
    let booking = context.project("sample-booking");
    let mut world = World::new();
    let mut settings = world.settings.load();
    settings.on = vec![Engine::Dot, Engine::Codex];
    world.settings.save(&settings).unwrap();
    world.stop().await;

    let mut work = cycle::work(ID, &[]);
    let key = ProjectKey {
        id: booking.id,
        generation: booking.generation,
    };
    let repo = WorkRepository {
        base_branch: "dev".into(),
        ..work.repository.clone().unwrap()
    };
    let projects = Arc::new(Projects {
        key: key.clone(),
        name: work.project.clone(),
        repo: repo.clone(),
    });
    work.project_id = Some(key);
    work.repository = Some(repo);
    work.stage = WorkStage::Done;
    work.decisions.clear();
    let proof = Attempt {
        id: "original-integrated-review".into(),
        work_id: work.id.clone(),
        role: Role::Review,
        revision: work.revision,
        ..cycle::attempt()
    };
    let receipt = integrated(&proof, "a".repeat(40), ReceiptResult::Pass);
    world
        .ledger()
        .save(
            &mut work,
            WorkChange {
                attempts: &[proof],
                receipt: Some(&receipt),
                ..Default::default()
            },
        )
        .unwrap();
    let code = Arc::new(Code::default());
    open(
        &mut world,
        context.context(),
        projects.clone(),
        code.clone(),
    );

    (world, context, projects, code)
}

// Simulate a long-running watch close to its call limit without doing 511
// homogeneous reads. Construct the domain transitions, not a malformed JSON
// budget. The current adopted check and its proof remain exactly the same.
fn bounded_healthy_watch(row: &WatchRecord, calls: u32) -> Watch {
    let check = row.watch.check().clone();
    let target = row.watch.target().clone();
    let observation = row.watch.observation().unwrap().clone();
    let access = WatchAccess {
        target: target.clone(),
        decision: check.decision.clone(),
        policy_version: 1,
        readable_projects: vec![target.project.clone()],
        enabled: true,
        cycle_enabled: true,
        allowed_dots: vec!["dot-1".into()],
        current_head: observation.head.clone(),
        current_sources: observation.sources.clone(),
        now: observation.at,
    };
    let mut watch = Watch::new(
        target,
        check,
        WatchPolicy {
            version: 1,
            read: true,
            recheck: true,
            until: i64::MAX,
            calls,
            repair: RepairMode::Notify,
        },
    )
    .unwrap();
    watch
        .apply(watch.version(), &access, WatchEvent::Observe(observation))
        .unwrap();
    watch
        .apply(
            watch.version(),
            &access,
            WatchEvent::ReserveRecheck {
                request_id: "fixture-budget-healthy".into(),
            },
        )
        .unwrap();
    let ticket = watch.pending().unwrap().clone();
    watch
        .apply(
            watch.version(),
            &access,
            WatchEvent::Rechecked(RecheckResult {
                ticket,
                outcome: CheckOutcome::Passed,
                evidence: access.current_head.as_ref().unwrap().clone(),
                at: access.now,
            }),
        )
        .unwrap();
    assert_eq!(watch.budget().sends_left, calls - 1);
    watch
}

fn set_bounded_watch(world: &World, calls: u32) -> WatchRecord {
    let mut row = watched(world);
    let version = row.version;
    row.watch = bounded_healthy_watch(&row, calls);
    row.version += 1;
    world
        .ledger()
        .many()
        .unwrap()
        .set_watch(&live_work(world), version, Some(&row), false)
        .unwrap();
    row
}

async fn another_healthy_watch(world: &World) -> String {
    let mut other = live_work(world);
    other.id = "z-unrelated-watch".into(); // second in the SQL scan
    other.version = 0;
    let proof = Attempt {
        id: "unrelated-integrated-review".into(),
        work_id: other.id.clone(),
        role: Role::Review,
        revision: other.revision,
        ..cycle::attempt()
    };
    let receipt = integrated(&proof, "a".repeat(40), ReceiptResult::Pass);
    world
        .ledger()
        .save(
            &mut other,
            WorkChange {
                attempts: &[proof],
                receipt: Some(&receipt),
                ..Default::default()
            },
        )
        .unwrap();
    let cards: Value = ask(
        world.host(),
        WORK_WATCH_METHOD,
        json!({"action":"register","workId":other.id,"version":0,
            "workVersion":other.version,"path":PATH,"pointer":"/stable"}),
    )
    .await
    .unwrap();
    assert_eq!(cards.as_array().unwrap().len(), 2);
    other.id
}

#[tokio::test]
async fn last_recheck_is_published_without_reserving_repair_or_starving_the_next_watch() {
    let (mut world, context, projects, code) = setup().await;
    code.healthy.store(true, Ordering::SeqCst);
    action(&world, "register", Some("/flag")).await;
    action(&world, "grant", None).await;
    let other_id = another_healthy_watch(&world).await;
    world.stop().await;
    let before = set_bounded_watch(&world, 2);
    assert_eq!(before.repairs_left, 2);
    assert_eq!(before.watch.budget().sends_left, 1);
    let work = live_work(&world);
    let previous = code.head_reads.load(Ordering::SeqCst);
    code.healthy.store(false, Ordering::SeqCst);
    open(
        &mut world,
        context.context(),
        projects.clone(),
        code.clone(),
    );
    // Wait for the actual automatic scan, not a manual list (which would
    // otherwise consume the final recheck itself and hide the failure).
    code.wait_for_head_read(previous).await;
    world.stop().await;
    let observed = watched(&world);
    let other = world
        .ledger()
        .many()
        .unwrap()
        .watches()
        .unwrap()
        .into_iter()
        .find(|row| row.work_id == other_id)
        .unwrap();
    assert_eq!(
        (
            observed.watch.state(),
            observed.watch.budget().sends_left,
            observed.last_commit.as_str(),
            other.watch.state(),
            other.last_commit.as_str(),
        ),
        (
            WatchState::ReproducedFailure,
            0,
            "b".repeat(40).as_str(),
            WatchState::Passed,
            "b".repeat(40).as_str(),
        ),
        "last recheck must persist and the next watch must still be observed"
    );
    assert!(observed.follow_up.is_none());
    assert!(observed.repairs_left <= before.repairs_left);
    assert!(observed.deadline <= before.deadline);
    assert_eq!(live_work(&world), work);
    assert_eq!(world.dots.sends(), 0);

    open(&mut world, context.context(), projects, code);
    let cards = action(&world, "list", None).await;
    assert_eq!(cards.as_array().unwrap().len(), 2);
    let exhausted = cards
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["workId"] == ID)
        .unwrap();
    assert_eq!(exhausted["status"], "changed");
    assert_eq!(exhausted["ready"], false);
    for name in ["once", "grant"] {
        let attempt: Result<Value, String> =
            ask(world.host(), WORK_WATCH_METHOD, request(&world, name, None)).await;
        assert!(
            attempt.is_err(),
            "{name} must not recharge an exhausted watch"
        );
    }
    assert_eq!(watched(&world), observed);
    assert_eq!(live_work(&world), work);
    assert_eq!(world.dots.sends(), 0);
}

#[tokio::test]
async fn a_passing_watch_with_no_calls_cannot_obtain_an_automatic_grant() {
    let (mut world, context, projects, code) = setup().await;
    code.healthy.store(true, Ordering::SeqCst);
    action(&world, "register", Some("/flag")).await;
    world.stop().await;
    let before = set_bounded_watch(&world, 1);
    assert_eq!(before.watch.budget().sends_left, 0);
    assert_eq!(before.repairs_left, 0);
    open(&mut world, context.context(), projects, code);
    let card = action(&world, "list", None).await;
    let attempt: Result<Value, String> = ask(
        world.host(),
        WORK_WATCH_METHOD,
        request(&world, "grant", None),
    )
    .await;
    assert_eq!((&card[0]["ready"], attempt.is_err()), (&json!(false), true));
    assert_eq!(watched(&world), before);
    assert_eq!(world.dots.sends(), 0);
}

#[tokio::test]
async fn the_last_call_already_reserved_for_repair_does_not_close_the_active_repair() {
    let (mut world, context, projects, code) = setup().await;
    code.healthy.store(true, Ordering::SeqCst);
    action(&world, "register", Some("/flag")).await;
    world.stop().await;
    let before = set_bounded_watch(&world, 3);
    assert_eq!(before.watch.budget().sends_left, 2);
    open(&mut world, context.context(), projects, code.clone());
    code.healthy.store(false, Ordering::SeqCst);
    let changed = action(&world, "list", None).await;
    assert_eq!(changed[0]["status"], "changed");
    assert_eq!(changed[0]["ready"], true);
    assert_eq!(watched(&world).watch.budget().sends_left, 1);
    let reserved = action(&world, "once", None).await;
    let row = watched(&world);
    assert_eq!(row.watch.budget().sends_left, 0);
    assert!(row.follow_up.is_some());
    assert_eq!(live_work(&world).stage, WorkStage::Doing);
    assert_eq!(reserved[0]["status"], "approved");
    assert_eq!(reserved[0]["ready"], true);
    assert_eq!(action(&world, "list", None).await, reserved);
    assert_eq!(watched(&world), row);
    assert_eq!(world.dots.sends(), 0);
}

/// Seed an already-sent attempt and its matching message in the synthetic
/// ledger/room. No call to the Dot send port is involved.
fn active_fixture(world: &World, chunk_id: &str) -> Attempt {
    let mut work = live_work(world);
    let chunk = work.chunks.last_mut().unwrap();
    assert_eq!(chunk.id, chunk_id);
    let id = format!("{chunk_id}/fixture-active");
    let request_id = format!("{id}/first");
    let message_id = format!("{id}/room-message");
    let at = world.clock.load(Ordering::SeqCst);
    let text = "fixture submitted repair".to_owned();
    world.dots.room.lock().unwrap().push(DotMessage {
        id: message_id.clone(),
        created_at: DateTime::from_timestamp_millis(at).unwrap().to_rfc3339(),
        author: "Me".into(),
        from_dot: false,
        text: text.clone(),
        reply_to: None,
        thread_attachments: vec![],
        sender_id: "me".into(),
        request_id: Some(request_id.clone()),
    });
    let attempt = Attempt {
        id: id.clone(),
        work_id: work.id.clone(),
        chunk_id: Some(chunk_id.into()),
        role: Role::Build,
        engine: Engine::Dot,
        revision: chunk.revision,
        state: AttemptState::Thrown,
        started_at: at,
        throw: Some(Throw {
            dot_id: "dot-1".into(),
            room_id: "room-1".into(),
            account: ACCOUNT.into(),
            messages: vec![ThrowMessage {
                request_id,
                kind: MessageKind::First,
                text,
                sent: Some(SentMessage {
                    message_id,
                    at,
                    service_time: true,
                }),
                not_sent: false,
            }],
        }),
        ..cycle::attempt()
    };
    chunk.state = ChunkState::Building;
    chunk.attempt_id = Some(id);
    work.budget.sends_left -= 1;
    world
        .ledger()
        .save(
            &mut work,
            WorkChange {
                attempts: std::slice::from_ref(&attempt),
                ..Default::default()
            },
        )
        .unwrap();
    attempt
}

#[tokio::test]
async fn old_format_active_repair_attempt_and_receipt_survive_restart() {
    let (mut world, context, projects, code) = setup().await;
    action(&world, "register", Some("/flag")).await;
    let before = watched(&world);
    let old_id = format!(
        "{ID}/watch/{}-{}",
        before.version,
        before.watch.problem().unwrap().id
    );
    action(&world, "once", None).await;
    world.stop().await;
    // Recreate the previous release's exact reservation ID throughout its
    // serialized state, including the domain repair request ID.
    let row = watched(&world);
    let new_id = row.follow_up.as_ref().unwrap();
    let mut legacy: Value = serde_json::from_str(
        &serde_json::to_string(&row)
            .unwrap()
            .replace(new_id, &old_id),
    )
    .unwrap();
    write_legacy_row(&world, &mut legacy);
    let mut work = live_work(&world);
    work.chunks.last_mut().unwrap().id = old_id.clone();
    world
        .ledger()
        .save(&mut work, WorkChange::default())
        .unwrap();
    let attempt = active_fixture(&world, &old_id);
    let receipt = Receipt {
        attempt_id: attempt.id.clone(),
        result: ReceiptResult::Quiet,
        line: "fixture prior observation".into(),
        refs: vec![],
        touches: vec![old_id.clone()],
        target: None,
        revision: attempt.revision,
    };
    world
        .ledger()
        .save(
            &mut live_work(&world),
            WorkChange {
                receipt: Some(&receipt),
                ..Default::default()
            },
        )
        .unwrap();
    let original = live_work(&world);
    let legacy_row = watched(&world);
    assert!(legacy_row.adoption_version.is_none());
    let original_attempts = world.ledger().attempts(Some(ID)).unwrap();
    let original_receipts = world.ledger().receipts(ID).unwrap();
    open(&mut world, context.context(), projects, code);
    assert_eq!(watched(&world), legacy_row);
    assert_eq!(live_work(&world), original);
    assert_eq!(
        world.ledger().attempts(Some(ID)).unwrap(),
        original_attempts
    );
    assert_eq!(world.ledger().receipts(ID).unwrap(), original_receipts);
    assert!(original_attempts.contains(&attempt));
    assert!(original_receipts.contains(&receipt));
    let observed: ThrowRecord = ask(world.host(), DOTS_LOOK_METHOD, json!({"id":ID}))
        .await
        .unwrap();
    assert_eq!(observed.attempt.id, attempt.id);
    assert_eq!(observed.attempt.throw, attempt.throw);
    assert_eq!(observed.attempt.chunk_id, Some(old_id.clone()));
    assert!(observed.receipts.contains(&receipt));
    assert_eq!(watched(&world).follow_up.as_deref(), Some(old_id.as_str()));
    assert_eq!(world.dots.sends(), 0);
    assert!(world.github.merges.lock().unwrap().is_empty());
}

#[tokio::test]
async fn re_adopting_a_watch_cannot_reuse_an_old_repair_or_receipt_after_restart() {
    let (mut world, context, projects, code) = setup().await;
    let mut old_click: Option<Value> = None;
    let mut old_ids: Vec<String> = Vec::new();
    let mut old_reply: Option<String> = None;
    for (n, pointer) in ["/flag", "/flag", "/other"].into_iter().enumerate() {
        let registered = action(&world, "register", Some(pointer)).await;
        assert_eq!(registered[0]["status"], "changed");
        assert_eq!(
            watched(&world).adoption_version,
            Some(live_work(&world).version)
        );
        if n == 0 {
            world.stop().await;
            omit_legacy_adoption(&world);
            open(
                &mut world,
                context.context(),
                projects.clone(),
                code.clone(),
            );
            assert!(watched(&world).adoption_version.is_none());
        }
        reject_adoption_rewrite(&world);
        if n == 2 {
            reject_historical_collision(&world).await;
        }
        let adoption = watched(&world)
            .adoption_version
            .unwrap_or(live_work(&world).version);
        let once = request(&world, "once", None);
        if let Some(old) = old_click.as_ref() {
            assert_eq!(
                once["version"], old["version"],
                "same watch action sequence"
            );
            assert!(
                ask::<Value>(world.host(), WORK_WATCH_METHOD, old.clone())
                    .await
                    .unwrap_err()
                    .contains("stale work")
            );
        } else {
            old_click = Some(once.clone());
        }
        let reserved: Value = ask(world.host(), WORK_WATCH_METHOD, once).await.unwrap();
        let after = live_work(&world);
        let id = after.chunks.last().unwrap().id.clone();
        assert!(!old_ids.contains(&id), "duplicate repair ID on re-adoption");
        assert_eq!(reserved[0]["status"], "approved");
        assert_eq!(watched(&world).adoption_version, Some(adoption));
        assert_eq!(after.chunks.last().unwrap().state, ChunkState::Waiting);
        assert!(after.chunks.last().unwrap().attempt_id.is_none());
        assert!(after.chunks.last().unwrap().pull.is_none());

        if let Some(reply_to) = old_reply.as_ref() {
            world.reply("late fixture PR #999", reply_to);
            assert_eq!(
                ask::<ThrowRecord>(world.host(), DOTS_LOOK_METHOD, json!({"id":ID}))
                    .await
                    .unwrap_err(),
                "akra_attempt_missing"
            );
            let after_reply = live_work(&world);
            assert_eq!(after_reply.chunks.last().unwrap().id, id);
            assert!(after_reply.chunks.last().unwrap().pull.is_none());
            assert!(after_reply.chunks.last().unwrap().attempt_id.is_none());
        }

        // A legacy row with an already active reservation must not acquire a
        // new identity or rename its persisted execution on startup.
        if n == 0 {
            world.stop().await;
            omit_legacy_adoption(&world);
            open(
                &mut world,
                context.context(),
                projects.clone(),
                code.clone(),
            );
            let active = watched(&world);
            assert_eq!(active.adoption_version, None);
            reject_adoption_rewrite(&world);
            assert_eq!(active.follow_up.as_deref(), Some(id.as_str()));
            assert_eq!(live_work(&world).chunks.last().unwrap().id, id);
        }
        old_ids.push(id.clone());
        if n < 2 {
            old_reply = Some(complete_fixture(&world, &id, 41 + n as u64));
            // Reconcile the historical merge before revocation so a concurrent
            // background list does not introduce an unrelated CAS race.
            action(&world, "list", None).await;
            assert_eq!(action(&world, "revoke", None).await, json!([]));
            world.stop().await;
            open(
                &mut world,
                context.context(),
                projects.clone(),
                code.clone(),
            );
        }
    }
    // Both historical merged receipts target the now-passing exact commit.
    // Neither belongs to the new pending repair.
    code.healthy.store(true, Ordering::SeqCst);
    let external = action(&world, "list", None).await;
    assert_ne!(external[0]["status"], "restored");
    let newest = live_work(&world);
    assert_eq!(newest.chunks.last().unwrap().id, old_ids[2]);
    assert_eq!(newest.chunks.last().unwrap().state, ChunkState::Waiting);
    assert_eq!(live_work(&world).chunks.len(), 3);
    assert_eq!(world.ledger().receipts(ID).unwrap().len(), 3);

    // The new attempt now exists, with an actual persisted, distinct sent
    // message in the same fake room. A reply addressed to an old attempt must
    // not become current evidence, even if that PR exists on the right base.
    let prior_receipts = world.ledger().receipts(ID).unwrap();
    let active = active_fixture(&world, &old_ids[2]);
    world.pull(999);
    world
        .github
        .pulls
        .lock()
        .unwrap()
        .last_mut()
        .unwrap()
        .pull_request
        .base_branch = "dev".into();
    world.reply(
        "https://github.com/sample/booking/pull/999",
        old_reply.as_ref().unwrap(),
    );
    let observed: ThrowRecord = ask(world.host(), DOTS_LOOK_METHOD, json!({"id":ID}))
        .await
        .unwrap();
    assert_eq!(observed.attempt.id, active.id);
    assert!(observed.attempt.linked.is_none());
    assert!(
        observed
            .attempt
            .observation
            .as_ref()
            .unwrap()
            .replies
            .is_empty()
    );
    assert!(
        observed
            .receipts
            .iter()
            .all(|r| r.attempt_id == active.id && r.target.is_none())
    );
    let current = live_work(&world);
    assert_eq!(current.chunks.last().unwrap().state, ChunkState::Building);
    assert_eq!(
        current.chunks.last().unwrap().attempt_id.as_deref(),
        Some(active.id.as_str())
    );
    assert!(current.chunks.last().unwrap().pull.is_none());
    assert_eq!(&current.chunks[..2], &newest.chunks[..2]);
    let receipts = world.ledger().receipts(ID).unwrap();
    assert_eq!(&receipts[..prior_receipts.len()], prior_receipts.as_slice());
    assert_eq!(world.dots.sends(), 0);
    assert!(world.github.merges.lock().unwrap().is_empty());
}
