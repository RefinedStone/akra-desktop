use crate::adapter::outbound::chatgpt_shim::test_support::*;
use crate::application::port::outbound::chat_page_driver_port::ApprovalDecision;
use crate::application::port::outbound::gateway_upstream_port::GatewayUpstreamPort;
use crate::application::port::outbound::interactive_turn_runtime_port::{
    WebConversationAction, WebConversationApprovalChoice, WebConversationApprovalHandoff,
    WebConversationApprovalRequest, WebConversationDelivery, WebConversationImage,
    WebConversationTarget, WebConversationThread, WebConversationTurnRequest,
    WebConversationTurnState,
};
use crate::application::service::conversation_service::ConversationService;
use futures_util::SinkExt;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

fn new_target(workspace: &std::path::Path, host: Option<&str>) -> WebConversationTarget {
    WebConversationTarget::New {
        workspace: workspace.display().to_string(),
        task_id: "task-test-42".into(),
        tool_host_id: host.map(str::to_owned),
        execution_cwd: None,
    }
}

fn request_for(key: &str, target: WebConversationTarget) -> WebConversationTurnRequest {
    WebConversationTurnRequest {
        request_id: key.to_owned(),
        target,
        prompt: "hello".into(),
        images: Vec::new(),
        model: None,
        reasoning_effort: None,
        approval_handoff: None,
    }
}

async fn settled(service: &ConversationService, thread_id: &str) -> WebConversationThread {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let thread = service.load_web_thread(thread_id).expect("load thread");
            if thread
                .turns
                .last()
                .is_some_and(|turn| turn.state != WebConversationTurnState::Running)
            {
                return thread;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("web turn timed out")
}

#[tokio::test]
async fn common_web_conversation_port_shares_turns_attachments_and_history() {
    let directory = temp_directory("common-web-turn");
    let shim = open_shim(&directory);
    let upstream = Arc::new(shim.upstream);
    let first_client = ConversationService::new(upstream.clone());
    let second_client = ConversationService::new(upstream.clone());

    let first_request = || {
        let mut request = request_for("start-common-web-turn-1", new_target(&directory, None));
        request.images.push(WebConversationImage {
            mime_type: "image/png".into(),
            data: "iVBORw0KGgo=".into(),
        });
        request
    };
    let first = first_client
        .submit_web_turn(first_request())
        .expect("first turn");
    let replay = second_client
        .submit_web_turn(first_request())
        .expect("replay");
    assert_eq!(first.thread_id, replay.thread_id);
    assert_eq!(first.turn_id, replay.turn_id);
    assert_eq!(first.delivery, WebConversationDelivery::Queued);
    let thread = settled(&first_client, &first.thread_id).await;
    assert_eq!(thread.turns[0].state, WebConversationTurnState::Completed);
    assert_eq!(thread.turns[0].delivery, WebConversationDelivery::Observed);
    assert_eq!(
        thread.turns[0].web_host_id.as_deref(),
        Some("test-web-host")
    );
    assert_eq!(thread.task_id.as_deref(), Some("task-test-42"));
    assert_eq!(thread.repository_workspace.as_deref(), directory.to_str());
    assert_eq!(thread.provider, "chatgpt");
    assert!(thread.tool_host.is_none());
    assert!(
        thread
            .snapshot
            .messages
            .iter()
            .any(|message| message.text == RECORD_ANSWER)
    );
    assert_eq!(
        shim.driver.images.lock().unwrap()[0][0].mime_type,
        "image/png"
    );
    assert_eq!(
        shim.driver.images.lock().unwrap()[0][0].data,
        "iVBORw0KGgo="
    );
    assert_eq!(shim.driver.submits().len(), 1);

    let mut compatible = connect(&upstream).await;
    let visible = request(
        &mut compatible,
        1,
        "thread/read",
        json!({"threadId": first.thread_id, "includeTurns": true}),
    )
    .await;
    assert_schema("ThreadReadResponse", &visible["result"]);
    assert_eq!(visible["result"]["thread"]["turns"][0]["id"], first.turn_id);

    shim.driver.script(std::iter::repeat_n(
        json!({"delivery": "observed", "phase": "working"}),
        512,
    ));
    let follow_up = second_client
        .submit_web_turn(request_for(
            "follow-up-web-turn-2",
            WebConversationTarget::Existing {
                thread_id: first.thread_id.clone(),
            },
        ))
        .expect("follow-up");
    assert_ne!(first.turn_id, follow_up.turn_id);
    assert!(
        first_client
            .request_turn_interrupt(&first.thread_id, "unknown-turn")
            .is_err()
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while shim.driver.submits().len() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("follow-up dispatched");
    assert_eq!(
        shim.driver.submits()[1].2,
        json!({"mode":"continue", "chatUrl": CHAT_URL})
    );
    first_client
        .request_turn_interrupt(&first.thread_id, &follow_up.turn_id)
        .expect("interrupt");
    let thread = settled(&second_client, &first.thread_id).await;
    assert_eq!(thread.turns.len(), 2);
    assert_eq!(thread.turns[0].state, WebConversationTurnState::Completed);
    assert_eq!(thread.turns[1].state, WebConversationTurnState::Interrupted);
    assert_eq!(*shim.driver.stops.lock().unwrap(), [follow_up.turn_id]);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn common_web_conversation_port_keeps_repository_and_remote_execution_distinct() {
    let directory = temp_directory("common-web-tool-choice");
    let shim = open_shim(&directory);
    let configuration = Arc::new(Mutex::new(Some(tool_source(
        vec![
            tool_host("win", "app-win", "Windows", "local"),
            tool_host("mac", "app-mac", "Mac", "remote"),
        ],
        Some("win"),
    ))));
    let source = configuration.clone();
    let upstream = shim
        .upstream
        .with_tool_source_loader(move || source.lock().unwrap().clone());
    let service = ConversationService::new(Arc::new(upstream));
    let require_handoff = service
        .submit_web_turn(request_for(
            "common-tools-no-handoff",
            new_target(&directory, Some("win")),
        ))
        .unwrap_err();
    assert!(require_handoff.to_string().contains("approvalHandoff"));

    let with_handoff = |mut request: WebConversationTurnRequest| {
        request.approval_handoff = Some(WebConversationApprovalHandoff::ChatgptPoc);
        request
    };

    let local = service
        .submit_web_turn(with_handoff(request_for(
            "common-tools-local-1",
            new_target(&directory, Some("win")),
        )))
        .expect("local tools");
    let local_thread = settled(&service, &local.thread_id).await;
    assert_eq!(local_thread.tool_host.unwrap().id, "win");
    assert_eq!(local_thread.snapshot.cwd, directory.display().to_string());
    let remote = service
        .submit_web_turn(with_handoff(request_for(
            "common-tools-remote-2",
            new_target(&directory, Some("mac")),
        )))
        .expect("remote tools");
    let remote_thread = settled(&service, &remote.thread_id).await;
    assert_eq!(remote_thread.tool_host.unwrap().id, "mac");
    assert!(remote_thread.snapshot.cwd.is_empty());
    assert_eq!(
        remote_thread.repository_workspace.as_deref(),
        directory.to_str()
    );
    assert_eq!(
        *shim.driver.connectors.lock().unwrap(),
        [Some("app-win".into()), Some("app-mac".into())]
    );

    let existing = || {
        with_handoff(request_for(
            "common-tools-continue-3",
            WebConversationTarget::Existing {
                thread_id: remote.thread_id.clone(),
            },
        ))
    };
    *configuration.lock().unwrap() = None;
    assert!(
        service
            .submit_web_turn(existing())
            .unwrap_err()
            .to_string()
            .contains("tool_host_removed")
    );
    *configuration.lock().unwrap() = Some(tool_source(
        vec![tool_host("mac", "app-replacement", "Mac", "remote")],
        None,
    ));
    assert!(
        service
            .submit_web_turn(existing())
            .unwrap_err()
            .to_string()
            .contains("tool_host_changed")
    );
    assert_eq!(shim.driver.submits().len(), 2);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_linked_worktree_runs_in_its_own_folder_but_keeps_the_kernel_task_scope() {
    let directory = temp_directory("common-web-worktree");
    let worktree = directory.join("linked-worktree");
    std::fs::create_dir_all(&worktree).unwrap();
    let shim = open_shim(&directory);
    let service = ConversationService::new(Arc::new(shim.upstream));
    let mut target = new_target(&directory, None);
    if let WebConversationTarget::New { execution_cwd, .. } = &mut target {
        *execution_cwd = Some(worktree.display().to_string());
    }

    let receipt = service
        .submit_web_turn(request_for("linked-worktree-cwd-1", target))
        .expect("worktree turn");
    let thread = settled(&service, &receipt.thread_id).await;

    assert_eq!(thread.snapshot.cwd, worktree.display().to_string());
    assert_eq!(thread.repository_workspace.as_deref(), directory.to_str());
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn common_web_conversation_port_reports_pending_poc_approval_and_resumes_after_choice() {
    let directory = temp_directory("common-web-poc-approval");
    let shim = open_shim_links(&directory, FakeDriver::new(), |links| {
        links.tools = Some(tool_source(
            vec![tool_host("win", "app-win", "Windows", "local")],
            None,
        ));
    });
    *shim.driver.card.lock().unwrap() = Some(json!({
        "id":"fixture-card", "app":"Windows", "tool":"Fixture", "details":"Fixture request",
    }));
    let upstream = Arc::new(shim.upstream);
    let service = ConversationService::new(upstream.clone());
    let mut submit = request_for(
        "common-tools-poc-approval",
        new_target(&directory, Some("win")),
    );
    submit.approval_handoff = Some(WebConversationApprovalHandoff::ChatgptPoc);
    let turn = service.submit_web_turn(submit).unwrap();
    let pending = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(approval) = service
                .load_web_thread(&turn.thread_id)
                .unwrap()
                .pending_approval
            {
                break approval;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("pending approval");
    assert!(
        upstream.has_pending_work(),
        "approval outlives the submitting client"
    );
    *shim.driver.manual.lock().unwrap() = true;
    tokio::time::timeout(Duration::from_secs(5), async {
        while service
            .load_web_thread(&turn.thread_id)
            .unwrap()
            .pending_approval
            .is_some()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("manual mode withdrew the pending approval");
    *shim.driver.manual.lock().unwrap() = false;
    let restored = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(approval) = service
                .load_web_thread(&turn.thread_id)
                .unwrap()
                .pending_approval
            {
                break approval;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("return from manual mode restored the pending approval");
    assert_ne!(pending.approval_id, restored.approval_id);
    assert!(restored.remaining_ms < pending.remaining_ms);
    assert_eq!(pending.host, "chatgpt-poc");
    assert_eq!(pending.turn_id, turn.turn_id);
    assert!(pending.remaining_ms > 0);
    let mut client = connect(&upstream).await;
    let resumed = request(
        &mut client,
        1,
        "thread/resume",
        json!({"threadId":turn.thread_id}),
    )
    .await;
    assert!(resumed.get("result").is_some());
    let card = next_message(&mut client).await;
    assert_eq!(card["method"], "mcpServer/elicitation/request");
    client
        .send(Message::text(
            json!({
                "jsonrpc":"2.0", "id":card["id"], "result":{"action":"accept"},
            })
            .to_string(),
        ))
        .await
        .unwrap();
    let accepted = settled(&service, &turn.thread_id).await;
    assert_eq!(accepted.turns[0].state, WebConversationTurnState::Completed);
    assert!(accepted.pending_approval.is_none());
    assert_eq!(
        *shim.driver.approvals.lock().unwrap(),
        [(
            turn.turn_id,
            "fixture-card".into(),
            ApprovalDecision::AllowOnce
        )]
    );
    assert_eq!(
        *shim.driver.native_approvals.lock().unwrap(),
        ["fixture-card"]
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn common_web_approval_rejects_stale_identity_and_schedules_one_native_confirmation() {
    let directory = temp_directory("common-web-native-choice");
    let shim = open_shim_links(&directory, FakeDriver::new(), |links| {
        links.tools = Some(tool_source(
            vec![tool_host("win", "app-win", "Windows", "local")],
            None,
        ));
    });
    *shim.driver.card.lock().unwrap() = Some(json!({
        "id":"native-card", "app":"Windows", "tool":"Fixture", "details":"Fixture request",
    }));
    let service = ConversationService::new(Arc::new(shim.upstream));
    let mut input = request_for(
        "common-native-approval",
        new_target(&directory, Some("win")),
    );
    input.approval_handoff = Some(WebConversationApprovalHandoff::ChatgptPoc);
    let turn = service.submit_web_turn(input).unwrap();
    let pending = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(approval) = service
                .load_web_thread(&turn.thread_id)
                .unwrap()
                .pending_approval
            {
                break approval;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("pending approval");
    let assign = |id: &str| WebConversationApprovalRequest {
        thread_id: turn.thread_id.clone(),
        turn_id: turn.turn_id.clone(),
        approval_id: id.to_owned(),
        choice: WebConversationApprovalChoice::Deny,
    };
    assert!(
        service
            .request_web_approval(assign("stale-approval"))
            .is_err()
    );
    assert!(shim.driver.native_approvals.lock().unwrap().is_empty());
    service
        .request_web_approval(assign(&pending.approval_id))
        .unwrap();
    assert!(
        service
            .request_web_approval(assign(&pending.approval_id))
            .is_err()
    );
    let result = settled(&service, &turn.thread_id).await;
    assert_eq!(result.turns[0].state, WebConversationTurnState::Completed);
    assert_eq!(
        *shim.driver.native_approvals.lock().unwrap(),
        ["native-card"]
    );
    assert_eq!(
        *shim.driver.approvals.lock().unwrap(),
        [(turn.turn_id, "native-card".into(), ApprovalDecision::Deny)]
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_logged_out_web_host_preserves_the_work_and_never_dispatches() {
    use crate::domain::delegation::{TunnelReadiness, TunnelStatus};

    let directory = temp_directory("common-web-login-handoff");
    let shim = open_shim(&directory);
    shim.driver.status.lock().unwrap().tunnel = Some(TunnelStatus {
        host: true,
        manual: Some(false),
        readiness: Some(TunnelReadiness::LoginRequired),
        install: None,
        connection: None,
    });
    let service = ConversationService::new(Arc::new(shim.upstream));
    let target = || request_for("logged-out-web-turn", new_target(&directory, None));
    let submitted = service.submit_web_turn(target()).unwrap();
    let result = settled(&service, &submitted.thread_id).await;
    assert_eq!(result.task_id.as_deref(), Some("task-test-42"));
    assert_eq!(
        result.turns[0].action_required,
        Some(WebConversationAction::SignIn)
    );
    assert!(
        result
            .snapshot
            .messages
            .iter()
            .any(|message| message.text == "hello")
    );
    assert!(shim.driver.submits().is_empty());
    assert_eq!(
        service.submit_web_turn(target()).unwrap().turn_id,
        submitted.turn_id
    );
    assert!(shim.driver.submits().is_empty());
    let _ = std::fs::remove_dir_all(&directory);
}
