use std::time::{Duration, Instant};

use serde_json::json;

use super::fixture::{accepted_operation, gateway_fixture};
use crate::adapter::outbound::gateway_kernel_client::KernelValueUpdate;
use crate::core::app::{AppCommand, AppEvent, CoreInput, TurnSteerAdmission, TurnSteerCorrelation};
use crate::core::native_client_port::{
    NativeClientDispatchOutcome, NativeClientEvent, NativeClientPort,
};
use crate::domain::conversation::{
    ConversationApprovalDecision, ConversationApprovalRequestIdentity, ConversationTurnSteerRequest,
};

fn dispatch(client: &mut super::GatewayKernelClientRuntime, command: AppCommand) -> Vec<AppEvent> {
    events(vec![client.dispatch_client_event(NativeClientEvent::core(
        CoreInput::Command(command),
    ))])
}

fn events(outcomes: Vec<NativeClientDispatchOutcome>) -> Vec<AppEvent> {
    outcomes
        .into_iter()
        .flat_map(|outcome| match outcome {
            NativeClientDispatchOutcome::Core(core) => core.events,
            _ => panic!("Gateway commands use core outcomes"),
        })
        .collect()
}

fn finish(client: &mut super::GatewayKernelClientRuntime) -> Vec<AppEvent> {
    events(client.run_host_cycle(Instant::now(), Duration::from_secs(2), 1))
}

fn steer() -> AppCommand {
    AppCommand::SteerTurn(ConversationTurnSteerRequest {
        thread_id: "thread-1".into(),
        expected_turn_id: "turn-1".into(),
        prompt: "focus the current work".into(),
    })
}

fn accepted(events: &[AppEvent]) -> TurnSteerCorrelation {
    events
        .iter()
        .find_map(|event| match event {
            AppEvent::TurnSteerAdmissionResolved(TurnSteerAdmission::Accepted { correlation }) => {
                Some(*correlation)
            }
            _ => None,
        })
        .expect("the UI must receive a binding before the worker can complete")
}

fn reject_approval() -> AppCommand {
    AppCommand::SubmitApprovalDecision {
        request_identity: ConversationApprovalRequestIdentity {
            approval_id: "approval-1".into(),
            server_request_id: "request-1".into(),
        },
        decision: ConversationApprovalDecision::Decline,
    }
}

#[test]
fn steering_waits_for_the_terminal_operation_and_stop_bypasses_that_wait() {
    let (mut client, _updates, requests) = gateway_fixture("/repo", Vec::new());
    client.apply_kernel(KernelValueUpdate::Synchronized);
    let correlation = accepted(&dispatch(&mut client, steer()));
    let command = requests.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(command.method, "akra/kernel/command");
    assert!(!command.wait);
    assert_eq!(
        command.params["command"],
        json!({"type":"steer_turn","thread_id":"thread-1","expected_turn_id":"turn-1","prompt":"focus the current work"})
    );
    command.answer(accepted_operation(17));
    let completion = requests.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(completion.method, "akra/kernel/query");
    assert!(completion.wait);
    assert_eq!(
        completion.params,
        json!({"query":{"type":"operation","op_id":17}})
    );
    assert!(
        client
            .run_host_cycle(Instant::now(), Duration::ZERO, 1)
            .is_empty(),
        "admission must not complete or clear the draft"
    );
    let duplicate = dispatch(&mut client, steer());
    assert!(duplicate.iter().any(|event| matches!(event, AppEvent::TurnSteerAdmissionResolved(TurnSteerAdmission::RejectedActive { active_correlation }) if *active_correlation == correlation)));

    dispatch(&mut client, AppCommand::RequestStopAllSessions);
    let stop = requests.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(stop.params["command"], json!({"type":"stop_all"}));
    assert!(!stop.wait);
    stop.answer(accepted_operation(18));
    assert!(finish(&mut client).iter().any(|event| matches!(event, AppEvent::GatewayCommandStatus(message) if message.contains("stop operation 18"))));
    assert!(dispatch(&mut client, steer()).iter().any(|event| matches!(event, AppEvent::TurnSteerAdmissionResolved(TurnSteerAdmission::RejectedActive { active_correlation }) if *active_correlation == correlation)), "a stop reply must not release the steering binding");

    completion.answer(json!({"type":"operation","op_id":17,"state":"done","records":[]}));
    assert!(finish(&mut client).iter().any(|event| matches!(event, AppEvent::TurnSteerCompleted { correlation: completed, result: Ok(receipt) } if *completed == correlation && receipt.turn_id == "turn-1")));
    let next = accepted(&dispatch(&mut client, steer()));
    assert_ne!(
        next, correlation,
        "a later intent must never match a stale completion"
    );
    requests
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .answer(json!({"processed":true,"failure":"fixture refused"}));
    let _ = finish(&mut client);
}

#[test]
fn unavailable_and_failed_steering_have_explicit_admission_and_completion() {
    let (mut client, _updates, requests) = gateway_fixture("/repo", Vec::new());
    assert!(dispatch(&mut client, steer()).iter().any(|event| matches!(
        event,
        AppEvent::TurnSteerAdmissionResolved(TurnSteerAdmission::RejectedUnavailable)
    )));
    assert!(requests.try_recv().is_err());
    client.apply_kernel(KernelValueUpdate::Synchronized);
    let correlation = accepted(&dispatch(&mut client, steer()));
    requests
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .answer(accepted_operation(21));
    requests
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .answer(json!({"type":"operation","op_id":21,"state":"failed","records":[]}));
    assert!(finish(&mut client).iter().any(|event| matches!(event, AppEvent::TurnSteerCompleted { correlation: completed, result: Err(reason) } if *completed == correlation && reason.contains("failed"))));
    accepted(&dispatch(&mut client, steer()));
    requests
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .answer(json!({"processed":true,"failure":"active turn ended"}));
    assert!(finish(&mut client).iter().any(|event| matches!(event, AppEvent::TurnSteerCompleted { result: Err(reason), .. } if reason == "active turn ended")));
}

#[test]
fn an_uncertain_steering_completion_is_not_replayed_after_reconnect() {
    for response in [
        Err(anyhow::anyhow!("fixture lost the operation reply")),
        Ok(json!({"type":"operation","op_id":99,"state":"done","records":[]})),
        Ok(json!({"type":"operation","op_id":31,"state":"lost","records":[]})),
        Ok(json!({"type":"operation","op_id":31,"state":"running","records":[]})),
        Ok(json!({"type":"operation","op_id":31,"state":"unknown","records":[]})),
    ] {
        let (mut client, _updates, requests) = gateway_fixture("/repo", Vec::new());
        client.apply_kernel(KernelValueUpdate::Synchronized);
        let correlation = accepted(&dispatch(&mut client, steer()));
        requests
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .answer(accepted_operation(31));
        let query = requests.recv_timeout(Duration::from_secs(2)).unwrap();
        query
            .reply
            .send(response.map(
                crate::application::port::outbound::kernel_gateway_port::KernelGatewayReply::Answer,
            ))
            .unwrap();
        assert!(finish(&mut client).iter().any(|event| matches!(event, AppEvent::TurnSteerCompleted { correlation: completed, result: Err(reason) } if *completed == correlation && reason.contains("unknown"))));
        client.apply_kernel(KernelValueUpdate::Disconnected("fixture disconnect".into()));
        client.apply_kernel(KernelValueUpdate::Synchronized);
        let retried = dispatch(&mut client, steer());
        assert!(retried.iter().any(|event| matches!(
            event,
            AppEvent::TurnSteerAdmissionResolved(TurnSteerAdmission::RejectedUnavailable)
        )));
        assert!(retried.iter().any(|event| matches!(event, AppEvent::GatewayCommandStatus(message) if message.contains("not sent again"))));
        assert!(requests.try_recv().is_err());
    }
}

#[test]
fn approval_rejection_cannot_block_or_be_completed_by_stop_all() {
    let (mut client, _updates, requests) = gateway_fixture("/repo", Vec::new());
    client.apply_kernel(KernelValueUpdate::Synchronized);
    dispatch(&mut client, reject_approval());
    let approval = requests.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(
        approval.params["command"],
        json!({"type":"decide_approval","approval_id":"approval-1","server_request_id":"request-1","decision":"decline"})
    );
    dispatch(&mut client, AppCommand::RequestStopAllSessions);
    let stop = requests.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(stop.params["command"], json!({"type":"stop_all"}));
    assert_ne!(
        stop.params["idempotency_key"],
        approval.params["idempotency_key"]
    );
    let duplicate = dispatch(&mut client, AppCommand::RequestStopAllSessions);
    assert!(duplicate.iter().any(|event| matches!(event, AppEvent::GatewayCommandStatus(message) if message.contains("already awaiting"))));
    assert!(requests.try_recv().is_err());

    stop.answer(accepted_operation(42));
    let _ = finish(&mut client);
    let blocked = dispatch(&mut client, AppCommand::SetAutoFollowMaxTurns { value: 3 });
    assert!(blocked.iter().any(|event| matches!(event, AppEvent::GatewayCommandStatus(message) if message.contains("already awaiting"))), "a stop reply must not release the approval's pending slot");
    assert!(requests.try_recv().is_err());
    approval.answer(accepted_operation(41));
    let _ = finish(&mut client);
    dispatch(&mut client, AppCommand::SetAutoFollowMaxTurns { value: 3 });
    requests
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .answer(accepted_operation(43));
    let _ = finish(&mut client);
}

#[test]
fn a_lost_stop_reply_is_not_replayed_and_does_not_consume_the_ordinary_reply() {
    let (mut client, _updates, requests) = gateway_fixture("/repo", Vec::new());
    client.apply_kernel(KernelValueUpdate::Synchronized);
    dispatch(&mut client, reject_approval());
    let approval = requests.recv_timeout(Duration::from_secs(2)).unwrap();
    dispatch(&mut client, AppCommand::RequestStopAllSessions);
    requests
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .reply
        .send(Err(anyhow::anyhow!("fixture lost the stop reply")))
        .unwrap();
    assert!(finish(&mut client).iter().any(|event| matches!(event, AppEvent::GatewayCommandStatus(message) if message.contains("stop outcome unknown"))));
    client.apply_kernel(KernelValueUpdate::Disconnected("fixture disconnect".into()));
    client.apply_kernel(KernelValueUpdate::Synchronized);
    assert!(dispatch(&mut client, AppCommand::RequestStopAllSessions).iter().any(|event| matches!(event, AppEvent::GatewayCommandStatus(message) if message.contains("not sent again"))));
    approval.answer(accepted_operation(51));
    assert!(finish(&mut client).iter().any(|event| matches!(event, AppEvent::GatewayCommandStatus(message) if message.contains("operation 51"))));
    assert!(requests.try_recv().is_err());
}
