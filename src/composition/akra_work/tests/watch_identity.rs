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
use crate::application::port::outbound::akra_work_store_port::WorkChange;
use crate::composition::project_context::tests::World as ContextWorld;
use crate::domain::akra_work::attempt::{
    Attempt, MessageKind, Receipt, ReceiptTarget, Role, SentMessage, Throw, ThrowMessage,
};
use crate::domain::akra_work::speech::ProjectKey;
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
            text: json!({"flag":value,"other":value}).to_string(),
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
        target: Some(ReceiptTarget::Integrated { sha }),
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

#[tokio::test]
async fn re_adopting_a_watch_cannot_reuse_an_old_repair_or_receipt_after_restart() {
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
    assert_eq!(world.dots.sends(), 0);
    assert!(world.github.merges.lock().unwrap().is_empty());
}
