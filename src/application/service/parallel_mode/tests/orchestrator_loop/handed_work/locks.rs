//! 맡긴 일의 글이 나온 프로젝트를, 일이 slot 을 기다리는 사이에 잠갔다 (#4704). 잠금의 장부도 실제 SQLite 이다.
use super::*;
use crate::adapter::outbound::db::sqlite_project_context_store::SqliteProjectContextStore;
use crate::application::port::conversation_stream::ConversationStreamSender;
use crate::application::port::inbound::planning_task_tool_port::PlanningTaskToolPort;
use crate::application::port::outbound::parallel_agent_worker_port::{
    ParallelAgentWorkerStartAuthorization, ParallelAgentWorkerStreamRequest,
};
use crate::application::service::planning::{
    PlanningPostTurnAutoFollowDecision, PlanningPostTurnAutoFollowRequest,
    PlanningPostTurnAutoFollowSkipReason,
};
use crate::domain::project_context::Project;
use crate::domain::turn_terminal::ConversationTurnTerminalReceipt;

const OTHER: &str = "0123456789abcdef";
/// 봇의 표시에는 끝의 여덟 자만 있다.
const SEEN: &str = "89abcdef";

/// 만든 봇이 `OTHER` 를 본 일이 기다리고 있다.
fn waiting(prefix: &str, seen: &str) -> (Kernel, Arc<dyn ProjectContextStorePort>) {
    let mut kernel = Kernel::new(prefix);
    let home = Path::new(&kernel.workspace).with_extension("locks");
    let locks: Arc<dyn ProjectContextStorePort> = Arc::new(SqliteProjectContextStore::new(&home));
    let project = Project {
        id: OTHER.into(),
        name: "다른 가게".into(),
        aliases: Vec::new(),
        places: Vec::new(),
        locked: false,
        generation: 1,
    };
    locks.add_projects(&[project]).unwrap();
    kernel.locks = Some(locks.clone());
    kernel.seen = vec![seen.into()];
    kernel.hand_over(ATTEMPT, None).unwrap();
    (kernel, locks)
}

fn lock(locks: &dyn ProjectContextStorePort) {
    let mut project = locks.project(OTHER).unwrap().unwrap();
    project.locked = true;
    locks.save_project(&project, project.generation).unwrap();
}

/// 봇에게 간 글이다. 시작하지 않았으면 없다.
fn sent(kernel: &Kernel) -> Option<String> {
    let (release, held) = mpsc::channel();
    let worker = Arc::new(HoldingParallelAgentWorkerPort::new(held));
    let (launched, events) = kernel.dispatch(worker.clone());
    if launched.is_empty() {
        assert_eq!(worker.launch_count(), 0);
        return None;
    }
    assert!(worker.wait_for_captured_launch());
    release.send(()).unwrap();
    finished(&events);
    Some(worker.launches().remove(0).prompt)
}

#[test]
fn work_that_waited_until_its_project_was_locked_never_starts() {
    for seen in [OTHER, SEEN] {
        let (kernel, locks) = waiting("handed-locked", seen);
        assert_eq!(kernel.look(), HandedWorkState::Waiting);
        lock(&*locks);
        assert_eq!(sent(&kernel), None);
        assert_eq!(kernel.look(), failed(HandedWorkFailure::ProjectLocked));
        assert!(kernel.runtime().slot_leases.is_empty());
        kernel.assert_never_runs_again();
    }
}

/// 거절된 일도 kernel 의 대기열에 남는다. 그래도 본 대화와 계획 작업자는 그 글을 받지 않는다 (#4713).
#[test]
fn work_that_was_refused_for_a_lock_goes_to_no_other_bot() {
    let (kernel, locks) = waiting("handed-locked-follow", SEEN);
    lock(&*locks);
    assert_eq!(sent(&kernel), None);
    assert_eq!(kernel.look(), failed(HandedWorkFailure::ProjectLocked));

    let planning = planning();
    let projection = || {
        let runtime = &planning.runtime;
        runtime.load_runtime_projection_or_invalid(&kernel.workspace)
    };
    let follow = || {
        let request = PlanningPostTurnAutoFollowRequest {
            continuation_paused: false,
            can_queue_next: true,
            latest_agent_message: Some("completed"),
            stop_keyword: "stop",
            stop_keyword_matched: false,
            no_file_changes_stop_matched: false,
            workspace_directory: &kernel.workspace,
            runtime_projection: &projection(),
        };
        planning.runtime.decide_post_turn_auto_follow(request)
    };
    let handed = projection().queue_head().unwrap().task_title.clone();
    assert_eq!(handed, "Add the export button");
    assert_eq!(
        follow(),
        PlanningPostTurnAutoFollowDecision::Skip(
            PlanningPostTurnAutoFollowSkipReason::PlanningQueueHeadRequired
        )
    );

    commit_ready_queue_task(&planning, &kernel.workspace);
    let PlanningPostTurnAutoFollowDecision::QueuePrompt(prompt) = follow() else {
        panic!("the ordinary task should follow");
    };
    assert!(prompt.prompt.contains("Only one loop should claim"));
    let list = serde_json::from_str(r#"{"version":1,"op":"list_tasks"}"#).unwrap();
    let listed = planning.task_tool.run(&kernel.workspace, list).unwrap();
    assert_eq!(listed.tasks.len(), 1);
    for text in [prompt.prompt, serde_json::to_string(&listed).unwrap()] {
        assert!(!text.contains(&handed), "{text}");
        assert!(!text.contains("saves the list as CSV"), "{text}");
    }
}

#[test]
fn a_forgotten_project_is_the_same_as_a_locked_one() {
    let (kernel, _) = waiting("handed-forgotten", "p-forgotten");
    assert_eq!(sent(&kernel), None);
    assert_eq!(kernel.look(), failed(HandedWorkFailure::ProjectLocked));
}

/// 이번만 보내기로 허락한 프로젝트는 잠겨 있어도 시작한다. 잊은 것은 허락보다 뒤의 뜻이다.
#[test]
fn a_granted_project_may_be_locked_but_not_forgotten() {
    for forgotten in [false, true] {
        let (mut kernel, locks) = waiting("handed-granted", SEEN);
        (kernel.seen, kernel.granted) = (Vec::new(), vec![OTHER.into()]);
        kernel.hand_over("attempt-2", None).unwrap();
        lock(&*locks);
        if forgotten {
            let generation = locks.project(OTHER).unwrap().unwrap().generation;
            locks.forget(OTHER, generation, &[]).unwrap();
        }
        assert_eq!(sent(&kernel).is_some(), !forgotten);
        let state = kernel.work().look(&kernel.workspace, "attempt-2").unwrap();
        let refused = failed(HandedWorkFailure::ProjectLocked);
        assert_eq!(state == refused, forgotten, "{state:?}");
    }
}

/// 거절된 일이 빈 자리를 몇 번이고 모두 차지해도, 그 뒤에서 기다리던 일은 다음 때를 기다리지 않는다.
#[test]
fn work_behind_the_refused_ones_starts_at_once() {
    let (mut kernel, locks) = waiting("handed-behind", SEEN);
    // 빈 자리 셋을 다섯 번 채우고 남는다.
    for number in 2..17 {
        kernel
            .hand_over(&format!("attempt-{number}"), None)
            .unwrap();
    }
    kernel.seen.clear();
    kernel.hand_over("attempt-17", None).unwrap();
    lock(&*locks);
    assert!(sent(&kernel).is_some());
    assert_eq!(kernel.look(), failed(HandedWorkFailure::ProjectLocked));
}

#[test]
fn an_open_project_changes_nothing_that_is_sent() {
    let (kernel, _) = waiting("handed-open", SEEN);
    let plain = Kernel::new("handed-open-plain");
    plain.hand_over(ATTEMPT, None).unwrap();
    // 작업의 id 는 저장소마다 다르다.
    let task = |kernel: &Kernel| kernel.hand_over(ATTEMPT, None).unwrap();
    let (of_kernel, of_plain) = (task(&kernel), task(&plain));
    let sent = |kernel: &Kernel, task: &str| {
        let prompt = sent(kernel).expect("the work starts");
        prompt.replace(task, "").replace(&kernel.workspace, "")
    };
    assert_eq!(sent(&kernel, &of_kernel), sent(&plain, &of_plain));
}

/// 막힌 배정은 스스로 다시 깨지 않는다. 기다리게 두지 않고 끝내야 맡긴 쪽이 다시 준비하거나 사람에게 묻는다.
#[test]
fn locks_that_cannot_be_read_end_the_attempt_too() {
    let (mut kernel, _) = waiting("handed-unread", SEEN);
    kernel.locks = None;
    assert_eq!(sent(&kernel), None);
    assert_eq!(kernel.look(), failed(HandedWorkFailure::ProjectLocked));
}

/// 본 프로젝트가 없으면 잠금을 읽지 않는다. 옛 장부의 일도 여기에 든다.
#[test]
fn work_that_saw_no_project_does_not_need_the_locks() {
    let kernel = Kernel::new("handed-unseen");
    kernel.hand_over(ATTEMPT, None).unwrap();
    assert!(sent(&kernel).is_some());
}

/// 봇을 띄운 뒤, 할 일을 보내기 바로 앞에 잠근다.
struct LocksBeforeTheTurn {
    locks: Arc<dyn ProjectContextStorePort>,
    sent: AtomicUsize,
}

impl ParallelAgentWorkerPort for LocksBeforeTheTurn {
    fn run_authorized_isolated_new_thread_stream(
        &self,
        request: ParallelAgentWorkerStreamRequest<'_>,
        events: ConversationStreamSender,
        start: &dyn ParallelAgentWorkerStartAuthorization,
    ) -> anyhow::Result<ConversationTurnTerminalReceipt> {
        start.validate()?;
        lock(&*self.locks);
        start.acquire()?;
        self.run_isolated_new_thread_stream(request, events)
    }

    fn run_isolated_new_thread_stream(
        &self,
        _: ParallelAgentWorkerStreamRequest<'_>,
        _: ConversationStreamSender,
    ) -> anyhow::Result<ConversationTurnTerminalReceipt> {
        self.sent.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("the test does not run a turn")
    }
}

#[test]
fn a_lock_after_the_slot_was_taken_stops_the_work_before_its_first_turn() {
    let (kernel, locks) = waiting("handed-late-lock", SEEN);
    let sent = AtomicUsize::new(0);
    let worker = Arc::new(LocksBeforeTheTurn { locks, sent });
    let (launched, events) = kernel.dispatch(worker.clone());
    assert_eq!(launched.len(), 1);
    finished(&events);
    assert_eq!(worker.sent.load(Ordering::SeqCst), 0);
    assert_eq!(kernel.look(), failed(HandedWorkFailure::ProjectLocked));
    kernel.assert_never_runs_again();
}
