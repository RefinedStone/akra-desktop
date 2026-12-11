use super::*;
use crate::application::port::outbound::interactive_turn_runtime_port::{
    WebConversationImage, WebConversationTarget, WebConversationThread, WebConversationTurnRequest,
    WebConversationTurnState,
};
use crate::application::service::conversation_service::ConversationService;

fn new_target(workspace: &std::path::Path, host: Option<&str>) -> WebConversationTarget {
    WebConversationTarget::New {
        workspace: workspace.display().to_string(),
        task_id: "task-test-42".into(),
        tool_host_id: host.map(str::to_owned),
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
    let thread = settled(&first_client, &first.thread_id).await;
    assert_eq!(thread.turns[0].state, WebConversationTurnState::Completed);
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

    let local = service
        .submit_web_turn(request_for(
            "common-tools-local-1",
            new_target(&directory, Some("win")),
        ))
        .expect("local tools");
    let local_thread = settled(&service, &local.thread_id).await;
    assert_eq!(local_thread.tool_host.unwrap().id, "win");
    assert_eq!(local_thread.snapshot.cwd, directory.display().to_string());
    let remote = service
        .submit_web_turn(request_for(
            "common-tools-remote-2",
            new_target(&directory, Some("mac")),
        ))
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
        request_for(
            "common-tools-continue-3",
            WebConversationTarget::Existing {
                thread_id: remote.thread_id.clone(),
            },
        )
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
