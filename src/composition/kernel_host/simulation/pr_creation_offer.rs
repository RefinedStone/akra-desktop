//! #2819: 실제 커널 호스트, 저장 명령 실행기, SQLite 제안 저장소로 PR 생성 제안을 끝까지 돈다. 증거와 리뷰만 가짜이다.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use super::*;
use crate::adapter::inbound::kernel_protocol::{CommandRequest, KernelCommandInput};
use crate::adapter::outbound::db::sqlite_pr_creation_offers::SqlitePrCreationOffers;
use crate::application::port::inbound::stored_command_port::{
    StoredCommandOutcome, StoredCommandResult,
};
use crate::application::port::outbound::planning_authority_port::NoopPlanningAuthorityPort;
use crate::application::port::outbound::planning_task_repository_port::NoopPlanningTaskRepositoryPort;
use crate::application::port::outbound::pr_creation_offer_port::{
    PrCreationEvidencePort, PrCreationOfferJournalPort, PrFlowReviewPort,
};
use crate::application::service::planning::PlanningAdminFacadeService;
use crate::application::service::pr_creation_offer::PrCreationOfferService;
use crate::application::service::stored_command::StoredCommandService;
use crate::composition::native_client_runtime::{KernelClientCommand, StoredCommandEnd};
use crate::domain::kernel_event::RecordedKernelEvent;
use crate::domain::kernel_spec::ReasonCode;
use crate::domain::pr_creation_offer::{
    ObservedCommand, PrCreationOfferResolution, PrIdentity, PrPollEvidence, WorktreeHead,
};

const STARTED: u64 = 1_796_710_800;

/// 작업 트리와 GitHub 의 가짜이다. 시험이 HEAD 를 바꾸고 읽기를 실패시킨다.
struct Evidence {
    head_sha: Mutex<String>,
    read_fails: AtomicBool,
}

impl PrCreationEvidencePort for Evidence {
    fn worktree_head(&self, _worktree: &str) -> anyhow::Result<Option<WorktreeHead>> {
        Ok(Some(WorktreeHead {
            commit_sha: self.head_sha.lock().unwrap().clone(),
            ..head()
        }))
    }

    fn read_pull_request(
        &self,
        _worktree: &str,
        pr: &PrIdentity,
        now: u64,
    ) -> anyhow::Result<Option<PrPollEvidence>> {
        anyhow::ensure!(
            !self.read_fails.load(Ordering::SeqCst),
            "GitHub read timed out"
        );
        Ok(Some(PrPollEvidence {
            head_sha: self.head_sha.lock().unwrap().clone(),
            ..poll(pr.number(), now)
        }))
    }
}

#[derive(Default)]
struct Review(AtomicUsize);

impl PrFlowReviewPort for Review {
    fn review_enabled(&self, _worktree: &str, _pr: &PrIdentity) -> anyhow::Result<bool> {
        Ok(true)
    }

    fn start_review(&self, _worktree: &str, _pr: &PrIdentity) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn head() -> WorktreeHead {
    WorktreeHead {
        worktree_id: "/sim".into(),
        repository: "acme/project".into(),
        branch: "feature/one".into(),
        commit_sha: "a".repeat(40),
    }
}

fn poll(number: u64, observed_at: u64) -> PrPollEvidence {
    PrPollEvidence {
        pr: PrIdentity::new("acme/project", number).unwrap(),
        head_repository: "acme/project".into(),
        head_branch: "feature/one".into(),
        head_sha: "a".repeat(40),
        base_branch: "dev".into(),
        created_at: STARTED + 2,
        observed_at,
        open: true,
    }
}

fn observed(simulation: &mut Simulation, number: u64) {
    let command = ObservedCommand {
        argv: vec!["gh".into(), "pr".into(), "create".into(), "--fill".into()],
        exit_code: Some(0),
        pr_url: format!("https://github.com/acme/project/pull/{number}"),
        thread_id: "thread-a".into(),
        item_id: format!("exec-{number}"),
        cwd: "/sim".into(),
        started_at: STARTED,
        completed_at: STARTED + 3,
    };
    simulation
        .host
        .handle_input(KernelHostInput::PrCreationObserved {
            observation: Box::new(command.observation(head()).unwrap()),
            poll: Box::new(poll(number, STARTED + 4)),
        });
}

/*
 * 결정 하나를 보내고 답을 받는다. 등록은 worker 가 증거를 읽은 뒤에 커널 주기가 답한다. 시뮬레이션의 worker 는 그
 * 자리에서 돌고 결과를 커널 입력함에 넣으므로, 주기 하나가 지나면 답이 있다.
 */
fn decide(
    simulation: &mut Simulation,
    number: u64,
    revision: u64,
    decision: &str,
    key: &str,
) -> Result<KernelCommandOutcome, Violation> {
    let request: CommandRequest = serde_json::from_value(serde_json::json!({
        "command": {"type":"decide_pr_creation_offer","repository":"acme/project","number":number,
            "revision":revision,"decision":decision},
        "idempotency_key": key,
    }))
    .unwrap();
    let descriptor = request.descriptor().unwrap();
    let KernelCommandInput::Stored(command) = request.command.into_input("/sim").unwrap() else {
        panic!("the offer decision must be a stored command");
    };
    let (reply, response) = mpsc::channel();
    simulation.host.handle_input(KernelHostInput::Command {
        command: KernelClientCommand::Stored(Box::new(command)),
        descriptor,
        reply,
    });
    if let Ok(outcome) = response.try_recv() {
        return Ok(outcome);
    }
    simulation.host_woken = true;
    simulation.run_host_cycle(Duration::from_millis(10))?;
    Ok(response
        .try_recv()
        .expect("the register decision answers after its evidence read"))
}

/// 시뮬레이션의 worker 는 그 자리에서 돈다. 결과는 다음 커널 주기가 처리한다.
fn inline_worker() -> crate::composition::native_client_runtime::PrCreationWorker {
    Arc::new(|work: Box<dyn FnOnce() + Send>| work())
}

struct Fixture {
    runtime: PathBuf,
    evidence: Arc<Evidence>,
    review: Arc<Review>,
    clock: Arc<AtomicU64>,
}

fn fixture() -> Fixture {
    let runtime = crate::test_utils::platform_safe_temp_dir()
        .join(format!("sim-pr-offers-{:x}", rand::random::<u128>()));
    std::fs::create_dir_all(&runtime).unwrap();
    Fixture {
        runtime,
        evidence: Arc::new(Evidence {
            head_sha: Mutex::new("a".repeat(40)),
            read_fails: AtomicBool::new(false),
        }),
        review: Arc::new(Review::default()),
        clock: Arc::new(AtomicU64::new(STARTED + 5)),
    }
}

fn service(fixture: &Fixture) -> Arc<PrCreationOfferService> {
    let clock = fixture.clock.clone();
    Arc::new(
        PrCreationOfferService::new(
            Arc::new(SqlitePrCreationOffers::new(fixture.runtime.clone())),
            fixture.evidence.clone(),
            fixture.review.clone(),
        )
        .with_clock(move || clock.load(Ordering::SeqCst)),
    )
}

fn attach(simulation: &mut Simulation, fixture: &Fixture) {
    let offers = service(fixture);
    let workspace = Arc::new(FilesystemPlanningWorkspaceAdapter::new());
    let admin = PlanningAdminFacadeService::from_planning_with_authority(
        "/sim",
        test_planning_services(workspace.clone()),
        workspace,
        Arc::new(NoopPlanningAuthorityPort::default()),
        Arc::new(NoopPlanningTaskRepositoryPort),
    );
    simulation.host.runtime.attach_stored_commands(
        Arc::new(StoredCommandService::new(admin).with_pr_creation_offers(offers.clone())),
        "/sim",
    );
    simulation
        .host
        .runtime
        .attach_pr_creation_offers_with(offers, inline_worker());
}

fn decided(outcome: &KernelCommandOutcome) -> Option<(PrCreationOfferResolution, bool, u64)> {
    match outcome {
        KernelCommandOutcome::Handled {
            stored:
                Some(StoredCommandEnd::Finished(StoredCommandOutcome::Done(
                    StoredCommandResult::PrCreationOfferDecided {
                        resolution,
                        changed,
                        revision,
                        ..
                    },
                ))),
            ..
        } => Some((*resolution, *changed, *revision)),
        _ => None,
    }
}

fn failed(outcome: &KernelCommandOutcome) -> bool {
    matches!(
        outcome,
        KernelCommandOutcome::Handled {
            stored: Some(StoredCommandEnd::Failed(_)),
            ..
        }
    )
}

fn offered_numbers(log: &[RecordedKernelEvent]) -> Vec<(u64, u64)> {
    log.iter()
        .filter_map(|record| match &record.event {
            KernelEvent::PrCreationOffered {
                number, revision, ..
            } => Some((*number, *revision)),
            _ => None,
        })
        .collect()
}

fn resolutions(log: &[RecordedKernelEvent]) -> Vec<(u64, PrCreationOfferResolution)> {
    log.iter()
        .filter_map(|record| match &record.event {
            KernelEvent::PrCreationOfferResolved {
                number, resolution, ..
            } => Some((*number, *resolution)),
            _ => None,
        })
        .collect()
}

#[test]
fn kernel_simulation_offers_a_created_pr_once_and_registers_once() {
    /*
     * 같은 관찰을 두 번 받는다 → 제안은 하나이다. 같은 키로 두 번, 다른 키로 한 번 등록을 보낸다 → 등록과 리뷰는
     * 하나이고, 다른 키는 끝난 상태를 바꾸지 않고 답한다. 한 PR 은 이번만 무시한다. 한 PR 은 새 커밋으로 다시 열고
     * 다시 등록한다. 한 PR 은 읽기 실패 뒤 새 키로 다시 등록한다. 남은 제안은 마감 뒤에 만료로 닫힌다. 관찰과 결정은
     * 커널의 턴 자리를 차지하지 않는다.
     */
    let mut simulation = Simulation::new(0, 1);
    let fixture = fixture();
    attach(&mut simulation, &fixture);
    let mut outcomes = BTreeMap::new();
    let script = |simulation: &mut Simulation,
                  outcomes: &mut BTreeMap<&'static str, KernelCommandOutcome>|
     -> Result<(), Violation> {
        let cycle = Duration::from_millis(10);
        simulation.open_client_session();
        simulation.run_host_cycle(cycle)?;
        simulation.deliver_completion();
        simulation.run_host_cycle(cycle)?;

        for number in [42, 42, 43, 44, 45, 46] {
            observed(simulation, number);
        }
        simulation.run_host_cycle(cycle)?;
        let mut send = |name, number, revision, decision, key| -> Result<(), Violation> {
            let outcome = decide(simulation, number, revision, decision, key)?;
            outcomes.insert(name, outcome);
            Ok(())
        };
        send("register", 42, 1, "register", "pr-offer:42:register:0")?;
        send("replay", 42, 1, "register", "pr-offer:42:register:0")?;
        send("other key", 42, 1, "register", "pr-offer:42:register:1")?;
        send("ignore", 44, 1, "ignore_once", "pr-offer:44:ignore_once:0")?;
        send(
            "ignored register",
            44,
            1,
            "register",
            "pr-offer:44:register:0",
        )?;
        fixture.evidence.read_fails.store(true, Ordering::SeqCst);
        send("failed", 46, 1, "register", "pr-offer:46:register:0")?;
        fixture.evidence.read_fails.store(false, Ordering::SeqCst);
        send("failed replay", 46, 1, "register", "pr-offer:46:register:0")?;
        send("retry", 46, 1, "register", "pr-offer:46:register:1")?;
        *fixture.evidence.head_sha.lock().unwrap() = "b".repeat(40);
        send("revalidated", 45, 1, "register", "pr-offer:45:register:0")?;
        send("stale", 45, 1, "register", "pr-offer:45:register:1")?;
        send(
            "register new head",
            45,
            2,
            "register",
            "pr-offer:45:register:2",
        )?;

        fixture.clock.store(
            STARTED + 5 + crate::domain::pr_creation_offer::OFFER_TTL,
            Ordering::SeqCst,
        );
        simulation.host_woken = true;
        simulation.run_host_cycle(Duration::from_secs(6))?;

        simulation.submit_manual_turn();
        simulation.run_host_cycle(cycle)?;
        assert_eq!(
            simulation.turns.len(),
            1,
            "offers and decisions must not hold the kernel turn slot"
        );
        simulation.settle()
    };
    let result = script(&mut simulation, &mut outcomes);
    let log = simulation.kernel_log.clone();
    if let Err((violation, trace)) = simulation.finish(result) {
        panic!(
            "step {}: {}\n{}",
            violation.step,
            violation.message,
            trace.join("\n")
        );
    }
    use PrCreationOfferResolution::*;
    let expect = |name: &str, value: Option<(PrCreationOfferResolution, bool, u64)>| {
        assert_eq!(
            decided(&outcomes[name]),
            value,
            "{name}: {:?}",
            outcomes[name]
        );
    };
    expect("register", Some((Registered, true, 2)));
    assert!(
        matches!(outcomes["replay"], KernelCommandOutcome::Replayed(_)),
        "{:?}",
        outcomes["replay"]
    );
    expect("other key", Some((Registered, false, 2)));
    expect("ignore", Some((Ignored, true, 2)));
    expect("ignored register", Some((Ignored, false, 2)));
    assert!(failed(&outcomes["failed"]), "{:?}", outcomes["failed"]);
    assert!(matches!(
        outcomes["failed replay"],
        KernelCommandOutcome::Replayed(_)
    ));
    expect("retry", Some((Registered, true, 2)));
    expect("revalidated", Some((Revalidated, true, 2)));
    assert!(
        matches!(
            &outcomes["stale"],
            KernelCommandOutcome::Handled {
                stored: Some(StoredCommandEnd::Finished(StoredCommandOutcome::Rejected(rejection))),
                ..
            } if rejection.reason == ReasonCode::DecisionSuperseded
        ),
        "{:?}",
        outcomes["stale"]
    );
    expect("register new head", Some((Registered, true, 3)));

    let records = log.0.lock().expect("kernel log should lock").clone();
    assert_eq!(
        offered_numbers(&records),
        [(42, 1), (43, 1), (44, 1), (45, 1), (46, 1), (45, 2)],
        "one offer per PR despite the replay; the new commit reopens 45"
    );
    assert_eq!(
        resolutions(&records),
        [
            (42, Registered),
            (44, Ignored),
            (46, Registered),
            (45, Registered),
            (43, Expired)
        ]
    );
    assert_eq!(fixture.review.0.load(Ordering::SeqCst), 3);
    assert_eq!(
        SqlitePrCreationOffers::new(fixture.runtime.clone())
            .registrations()
            .unwrap(),
        3
    );
}

#[test]
fn kernel_simulation_finishes_a_registration_that_stopped_before_its_review() {
    /*
     * 등록 거래 뒤, 리뷰 시작을 적기 전에 프로세스가 멈췄다. 다시 조립한 커널은 그 등록의 리뷰를 한 번 시작하고 끝을
     * 기록한다. 같은 저장소로 한 번 더 조립해도 다시 시작하지 않는다.
     */
    let fixture = fixture();
    let journal = SqlitePrCreationOffers::new(fixture.runtime.clone());
    let command = ObservedCommand {
        argv: vec!["gh".into(), "pr".into(), "create".into()],
        exit_code: Some(0),
        pr_url: "https://github.com/acme/project/pull/42".into(),
        thread_id: "thread-a".into(),
        item_id: "exec-42".into(),
        cwd: "/sim".into(),
        started_at: STARTED,
        completed_at: STARTED + 3,
    };
    service(&fixture)
        .observe(command.observation(head()).unwrap(), &poll(42, STARTED + 4))
        .unwrap()
        .unwrap();
    let pr = PrIdentity::new("acme/project", 42).unwrap();
    journal
        .decide_and_register(&pr, 1, STARTED + 6, &mut |offer| {
            let intent = offer
                .accept(&head(), &poll(42, STARTED + 6), STARTED + 6)
                .ok()?;
            offer.record_outcome(
                &intent,
                crate::domain::pr_creation_offer::CommandOutcome::Registered,
            );
            Some(intent)
        })
        .unwrap();
    for _restart in 0..2 {
        let mut simulation = Simulation::new(0, 1);
        attach(&mut simulation, &fixture);
        let result = (|| {
            simulation.open_client_session();
            simulation.run_host_cycle(Duration::from_millis(10))?;
            simulation.deliver_completion();
            simulation.host_woken = true;
            simulation.run_host_cycle(Duration::from_millis(10))?;
            simulation.settle()
        })();
        let log = simulation.kernel_log.clone();
        if let Err((violation, trace)) = simulation.finish(result) {
            panic!(
                "step {}: {}\n{}",
                violation.step,
                violation.message,
                trace.join("\n")
            );
        }
        let records = log.0.lock().expect("kernel log should lock").clone();
        let expected: &[(u64, PrCreationOfferResolution)] = if _restart == 0 {
            &[(42, PrCreationOfferResolution::Registered)]
        } else {
            &[]
        };
        assert_eq!(resolutions(&records), expected);
    }
    assert_eq!(fixture.review.0.load(Ordering::SeqCst), 1);
}
