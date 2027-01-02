//! Real host request and SQLite restart, with a seeded historical repair and
//! entirely synthetic code, repository, Dot and model ports.
use super::*;
use crate::application::port::inbound::akra_work_host_port::WORK_WATCH_METHOD;
use crate::application::port::outbound::akra_work_code_port::{
    AkraWorkCodePort, CodeFile, PinnedFile,
};
use crate::application::port::outbound::akra_work_project_port::AkraWorkProjectPort;
use crate::application::port::outbound::akra_work_store_port::{WatchRecord, WorkChange};
use crate::composition::project_context::tests::World as ContextWorld;
use crate::domain::akra_work::{
    ChunkState, Work, WorkStage,
    attempt::{
        Attempt, LinkedBy, LinkedPull, MessageKind, Receipt, ReceiptTarget, Role, SentMessage,
        Throw, ThrowMessage,
    },
    speech::ProjectKey,
    watch::*,
};
use crate::domain::project_context::SourceKind;

const WATCH_DAY: i64 = 86_400_000;

struct Projects {
    key: ProjectKey,
    repo: WorkRepository,
}
impl AkraWorkProjectPort for Projects {
    fn lock_changes(&self) -> u64 {
        0
    }
    fn local(&self, key: &ProjectKey) -> Result<(String, String, String), RepositoryIssue> {
        assert_eq!(key, &self.key);
        Ok((
            "sample/booking".into(),
            self.repo.workspace.0.clone(),
            self.repo.base_branch.0.clone(),
        ))
    }
    fn resolve(
        &self,
        key: &ProjectKey,
        expected: Option<&WorkRepository>,
    ) -> Result<(String, WorkRepository), RepositoryIssue> {
        assert_eq!(key, &self.key);
        if let Some(expected) = expected {
            assert_eq!(expected, &self.repo);
        }
        Ok(("sample/booking".into(), self.repo.clone()))
    }
}

struct Code(Mutex<char>);
impl AkraWorkCodePort for Code {
    fn paths(&self, _: &WorkRepository) -> Result<Vec<String>> {
        panic!("no planning")
    }
    fn read(&self, _: &WorkRepository, _: &[String]) -> Result<Vec<CodeFile>> {
        panic!("no planning")
    }
    fn read_at(&self, _: &str, revision: &str, path: &str) -> Result<Option<PinnedFile>> {
        assert_eq!(path, "prefs.json");
        let head = *self.0.lock().unwrap();
        let sha = if revision == "origin/dev" {
            head
        } else {
            revision.chars().next().unwrap()
        };
        assert!(matches!(sha, 'a' | 'b' | 'c' | 'd' | 'e'));
        if revision != "origin/dev" {
            assert_eq!(revision, sha.to_string().repeat(40));
        }
        Ok(Some(PinnedFile {
            commit: sha.to_string().repeat(40),
            text: format!("{{\"flag\":{}}}", !matches!(sha, 'b' | 'e')),
        }))
    }
    fn remote_dev_head(&self, _: &WorkRepository) -> Result<String> {
        Ok(self.0.lock().unwrap().to_string().repeat(40))
    }
}

struct NoModel;
impl crate::application::port::outbound::akra_work_bot_port::AkraWorkBotPort for NoModel {
    fn read(
        &self,
        _: crate::application::port::outbound::akra_work_bot_port::AkraWorkBotRequest<'_>,
        _: &AtomicBool,
        _: std::time::Duration,
    ) -> Result<String> {
        panic!("this test has no model turn")
    }
}

fn recorded_failure(w: &Work, request_id: &str, now: i64) -> Watch {
    let repo = w.repository.as_ref().unwrap();
    let key = w.project_id.clone().unwrap();
    let target = WatchTarget {
        project: key.clone(),
        repository_id: repo.id.clone(),
        branch: repo.base_branch.clone(),
        goal_id: w.id.clone(),
        revision: w.revision,
    };
    let decision = DecisionVersion {
        id: w.id.clone(),
        version: w.revision,
    };
    let check = AdoptedCheck {
        id: "prefs.json#/flag".into(),
        method_version: "json-pointer-v1".into(),
        passed_commit: "a".repeat(40),
        passed_evidence: "old-independent-pass".into(),
        passed_at: now - 130_000,
        decision: decision.clone(),
        sources: vec![AdoptedSource {
            project: key.clone(),
            kind: SourceKind::File,
            origin_ref: "prefs.json".into(),
            origin_version: "a".repeat(40),
            tracking_ref: "prefs.json".into(),
        }],
    };
    // The old incident and dispatch happened more than the normal one-minute
    // send interval ago; do not depend on real time passing during this test.
    let mut watch = Watch::new(
        target.clone(),
        check,
        WatchPolicy {
            version: 1,
            read: true,
            recheck: true,
            calls: 512,
            until: i64::MAX,
            repair: RepairMode::Notify,
        },
    )
    .unwrap();
    let access = WatchAccess {
        target: target.clone(),
        decision: decision.clone(),
        policy_version: 1,
        readable_projects: vec![key.clone()],
        enabled: true,
        cycle_enabled: true,
        allowed_dots: vec!["dot-1".into()],
        current_head: Some("b".repeat(40)),
        current_sources: vec![ObservedSource {
            project: key,
            kind: SourceKind::File,
            tracking_ref: "prefs.json".into(),
            resolved_ref: None,
            version: SourceVersion::Present("b".repeat(40)),
        }],
        now: now - 120_000,
    };
    let observation = Observation {
        target: target.clone(),
        sequence: watch.version() + 1,
        head: access.current_head.clone(),
        sources: access.current_sources.clone(),
        at: access.now,
    };
    watch
        .apply(watch.version(), &access, WatchEvent::Observe(observation))
        .unwrap();
    watch
        .apply(
            watch.version(),
            &access,
            WatchEvent::ReserveRecheck {
                request_id: "old-check".into(),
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
                outcome: CheckOutcome::ReproducedFailure,
                evidence: "b".repeat(40),
                at: access.now,
            }),
        )
        .unwrap();
    let problem_id = watch.problem().unwrap().id;
    watch
        .apply(
            watch.version(),
            &access,
            WatchEvent::ApproveOnce(Approval {
                target,
                check_id: "prefs.json#/flag".into(),
                problem_id,
                decision,
                policy_version: 1,
                until: now + WATCH_DAY,
            }),
        )
        .unwrap();
    watch
        .apply(
            watch.version(),
            &access,
            WatchEvent::ReserveRepair {
                problem_id,
                request_id: request_id.into(),
                builder: "dot-1".into(),
            },
        )
        .unwrap();
    watch
}

fn seed(
    world: &World,
    key: ProjectKey,
    repo: WorkRepository,
    include_receipt: bool,
) -> (Work, WatchRecord, Receipt) {
    let now = world.clock.load(Ordering::SeqCst);
    let id = "watched/watch/old";
    let mut w = cycle::work("watched", &[(id, &[])]);
    w.project_id = Some(key);
    w.repository = Some(repo.clone());
    w.decisions.clear();
    w.stage = WorkStage::Done;
    w.budget.until = now + WATCH_DAY;
    w.chunks[0].revision = w.revision;
    let pull = PullRef {
        repository_id: repo.id.0,
        number: 9,
        head_sha: "c".repeat(40),
    };
    let builder = Attempt {
        id: format!("{id}/build/1"),
        work_id: w.id.clone(),
        chunk_id: Some(id.into()),
        role: Role::Build,
        engine: Engine::Dot,
        revision: w.chunks[0].revision,
        started_at: now - 119_000,
        state: AttemptState::Passed,
        throw: Some(Throw {
            dot_id: "dot-1".into(),
            room_id: "room-1".into(),
            account: ACCOUNT.into(),
            messages: vec![ThrowMessage {
                request_id: "old-send".into(),
                kind: MessageKind::First,
                text: "old repair".into(),
                sent: Some(SentMessage {
                    message_id: "old-message".into(),
                    at: now - 119_000,
                    service_time: true,
                }),
                not_sent: false,
            }],
        }),
        linked: Some(LinkedPull {
            pull: pull.clone(),
            linked_by: LinkedBy::Reply,
        }),
        ..cycle::attempt()
    };
    w.chunks[0].state = ChunkState::Merged;
    w.chunks[0].attempt_id = Some(builder.id.clone());
    w.chunks[0].pull = Some(pull);
    let receipt = Receipt {
        attempt_id: builder.id.clone(),
        result: ReceiptResult::Done,
        line: "earlier merge".into(),
        refs: vec![],
        touches: vec![id.into()],
        target: Some(ReceiptTarget::Integrated {
            sha: "c".repeat(40),
            repair_proof: None,
        }),
        revision: builder.revision,
    };
    let db = world.ledger();
    // The original completed work has already been given back to its
    // project. A bookkeeping pass is not a second repair.
    let given = Attempt {
        id: format!("{}/given", w.id),
        work_id: w.id.clone(),
        role: Role::Read,
        engine: Engine::Codex,
        revision: w.revision,
        started_at: now - 118_000,
        state: AttemptState::Passed,
        ..cycle::attempt()
    };
    db.save(
        &mut w,
        WorkChange {
            attempts: &[builder, given],
            receipt: include_receipt.then_some(&receipt),
            ..Default::default()
        },
    )
    .unwrap();
    let row = WatchRecord {
        work_id: w.id.clone(),
        version: 1,
        adoption_version: Some(w.version),
        path: "prefs.json".into(),
        pointer: "/flag".into(),
        expected: json!(true),
        watch: recorded_failure(&w, id, now),
        last_commit: "b".repeat(40),
        checked_at: now - 120_000,
        follow_up: Some(id.into()),
        dot: Some("dot-1".into()),
        repairs_left: 1,
        deadline: now + WATCH_DAY,
        failed: false,
        ci: None,
    };
    db.many()
        .unwrap()
        .set_watch(&w, 0, Some(&row), false)
        .unwrap();
    (w, row, receipt)
}

fn attach(world: &World, projects: Arc<Projects>, code: Arc<Code>) {
    world
        .host()
        .connect_many_projects(true, Some(projects))
        .unwrap();
    world
        .host()
        .start_planning(Arc::new(NoModel), world.settings.clone(), code);
    world.host().start_observing();
}

async fn list(world: &World) -> Value {
    ask(world.host(), WORK_WATCH_METHOD, json!({"action":"list"}))
        .await
        .unwrap()
}

struct Scenario {
    world: World,
    _context: ContextWorld,
    original: Work,
    before: WatchRecord,
    receipt: Receipt,
    projects: Arc<Projects>,
    code: Arc<Code>,
}

fn scenario(include_receipt: bool) -> Scenario {
    let context = ContextWorld::new();
    context.turn_on();
    context.collected(3);
    let booking = context.project("sample-booking");
    let key = ProjectKey {
        id: booking.id,
        generation: booking.generation,
    };
    let repo = WorkRepository {
        id: "repo-sample-1".into(),
        workspace: context.folder("sample-booking").into(),
        base_branch: "dev".into(),
    };
    let mut world = World::cycling(vec![]);
    world.context = Some(context.context());
    world.restart();
    let (original, before, receipt) = seed(&world, key.clone(), repo.clone(), include_receipt);
    let projects = Arc::new(Projects { key, repo });
    let code = Arc::new(Code(Mutex::new('d')));
    attach(&world, projects.clone(), code.clone());
    Scenario {
        world,
        _context: context,
        original,
        before,
        receipt,
        projects,
        code,
    }
}

#[tokio::test]
async fn external_pass_releases_only_the_terminal_old_link_then_new_failure_sends_once_after_restart()
 {
    let Scenario {
        mut world,
        _context,
        original,
        before,
        receipt,
        projects,
        code,
    } = scenario(true);
    let cards = list(&world).await;
    assert_eq!(
        cards[0]["status"], "external",
        "a benign later head is not exact integrated recovery"
    );
    let passed = world
        .ledger()
        .many()
        .unwrap()
        .watches()
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(passed.watch.state(), WatchState::Passed);
    assert!(
        passed.follow_up.is_none(),
        "resolved terminal old repair must not occupy a future reservation"
    );
    assert_eq!(passed.repairs_left, 1);
    assert_eq!(passed.deadline, before.deadline);
    assert_eq!(passed.adoption_version, before.adoption_version);
    assert_eq!(world.work_of(&original.id), original);
    assert_eq!(world.dots.sends(), 0);
    let archived = passed.watch.history()[0].clone();
    drop(passed);
    world.stop().await;
    world.restart();
    attach(&world, projects.clone(), code.clone());
    assert_eq!(list(&world).await[0]["status"], "external");
    *code.0.lock().unwrap() = 'e';
    let _ = list(&world).await;
    // The list persists the fresh regression and signals the background guard.
    let sent = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while world.dots.sends() != 1 {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await;
    assert!(
        sent.is_ok(),
        "one fake dispatch: {:?}; work={:?}; attempts={:?}; watch={:?}",
        world.dots.sends(),
        world.work_of(&original.id),
        world.ledger().attempts(Some(&original.id)).unwrap(),
        world.ledger().many().unwrap().watches().unwrap()
    );
    let row = world
        .ledger()
        .many()
        .unwrap()
        .watches()
        .unwrap()
        .pop()
        .unwrap();
    let id = row.follow_up.as_ref().unwrap().clone();
    assert_ne!(id, archived.repair.as_ref().unwrap().request_id);
    assert_ne!(row.watch.problem().unwrap().id, archived.id);
    assert_eq!(row.watch.history(), &[archived]);
    assert_eq!(row.adoption_version, before.adoption_version);
    assert_eq!(row.repairs_left, 0);
    assert_eq!(row.deadline, before.deadline);
    let work = world.work_of(&original.id);
    assert_eq!(work.chunks.len(), 2);
    assert_eq!(work.chunks[0], original.chunks[0]);
    assert!(work.budget.sends_left <= original.budget.sends_left);
    assert!(
        world
            .ledger()
            .receipts(&original.id)
            .unwrap()
            .starts_with(&[receipt])
    );
    assert_ne!(list(&world).await[0]["status"], "merged");
    world.stop().await;
    world.restart();
    attach(&world, projects, code);
    let _ = list(&world).await;
    assert_eq!(world.dots.sends(), 1);
    assert_eq!(
        world.ledger().many().unwrap().watches().unwrap()[0]
            .follow_up
            .as_deref(),
        Some(id.as_str())
    );
}

#[tokio::test]
async fn an_unproved_terminal_link_never_masks_new_failure_or_allows_another_dispatch() {
    let Scenario {
        mut world,
        _context,
        original,
        before,
        projects,
        code,
        ..
    } = scenario(false);
    let passed = list(&world).await;
    assert_eq!(passed[0]["status"], "external");
    assert_eq!(passed[0]["ready"], false);
    world.stop().await;
    world.restart();
    attach(&world, projects, code.clone());
    *code.0.lock().unwrap() = 'e';
    let changed = list(&world).await;
    assert_eq!(
        changed[0]["status"], "changed",
        "the historical merge is not the new failure"
    );
    assert_eq!(changed[0]["ready"], false);
    let row = world
        .ledger()
        .many()
        .unwrap()
        .watches()
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(row.follow_up, before.follow_up);
    assert_ne!(row.watch.problem().unwrap().id, row.watch.history()[0].id);
    assert_eq!(row.repairs_left, before.repairs_left);
    let latest = world.work_of(&original.id);
    let refused: Result<Value,String> = ask(world.host(),WORK_WATCH_METHOD,json!({"action":"once","workId":original.id,"workVersion":latest.version,"version":row.version})).await;
    assert!(refused.is_err());
    assert_eq!(world.work_of(&original.id), original);
    assert_eq!(world.dots.sends(), 0);
}
