use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use anyhow::anyhow;
use serde_json::{Value, json};

use super::*;
use crate::domain::handed_work::HandedWorkFailure;
use crate::domain::kernel_spec::KernelCommandKind;

const ATTEMPT: &str = "attempt-1";

/// 답을 차례로 낸다. 보낸 명령과 조회를 적는다.
#[derive(Clone, Default)]
struct FakeKernel {
    commands: Arc<Mutex<VecDeque<Result<Value>>>>,
    queries: Arc<Mutex<VecDeque<Result<Value>>>>,
    sent: Arc<Mutex<Vec<Value>>>,
}

impl KernelCommandPort for FakeKernel {
    fn command(
        &self,
        kind: KernelCommandKind,
        input: Value,
        idempotency_key: Option<String>,
    ) -> Result<Value> {
        assert_eq!(kind, KernelCommandKind::HandOverWork);
        assert_eq!(idempotency_key, None, "the attempt id is the identity");
        self.sent.lock().unwrap().push(input);
        self.commands.lock().unwrap().pop_front().unwrap()
    }

    fn query(&self, input: Value, wait: bool) -> Result<Value> {
        assert!(!wait);
        assert_eq!(input, json!({"type":"handed_work","attempt_id":ATTEMPT}));
        self.queries.lock().unwrap().pop_front().unwrap()
    }
}

impl FakeKernel {
    fn answering(
        commands: impl IntoIterator<Item = Result<Value>>,
        queries: impl IntoIterator<Item = Result<Value>>,
    ) -> Self {
        Self {
            commands: Arc::new(Mutex::new(commands.into_iter().collect())),
            queries: Arc::new(Mutex::new(queries.into_iter().collect())),
            sent: Arc::default(),
        }
    }

    fn adapter(&self) -> AkraWorkKernelAdapter {
        let kernel = self.clone();
        AkraWorkKernelAdapter::connected_by(Box::new(move |workspace| {
            assert_eq!(workspace, "/repo");
            Ok(Box::new(kernel.clone()))
        }))
    }
}

fn repository() -> WorkRepository {
    WorkRepository {
        id: "R_1".into(),
        workspace: "/repo".into(),
        base_branch: "dev".into(),
    }
}

fn hand_over(kernel: &FakeKernel, start_commit_sha: Option<&str>) -> HandOverOutcome {
    kernel.adapter().hand_over(AkraWorkHandOver {
        cancel: &std::sync::atomic::AtomicBool::new(false),
        attempt_id: ATTEMPT,
        repository: &repository(),
        title: "Add the button",
        task: "Write the button.",
        start_commit_sha,
        seen_projects: &["p-other".into()],
        granted_projects: &["p-granted".into()],
    })
}

fn accepted() -> Result<Value> {
    Ok(json!({"processed":true,"result":{"type":"work_handed_over","task_id":"task-1"}}))
}

fn rejected(reason: &str) -> Result<Value> {
    Ok(json!({"processed":true,"rejection":{"reason":reason,"message":"why","next":[]}}))
}

fn work(state: Value) -> Result<Value> {
    Ok(json!({"type":"handed_work","attempt_id":ATTEMPT,"work":state}))
}

fn not_known() -> Result<Value> {
    work(json!({"state":"not_known"}))
}

#[test]
fn one_chunk_goes_out_as_one_command_each_time_it_is_sent() {
    let sha = "a".repeat(40);
    let kernel = FakeKernel::answering([accepted(), accepted()], []);

    assert_eq!(hand_over(&kernel, Some(&sha)), HandOverOutcome::Accepted);
    assert_eq!(hand_over(&kernel, None), HandOverOutcome::Accepted);

    let command = json!({
        "type":"hand_over_work","attempt_id":ATTEMPT,"title":"Add the button",
        "task":"Write the button.","base_branch":"dev","seen_projects":["p-other"],
        "granted_projects":["p-granted"]
    });
    let mut with_start = command.clone();
    with_start["start_commit_sha"] = json!(sha);
    assert_eq!(*kernel.sent.lock().unwrap(), [with_start, command]);
}

#[test]
fn an_answer_that_does_not_come_back_is_unknown() {
    for lost in [
        Err(anyhow!("connection lost after send")),
        Err(KernelCallError {
            code: -32603,
            message: "internal".into(),
        }
        .into()),
        Ok(json!({"processed":false})),
        Ok(json!({"processed":true,"failure":"disk is full"})),
        Ok(
            json!({"processed":true,"result":{"type":"task_created","task_id":"t","planning_revision":1}}),
        ),
        Ok(json!({"another":"shape"})),
    ] {
        let label = format!("{lost:?}");
        let kernel = FakeKernel::answering([lost, accepted()], []);
        assert!(
            matches!(hand_over(&kernel, None), HandOverOutcome::Unknown { .. }),
            "{label}"
        );
        // 다시 보내는 것이 안전하다.
        assert_eq!(hand_over(&kernel, None), HandOverOutcome::Accepted);
    }
    let unreachable = AkraWorkKernelAdapter::connected_by(Box::new(|_| Err(anyhow!("no folder"))));
    assert!(unreachable.look(&repository(), ATTEMPT).is_err());
}

#[test]
fn a_refusal_counts_only_when_the_kernel_has_no_record_of_the_attempt() {
    for reason in ["planning_locked", "base_branch_mismatch"] {
        let kernel = FakeKernel::answering([rejected(reason)], [not_known()]);
        assert_eq!(
            hand_over(&kernel, None),
            HandOverOutcome::Refused {
                reason: reason.into(),
                message: "why".into()
            }
        );
    }
    let invalid = || {
        Err(KernelCallError {
            code: ERROR_INVALID_PARAMS,
            message: "start_commit_sha must be a full commit SHA".into(),
        }
        .into())
    };
    let kernel = FakeKernel::answering([invalid()], [not_known()]);
    assert!(matches!(
        hand_over(&kernel, Some("abc")),
        HandOverOutcome::Refused { reason, .. } if reason == "invalid_request"
    ));

    // 앞의 호출은 답을 잃었고 아직 kernel 의 줄에 있다. 그 뒤에 닿지 못한 것은 시작하지 않았다는 증거가 아니다.
    let kernel = FakeKernel::answering(
        [
            Err(anyhow!("timed out")),
            rejected("kernel_unreachable"),
            accepted(),
        ],
        [not_known()],
    );
    for _ in 0..2 {
        assert!(matches!(
            hand_over(&kernel, None),
            HandOverOutcome::Unknown { .. }
        ));
    }
    assert_eq!(hand_over(&kernel, None), HandOverOutcome::Accepted);

    // 앞의 호출이 맡긴 뒤에 Gateway 가 꺼졌다.
    let kernel = FakeKernel::answering(
        [rejected("kernel_unreachable")],
        [work(json!({"state":"running"}))],
    );
    assert_eq!(hand_over(&kernel, None), HandOverOutcome::Accepted);
    // 장부도 읽지 못하면 모른다.
    for unread in [
        Err(anyhow!("database is locked")),
        Ok(json!({"type":"handed_work","attempt_id":ATTEMPT})),
    ] {
        let kernel = FakeKernel::answering([rejected("kernel_unreachable")], [unread]);
        assert!(matches!(
            hand_over(&kernel, None),
            HandOverOutcome::Unknown { .. }
        ));
    }
}

#[test]
fn a_look_gives_the_state_or_an_error_but_never_a_guess() {
    for (state, expected) in [
        (json!({"state":"not_known"}), KernelWork::NotKnown),
        (json!({"state":"waiting"}), KernelWork::Waiting),
        (json!({"state":"running"}), KernelWork::Running),
        (
            json!({"state":"pull","number":7,"head_sha":"abc"}),
            KernelWork::Pull(PullRef {
                repository_id: "R_1".into(),
                number: 7,
                head_sha: "abc".into(),
            }),
        ),
        (
            json!({"state":"failed","reason":"start_commit_unavailable"}),
            KernelWork::Failed(HandedWorkFailure::StartCommitUnavailable),
        ),
    ] {
        let kernel = FakeKernel::answering([], [work(state)]);
        assert_eq!(
            kernel.adapter().look(&repository(), ATTEMPT).unwrap(),
            expected
        );
    }
    for wrong in [
        Err(anyhow!("connection lost")),
        Ok(json!({"type":"handed_work","attempt_id":ATTEMPT})),
        Ok(json!({"type":"handed_work","attempt_id":"attempt-2","work":{"state":"not_known"}})),
        work(json!({"state":"merged"})),
    ] {
        let label = format!("{wrong:?}");
        let kernel = FakeKernel::answering([], [wrong]);
        assert!(
            kernel.adapter().look(&repository(), ATTEMPT).is_err(),
            "{label}"
        );
    }
}

#[test]
fn stopping_while_connecting_sends_no_command() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = stop.clone();
    let kernel = FakeKernel::default();
    let connected = kernel.clone();
    let adapter = AkraWorkKernelAdapter::connected_by(Box::new(move |_| {
        stop.store(true, Ordering::Release);
        Ok(Box::new(connected.clone()))
    }));
    let result = adapter.hand_over(AkraWorkHandOver {
        cancel: &cancel,
        attempt_id: ATTEMPT,
        repository: &repository(),
        title: "Stop",
        task: "This command cannot go out",
        start_commit_sha: None,
        seen_projects: &[],
        granted_projects: &[],
    });
    assert!(matches!(result, HandOverOutcome::Unknown { .. }));
    assert!(kernel.sent.lock().unwrap().is_empty());
}
