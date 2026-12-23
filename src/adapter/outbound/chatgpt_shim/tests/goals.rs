use super::*;
use crate::adapter::outbound::db::goal_store::SqliteGoals;
use crate::adapter::outbound::filesystem::goal_verify::WorkspaceVerifier;
use crate::application::port::outbound::goal_port::{GoalExecutorPort, GoalStorePort};
use crate::application::service::goals::GoalService;
use crate::domain::goal::Phase;

fn open_goal_shim(directory: &std::path::Path) -> Shim {
    open_goal_shim_with(directory, FakeDriver::new())
}

fn open_goal_shim_with(directory: &std::path::Path, driver: FakeDriver) -> Shim {
    let shim = open_shim_with(directory, driver);
    let verifier = WorkspaceVerifier::new(
        |_, _| panic!("planning does not read tool-host evidence"),
        |_, _| panic!("planning does not read GitHub checks"),
    );
    Shim {
        upstream: shim.upstream.with_goals(Arc::new(GoalService::new(
            Box::new(SqliteGoals::open(directory).unwrap()),
            Box::new(verifier),
        ))),
        ..shim
    }
}

#[tokio::test]
async fn plan40_gateway_restart_observes_the_original_request_before_releasing_the_queue() {
    let directory = temp_directory("goal-queue-restart");
    let shim = open_goal_shim(&directory);
    let state = &shim.upstream.state;
    let (outbox, mut replies) = tokio::sync::mpsc::unbounded_channel();
    let connection = state.lock().unwrap().connect(outbox);
    let mut call = |method: &str, params: Value| {
        let request = json!({"id": 1, "method": method, "params": params});
        assert!(
            state
                .lock()
                .unwrap()
                .handle_text(connection, &request.to_string())
                .is_empty()
        );
        loop {
            let response: Value = serde_json::from_str(&replies.try_recv().unwrap()).unwrap();
            if response["id"] == 1 {
                assert!(
                    response.get("result").is_some(),
                    "{method} failed: {response}"
                );
                return response["result"].clone();
            }
        }
    };
    for id in ["first", "second"] {
        let thread = call("thread/start", json!({}));
        call(
            "goal/control",
            json!({"action": "plan", "requestId": id, "threadId": thread["thread"]["id"], "goal": id}),
        );
    }

    *shim.driver.observe_fails.lock().unwrap() = true;
    let mut turns = state.lock().unwrap().tick_goals();
    assert_eq!(turns.len(), 1);
    let turn = turns.pop().unwrap();
    let manual = json!({"id": 99, "method": "turn/start", "params": {"threadId": "another"}});
    assert!(
        state
            .lock()
            .unwrap()
            .handle_text(connection, &manual.to_string())
            .is_empty()
    );
    loop {
        let reply: Value = serde_json::from_str(&replies.try_recv().unwrap()).unwrap();
        if reply["id"] == 99 {
            assert_eq!(reply["error"]["code"], -32043);
            let block = &reply["error"]["data"];
            assert!(block["goalId"].is_string());
            assert_eq!(block["global"], true);
            assert_eq!(block["canCheck"], true);
            assert!(block.get("target").is_none());
            break;
        }
    }
    let (thread, request) = (turn.thread_id.clone(), turn.turn_id.clone());
    let runner = tokio::spawn(super::super::turn::run(
        state.clone(),
        shim.upstream.links.clone(),
        turn,
    ));
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let sample = state.lock().unwrap().sample(
                &thread,
                &request,
                chrono::Utc::now().timestamp_millis(),
            );
            if sample.activity.transport_lost_at.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the page driver must disconnect after the send");
    assert!(state.lock().unwrap().tick_goals().is_empty());
    assert_eq!(shim.driver.submits()[0].0, request);
    assert_eq!(shim.driver.submits().len(), 1);
    state.lock().unwrap().disconnect(connection);
    runner.abort();
    assert!(runner.await.unwrap_err().is_cancelled());
    drop(shim);

    let shim = open_goal_shim(&directory);
    let state = &shim.upstream.state;
    let (outbox, _replies) = tokio::sync::mpsc::unbounded_channel();
    state.lock().unwrap().connect(outbox);
    assert!(state.lock().unwrap().tick_goals().is_empty());
    let mut pending = state.lock().unwrap().unfinished_turns();
    assert_eq!(pending.len(), 1);
    let resumed = pending.pop().unwrap();
    assert!(resumed.resumed);
    assert_eq!(resumed.turn_id, request);
    assert_eq!(resumed.thread_id, thread);

    let answer = json!([{
        "id": "T1", "title": "Draft a note", "scope": "Write one note",
        "deliverables": ["note.txt"], "acceptanceCriteria": ["file:note.txt"]
    }]);
    *shim.chats.override_record.lock().unwrap() = Some(ChatRecord {
        id: CHAT_URL.rsplit('/').next().unwrap().into(),
        title: "Synthetic plan".into(),
        messages: vec![
            record_message("user", &format!("{MARKER}\n\nPlan the work")),
            record_message("assistant", &answer.to_string()),
        ],
        truncated: false,
    });
    tokio::time::timeout(
        Duration::from_secs(5),
        super::super::turn::run(state.clone(), shim.upstream.links.clone(), resumed),
    )
    .await
    .expect("the shim must read the existing answer");
    assert_eq!(*shim.driver.observed.lock().unwrap(), [request]);
    assert!(shim.driver.submits().is_empty());

    assert!(state.lock().unwrap().tick_goals().is_empty());
    let book = SqliteGoals::open(&directory).unwrap().load().unwrap();
    assert_eq!(book.goals[0].phase, Phase::Review);
    assert_eq!(book.goals[0].tasks.len(), 1);
    assert_eq!(book.goals[1].phase, Phase::Queued);
    let next = state.lock().unwrap().tick_goals();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].thread_id, book.goals[1].thread_id);
    drop(shim);
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn managed_execution_missing_host_stays_unsent_after_restart() {
    use crate::domain::goal::{ExecutionIntent, Outcome};
    let directory = temp_directory("execution-not-sent");
    let shim = open_shim(&directory);
    let mut client = connect(&shim.upstream).await;
    let thread = start_thread(&mut client, 1).await;
    let key = "goal-test-1";
    let mut turn = {
        let mut state = shim.upstream.state.lock().unwrap();
        state.submit(&thread, key, "one step", false).unwrap();
        state.tick_goals().pop().unwrap()
    };
    let mut source = tool_source(vec![], None);
    source.observation_directory = Some(directory.clone());
    std::fs::write(directory.join("managed-required"), "").unwrap();
    turn.tools = Some(source);
    turn.execution = Some(ExecutionIntent {
        goal: "test".into(),
        plan_version: 1,
        task: "t".into(),
        generation: 1,
        request: key.into(),
        thread: thread.clone(),
        scope: "repo".into(),
        target: shim
            .upstream
            .state
            .lock()
            .unwrap()
            .room(&thread)
            .unwrap()
            .target,
    });
    super::super::turn::run(
        shim.upstream.state.clone(),
        shim.upstream.links.clone(),
        turn,
    )
    .await;
    assert!(shim.driver.submits().is_empty());
    drop(client);
    drop(shim);
    let reopened = open_shim(&directory);
    let sample = reopened
        .upstream
        .state
        .lock()
        .unwrap()
        .sample(&thread, key, 0);
    assert_eq!(sample.state, Outcome::NotSent);
    assert!(sample.activity.send_started_at.is_none());
}

#[tokio::test]
async fn plan40_goal_readiness_reports_login_and_pinned_account_without_sending() {
    use crate::domain::delegation::{TunnelReadiness, TunnelStatus};
    use sha2::{Digest, Sha256};
    let directory = temp_directory("goal-login-readiness");
    let shim = open_goal_shim(&directory);
    let mut client = connect(&shim.upstream).await;
    let thread = start_thread(&mut client, 1).await;
    let id = thread.as_str();
    {
        let mut status = shim.driver.status.lock().unwrap();
        status.account_match = AccountMatch::Unknown;
        status.tunnel = Some(TunnelStatus {
            host: true,
            manual: Some(false),
            readiness: Some(TunnelReadiness::LoginRequired),
            install: None,
            connection: None,
        });
    }
    let login = request(&mut client, 2, "goal/readiness", json!({"threadId":id})).await;
    assert_eq!(login["result"], json!({"state":"loginRequired"}));
    {
        let mut status = shim.driver.status.lock().unwrap();
        status.account_match = AccountMatch::Mismatch;
        status.tunnel.as_mut().unwrap().readiness = Some(TunnelReadiness::Ready);
    }
    assert_eq!(
        request(&mut client, 3, "goal/readiness", json!({"threadId":id})).await["result"],
        json!({"state":"accountMismatch"})
    );
    shim.driver.status.lock().unwrap().account_match = AccountMatch::Match;
    assert_eq!(
        request(&mut client, 4, "goal/readiness", json!({"threadId":id})).await["result"],
        json!({"state":"ready"})
    );
    shim.upstream
        .state
        .lock()
        .unwrap()
        .pin_goal_account(id, &format!("{:x}", Sha256::digest(b"other-account")))
        .unwrap();
    assert_eq!(
        request(&mut client, 5, "goal/readiness", json!({"threadId":id})).await["result"],
        json!({"state":"accountMismatch"})
    );
    assert!(shim.driver.submits().is_empty());
    drop(client);
    drop(shim);
    let _ = std::fs::remove_dir_all(directory);
}

/// #3746: two clients on one host reach the same goal service. A goal control gives the same
/// result, replay and refusal whichever connection sends it. No connection names an AI or a person.
#[tokio::test]
async fn two_connections_get_the_same_goal_control_result_and_refusal() {
    let directory = temp_directory("goal-control-conformance");
    let shim = open_goal_shim(&directory);
    let state = &shim.upstream.state;
    let (desktop_out, mut desktop_in) = tokio::sync::mpsc::unbounded_channel();
    let (cli_out, mut cli_in) = tokio::sync::mpsc::unbounded_channel();
    let desktop = state.lock().unwrap().connect(desktop_out);
    let cli = state.lock().unwrap().connect(cli_out);
    let call = |connection,
                replies: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
                method: &str,
                params: Value| {
        let request = json!({"id": 7, "method": method, "params": params});
        assert!(
            state
                .lock()
                .unwrap()
                .handle_text(connection, &request.to_string())
                .is_empty()
        );
        loop {
            let response: Value = serde_json::from_str(&replies.try_recv().unwrap()).unwrap();
            if response["id"] == 7 {
                return response;
            }
        }
    };

    let thread = call(desktop, &mut desktop_in, "thread/start", json!({}));
    let thread = thread["result"]["thread"]["id"].clone();
    let plan = json!({"action": "plan", "requestId": "conformance-goal", "threadId": thread, "goal": "Draft"});
    let from_desktop = call(desktop, &mut desktop_in, "goal/control", plan.clone());
    let from_cli = call(cli, &mut cli_in, "goal/control", plan);
    let goal = &from_desktop["result"]["goals"][0];
    assert_eq!(from_cli["result"]["goals"][0]["id"], goal["id"]);
    assert_eq!(from_cli["result"]["goals"].as_array().unwrap().len(), 1);

    let pause = json!({"action": "pause", "id": goal["id"], "revision": goal["revision"],
        "requestKey": "conformance-pause-1"});
    let first = call(desktop, &mut desktop_in, "goal/control", pause.clone());
    assert_eq!(first["result"]["replayed"], false, "{first}");
    let replay = call(cli, &mut cli_in, "goal/control", pause.clone());
    assert_eq!(replay["result"]["replayed"], true, "{replay}");
    assert_eq!(replay["result"]["goals"], first["result"]["goals"]);

    // The same key with another input, and an action no client may send, fail the same way.
    let mut reuse = pause;
    reuse["action"] = json!("cancel");
    let advise = json!({"action": "advise", "id": goal["id"], "revision": goal["revision"],
        "answer": "dev", "confirmed": true});
    for refused in [reuse, advise] {
        let a = call(desktop, &mut desktop_in, "goal/control", refused.clone());
        let b = call(cli, &mut cli_in, "goal/control", refused);
        assert!(a["error"]["message"].is_string(), "{a}");
        assert_eq!(a["error"], b["error"]);
    }
    let list = call(cli, &mut cli_in, "goal/control", json!({"action": "list"}));
    assert_eq!(list["result"]["goals"], first["result"]["goals"]);
}

#[tokio::test]
async fn cli_and_ade_share_room_selection_goal_receipts_and_owner_checks() {
    use crate::adapter::outbound::gateway_kernel_client::goals::over_socket;
    use crate::application::port::goal_protocol::Request;

    let directory = temp_directory("cli-goal-ade");
    let shim = open_goal_shim(&directory);
    // This test drives the host over the real socket protocol but never starts its goal clock.
    shim.upstream
        .resumed
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let mut ade = connect(&shim.upstream).await;
    let mut cli = connect(&shim.upstream).await;
    let room = json!({"requestKey":"cli-empty-goal-room-1","akraToolHost":null,
        "model":"chatgpt-thinking", "effort":"xhigh"});
    let mut bad_model = room.clone();
    bad_model["effort"] = json!("unavailable");
    assert!(
        over_socket(&mut cli, Request::CreateThread(bad_model))
            .await
            .is_err()
    );
    let opened = over_socket(&mut cli, Request::CreateThread(room.clone()))
        .await
        .unwrap();
    let thread = opened["thread"]["id"].clone();
    assert_eq!(opened["thread"]["turns"], json!([]));
    let selected = request(&mut ade, 11, "thread/resume", json!({"threadId":thread})).await;
    for (key, expected) in [("model", "chatgpt-thinking"), ("reasoningEffort", "xhigh")] {
        assert_eq!(opened[key], expected);
        assert_eq!(selected["result"][key], expected);
    }
    let retry = over_socket(&mut cli, Request::CreateThread(room))
        .await
        .unwrap();
    assert_eq!(retry["thread"]["id"], thread);
    assert_eq!(
        over_socket(&mut cli, Request::Threads).await.unwrap()["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let plan = json!({"action":"plan","threadId":thread,"goal":"Draft","requestId":"cli-goal"});
    shim.driver.status.lock().unwrap().account_match = AccountMatch::Mismatch;
    let denied = over_socket(&mut cli, Request::Control(plan.clone()))
        .await
        .unwrap_err();
    assert!(denied.to_string().contains("accountMismatch"));
    assert_eq!(
        over_socket(&mut cli, Request::List).await.unwrap()["goals"],
        json!([])
    );
    shim.driver.status.lock().unwrap().account_match = AccountMatch::Match;
    let from_cli = over_socket(&mut cli, Request::Control(plan.clone()))
        .await
        .unwrap();
    let mut changed = plan.clone();
    changed["auto"] = json!(true);
    assert!(
        over_socket(&mut cli, Request::Control(changed))
            .await
            .is_err()
    );
    let from_ade = request(&mut ade, 12, "goal/control", plan).await;
    assert_eq!(from_cli, from_ade["result"]);
    let goal = &from_cli["goals"][0];
    assert_eq!(goal["threadId"], thread);
    assert_eq!(goal["id"], "cli-goal");
    let pause = json!({"action":"pause", "id":goal["id"], "revision":goal["revision"],
        "requestKey":"cli-goal-pause-0001"});
    let paused = request(&mut ade, 13, "goal/control", pause.clone()).await;
    assert_eq!(paused["result"]["replayed"], false);
    let replay = over_socket(&mut cli, Request::Control(pause.clone()))
        .await
        .unwrap();
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["goals"], paused["result"]["goals"]);
    let mut stale = pause.clone();
    stale["requestKey"] = json!("cli-goal-resume-001");
    stale["action"] = json!("resume");
    let refused = request(&mut ade, 14, "goal/control", stale.clone()).await;
    let error = over_socket(&mut cli, Request::Control(stale.clone()))
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains(refused["error"]["message"].as_str().unwrap())
    );
    stale["revision"] = replay["goals"][0]["revision"].clone();
    shim.driver.status.lock().unwrap().account_match = AccountMatch::Mismatch;
    assert!(
        over_socket(&mut cli, Request::Control(stale))
            .await
            .unwrap_err()
            .to_string()
            .contains("accountMismatch")
    );
    // A status read remains available without fresh dispatch permission. Compare a
    // new CLI connection against ADE's persisted selection, not a cached reply.
    let mut reader = connect(&shim.upstream).await;
    let summary = over_socket(&mut reader, Request::Status("cli-goal".to_owned()))
        .await
        .unwrap();
    let ade_snapshot = request(&mut ade, 15, "goal/control", json!({"action":"list"})).await;
    let selected = &ade_snapshot["result"]["goals"][0];
    for key in [
        "id",
        "threadId",
        "revision",
        "phase",
        "hasActive",
        "processUnconfirmed",
        "pendingEvidence",
    ] {
        assert_eq!(summary[key], selected[key], "{key}");
    }
    assert_eq!(
        summary["total"],
        selected["tasks"].as_array().unwrap().len()
    );
    assert_eq!(summary["completed"], 0);
    assert_eq!(summary["revision"], replay["goals"][0]["revision"]);
    assert!(summary.get("goal").is_none());
    let details = over_socket(&mut cli, Request::Decisions("cli-goal".to_owned()))
        .await
        .unwrap();
    assert_eq!(details["revision"], replay["goals"][0]["revision"]);
    assert!(details.get("goal").is_none());
    for (action, key) in [
        ("auto", "disable-auto-cli-001"),
        ("autoHandoff", "disable-auto-cli-002"),
    ] {
        let mut toggle = json!({"id":"cli-goal","action":action,"enabled":true,
          "revision":over_socket(&mut cli, Request::List).await.unwrap()["goals"][0]["revision"],"requestKey":key});
        assert!(
            over_socket(&mut cli, Request::Control(toggle.clone()))
                .await
                .is_err()
        );
        toggle["enabled"] = json!(false);
        let result = over_socket(&mut cli, Request::Control(toggle))
            .await
            .unwrap();
        assert_eq!(result["replayed"], false);
    }
    assert!(shim.driver.submits().is_empty());
}

#[tokio::test]
async fn owner_alone_can_tick_an_admitted_goal_but_a_different_matching_account_cannot_send() {
    use crate::adapter::outbound::gateway_kernel_client::goals::over_socket;
    use crate::application::port::goal_protocol::Request;
    for (switch, stop) in [(false, false), (true, false), (false, true)] {
        // Each Windows socket task can retain the prior database until the next poll.
        let directory = temp_directory(&format!("cli-owner-only-{switch}-{stop}"));
        let shim = open_goal_shim(&directory);
        shim.upstream
            .resumed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let mut cli = connect(&shim.upstream).await;
        let opened = over_socket(
            &mut cli,
            Request::CreateThread(json!({"requestKey":"cli-standalone-room", "akraToolHost":null})),
        )
        .await
        .unwrap();
        let thread = opened["thread"]["id"].as_str().unwrap();
        let plan = json!({"action":"plan","threadId":thread,"requestId":"standalone","goal":"Plan a note"});
        let accepted = over_socket(&mut cli, Request::Control(plan.clone()))
            .await
            .unwrap();
        assert_eq!(accepted["goals"][0]["id"], "standalone");
        assert!(!accepted.to_string().contains("account-1"));
        assert!(accepted["goals"][0].get("target").is_none());
        let mut revision = accepted["goals"][0]["revision"].clone();
        for action in ["auto", "pause", "resume"] {
            let mut p = json!({"id":"standalone", "action":action, "revision":revision,
                "requestKey":format!("cli-owner-only-{action}")});
            if action == "auto" {
                p["enabled"] = json!(true);
            }
            let changed = over_socket(&mut cli, Request::Control(p)).await.unwrap();
            revision = changed["goals"][0]["revision"].clone();
        }
        // A later edit must not replace the options against which replay is compared.
        let replay = over_socket(&mut cli, Request::Control(plan.clone()))
            .await
            .unwrap();
        assert_eq!(replay["goals"][0]["revision"], revision);
        let mut changed = plan.clone();
        changed["coordinate"] = json!(true);
        assert!(
            over_socket(&mut cli, Request::Control(changed))
                .await
                .is_err()
        );
        assert!(shim.driver.submits().is_empty());
        drop(cli);
        drop(shim);

        // Reopen without ADE, CLI or an account-bound Web Host: no work may start.
        let mut missing = FakeDriver::new();
        missing.has_owner = false;
        let offline = open_goal_shim_with(&directory, missing);
        assert!(
            offline
                .upstream
                .state
                .lock()
                .unwrap()
                .tick_goals()
                .is_empty()
        );
        offline
            .upstream
            .resumed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let mut offline_cli = connect(&offline.upstream).await;
        assert!(
            over_socket(&mut offline_cli, Request::Control(plan.clone()))
                .await
                .unwrap_err()
                .to_string()
                .contains("web_host_unavailable")
        );
        drop(offline_cli);
        drop(offline);

        // Even if the credential AND browser moved together, the persisted owner must match.
        let mut driver = FakeDriver::new();
        if switch {
            driver.account = Some("account-2".into());
        }
        let owner = open_goal_shim_with(&directory, driver);
        let state = &owner.upstream.state;
        let mut turns = state.lock().unwrap().tick_goals();
        assert_eq!(turns.len(), 1);
        let pending = turns.pop().unwrap();
        assert_eq!(pending.thread_id, thread);
        let key = pending.turn_id.clone();
        if stop {
            owner
                .upstream
                .resumed
                .store(true, std::sync::atomic::Ordering::SeqCst);
            let mut stopper = connect(&owner.upstream).await;
            let current = over_socket(&mut stopper, Request::List).await.unwrap();
            let stopped = over_socket(
                &mut stopper,
                Request::Control(json!({
                "id":"standalone","action":"stop","confirmed":true,
                "revision":current["goals"][0]["revision"],"requestKey":"cli-owner-only-stop"})),
            )
            .await
            .unwrap();
            assert_eq!(stopped["goals"][0]["phase"], "stopping");
            drop(stopper);
            drop(owner);
            let restarted = open_goal_shim(&directory);
            let mut host = restarted.upstream.state.lock().unwrap();
            assert!(host.tick_goals().is_empty());
            assert!(host.stop_requested(&key));
            assert!(restarted.driver.submits().is_empty());
            continue;
        }
        tokio::time::timeout(
            Duration::from_secs(5),
            super::super::turn::run(state.clone(), owner.upstream.links.clone(), pending),
        )
        .await
        .unwrap();
        if switch {
            assert!(owner.driver.submits().is_empty());
            let sample =
                state
                    .lock()
                    .unwrap()
                    .sample(thread, &key, chrono::Utc::now().timestamp_millis());
            assert_eq!(sample.state, crate::domain::goal::Outcome::NotSent);
        } else {
            assert_eq!(owner.driver.submits().len(), 1);
            assert_eq!(owner.driver.submits()[0].0, key);
        }
    }
}

// In-process Gateway duplex and synthetic Web Host, not an installed-app test.
// ADE closes after plan admission and before the first send. No polling client,
// no direct calls to tick_goals, and no exception to the account or approval gates.
#[tokio::test]
async fn ade_exit_keeps_the_owner_clock_and_restores_both_turns_without_resending() {
    use std::sync::atomic::Ordering;

    let directory = temp_directory("ade-exit");
    let shim = open_goal_shim(&directory);
    // Hold the real two-second owner clock until we know the ADE socket has gone away.
    shim.upstream.resumed.store(true, Ordering::SeqCst);
    let mut ade = connect(&shim.upstream).await;
    let opened = request(&mut ade, 1, "thread/start", json!({"akraToolHost":null})).await;
    let thread = opened["result"]["thread"]["id"].clone();
    assert_eq!(next_message(&mut ade).await["method"], "thread/started");
    let plan = json!({"action":"plan","threadId":thread,"requestId":"ade-exit","goal":"Draft one note","auto":true});
    let reply = request(&mut ade, 2, "goal/plan", plan.clone()).await;
    assert_eq!(reply["result"]["goals"][0]["id"], "ade-exit", "{reply}");
    drop(ade);
    let state = &shim.upstream.state;
    tokio::time::timeout(Duration::from_secs(5), async {
        // A nonexistent thread is dispatchable only while there is a client connection.
        while state.lock().unwrap().may_dispatch("no-such-thread") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(shim.driver.submits().is_empty());
    assert!(shim.upstream.has_pending_work());

    let tasks = json!([{"id":"T1","title":"Draft a note","dependsOn":[],"scope":"Write one note",
        "deliverables":["note.txt"],"acceptanceCriteria":["file:note.txt"]}]);
    *shim.chats.override_record.lock().unwrap() = Some(ChatRecord {
        id: CHAT_URL.rsplit('/').next().unwrap().into(),
        title: "Synthetic plan".into(),
        messages: vec![
            record_message("user", &format!("{MARKER}\n\nPlan the work")),
            record_message("assistant", &tasks.to_string()),
        ],
        truncated: false,
    });
    shim.upstream.resumed.store(false, Ordering::SeqCst);
    shim.upstream.resume_saved_turns();
    tokio::time::timeout(Duration::from_secs(20), async {
        while shim.driver.submits().len() < 2 {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("expected a plan followed by T1 without a client");
    let sent = shim.driver.submits();
    assert_eq!(sent.len(), 2);
    assert_ne!(sent[0].0, sent[1].0);
    assert_eq!(sent[1].2["mode"], "continue");
    assert!(!state.lock().unwrap().may_dispatch("no-such-thread"));

    let mut reopened = connect(&shim.upstream).await;
    let list = request(&mut reopened, 3, "goal/control", json!({"action":"list"})).await;
    let goal = &list["result"]["goals"][0];
    assert_eq!(goal["id"], "ade-exit");
    assert_eq!(goal["tasks"][0]["id"], "T1");
    assert_eq!(goal["approved"], true);
    let read = request(
        &mut reopened,
        4,
        "thread/read",
        json!({"threadId":thread, "includeTurns":true}),
    )
    .await;
    let turns = read["result"]["thread"]["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 2);
    for (turn, (key, _, _)) in turns.iter().zip(&sent) {
        assert_eq!(turn["id"], *key);
    }
    let replay = request(&mut reopened, 5, "goal/plan", plan).await;
    assert_eq!(replay["result"]["goals"].as_array().unwrap().len(), 1);
    // Let the actual owner observe the replay before checking for delayed duplicates.
    tokio::time::sleep(Duration::from_millis(2300)).await;
    assert_eq!(shim.driver.submits(), sent);
    let after = request(
        &mut reopened,
        6,
        "thread/read",
        json!({"threadId":thread, "includeTurns":true}),
    )
    .await;
    assert_eq!(
        after["result"]["thread"]["turns"].as_array().unwrap().len(),
        2
    );
}

#[tokio::test]
async fn first_authenticated_chat_is_eligible_but_legacy_url_cannot_inherit_current_login() {
    use std::sync::atomic::Ordering;
    for legacy in [false, true] {
        let directory = temp_directory(&format!("first-chat-goal-{legacy}"));
        let thread = {
            let shim = if legacy {
                open_shim(&directory)
            } else {
                open_goal_shim(&directory)
            };
            shim.upstream.resumed.store(true, Ordering::SeqCst);
            let mut ade = connect(&shim.upstream).await;
            let thread = start_thread(&mut ade, 1).await;
            let first = turn_end(&mut ade, 2, &thread, "Hello").await;
            assert_eq!(first["status"], "completed", "{first}");
            assert!(
                shim.upstream
                    .state
                    .lock()
                    .unwrap()
                    .conversation_url(&thread)
                    .is_some()
            );
            thread
        };
        let shim = open_goal_shim(&directory);
        shim.upstream.resumed.store(true, Ordering::SeqCst);
        let mut ade = connect(&shim.upstream).await;
        let readiness = request(&mut ade, 3, "goal/readiness", json!({"threadId":thread})).await;
        let admitted = request(&mut ade, 4,"goal/plan",json!({"action":"plan","requestId":"after-chat","goal":"Draft notes","threadId":thread})).await;
        if legacy {
            assert_eq!(readiness["result"]["state"], "accountUnverified");
            assert!(
                admitted["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("accountUnverified")
            );
        } else {
            assert_eq!(readiness["result"]["state"], "ready");
            assert_eq!(
                admitted["result"]["goals"][0]["id"], "after-chat",
                "{admitted}"
            );
        }
        assert!(shim.driver.submits().is_empty());
    }
}

#[tokio::test]
async fn handoff_to_ade_blank_room_persists_both_pins_before_owner_only_restart() {
    use sha2::{Digest, Sha256};
    use std::sync::atomic::Ordering;
    for switched in [false, true] {
        let directory = temp_directory(&format!("ade-manual-handoff-{switched}"));
        let to = {
            let shim = open_goal_shim(&directory);
            shim.upstream.resumed.store(true, Ordering::SeqCst);
            let mut ade = connect(&shim.upstream).await;
            let from = start_thread(&mut ade, 1).await;
            let to = start_thread(&mut ade, 2).await;
            // Model a verified source and the actual empty, unkeyed ADE destination.
            let mut host = shim.upstream.state.lock().unwrap();
            host.pin_goal_account(&from, &format!("{:x}", Sha256::digest(b"account-1")))
                .unwrap();
            host.transfer(&from, &to).unwrap();
            to
        };
        let mut driver = FakeDriver::new();
        if switched {
            driver.account = Some("account-2".into());
        }
        let shim = open_goal_shim_with(&directory, driver);
        let state = &shim.upstream.state;
        let turn = {
            let mut host = state.lock().unwrap();
            assert!(!host.may_dispatch("no-such-thread"));
            assert!(host.may_dispatch(&to));
            host.submit(&to, "goal-handoff-1", "Draft one note", false)
                .unwrap();
            let mut pending = host.tick_goals();
            assert_eq!(pending.len(), 1);
            pending.pop().unwrap()
        };
        tokio::time::timeout(
            Duration::from_secs(5),
            super::super::turn::run(state.clone(), shim.upstream.links.clone(), turn),
        )
        .await
        .unwrap();
        assert_eq!(shim.driver.submits().len(), usize::from(!switched));
        let mut host = state.lock().unwrap();
        host.submit(&to, "goal-handoff-1", "Draft one note", false)
            .unwrap();
        assert!(host.tick_goals().is_empty());
    }
}
