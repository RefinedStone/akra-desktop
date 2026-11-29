use std::time::{Duration, Instant};

use super::commands::{GatewayCommands, MutationOutcome};
use super::fixture::{client_fixture, conversation};
use crate::adapter::outbound::gateway_kernel_client::KernelValueUpdate;
use crate::application::port::outbound::kernel_gateway_port::{
    KernelGatewayPort, KernelGatewayReply,
};
use crate::core::app::{AppCommand, AppEvent, ConversationSnapshot, CoreInput};
use crate::core::native_client_port::{NativeClientEvent, NativeClientPort};
use serde_json::{Value, json};
use std::sync::Arc;

struct NoKernelWrites;

impl KernelGatewayPort for NoKernelWrites {
    fn request(&self, _: &str, _: Value, _: bool) -> anyhow::Result<KernelGatewayReply> {
        panic!("a thread start must not send a kernel mutation");
    }
}

fn load(thread_id: &str) -> NativeClientEvent {
    NativeClientEvent::core(CoreInput::Command(AppCommand::LoadConversation {
        thread_id: thread_id.into(),
        fallback_workspace_directory: "/repo".into(),
    }))
}

#[test]
fn changing_selection_discards_the_earlier_gateway_history_result() {
    let (mut client, _updates) = client_fixture(
        "/repo",
        vec![
            ("first".into(), conversation("first")),
            ("second".into(), conversation("second")),
        ],
    );
    let _ = client.dispatch_client_event(load("first"));
    let _ = client.dispatch_client_event(load("second"));
    assert!(matches!(
        client.snapshot().conversation,
        ConversationSnapshot::Loading
    ));

    assert!(
        client
            .run_host_cycle(Instant::now(), Duration::from_secs(2), 1)
            .is_empty()
    );
    let outcomes = client.run_host_cycle(Instant::now(), Duration::from_secs(2), 1);
    assert_eq!(outcomes.len(), 1);
    let ConversationSnapshot::Ready(ready) = client.snapshot().conversation else {
        panic!("the selected history must become ready");
    };
    assert_eq!(ready.thread_id, "second");
    assert_eq!(ready.conversation, Box::new(conversation("second")));
}

#[test]
fn delayed_gateway_start_keeps_the_newer_selection_and_remains_in_scoped_history() {
    let (mut client, updates) = client_fixture(
        "/repo",
        vec![
            ("existing-b".into(), conversation("existing-b")),
            ("created-a".into(), conversation("created-a")),
        ],
    );
    client.commands = Some(GatewayCommands::new(Arc::new(NoKernelWrites), None, updates).unwrap());
    client.apply_kernel(KernelValueUpdate::Synchronized);

    let dispatch = client.dispatch_client_event(NativeClientEvent::core(CoreInput::Command(
        AppCommand::CreateGatewayConversation,
    )));
    let crate::core::native_client_port::NativeClientDispatchOutcome::Core(dispatched) = dispatch
    else {
        panic!("the start command must be dispatched to the core");
    };
    assert!(matches!(
        &dispatched.events[..],
        [AppEvent::GatewayCommandStatus(message)] if message.contains("Waiting")
    ));
    // The fixture has no relay; take its refusal off the channel without
    // applying it so the test can deliver the successful reply in order.
    assert!(matches!(
        client.updates.recv_timeout(Duration::from_secs(2)).unwrap(),
        super::ClientUpdate::MutationFinished {
            outcome: MutationOutcome::Refused(_),
            ..
        }
    ));
    let _ = client.dispatch_client_event(load("existing-b"));
    client.run_host_cycle(Instant::now(), Duration::from_secs(2), 1);
    let selection = client.snapshot().conversation;
    assert!(
        matches!(&selection, ConversationSnapshot::Ready(ready) if ready.thread_id == "existing-b")
    );
    let mut receipt = conversation("created-a");
    receipt.messages.clear();
    let events = client.apply_mutation(
        MutationOutcome::ThreadStarted(Box::new(receipt.into())),
        None,
    );

    assert_eq!(
        client.snapshot.conversation, selection,
        "the late start must not replace existing-b with created-a"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AppEvent::ConversationChanged { .. }))
    );
    assert!(client.snapshot().session_catalog.lists_thread("created-a"));

    // A reconnect query can omit an empty thread even though its start succeeded.
    client.apply_kernel(KernelValueUpdate::Disconnected(
        "fixture disconnected".into(),
    ));
    client.apply_kernel(KernelValueUpdate::Value(serde_json::json!({
        "type": "sessions", "status": "ready",
        "sessions": [{"thread_id":"existing-b","title":"Existing B","workspace":"/repo",
                      "updated_at_epoch":7}]
    })));
    client.apply_kernel(KernelValueUpdate::Synchronized);
    assert_eq!(client.snapshot().conversation, selection);
    assert!(client.snapshot().session_catalog.lists_thread("created-a"));
    assert!(client.snapshot().session_catalog.lists_thread("existing-b"));

    let _ = client.dispatch_client_event(load("created-a"));
    client.run_host_cycle(Instant::now(), Duration::from_secs(2), 1);
    assert!(matches!(
        client.snapshot().conversation,
        ConversationSnapshot::Ready(ready)
            if *ready.conversation == conversation("created-a")
    ));
}

#[test]
fn leaving_the_view_discards_an_inflight_read() {
    let (mut client, _updates) =
        client_fixture("/repo", vec![("first".into(), conversation("first"))]);
    let _ = client.dispatch_client_event(load("first"));
    let _ = client.dispatch_client_event(NativeClientEvent::core(CoreInput::Command(
        AppCommand::InvalidateConversationLoad,
    )));
    assert!(
        client
            .run_host_cycle(Instant::now(), Duration::from_secs(2), 1)
            .is_empty()
    );
    assert_eq!(client.snapshot().conversation, ConversationSnapshot::Idle);
}

#[test]
fn a_provider_response_for_another_thread_is_not_displayed() {
    let (mut client, _updates) =
        client_fixture("/repo", vec![("requested".into(), conversation("foreign"))]);
    let _ = client.dispatch_client_event(load("requested"));
    client.run_host_cycle(Instant::now(), Duration::from_secs(2), 1);
    assert!(matches!(
        client.snapshot().conversation,
        ConversationSnapshot::Failed { message } if message.contains("different thread")
    ));
}

#[test]
fn gateway_disconnect_invalidates_a_pending_history_read() {
    let (mut client, updates) =
        client_fixture("/repo", vec![("first".into(), conversation("first"))]);
    updates
        .send(KernelValueUpdate::Disconnected("connection lost".into()).into())
        .unwrap();
    let _ = client.dispatch_client_event(load("first"));
    client.run_host_cycle(Instant::now(), Duration::from_secs(2), 1);
    assert!(
        client
            .run_host_cycle(Instant::now(), Duration::from_secs(2), 1)
            .is_empty()
    );
    assert!(matches!(
        client.snapshot().conversation,
        ConversationSnapshot::Failed { message } if message.contains("connection lost")
    ));
}

#[test]
fn viewed_gateway_turn_and_approval_follow_only_current_thread_activity() {
    let (mut client, _) = client_fixture(
        "/repo",
        ["t-1", "t-2"]
            .into_iter()
            .map(|id| (id.to_string(), conversation(id)))
            .collect(),
    );
    let activity = json!({"type":"thread_activity","threads":[
        {"thread_id":"t-1","running":true,"active_turn_id":"turn-1","auto_follow_active":false,
         "approval":{"approval_id":"a-1","server_request_id":"7","summary":"run tests","details":[]}}
    ]});
    client.apply_value(activity.clone());
    assert!(client.snapshot.conversation_runtime.active_turn.is_none());
    assert!(client.snapshot.conversation_runtime.approval.is_none());

    for id in ["t-2", "t-1"] {
        let _loading = client.dispatch_client_event(load(id));
        client.run_host_cycle(Instant::now(), Duration::from_secs(2), 1);
        let runtime = &client.snapshot.conversation_runtime;
        assert_eq!(runtime.active_turn.is_some(), id == "t-1");
        assert_eq!(runtime.approval.is_some(), id == "t-1");
    }
    let started_at = client
        .snapshot
        .conversation_runtime
        .active_turn
        .as_ref()
        .unwrap()
        .started_at;
    client.apply_value(activity.clone());
    assert_eq!(
        client
            .snapshot
            .conversation_runtime
            .active_turn
            .as_ref()
            .unwrap()
            .started_at,
        started_at
    );

    client.apply_kernel(KernelValueUpdate::Disconnected("closed".to_string()));
    assert!(client.snapshot.conversation_runtime.active_turn.is_none());
    assert!(client.snapshot.conversation_runtime.approval.is_none());
    client.apply_value(activity);
    assert!(client.snapshot.conversation_runtime.active_turn.is_some());
    assert!(client.snapshot.conversation_runtime.approval.is_some());
}
