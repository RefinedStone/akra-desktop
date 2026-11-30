use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::json;

use super::GatewayKernelClientRuntime;
use super::commands::MutationOutcome;
use super::conversation::GatewayConversationClient;
use super::fixture::conversation;
use crate::adapter::outbound::gateway_kernel_client::KernelValueUpdate;
use crate::application::port::conversation_stream::ConversationStreamSender;
use crate::application::port::outbound::interactive_turn_runtime_port::InteractiveTurnRuntimePort;
use crate::core::app::ConversationSnapshot;
use crate::core::native_client_port::NativeClientPort;
use crate::domain::conversation::{
    ConversationMessage, ConversationMessageKind, ConversationRuntimeControlTruth,
    ConversationSnapshot as History, ConversationTurnOptions,
};
use crate::domain::turn_terminal::ConversationTurnTerminalReceipt;

struct Read {
    thread_id: String,
    reply: mpsc::Sender<Result<History>>,
}

struct Reader(mpsc::Sender<Read>);

impl InteractiveTurnRuntimePort for Reader {
    fn runtime_control_truth(&self) -> ConversationRuntimeControlTruth {
        ConversationRuntimeControlTruth::codex_app_server()
    }
    fn load_conversation_snapshot(&self, thread_id: &str) -> Result<History> {
        let (reply, result) = mpsc::channel();
        self.0.send(Read {
            thread_id: thread_id.into(),
            reply,
        })?;
        result.recv_timeout(Duration::from_secs(5))?
    }
    fn request_stop_all_sessions(&self) -> Result<()> {
        panic!("history reads must not mutate the provider");
    }
    fn run_new_thread_stream(
        &self,
        _: &str,
        _: &str,
        _: &[String],
        _: ConversationTurnOptions,
        _: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        panic!("history reads must not create model turns");
    }
    fn run_turn_stream(
        &self,
        _: &str,
        _: &str,
        _: &[String],
        _: ConversationTurnOptions,
        _: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        panic!("history reads must not create model turns");
    }
}

fn fixture() -> (GatewayKernelClientRuntime, mpsc::Receiver<Read>) {
    let (reads, requests) = mpsc::channel();
    let (sender, updates) = mpsc::channel();
    let reader = GatewayConversationClient::new(Arc::new(Reader(reads)), sender).unwrap();
    let mut client = GatewayKernelClientRuntime::with_updates("/repo".into(), updates, reader);
    client.apply_kernel(KernelValueUpdate::Synchronized);
    (client, requests)
}

fn read(requests: &mpsc::Receiver<Read>, thread_id: &str) -> Read {
    let request = requests.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(request.thread_id, thread_id);
    request
}

fn finish(client: &mut GatewayKernelClientRuntime, request: Read, history: History, now: Instant) {
    request.reply.send(Ok(history)).unwrap();
    client.run_host_cycle(now, Duration::from_secs(2), 1);
}

fn activity(client: &mut GatewayKernelClientRuntime, running: bool) {
    let threads = if running {
        json!([{"thread_id":"a","running":true,"active_turn_id":"turn-a","auto_follow_active":false}])
    } else {
        json!([])
    };
    client.apply_value(json!({"type":"thread_activity","threads":threads}));
}

fn history(prompt: bool, answer: Option<&str>) -> History {
    let mut history = conversation("a");
    if prompt {
        history.messages.push(ConversationMessage::new(
            ConversationMessageKind::User,
            "new prompt",
            None,
            Some("user-a".into()),
        ));
    }
    if let Some(answer) = answer {
        history.messages.push(ConversationMessage::new(
            ConversationMessageKind::Agent,
            answer,
            None,
            Some("answer-a".into()),
        ));
    }
    history
}

#[test]
fn accepted_prompt_progress_and_completion_refresh_history_without_reselection() {
    let (mut client, requests) = fixture();
    let now = Instant::now();
    client.load_conversation("a".into());
    finish(&mut client, read(&requests, "a"), history(false, None), now);
    let generation = client.conversation.selection_generation();

    client.apply_mutation(
        MutationOutcome::Accepted(7),
        Some(("a".into(), "new prompt".into())),
    );
    client.refresh_history_if_due(now);
    finish(&mut client, read(&requests, "a"), history(true, None), now);
    activity(&mut client, true);
    client.refresh_history_if_due(now + Duration::from_millis(500));
    finish(
        &mut client,
        read(&requests, "a"),
        history(true, Some("partial")),
        now + Duration::from_millis(500),
    );

    // Completion arrives while a progress read is still running. Its final read must not be lost.
    client.refresh_history_if_due(now + Duration::from_secs(1));
    let pending = read(&requests, "a");
    activity(&mut client, false);
    for _ in 0..4 {
        client.refresh_history_if_due(now + Duration::from_secs(1));
    }
    assert!(requests.try_recv().is_err());
    finish(
        &mut client,
        pending,
        history(true, Some("partial")),
        now + Duration::from_secs(1),
    );
    client.refresh_history_if_due(now + Duration::from_millis(1500));
    finish(
        &mut client,
        read(&requests, "a"),
        history(true, Some("final answer")),
        now + Duration::from_millis(1500),
    );

    let ConversationSnapshot::Ready(ready) = &client.snapshot.conversation else {
        panic!("history must stay ready")
    };
    assert_eq!(*ready.conversation, history(true, Some("final answer")));
    assert_eq!(
        client.conversation.selection_generation(),
        generation,
        "refresh must not pretend the user navigated"
    );
    client.refresh_history_if_due(now + Duration::from_secs(2));
    assert!(
        requests.try_recv().is_err(),
        "idle completion must not poll forever"
    );
}

#[test]
fn navigation_and_disconnect_discard_inflight_background_history() {
    let (mut client, requests) = fixture();
    let now = Instant::now();
    client.load_conversation("a".into());
    finish(&mut client, read(&requests, "a"), history(false, None), now);
    client.history_refresh_requested = true;
    client.refresh_history_if_due(now);
    let old = read(&requests, "a");
    client.load_conversation("b".into());
    finish(&mut client, old, history(true, Some("stale answer")), now);
    assert!(matches!(
        client.snapshot.conversation,
        ConversationSnapshot::Loading
    ));
    finish(&mut client, read(&requests, "b"), conversation("b"), now);
    let selected = client.snapshot.conversation.clone();

    client.history_refresh_requested = true;
    client.refresh_history_if_due(now + Duration::from_secs(1));
    let pending = read(&requests, "b");
    client.apply_kernel(KernelValueUpdate::Disconnected("lost".into()));
    finish(
        &mut client,
        pending,
        conversation("b"),
        now + Duration::from_secs(1),
    );
    assert_eq!(client.snapshot.conversation, selected);
    client.refresh_history_if_due(now + Duration::from_secs(2));
    assert!(requests.try_recv().is_err());

    client.apply_kernel(KernelValueUpdate::Synchronized);
    client.refresh_history_if_due(now + Duration::from_secs(3));
    finish(
        &mut client,
        read(&requests, "b"),
        conversation("b"),
        now + Duration::from_secs(3),
    );
    assert_eq!(client.snapshot.conversation, selected);
}

#[test]
fn wrong_workspace_refresh_keeps_the_last_confirmed_history() {
    let (mut client, requests) = fixture();
    let now = Instant::now();
    client.load_conversation("a".into());
    finish(&mut client, read(&requests, "a"), history(false, None), now);
    let before = client.snapshot.conversation.clone();
    client.history_refresh_requested = true;
    client.refresh_history_if_due(now);
    let mut foreign = history(true, Some("foreign"));
    foreign.cwd = "/other".into();
    finish(&mut client, read(&requests, "a"), foreign, now);
    assert_eq!(client.snapshot.conversation, before);
}
