use super::*;
use akra_domain::domain::akra_work::{WorkRepository, watch::*};
use akra_domain::domain::project_context::ListedProject;
use akra_ports::application::port::inbound::akra_work_host_port::WORK_WATCH_METHOD;
use akra_ports::application::port::outbound::akra_work_code_port::{
    AkraWorkCodePort, CiRun, CiSnapshot, CodeFile,
};
use akra_ports::application::port::outbound::akra_work_project_port::{
    AkraWorkProjectPort, RepositoryIssue,
};
use sha2::{Digest, Sha256};
use std::sync::Condvar;

struct LocalProject {
    key: ProjectKey,
    name: String,
    repo: WorkRepository,
}
impl AkraWorkProjectPort for LocalProject {
    fn lock_changes(&self) -> u64 {
        0
    }
    fn local(&self, key: &ProjectKey) -> Result<(String, String, String), RepositoryIssue> {
        assert_eq!(key, &self.key);
        Ok((
            self.name.clone(),
            self.repo.workspace.0.clone(),
            self.repo.base_branch.0.clone(),
        ))
    }
    fn resolve(
        &self,
        key: &ProjectKey,
        _: Option<&WorkRepository>,
    ) -> Result<(String, WorkRepository), RepositoryIssue> {
        assert_eq!(key, &self.key);
        Ok((self.name.clone(), self.repo.clone()))
    }
}

#[derive(Default)]
struct NeverBot(AtomicUsize);
impl AkraWorkBotPort for NeverBot {
    fn read(&self, _: AkraWorkBotRequest<'_>, _: &AtomicBool, _: Duration) -> Result<String> {
        self.0.fetch_add(1, SeqCst);
        bail!("completed watches must never call a model")
    }
}

#[derive(Default)]
struct BlockState {
    released: BTreeSet<u64>,
    all: bool,
    calls: Vec<u64>,
}
struct BlockingCode {
    started: tokio::sync::mpsc::UnboundedSender<u64>,
    state: Mutex<BlockState>,
    wake: Condvar,
}
impl BlockingCode {
    fn release(&self, workflow: u64) {
        self.state.lock().unwrap().released.insert(workflow);
        self.wake.notify_all();
    }
    fn release_all(&self) {
        self.state.lock().unwrap().all = true;
        self.wake.notify_all();
    }
}
struct Unblock(Arc<BlockingCode>);
impl Drop for Unblock {
    fn drop(&mut self) {
        self.0.release_all();
    }
}
fn ci_snapshot(repo: &WorkRepository, workflow: u64, passed: bool, head: &str) -> CiSnapshot {
    CiSnapshot {
        repository_id: repo.id.0.clone(),
        head: head.into(),
        workflow_id: workflow,
        path: ".github/workflows/fixture.yml".into(),
        definition: "f".repeat(40),
        run: Some(CiRun {
            id: workflow * 100 + 1 + u64::from(head != BASE) * 10,
            attempt: 1,
            suite_id: workflow * 100 + 2 + u64::from(head != BASE) * 10,
            app_id: 123,
            passed,
        }),
        pending: None,
    }
}
impl AkraWorkCodePort for BlockingCode {
    fn paths(&self, _: &WorkRepository) -> Result<Vec<String>> {
        bail!("unexpected paths read")
    }
    fn read(&self, _: &WorkRepository, _: &[String]) -> Result<Vec<CodeFile>> {
        bail!("unexpected code read")
    }
    fn ci_check(
        &self,
        repo: &WorkRepository,
        workflow: u64,
        revision: Option<&str>,
    ) -> Result<CiSnapshot> {
        assert!(
            revision.is_none(),
            "fixture observes existing adopted watch"
        );
        let mut state = self.state.lock().unwrap();
        state.calls.push(workflow);
        self.started.send(workflow)?;
        state = self
            .wake
            .wait_while(state, |s| !s.all && !s.released.contains(&workflow))
            .unwrap();
        drop(state);
        Ok(ci_snapshot(repo, workflow, true, &"b".repeat(40)))
    }
}

fn seed_ci_watch(world: &World, work: &Work, workflow: u64) {
    let repo = work.repository.as_ref().unwrap();
    let project = work.project_id.clone().unwrap();
    let baseline = ci_snapshot(repo, workflow, true, BASE);
    let run = baseline.run.as_ref().unwrap();
    let id = format!("github-actions:{workflow}");
    let evidence = format!(
        "{id}:{}:{}:{}:{}:{}:true",
        baseline.definition, run.id, run.attempt, run.suite_id, run.app_id
    );
    let digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(&work.goal, &work.decisions)).unwrap())
    );
    let until = NOW + 7 * 24 * 60 * MINUTE;
    let watch = Watch::new(
        WatchTarget {
            project: project.clone(),
            repository_id: repo.id.clone(),
            branch: repo.base_branch.clone(),
            goal_id: work.id.clone(),
            revision: work.revision,
        },
        AdoptedCheck {
            id: id.clone(),
            method_version: "github-actions-workflow-v1".into(),
            passed_commit: BASE.into(),
            passed_evidence: format!("fixture:{evidence}"),
            passed_at: NOW,
            decision: DecisionVersion {
                id: format!("{}:{digest}", work.id),
                version: work.revision,
            },
            sources: vec![AdoptedSource {
                project,
                kind: SourceKind::Commit,
                origin_ref: id.clone(),
                origin_version: evidence,
                tracking_ref: id,
            }],
        },
        WatchPolicy {
            version: 1,
            read: true,
            recheck: true,
            until,
            calls: 512,
            repair: RepairMode::Notify,
        },
    )
    .unwrap();
    // Seed a compatible persisted watch, with no actual provider registration
    // or integrated PR side effect. Deserialize allows legacy optional fields.
    let row:WatchRecord=serde_json::from_value(json!({
        "workId":work.id,"version":1,"path":"","pointer":"","expected":Value::Null,
        "watch":watch,"lastCommit":BASE,"checkedAt":0,"followUp":null,"dot":null,
        "repairsLeft":0,"deadline":0,"failed":false,
        "ci":CiWatch{baseline,current:None,decision_digest:digest,reads_left:511,until,attempts:vec![]}
    })).unwrap();
    world
        .ledger
        .db
        .set_watch(work, 0, Some(&row), false)
        .unwrap();
}
async fn request(host: &Arc<AkraWorkHost>, params: Value) -> Value {
    tokio::time::timeout(
        Duration::from_secs(5),
        host.clone().request(WORK_WATCH_METHOD.into(), params),
    )
    .await
    .expect("watch request blocked on provider")
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_host_lists_rechecks_and_revokes_while_ci_workers_block_then_starts_third() {
    let key = ProjectKey {
        id: "fixture-ci-project".into(),
        generation: 0,
    };
    let world = World::with_project(vec![], Some(key.clone()));
    world.edit(|w| {
        w.stage = WorkStage::Done;
        w.decisions.clear();
        w.questions.clear();
        w.repository.as_mut().unwrap().base_branch = "dev".into();
    });
    let original = world.work();
    for workflow in 1..=3 {
        let mut work = original.clone();
        work.id = format!("ci-{workflow}");
        work.version = 0;
        world
            .ledger
            .db
            .save(&mut work, WorkChange::default())
            .unwrap();
        seed_ci_watch(&world, &work, workflow);
    }
    let host = test_host(&world, Arc::new(world.throws()));
    let ctx = Arc::new(FakeProjectContext::default());
    {
        let mut state = ctx.state.lock().unwrap();
        state.status.enabled = true;
        state.listed.projects.push(ListedProject {
            project: Project {
                id: key.id.clone(),
                name: original.project.clone(),
                aliases: vec![],
                places: vec![],
                locked: false,
                generation: key.generation,
            },
            talks: 0,
            repository_unclear: false,
        });
    }
    assert!(host.connect_project_context(ctx).is_ok());
    host.connect_many_projects(
        true,
        Some(Arc::new(LocalProject {
            key,
            name: original.project.clone(),
            repo: original.repository.unwrap(),
        })),
    )
    .unwrap();
    let (started, mut entries) = tokio::sync::mpsc::unbounded_channel();
    let code = Arc::new(BlockingCode {
        started,
        state: Mutex::default(),
        wake: Condvar::new(),
    });
    let _unblock = Unblock(code.clone());
    let bot = Arc::new(NeverBot::default());
    host.start_planning(bot.clone(), world.settings.clone(), code.clone());

    let first = tokio::time::timeout(Duration::from_secs(5), entries.recv())
        .await
        .unwrap()
        .unwrap();
    let second = tokio::time::timeout(Duration::from_secs(5), entries.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(BTreeSet::from([first, second]), BTreeSet::from([1, 2]));
    assert!(entries.try_recv().is_err());
    assert!(host.has_pending_work());
    let cards = request(&host, json!({"action":"list"})).await;
    assert_eq!(cards.as_array().unwrap().len(), 3);
    assert!(
        cards
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["status"] == "unknown")
    );
    let third = world
        .ledger
        .db
        .watches()
        .unwrap()
        .into_iter()
        .find(|r| r.work_id == "ci-3")
        .unwrap();
    let third_work = world.ledger.db.work("ci-3").unwrap().unwrap();
    request(&host,json!({"action":"recheck","workId":"ci-3","version":third.version,"workVersion":third_work.version})).await;
    let queued = world
        .ledger
        .db
        .watches()
        .unwrap()
        .into_iter()
        .find(|r| r.work_id == "ci-3")
        .unwrap();
    assert_eq!(queued.checked_at, 0);
    assert_eq!(queued.ci.unwrap().reads_left, 511);
    assert!(entries.try_recv().is_err());

    code.release(first);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), entries.recv())
            .await
            .unwrap(),
        Some(3)
    );
    assert!(host.has_pending_work());
    let other_id = format!("ci-{second}");
    let other = world
        .ledger
        .db
        .watches()
        .unwrap()
        .into_iter()
        .find(|r| r.work_id == other_id)
        .unwrap();
    let other_work = world.ledger.db.work(&other_id).unwrap().unwrap();
    let cards=request(&host,json!({"action":"revoke","workId":other_id,"version":other.version,"workVersion":other_work.version})).await;
    assert_eq!(cards.as_array().unwrap().len(), 2);
    code.release_all();
    tokio::time::timeout(Duration::from_secs(5), async {
        while host.has_pending_work() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("workers did not release their leases");
    let cards = request(&host, json!({"action":"list"})).await;
    assert!(
        cards
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["status"] == "healthy" && row["ci"]["readsLeft"] == 510),
        "{cards}"
    );
    assert_eq!(cards.as_array().unwrap().len(), 2);
    assert_eq!(bot.0.load(SeqCst), 0);
    let mut calls = code.state.lock().unwrap().calls.clone();
    calls.sort_unstable();
    assert_eq!(calls, vec![1, 2, 3]);
}
