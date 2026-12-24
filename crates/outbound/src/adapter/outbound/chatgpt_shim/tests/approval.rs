//! ChatGPT tool approval cards as server requests (plan 37 §5.3, C3). The page is the fake driver: it shows
//! a card until a plain click closes it. No real page, account or model turn is used.

use super::*;

fn card(id: &str) -> Value {
    json!({"id": id, "app": "Akra Tunnel", "tool": "Run command", "details": "ls -la"})
}

fn approval_shim(name: &str, window: Duration) -> (PathBuf, Shim) {
    let directory = temp_directory(name);
    let shim = open_shim_links(&directory, FakeDriver::new(), |links| {
        links.approval_window = window;
    });
    (directory, shim)
}

/// Starts a turn and reads its start notifications. The turn keeps running.
async fn start_turn(client: &mut Client, id: u64, thread_id: &str) -> String {
    let started = request(
        client,
        id,
        "turn/start",
        json!({ "threadId": thread_id, "input": [{ "type": "text", "text": "use the tool", "text_elements": [] }] }),
    )
    .await;
    for expected in [
        "thread/status/changed",
        "turn/started",
        "item/started",
        "item/completed",
    ] {
        assert_eq!(next_message(client).await["method"], json!(expected));
    }
    started["result"]["turn"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn next_method(client: &mut Client, method: &str) -> Value {
    loop {
        let message = next_message(client).await;
        if message["method"] == json!(method) {
            return message;
        }
    }
}

async fn next_request(client: &mut Client) -> Value {
    let request = next_method(client, "mcpServer/elicitation/request").await;
    let mut wire = request.clone();
    wire.as_object_mut().unwrap().remove("jsonrpc");
    let schema: Value = serde_json::from_str(include_str!(
        "../../../../../../../schema/codex_app_server_protocol.server_request.schema.json"
    ))
    .unwrap();
    let validator = jsonschema::draft7::new(&schema).expect("schema compiles");
    let errors: Vec<String> = validator
        .iter_errors(&wire)
        .map(|error| error.to_string())
        .collect();
    assert!(errors.is_empty(), "ServerRequest violations: {errors:?}");
    request
}

async fn resolved(client: &mut Client, request: &Value) {
    let message = next_method(client, "serverRequest/resolved").await;
    assert_notification_schema(&message);
    assert_eq!(message["params"]["requestId"], request["id"]);
    assert_eq!(message["params"]["threadId"], request["params"]["threadId"]);
}

async fn answer(client: &mut Client, request: &Value, action: &str) {
    let content = if action == "accept" {
        json!({})
    } else {
        Value::Null
    };
    client
        .send(Message::text(
            json!({ "id": request["id"], "result": { "action": action, "content": content, "_meta": null } })
                .to_string(),
        ))
        .await
        .unwrap();
}

async fn turn_completed(client: &mut Client) -> Value {
    let completed = next_method(client, "turn/completed").await;
    assert_status_after(client, &completed).await;
    completed["params"]["turn"].clone()
}

async fn answer_item(client: &mut Client, id: u64, thread_id: &str) -> Value {
    let read = request(
        client,
        id,
        "thread/read",
        json!({"threadId": thread_id, "includeTurns": true}),
    )
    .await;
    let turns = read["result"]["thread"]["turns"]
        .as_array()
        .unwrap()
        .clone();
    turns.last().unwrap()["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == json!("agentMessage"))
        .cloned()
        .expect("an answer item")
}

#[tokio::test]
async fn an_allowed_card_is_clicked_once_and_other_answers_are_dropped() {
    let (directory, shim) = approval_shim("approval-allow", Duration::from_secs(30));
    *shim.driver.card.lock().unwrap() = Some(card("card-1"));
    let mut writer = connect(&shim.upstream).await;
    let mut watcher = connect(&shim.upstream).await;
    let mut outsider = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut writer, 1).await;
    request(
        &mut watcher,
        1,
        "thread/resume",
        json!({ "threadId": thread_id }),
    )
    .await;
    let turn_id = start_turn(&mut writer, 2, &thread_id).await;

    let shown = next_request(&mut writer).await;
    let watched = next_request(&mut watcher).await;
    assert_eq!(watched["params"], shown["params"]);
    assert_ne!(
        watched["id"], shown["id"],
        "each connection has its own request generation"
    );
    let params = &shown["params"];
    assert_eq!(params["threadId"], json!(thread_id));
    assert_eq!(params["turnId"], json!(turn_id));
    assert_eq!(params["serverName"], json!("Akra Tunnel"));
    let message = params["message"].as_str().unwrap();
    assert!(message.contains("ChatGPT 가 Akra Tunnel 의 Run command 를 부르려 합니다."));
    assert!(message.contains("ls -la") && message.contains("Akra 의 sandbox 와 승인 밖에서"));
    assert!(!shown.to_string().contains("acceptForSession"));

    // A connection that subscribes while the card waits gets the same request.
    let mut late = connect(&shim.upstream).await;
    request(
        &mut late,
        1,
        "thread/resume",
        json!({ "threadId": thread_id }),
    )
    .await;
    let late_request = next_request(&mut late).await;
    assert_eq!(late_request["params"], shown["params"]);
    assert_ne!(late_request["id"], shown["id"]);

    // A connection that never got the request cannot answer it.
    answer(&mut outsider, &shown, "accept").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(shim.driver.approvals.lock().unwrap().is_empty());

    answer(&mut writer, &shown, "accept").await;
    resolved(&mut writer, &shown).await;
    resolved(&mut watcher, &watched).await;
    // A second window answers late: the choice is already made.
    answer(&mut watcher, &watched, "decline").await;
    answer(&mut late, &late_request, "decline").await;

    let ended = turn_completed(&mut writer).await;
    assert_eq!(ended["status"], json!("completed"));
    assert_eq!(
        *shim.driver.approvals.lock().unwrap(),
        vec![(turn_id, "card-1".to_string(), ApprovalDecision::AllowOnce)],
        "the driver gets Allow once exactly once"
    );
    let item = answer_item(&mut writer, 3, &thread_id).await;
    assert_eq!(
        item["akraToolApprovals"],
        json!(["tool approval Akra Tunnel / Run command: Allow once was clicked"])
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn decline_and_cancel_click_deny() {
    let (directory, shim) = approval_shim("approval-deny", Duration::from_secs(30));
    let mut client = connect(&shim.upstream).await;
    for (id, action) in [(10, "decline"), (20, "cancel")] {
        *shim.driver.card.lock().unwrap() = Some(card(action));
        let thread_id = start_thread(&mut client, id).await;
        start_turn(&mut client, id + 1, &thread_id).await;
        let shown = next_request(&mut client).await;
        answer(&mut client, &shown, action).await;
        assert_eq!(
            turn_completed(&mut client).await["status"],
            json!("completed")
        );
        let last = shim
            .driver
            .approvals
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap();
        assert_eq!((last.1.as_str(), last.2), (action, ApprovalDecision::Deny));
    }
    assert_eq!(shim.driver.approvals.lock().unwrap().len(), 2);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn an_unanswered_card_is_withdrawn_after_the_window_and_the_page_is_stopped() {
    let (directory, shim) = approval_shim("approval-window", Duration::from_millis(200));
    *shim.driver.card.lock().unwrap() = Some(card("card-1"));
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let turn_id = start_turn(&mut client, 2, &thread_id).await;
    let shown = next_request(&mut client).await;
    resolved(&mut client, &shown).await;
    let ended = turn_completed(&mut client).await;
    assert_eq!(ended["status"], json!("failed"));
    let error = ended["error"]["message"].as_str().unwrap();
    assert!(
        error.contains("no choice was made within 0 seconds; the page was asked to stop"),
        "{error}"
    );
    assert_eq!(*shim.driver.stops.lock().unwrap(), vec![turn_id]);
    answer(&mut client, &shown, "accept").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        shim.driver.approvals.lock().unwrap().is_empty(),
        "a late answer is dropped"
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_card_closed_on_the_page_is_withdrawn_and_a_late_answer_is_dropped() {
    let (directory, shim) = approval_shim("approval-page", Duration::from_secs(30));
    *shim.driver.card.lock().unwrap() = Some(card("card-1"));
    shim.driver
        .script([json!({"delivery": "observed", "phase": "working", "conversationUrl": CHAT_URL})]);
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    start_turn(&mut client, 2, &thread_id).await;
    let shown = next_request(&mut client).await;
    // The user clicked the card in the delegated view.
    *shim.driver.card.lock().unwrap() = None;
    resolved(&mut client, &shown).await;
    answer(&mut client, &shown, "accept").await;
    assert_eq!(
        turn_completed(&mut client).await["status"],
        json!("completed")
    );
    assert!(shim.driver.approvals.lock().unwrap().is_empty());
    let item = answer_item(&mut client, 3, &thread_id).await;
    assert_eq!(
        item["akraToolApprovals"],
        json!([
            "tool approval card card-1: the card closed on the ChatGPT page before a choice in Akra"
        ])
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_replaced_card_gets_a_new_request_and_the_old_answer_is_stale() {
    let (directory, shim) = approval_shim("approval-replace", Duration::from_secs(30));
    *shim.driver.card.lock().unwrap() = Some(card("card-1"));
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let turn_id = start_turn(&mut client, 2, &thread_id).await;
    let first = next_request(&mut client).await;
    *shim.driver.card.lock().unwrap() = Some(card("card-2"));
    resolved(&mut client, &first).await;
    let second = next_request(&mut client).await;
    assert_ne!(first["id"], second["id"]);
    answer(&mut client, &first, "accept").await;
    answer(&mut client, &second, "decline").await;
    assert_eq!(
        turn_completed(&mut client).await["status"],
        json!("completed")
    );
    assert_eq!(
        *shim.driver.approvals.lock().unwrap(),
        vec![(turn_id, "card-2".to_string(), ApprovalDecision::Deny)]
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn an_unknown_click_result_is_reported_and_never_clicked_again() {
    let (directory, shim) = approval_shim("approval-unknown", Duration::from_millis(500));
    *shim.driver.card.lock().unwrap() = Some(card("card-1"));
    *shim.driver.approval_outcome.lock().unwrap() =
        json!({"clicked": true, "reason": "approval_unconfirmed"});
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    start_turn(&mut client, 2, &thread_id).await;
    let shown = next_request(&mut client).await;
    answer(&mut client, &shown, "accept").await;
    resolved(&mut client, &shown).await;
    // The card stays on the page. It is not offered again, and the window ends the turn.
    let ended = turn_completed(&mut client).await;
    assert_eq!(ended["status"], json!("failed"));
    let error = ended["error"]["message"].as_str().unwrap();
    assert!(error.contains("the card did not close within"), "{error}");
    assert!(
        error.contains("Allow once was clicked, but its result is unknown (approval_unconfirmed); it is not clicked again"),
        "{error}"
    );
    assert_eq!(shim.driver.approvals.lock().unwrap().len(), 1);
    assert_eq!(ended["akraApprovalClicks"][0]["state"], "unknown");
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn a_saved_click_intent_becomes_unknown_on_restart_and_cannot_be_sent_again() {
    use super::super::host::ChatgptShimState;

    let directory = temp_directory("approval-click-restart");
    let mut state = ChatgptShimState::open(&directory).unwrap();
    let (sender, mut replies) = tokio::sync::mpsc::unbounded_channel();
    let connection = state.connect(sender);
    state.handle_text(
        connection,
        &json!({
            "jsonrpc":"2.0", "id":1, "method":"thread/start", "params":{},
        })
        .to_string(),
    );
    let opened: Value = serde_json::from_str(&replies.try_recv().unwrap()).unwrap();
    let thread_id = opened["result"]["thread"]["id"].as_str().unwrap();
    while replies.try_recv().is_ok() {}
    let pending = state.handle_text(connection, &json!({
        "jsonrpc":"2.0", "id":2, "method":"turn/start",
        "params":{"threadId":thread_id, "input":[{"type":"text", "text":"fixture", "text_elements":[]}]},
    }).to_string());
    let turn_id = &pending[0].turn_id;
    state
        .record_approval_intent(
            thread_id,
            turn_id,
            "fixture-card",
            ApprovalDecision::AllowOnce,
        )
        .unwrap();
    drop(state);

    let mut recovered = ChatgptShimState::open(&directory).unwrap();
    assert!(
        recovered
            .record_approval_intent(thread_id, turn_id, "fixture-card", ApprovalDecision::Deny)
            .is_err()
    );
    let (result, _) = recovered.handle_runtime_request(
        "thread/read",
        &json!({
            "threadId":thread_id, "includeTurns":true,
        }),
        None,
    );
    assert_eq!(
        result.unwrap()["thread"]["turns"][0]["akraApprovalClicks"],
        json!([{
            "cardId":"fixture-card", "decision":"allow_once", "state":"unknown",
        }])
    );
    drop(recovered);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn resubscribe_rotates_the_request_and_revokes_stale_authority() {
    let (directory, shim) = approval_shim("approval-replay", Duration::from_secs(30));
    *shim.driver.card.lock().unwrap() = Some(card("card-1"));
    let mut writer = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut writer, 1).await;
    let turn_id = start_turn(&mut writer, 2, &thread_id).await;
    let old = next_request(&mut writer).await;
    // Re-enable writes on the same live subscription (or resume after a UI reset).
    request(
        &mut writer,
        3,
        "thread/resume",
        json!({"threadId":thread_id,"excludeTurns":true}),
    )
    .await;
    resolved(&mut writer, &old).await;
    let renewed = next_request(&mut writer).await;
    assert_ne!(old["id"], renewed["id"]);
    answer(&mut writer, &old, "accept").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(shim.driver.approvals.lock().unwrap().is_empty());
    answer(&mut writer, &renewed, "decline").await;
    assert_eq!(turn_completed(&mut writer).await["status"], "completed");
    assert_eq!(
        *shim.driver.approvals.lock().unwrap(),
        vec![(turn_id, "card-1".into(), ApprovalDecision::Deny)]
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn oversized_approval_details_fail_closed_without_offering_a_card() {
    let (directory, shim) = approval_shim("approval-oversize", Duration::from_secs(30));
    let mut oversized = card("card-1");
    oversized["details"] = json!("가".repeat(2001));
    *shim.driver.card.lock().unwrap() = Some(oversized);
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let turn_id = start_turn(&mut client, 2, &thread_id).await;
    let ended = next_message(&mut client).await;
    assert_eq!(ended["method"], "turn/completed");
    assert_eq!(ended["params"]["turn"]["status"], "failed");
    assert!(shim.driver.approvals.lock().unwrap().is_empty());
    assert_eq!(*shim.driver.stops.lock().unwrap(), vec![turn_id]);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn unsubscribe_revokes_authority_and_a_current_subscriber_can_decide() {
    let (directory, shim) = approval_shim("approval-unsubscribe", Duration::from_secs(30));
    *shim.driver.card.lock().unwrap() = Some(card("card-1"));
    let mut writer = connect(&shim.upstream).await;
    let mut watcher = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut writer, 1).await;
    request(
        &mut watcher,
        1,
        "thread/resume",
        json!({"threadId":thread_id}),
    )
    .await;
    let turn_id = start_turn(&mut writer, 2, &thread_id).await;
    let old = next_request(&mut writer).await;
    let valid = next_request(&mut watcher).await;
    let reply = request(
        &mut writer,
        3,
        "thread/unsubscribe",
        json!({"threadId":thread_id}),
    )
    .await;
    assert_eq!(reply["result"]["status"], "unsubscribed");
    resolved(&mut writer, &old).await;
    answer(&mut writer, &old, "accept").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(shim.driver.approvals.lock().unwrap().is_empty());
    answer(&mut watcher, &valid, "decline").await;
    assert_eq!(turn_completed(&mut watcher).await["status"], "completed");
    assert_eq!(
        *shim.driver.approvals.lock().unwrap(),
        vec![(turn_id, "card-1".into(), ApprovalDecision::Deny)]
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn driver_disconnect_does_not_extend_the_approval_window() {
    let (directory, shim) = approval_shim("approval-disconnected", Duration::from_millis(250));
    *shim.driver.card.lock().unwrap() = Some(card("card-1"));
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let turn_id = start_turn(&mut client, 2, &thread_id).await;
    let shown = next_request(&mut client).await;
    *shim.driver.observe_fails.lock().unwrap() = true;
    resolved(&mut client, &shown).await;
    assert_eq!(turn_completed(&mut client).await["status"], "failed");
    answer(&mut client, &shown, "accept").await;
    assert!(shim.driver.approvals.lock().unwrap().is_empty());
    assert_eq!(*shim.driver.stops.lock().unwrap(), vec![turn_id]);
    let _ = std::fs::remove_dir_all(&directory);
}

/// Full automation: a goal controller that owns every turn and allows its tool cards.
struct AutoGoals(Arc<std::sync::atomic::AtomicBool>);
impl crate::application::port::outbound::goal_port::GoalControllerPort for AutoGoals {
    fn control(
        &self,
        _: &mut dyn crate::application::port::outbound::goal_port::GoalExecutorPort,
        _: &Value,
        _: i64,
    ) -> anyhow::Result<Value> {
        Ok(json!({"goals": []}))
    }
    fn tick(
        &self,
        _: &mut dyn crate::application::port::outbound::goal_port::GoalExecutorPort,
        _: i64,
    ) -> anyhow::Result<()> {
        Ok(())
    }
    fn turn_blocker(&self, _: Option<&str>) -> anyhow::Result<Option<Value>> {
        Ok(None)
    }
    fn publish(&self, _: &Value) -> anyhow::Result<Value> {
        anyhow::bail!("unused")
    }
    fn auto_approves_tools(&self, _: &str) -> bool {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[tokio::test]
async fn full_automation_clicks_allow_once_without_an_answer() {
    let (directory, shim) = approval_shim("approval-auto", Duration::from_secs(30));
    let shim = Shim {
        upstream: shim
            .upstream
            .with_goals(Arc::new(AutoGoals(Arc::new(true.into())))),
        ..shim
    };
    *shim.driver.card.lock().unwrap() = Some(card("card-1"));
    let mut writer = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut writer, 1).await;
    let turn_id = start_turn(&mut writer, 2, &thread_id).await;

    let ended = turn_completed(&mut writer).await;
    assert_eq!(ended["status"], json!("completed"));
    assert_eq!(
        *shim.driver.approvals.lock().unwrap(),
        vec![(turn_id, "card-1".to_string(), ApprovalDecision::AllowOnce)],
        "full automation clicks Allow once exactly once and never Always allow"
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn full_automation_switched_on_answers_a_card_that_already_waits() {
    let (directory, shim) = approval_shim("approval-auto-late", Duration::from_secs(30));
    let enabled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let shim = Shim {
        upstream: shim
            .upstream
            .with_goals(Arc::new(AutoGoals(enabled.clone()))),
        ..shim
    };
    *shim.driver.card.lock().unwrap() = Some(card("card-1"));
    let mut writer = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut writer, 1).await;
    let turn_id = start_turn(&mut writer, 2, &thread_id).await;
    let shown = next_request(&mut writer).await;
    assert!(shim.driver.approvals.lock().unwrap().is_empty());

    enabled.store(true, std::sync::atomic::Ordering::SeqCst);
    resolved(&mut writer, &shown).await;
    let ended = turn_completed(&mut writer).await;
    assert_eq!(ended["status"], json!("completed"));
    assert_eq!(
        *shim.driver.approvals.lock().unwrap(),
        vec![(turn_id, "card-1".to_string(), ApprovalDecision::AllowOnce)]
    );
    let _ = std::fs::remove_dir_all(&directory);
}
