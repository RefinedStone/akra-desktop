//! A stop that reaches one turn only (#3787). The page is the fake driver; no real page or model turn is used.

use sha2::{Digest, Sha256};

use super::super::store::{ChatgptShimStore, StoreRecord};
use super::*;
use crate::application::port::outbound::chat_page_driver_port::ChatPageStopScope;
use crate::application::port::outbound::chat_page_driver_port::ChatPageStopState::{
    self, ApprovalCancelled, Denied, Expired, Replayed, Stale, Unconfirmed,
};

const HOST: &str = "web-host-profile-1";

fn fingerprint(account: &str) -> String {
    format!("{:x}", Sha256::digest(account.as_bytes()))
}

fn binding_driver() -> FakeDriver {
    let driver = FakeDriver::new();
    *driver.stop_host.lock().unwrap() = Some(HOST.into());
    driver
}

/// A turn of `account` that a previous process sent with a scope. Its stop was requested before the restart.
fn store_bound_turn(directory: &std::path::Path, account: &str) {
    store_goal_turn(directory, account, true, true);
    let mut store = ChatgptShimStore::open(directory).unwrap();
    let thread = store.thread("thread").unwrap();
    let mut record = thread.record.clone();
    let mut turn = thread.turns[0].record.clone();
    record.account_binding = Some(fingerprint(account));
    turn.stop_host_id = Some(HOST.into());
    store.append(StoreRecord::Thread(record)).unwrap();
    store.append(StoreRecord::Turn(turn)).unwrap();
}

#[tokio::test]
async fn a_bound_turn_is_stopped_by_its_own_scope_and_never_by_the_unbound_stop() {
    let refused = "the page did not confirm the stop (the turn was not stopped: Denied)";
    let cases: [(&str, Vec<Option<ChatPageStopState>>, &str, usize); 6] = [
        ("stopped", vec![], "stopped by the user", 1),
        (
            "unconfirmed",
            vec![Some(Unconfirmed)],
            "the page did not confirm the stop;",
            1,
        ),
        (
            "replayed",
            vec![Some(Replayed)],
            "the page did not confirm the stop;",
            1,
        ),
        (
            "approval",
            vec![Some(ApprovalCancelled)],
            "the open tool approval was cancelled",
            1,
        ),
        // Nothing was stopped, or the reply was lost. The same request runs again.
        (
            "again",
            vec![Some(Stale), Some(Expired), None],
            "stopped by the user",
            4,
        ),
        ("refused", vec![Some(Denied); 5], refused, 5),
    ];
    let root = temp_directory("bound-stop");
    for (case, answers, expected, requests) in cases {
        let directory = root.join(case);
        store_bound_turn(&directory, "account-1");
        let shim = open_shim_with(&directory, binding_driver());
        shim.driver.bound_answers.lock().unwrap().extend(answers);
        shim.driver.script(std::iter::repeat_n(
            json!({"delivery": "observed", "phase": "working", "conversationUrl": CHAT_URL}),
            10,
        ));
        let outcome = run_goal_turn(&shim).await;
        assert_eq!(
            outcome == crate::domain::goal::Outcome::Stopped,
            expected == "stopped by the user",
            "{case}: {outcome:?}"
        );
        let error = ended_error(&directory);
        assert!(error.starts_with(expected), "{case}: {error}");
        let scope = ChatPageStopScope::new(HOST, &fingerprint("account-1"), "thread", "goal-prior")
            .unwrap();
        assert_eq!(
            *shim.driver.bound_stops.lock().unwrap(),
            vec![scope; requests],
            "{case}"
        );
        assert!(shim.driver.stops.lock().unwrap().is_empty(), "{case}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// Reads the end that the store kept for the turn.
fn ended_error(directory: &std::path::Path) -> String {
    let store = ChatgptShimStore::open(directory).unwrap();
    let turn = &store.thread("thread").unwrap().turns[0].record;
    assert_eq!(turn.status, "interrupted");
    turn.error.clone().unwrap()
}

#[tokio::test]
async fn a_look_at_the_page_confirms_an_end_that_the_receipt_missed() {
    let directory = temp_directory("bound-stop-ended");
    store_bound_turn(&directory, "account-1");
    let shim = open_shim_with(&directory, binding_driver());
    shim.driver.bound_answers.lock().unwrap().push_back(None);
    // Without a script the page shows a complete answer.
    assert_eq!(
        run_goal_turn(&shim).await,
        crate::domain::goal::Outcome::Stopped
    );
    assert_eq!(shim.driver.bound_stops.lock().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_send_carries_the_scope_only_for_a_bound_account_and_a_host_that_binds_stops() {
    use super::super::store::ThreadRecord;

    let root = temp_directory("bound-send");
    for (case, account, host, bound) in [
        ("bound", Some("account-1"), Some(HOST), true),
        ("older host", Some("account-1"), None, false),
        ("no account binding", None, Some(HOST), false),
        (
            "unsupported identity",
            Some("account-1"),
            Some("a b"),
            false,
        ),
    ] {
        let directory = root.join(case.replace(' ', "-"));
        store_goal_turn(&directory, "account-1", false, true);
        let mut store = ChatgptShimStore::open(&directory).unwrap();
        let record = store.thread("thread").unwrap().record.clone();
        store
            .append(StoreRecord::Thread(ThreadRecord {
                id: "fresh".into(),
                account_binding: account.map(fingerprint),
                goal_account_hash: None,
                conversation_url: None,
                ..record
            }))
            .unwrap();
        drop(store);
        let driver = FakeDriver::new();
        *driver.stop_host.lock().unwrap() = host.map(str::to_owned);
        let shim = open_shim_with(&directory, driver);
        shim.driver.script(std::iter::repeat_n(
            json!({"delivery": "observed", "phase": "working", "conversationUrl": CHAT_URL}),
            200,
        ));
        let mut client = connect(&shim.upstream).await;
        let started = request(
            &mut client,
            1,
            "turn/start",
            json!({"threadId": "fresh", "input": [{"type": "text", "text": "hello", "text_elements": []}]}),
        )
        .await;
        let turn_id = started["result"]["turn"]["id"].as_str().unwrap().to_owned();
        for _ in 0..4 {
            next_message(&mut client).await;
        }
        tokio::time::timeout(Duration::from_secs(5), async {
            while shim.driver.scopes.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let scope = ChatPageStopScope::new(HOST, &fingerprint("account-1"), "fresh", &turn_id);
        assert_eq!(
            *shim.driver.scopes.lock().unwrap(),
            [scope.filter(|_| bound)],
            "{case}"
        );
        request(
            &mut client,
            2,
            "turn/interrupt",
            json!({"threadId": "fresh", "turnId": turn_id}),
        )
        .await;
        while next_message(&mut client).await["method"] != "turn/completed" {}
        let stops = (
            shim.driver.bound_stops.lock().unwrap().len(),
            shim.driver.stops.lock().unwrap().len(),
        );
        assert_eq!(stops, if bound { (1, 0) } else { (0, 1) }, "{case}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn another_signed_in_account_gets_no_stop_request() {
    let directory = temp_directory("bound-stop-account");
    store_bound_turn(&directory, "account-1");
    let mut store = ChatgptShimStore::open(&directory).unwrap();
    // Without the goal hash only the scope protects the turn.
    let mut record = store.thread("thread").unwrap().record.clone();
    record.goal_account_hash = None;
    store.append(StoreRecord::Thread(record)).unwrap();
    drop(store);
    let mut driver = binding_driver();
    driver.account = Some("account-2".into());
    let shim = open_shim_with(&directory, driver);
    let turn = {
        let state = shim.upstream.state.lock().unwrap();
        state.unfinished_turns().pop().unwrap()
    };
    let asked = super::super::turn::ask_to_stop(&shim.upstream.state, &shim.upstream.links, &turn);
    assert!(matches!(
        asked.await,
        super::super::turn::PageStop::Failed(_)
    ));
    assert!(shim.driver.bound_stops.lock().unwrap().is_empty());
    assert!(shim.driver.stops.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&directory);
}
