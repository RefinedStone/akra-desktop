//! #2819: 실제 커널 호스트, 저장 명령 실행기, SQLite 제안 저장소로 PR 생성 제안을 끝까지 돈다. 증거와 리뷰만 가짜이다.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::*;
use crate::adapter::inbound::kernel_protocol::{CommandRequest, KernelCommandInput};
use crate::adapter::outbound::db::sqlite_pr_creation_offers::SqlitePrCreationOffers;
use crate::application::port::inbound::stored_command_port::{
    StoredCommandOutcome, StoredCommandResult,
};
use crate::application::port::outbound::planning_authority_port::NoopPlanningAuthorityPort;
use crate::application::port::outbound::planning_task_repository_port::NoopPlanningTaskRepositoryPort;
use crate::application::port::outbound::pr_creation_offer_port::{
    PrCreationEvidencePort, PrFlowReviewPort,
};
use crate::application::service::planning::PlanningAdminFacadeService;
use crate::application::service::pr_creation_offer::PrCreationOfferService;
use crate::application::service::stored_command::StoredCommandService;
use crate::composition::native_client_runtime::{KernelClientCommand, StoredCommandEnd};
use crate::domain::kernel_spec::ReasonCode;
use crate::domain::pr_creation_offer::{
    ObservedCommand, PrCreationOfferResolution, PrFlowReview, PrIdentity, PrPollEvidence,
    WorktreeHead,
};

const STARTED: u64 = 1_796_710_800;

struct Evidence;

impl PrCreationEvidencePort for Evidence {
    fn worktree_head(&self, _worktree: &str) -> anyhow::Result<Option<WorktreeHead>> {
        Ok(Some(head()))
    }

    fn read_pull_request(
        &self,
        _worktree: &str,
        pr: &PrIdentity,
        now: u64,
    ) -> anyhow::Result<Option<PrPollEvidence>> {
        Ok(Some(poll(pr.number(), now)))
    }
}

#[derive(Default)]
struct Review(AtomicUsize);

impl PrFlowReviewPort for Review {
    fn start_review(&self, _worktree: &str, _pr: &PrIdentity) -> anyhow::Result<PrFlowReview> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(PrFlowReview::Started)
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

fn decide(simulation: &mut Simulation, number: u64, key: &str) -> KernelCommandOutcome {
    let request: CommandRequest = serde_json::from_value(serde_json::json!({
        "command": {"type":"decide_pr_creation_offer","repository":"acme/project","number":number,
            "revision":1,"decision":"register"},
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
    response.try_recv().unwrap()
}

fn attach(simulation: &mut Simulation, clock: Arc<AtomicU64>, review: Arc<Review>) -> PathBuf {
    let runtime = crate::test_utils::platform_safe_temp_dir()
        .join(format!("sim-pr-offers-{:x}", rand::random::<u128>()));
    std::fs::create_dir_all(&runtime).unwrap();
    let offers = Arc::new(
        PrCreationOfferService::new(
            Arc::new(SqlitePrCreationOffers::new(runtime.clone())),
            Arc::new(Evidence),
            review,
        )
        .with_clock(move || clock.load(Ordering::SeqCst)),
    );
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
    simulation.host.runtime.attach_pr_creation_offers(offers);
    runtime
}

#[test]
fn kernel_simulation_offers_a_created_pr_once_and_registers_once() {
    /*
     * 같은 관찰을 두 번 받는다 → 제안은 하나이다. 같은 키로 두 번, 다른 키로 한 번 등록을 보낸다 → 등록과 리뷰는
     * 하나이다. 두 번째 제안은 마감 뒤에 만료로 닫힌다. 관찰과 결정은 커널의 턴 자리를 차지하지 않는다.
     */
    let mut simulation = Simulation::new(0, 1);
    let clock = Arc::new(AtomicU64::new(STARTED + 5));
    let review = Arc::new(Review::default());
    let runtime = attach(&mut simulation, clock.clone(), review.clone());
    let mut outcomes = Vec::new();
    let script = |simulation: &mut Simulation,
                  outcomes: &mut Vec<KernelCommandOutcome>|
     -> Result<(), Violation> {
        let cycle = Duration::from_millis(10);
        simulation.open_client_session();
        simulation.run_host_cycle(cycle)?;
        simulation.deliver_completion();
        simulation.run_host_cycle(cycle)?;

        observed(simulation, 42);
        observed(simulation, 42);
        observed(simulation, 43);
        simulation.run_host_cycle(cycle)?;
        outcomes.push(decide(simulation, 42, "pr-offer:42:register"));
        outcomes.push(decide(simulation, 42, "pr-offer:42:register"));
        outcomes.push(decide(simulation, 42, "another-key"));
        simulation.run_host_cycle(cycle)?;

        clock.store(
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
    assert!(matches!(
        &outcomes[0],
        KernelCommandOutcome::Handled {
            stored: Some(StoredCommandEnd::Finished(StoredCommandOutcome::Done(
                StoredCommandResult::PrCreationOfferDecided {
                    resolution: PrCreationOfferResolution::Registered,
                    review: Some(PrFlowReview::Started),
                    ..
                }
            ))),
            ..
        }
    ));
    assert!(
        matches!(outcomes[1], KernelCommandOutcome::Replayed(_)),
        "{:?}",
        outcomes[1]
    );
    assert!(
        matches!(
            &outcomes[2],
            KernelCommandOutcome::Handled {
                stored: Some(StoredCommandEnd::Finished(StoredCommandOutcome::Rejected(rejection))),
                ..
            } if rejection.reason == ReasonCode::DecisionSuperseded
        ),
        "{:?}",
        outcomes[2]
    );
    let records = log.0.lock().expect("kernel log should lock").clone();
    let offered = records
        .iter()
        .filter_map(|record| match &record.event {
            KernelEvent::PrCreationOffered { number, .. } => Some(*number),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(offered, [42, 43], "one offer per PR despite the replay");
    let resolved = records
        .iter()
        .filter_map(|record| match &record.event {
            KernelEvent::PrCreationOfferResolved {
                number, resolution, ..
            } => Some((*number, *resolution)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        resolved,
        [
            (42, PrCreationOfferResolution::Registered),
            (43, PrCreationOfferResolution::Expired)
        ]
    );
    assert_eq!(review.0.load(Ordering::SeqCst), 1);
    assert_eq!(
        SqlitePrCreationOffers::new(runtime)
            .registrations()
            .unwrap(),
        1
    );
}
