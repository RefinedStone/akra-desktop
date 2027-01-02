//! Goal requests and conversations through one real Gateway session (#3927). The page driver is synthetic.
use crate::adapter::inbound::gateway::tests::spawn_goal_session;
use crate::adapter::outbound::chatgpt_shim::ChatgptShimGatewayUpstream;
use crate::adapter::outbound::chatgpt_shim::test_support::{self, *};
use crate::adapter::outbound::db::goal_store::SqliteGoals;
use crate::adapter::outbound::filesystem::goal_verify::WorkspaceVerifier;
use crate::application::port::inbound::goal_host_port::GoalHostPort;
use crate::application::port::outbound::chats_port::ChatRecord;
use crate::application::port::outbound::gateway_upstream_port::{
    GatewayUpstreamPort, GatewayUpstreamStream,
};
use crate::application::port::outbound::goal_port::{
    GoalStorePort, GoalVerifierPort, VerifyGoalAttempt,
};
use crate::application::service::goal_host::GoalHost;
use crate::application::service::goals::GoalService;
use crate::domain::delegation::AccountMatch;
use crate::domain::goal::{
    Book, CriterionSource, CriterionStatus, CriterionVerification, Evidence, Outcome, Phase, Room,
    Task, VerificationEvidence,
};
use futures_util::SinkExt;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

const TEST_TIMEOUT: Duration = Duration::from_secs(10);
const GOAL_HOST: &str = "chatgpt-poc";

struct GoalShim {
    upstream: Arc<ChatgptShimGatewayUpstream>,
    driver: Arc<FakeDriver>,
    chats: Arc<FakeChats>,
    /// Its clock runs only when a test starts it.
    goals: Arc<GoalHost>,
}

fn open_goal_shim(directory: &Path) -> GoalShim {
    open_goal_shim_with(directory, FakeDriver::new())
}

fn open_goal_shim_with(directory: &Path, driver: FakeDriver) -> GoalShim {
    let shim = open_shim_with(directory, driver);
    let verifier = WorkspaceVerifier::new(
        |_, _| panic!("planning does not read tool-host evidence"),
        |_, _| panic!("planning does not read GitHub checks"),
    );
    let journal = SqliteGoals::open(directory).unwrap();
    goal_shim(shim, Box::new(journal), Box::new(verifier))
}

fn goal_shim(
    shim: Shim,
    journal: Box<dyn GoalStorePort>,
    verifier: Box<dyn GoalVerifierPort>,
) -> GoalShim {
    let service = Arc::new(GoalService::new(journal, verifier));
    let upstream = Arc::new(shim.upstream.with_goal_guard(service.clone()));
    GoalShim {
        goals: GoalHost::new(service, upstream.clone()),
        upstream,
        driver: shim.driver,
        chats: shim.chats,
    }
}

/// A client of the ChatGPT host. Its goal requests go to the goal host, everything else to the shim.
async fn connect(shim: &GoalShim) -> Client {
    let (client_side, gateway_side) = tokio::io::duplex(64 * 1024);
    let route = (GOAL_HOST.into(), shim.goals.clone() as _);
    spawn_goal_session(gateway_side, route, shim.upstream.clone());
    let stream: Box<dyn GatewayUpstreamStream> = Box::new(client_side);
    let path = format!("ws://localhost/host/{GOAL_HOST}/rpc");
    tokio_tungstenite::client_async(path, stream)
        .await
        .expect("the Gateway must accept the client")
        .0
}

/// The answer to one request. A goal signal and the notifications of an earlier turn can come first.
async fn answer(client: &mut Client, id: u64, method: &str, params: Value) -> Value {
    let request = json!({"id": id, "method": method, "params": params});
    client
        .send(Message::text(request.to_string()))
        .await
        .unwrap();
    loop {
        let message = next_message(client).await;
        if message["id"] == id {
            return message;
        }
    }
}

async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    tokio::time::timeout(TEST_TIMEOUT, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timeout: {what}"));
}

fn stored(directory: &Path) -> Book {
    SqliteGoals::open(directory).unwrap().load().unwrap()
}

/// The page shows this plan as the answer to the planning turn.
fn answer_with_plan(shim: &GoalShim, tasks: &Value) {
    answer_with(shim, tasks);
}

/// The page shows this text as the answer to the next turn it reads.
fn answer_with(shim: &GoalShim, text: &Value) {
    *shim.chats.override_record.lock().unwrap() = Some(ChatRecord {
        id: CHAT_URL.rsplit('/').next().unwrap().into(),
        title: "Synthetic plan".into(),
        messages: vec![
            record_message("user", &format!("{MARKER}\n\nPlan the work")),
            record_message("assistant", &text.to_string()),
        ],
        truncated: false,
    });
}

/// One Gateway process. Dropping it stops the running turns like a crash.
fn gateway_process() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn plan40_gateway_restart_observes_the_original_request_before_releasing_the_queue() {
    let directory = temp_directory("goal-queue-restart");
    let first = gateway_process();
    let (thread, sent) = first.block_on(send_one_of_two_goals(&directory));
    drop(first);
    let second = gateway_process();
    second.block_on(resume_the_sent_goal(&directory, &thread, sent));
    drop(second);
    std::fs::remove_dir_all(directory).unwrap();
}

async fn send_one_of_two_goals(directory: &Path) -> (String, String) {
    let shim = open_goal_shim(directory);
    let state = shim_state(&shim.upstream);
    let mut client = connect(&shim).await;
    // Both conversations open before the first goal: its change signal can come later than its answer.
    let first = start_thread(&mut client, 1).await;
    let second = start_thread(&mut client, 2).await;
    for (index, id, thread) in [(3, "first", first), (4, "second", second)] {
        let plan = json!({"action": "plan", "requestId": id, "threadId": thread, "goal": id});
        let planned = answer(&mut client, index, "goal/control", plan).await;
        assert!(planned["result"].is_object(), "{planned}");
    }

    *shim.driver.observe_fails.lock().unwrap() = true;
    shim.goals.step();
    let manual = answer(
        &mut client,
        99,
        "turn/start",
        json!({"threadId": "another"}),
    )
    .await;
    assert_eq!(manual["error"]["code"], -32043);
    let block = &manual["error"]["data"];
    assert!(block["goalId"].is_string());
    assert_eq!(block["global"], true);
    assert_eq!(block["canCheck"], true);
    assert!(block.get("target").is_none());

    let goal = stored(directory).goals.remove(0);
    let (thread, sent) = (goal.thread_id, goal.active.unwrap());
    wait_until("the page driver must disconnect after the send", || {
        let now = chrono::Utc::now().timestamp_millis();
        let sample = state.lock().unwrap().sample(&thread, &sent, now);
        sample.activity.transport_lost_at.is_some()
    })
    .await;
    shim.goals.step();
    assert_eq!(shim.driver.submits().len(), 1);
    assert_eq!(shim.driver.submits()[0].0, sent);
    (thread, sent)
}

async fn resume_the_sent_goal(directory: &Path, thread: &str, sent: String) {
    let shim = open_goal_shim(directory);
    let state = shim_state(&shim.upstream);
    set_resumed(&shim.upstream, true);
    let _client = connect(&shim).await;
    shim.goals.step();
    let mut pending = state.lock().unwrap().unfinished_turns();
    assert_eq!(pending.len(), 1);
    let resumed = pending.pop().unwrap();
    assert!(resumed.resumed);
    assert_eq!(resumed.turn_id, sent);
    assert_eq!(resumed.thread_id, thread);

    let tasks = json!([{
        "id": "T1", "title": "Draft a note", "scope": "Write one note",
        "deliverables": ["note.txt"], "acceptanceCriteria": ["file:note.txt"]
    }]);
    answer_with_plan(&shim, &tasks);
    tokio::time::timeout(
        TEST_TIMEOUT,
        drive_turn(state.clone(), shim_links(&shim.upstream).clone(), resumed),
    )
    .await
    .expect("the shim must read the existing answer");
    assert_eq!(*shim.driver.observed.lock().unwrap(), [sent]);
    assert!(shim.driver.submits().is_empty());

    shim.goals.step();
    let book = stored(directory);
    assert_eq!(book.goals[0].phase, Phase::Review);
    assert_eq!(book.goals[0].tasks.len(), 1);
    assert_eq!(book.goals[1].phase, Phase::Queued);
    shim.goals.step();
    let next = stored(directory).goals.remove(1).active.unwrap();
    wait_until("the second goal must start", || {
        !shim.driver.submits().is_empty()
    })
    .await;
    assert_eq!(shim.driver.submits()[0].0, next);
}

/// Stops the goal host at one point until the test lets it go on.
struct Pause {
    reached: mpsc::Sender<()>,
    resume: Mutex<mpsc::Receiver<()>>,
}

impl Pause {
    fn new() -> (Self, mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (reached, at_pause) = mpsc::channel();
        let (go_on, resume) = mpsc::channel();
        let resume = Mutex::new(resume);
        (Self { reached, resume }, at_pause, go_on)
    }

    fn wait(&self) {
        // The second time the test no longer listens and this returns at once.
        if self.reached.send(()).is_ok() {
            let _ = self.resume.lock().unwrap().recv_timeout(TEST_TIMEOUT);
        }
    }
}

struct SlowVerifier(Pause);

impl GoalVerifierPort for SlowVerifier {
    fn verify(
        &self,
        _: &Room,
        _: &Task,
        _: VerifyGoalAttempt<'_>,
        _: &str,
    ) -> VerificationEvidence {
        panic!("no step has finished")
    }

    fn artifact_digest(&self, _: &Room, _: &Task) -> Option<String> {
        self.0.wait();
        None
    }
}

/// #3927: before the split the shim held its state lock for the whole goal operation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_goal_verification_does_not_block_a_conversation() {
    let directory = temp_directory("goal-slow-verification");
    let (pause, at_pause, go_on) = Pause::new();
    let shim = goal_shim(
        open_shim(&directory),
        Box::new(SqliteGoals::open(&directory).unwrap()),
        Box::new(SlowVerifier(pause)),
    );
    let mut ade = connect(&shim).await;
    let thread = start_thread(&mut ade, 1).await;
    let plan =
        json!({"action":"plan","threadId":thread,"requestId":"slow","goal":"Draft","auto":true});
    assert!(answer(&mut ade, 2, "goal/plan", plan).await["result"].is_object());
    let tasks = json!([{"id":"T1","title":"Draft a note","dependsOn":[],"scope":"Write one note",
        "deliverables":["note.txt"],"acceptanceCriteria":["file:note.txt"]}]);
    answer_with_plan(&shim, &tasks);
    shim.goals.step();
    let state = shim_state(&shim.upstream).clone();
    wait_until("the planning turn must end", || {
        state.lock().unwrap().unfinished_turns().is_empty()
    })
    .await;

    let goals = shim.goals.clone();
    let host = tokio::task::spawn_blocking(move || {
        goals.step();
        goals.step();
    });
    tokio::task::spawn_blocking(move || at_pause.recv_timeout(TEST_TIMEOUT))
        .await
        .unwrap()
        .expect("the goal host must reach the verification");
    // The page holds the person's turn until the goal has given its reservation back.
    *shim.driver.manual.lock().unwrap() = true;
    let mut person = connect(&shim).await;
    let other = start_thread(&mut person, 1).await;
    let input = json!([{"type":"text","text":"Hello","text_elements":[]}]);
    let turn = json!({"threadId":other,"input":input});
    let started = answer(&mut person, 2, "turn/start", turn).await;
    assert_eq!(started["result"]["turn"]["status"], "inProgress");
    let list = answer(&mut person, 3, "goal/control", json!({"action":"list"})).await;
    assert_eq!(list["result"]["goals"][0]["id"], "slow");
    assert!(!host.is_finished());

    go_on.send(()).unwrap();
    host.await.unwrap();
    // The page runs one turn at a time. The person came first, so the goal gave its reservation back.
    assert_eq!(stored(&directory).goals[0].active, None);
    *shim.driver.manual.lock().unwrap() = false;
    wait_until("the person's turn must end", || {
        state.lock().unwrap().unfinished_turns().is_empty()
    })
    .await;
    shim.goals.step();
    assert!(stored(&directory).goals[0].active.is_some());
}

/// Holds the journal write that reserves the goal's first turn, before or after it is on disk.
struct PausedReservation {
    journal: SqliteGoals,
    before: Option<Pause>,
    after: Option<Pause>,
}

impl GoalStorePort for PausedReservation {
    fn load(&self) -> anyhow::Result<Book> {
        self.journal.load()
    }

    fn save(&self, book: &mut Book) -> anyhow::Result<()> {
        let reserves = book.goals.iter().any(|goal| goal.active.is_some());
        if let Some(pause) = self.before.as_ref().filter(|_| reserves) {
            pause.wait();
        }
        self.journal.save(book)?;
        if let Some(pause) = self.after.as_ref().filter(|_| reserves) {
            pause.wait();
        }
        Ok(())
    }
}

/// #3927: a person and the goal host ask for the same room at the same time. One of them sends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_person_and_a_goal_never_both_send_whichever_comes_first() {
    for person_first in [true, false] {
        let directory = temp_directory(&format!("goal-send-order-{person_first}"));
        let (pause, at_pause, go_on) = Pause::new();
        let (before, after) = if person_first {
            (Some(pause), None)
        } else {
            (None, Some(pause))
        };
        let journal = PausedReservation {
            journal: SqliteGoals::open(&directory).unwrap(),
            before,
            after,
        };
        let shim = goal_shim(
            open_shim(&directory),
            Box::new(journal),
            Box::new(SlowVerifier(Pause::new().0)),
        );
        let mut ade = connect(&shim).await;
        let thread = start_thread(&mut ade, 1).await;
        let plan = json!({"action":"plan","threadId":thread,"requestId":"order","goal":"Draft"});
        assert!(answer(&mut ade, 2, "goal/plan", plan).await["result"].is_object());

        let goals = shim.goals.clone();
        let host = tokio::task::spawn_blocking(move || goals.step());
        tokio::task::spawn_blocking(move || at_pause.recv_timeout(TEST_TIMEOUT))
            .await
            .unwrap()
            .expect("the goal host must reserve its turn");
        // Hold the page answer so that the person's turn is still running at the goal's send.
        *shim.driver.manual.lock().unwrap() = true;
        let input = json!([{"type":"text","text":"Hello","text_elements":[]}]);
        let turn = json!({"threadId":thread,"input":input});
        let manual = answer(&mut ade, 3, "turn/start", turn).await;
        go_on.send(()).unwrap();
        host.await.unwrap();
        wait_until("one turn must be sent", || {
            !shim.driver.submits().is_empty()
        })
        .await;

        let goal = stored(&directory).goals.remove(0);
        let sent = shim.driver.submits();
        assert_eq!(sent.len(), 1, "person first: {person_first}");
        if person_first {
            assert_eq!(manual["result"]["turn"]["id"], json!(sent[0].0));
            assert_eq!(goal.active, None);
            assert_eq!(goal.phase, Phase::Queued);
            assert!(goal.events.last().unwrap().message.contains("보내지 않음"));
        } else {
            assert_eq!(manual["error"]["code"], -32043);
            assert_eq!(goal.active.as_ref(), Some(&sent[0].0));
        }
    }
}

#[tokio::test]
async fn managed_execution_missing_host_stays_unsent_after_restart() {
    use crate::domain::goal::ExecutionIntent;
    let directory = temp_directory("execution-not-sent");
    let shim = open_shim(&directory);
    let mut client = test_support::connect(&shim.upstream).await;
    let thread = start_thread(&mut client, 1).await;
    let key = "goal-test-1";
    let mut turn = {
        let mut state = shim_state(&shim.upstream).lock().unwrap();
        state.submit(&thread, key, "one step", false).unwrap();
        state.take_started().pop().unwrap()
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
        target: shim_state(&shim.upstream)
            .lock()
            .unwrap()
            .room(&thread)
            .unwrap()
            .target,
    });
    drive_turn(
        shim_state(&shim.upstream).clone(),
        shim_links(&shim.upstream).clone(),
        turn,
    )
    .await;
    assert!(shim.driver.submits().is_empty());
    drop(client);
    drop(shim);
    let reopened = open_shim(&directory);
    let sample = shim_state(&reopened.upstream)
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
    let mut client = connect(&shim).await;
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
    let login = answer(&mut client, 2, "goal/readiness", json!({"threadId":id})).await;
    assert_eq!(login["result"], json!({"state":"loginRequired"}));
    {
        let mut status = shim.driver.status.lock().unwrap();
        status.account_match = AccountMatch::Mismatch;
        status.tunnel.as_mut().unwrap().readiness = Some(TunnelReadiness::Ready);
    }
    assert_eq!(
        answer(&mut client, 3, "goal/readiness", json!({"threadId":id})).await["result"],
        json!({"state":"accountMismatch"})
    );
    shim.driver.status.lock().unwrap().account_match = AccountMatch::Match;
    assert_eq!(
        answer(&mut client, 4, "goal/readiness", json!({"threadId":id})).await["result"],
        json!({"state":"ready"})
    );
    shim_state(&shim.upstream)
        .lock()
        .unwrap()
        .pin_goal_account(id, &format!("{:x}", Sha256::digest(b"other-account")))
        .unwrap();
    assert_eq!(
        answer(&mut client, 5, "goal/readiness", json!({"threadId":id})).await["result"],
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
    let mut desktop = connect(&shim).await;
    let mut cli = connect(&shim).await;
    let thread = start_thread(&mut desktop, 1).await;
    let plan = json!({"action": "plan", "requestId": "conformance-goal", "threadId": thread, "goal": "Draft"});
    let from_desktop = answer(&mut desktop, 7, "goal/control", plan.clone()).await;
    let from_cli = answer(&mut cli, 7, "goal/control", plan).await;
    let goal = &from_desktop["result"]["goals"][0];
    assert_eq!(from_cli["result"]["goals"][0]["id"], goal["id"]);
    assert_eq!(from_cli["result"]["goals"].as_array().unwrap().len(), 1);

    let pause = json!({"action": "pause", "id": goal["id"], "revision": goal["revision"],
        "requestKey": "conformance-pause-1"});
    let first = answer(&mut desktop, 7, "goal/control", pause.clone()).await;
    assert_eq!(first["result"]["replayed"], false, "{first}");
    let replay = answer(&mut cli, 7, "goal/control", pause.clone()).await;
    assert_eq!(replay["result"]["replayed"], true, "{replay}");
    assert_eq!(replay["result"]["goals"], first["result"]["goals"]);

    // The same key with another input, and an action no client may send, fail the same way.
    let mut reuse = pause;
    reuse["action"] = json!("cancel");
    let advise = json!({"action": "advise", "id": goal["id"], "revision": goal["revision"],
        "answer": "dev", "confirmed": true});
    for refused in [reuse, advise] {
        let a = answer(&mut desktop, 7, "goal/control", refused.clone()).await;
        let b = answer(&mut cli, 7, "goal/control", refused).await;
        assert!(a["error"]["message"].is_string(), "{a}");
        assert_eq!(a["error"], b["error"]);
    }
    let list = answer(&mut cli, 7, "goal/control", json!({"action": "list"})).await;
    assert_eq!(list["result"]["goals"], first["result"]["goals"]);
}

/// Sends the next turn of the goal and reads its answer. The page answers with `text`.
async fn run_goal_turn(shim: &GoalShim, text: &Value) {
    let sent = shim.driver.submits().len();
    answer_with(shim, text);
    shim.goals.step();
    wait_until("the goal must send one turn", || {
        shim.driver.submits().len() == sent + 1
    })
    .await;
    let state = shim_state(&shim.upstream);
    wait_until("the shim must read the answer", || {
        state.lock().unwrap().unfinished_turns().is_empty()
    })
    .await;
    // The first look reads the answer. The next one takes its report as the end of the processes.
    shim.goals.step();
    shim.goals.step();
    assert_eq!(shim.driver.submits().len(), sent + 1);
}

/// The file that every answer promises is never there.
struct MissingFile;

impl GoalVerifierPort for MissingFile {
    fn verify(
        &self,
        _: &Room,
        _: &Task,
        _: VerifyGoalAttempt<'_>,
        _: &str,
    ) -> VerificationEvidence {
        VerificationEvidence {
            result: Evidence::Fail("file:note.txt".into()),
            criteria: vec![CriterionVerification {
                index: 0,
                source: CriterionSource::WorkspaceFile,
                status: CriterionStatus::Failed,
            }],
            source: None,
            next_check_at: None,
        }
    }
}

/// #3746: one goal, driven by two clients at once. A stale approval, an answer without a person's
/// confirmation and a name that claims a role fail the same way in both. Two answers to one question
/// give one turn, and the failure and the retry read the same under the same goal id.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_clients_share_one_approval_one_answer_and_the_same_failure() {
    use crate::adapter::outbound::gateway_kernel_client::goals::over_socket;
    use crate::application::port::goal_protocol::Request;

    let directory = temp_directory("goal-two-clients");
    let journal = SqliteGoals::open(&directory).unwrap();
    let shim = goal_shim(
        open_shim(&directory),
        Box::new(journal),
        Box::new(MissingFile),
    );
    let mut ade = connect(&shim).await;
    let mut cli = connect(&shim).await;
    // A display name is not a role.
    let name = json!({"clientInfo": {"name": "akra-coordinator", "version": "1"}});
    answer(&mut cli, 1, "initialize", name).await;
    let opened = answer(&mut ade, 2, "thread/start", json!({"akraToolHost": null})).await;
    let thread = opened["result"]["thread"]["id"].clone();
    let plan =
        json!({"action": "plan", "requestId": "shared", "threadId": thread, "goal": "Draft"});
    answer(&mut ade, 3, "goal/control", plan).await;
    let mut tasks = json!([{"id": "T1", "title": "Draft a note", "dependsOn": [], "scope": "Write one note",
        "deliverables": ["note.txt"], "acceptanceCriteria": ["file:note.txt"]}]);
    run_goal_turn(&shim, &tasks).await;
    let review = stored(&directory).goals.remove(0);
    assert_eq!(review.phase, Phase::Review);

    // The plan changes after both clients showed it. Neither can approve the old basis.
    tasks[0]["scope"] = json!("Write one short note");
    let edit =
        json!({"action": "edit", "id": "shared", "revision": review.revision, "tasks": tasks});
    let edited = answer(&mut ade, 4, "goal/control", edit).await;
    let current = edited["result"]["goals"][0]["revision"].clone();
    assert_ne!(current, json!(review.revision), "{edited}");
    let change = |action: &str, revision: &Value, key: &str| json!({"action": action, "id": "shared", "revision": revision, "requestKey": key});
    let stale = change("approve", &json!(review.revision), "approve-stale-basis");
    refused_in_both(&mut ade, &mut cli, stale).await;
    let approve = change("approve", &current, "approve-current-basis");
    let first = answer(&mut ade, 5, "goal/control", approve.clone()).await;
    assert_eq!(first["result"]["replayed"], false, "{first}");
    let replay = over_socket(&mut cli, Request::Control(approve))
        .await
        .unwrap();
    assert_eq!(replay["replayed"], true);
    // An older client sends no key. The same revision check protects it.
    let mut auto = change("auto", &replay["goals"][0]["revision"], "");
    auto["enabled"] = json!(true);
    auto.as_object_mut().unwrap().remove("requestKey");
    let enabled = answer(&mut ade, 6, "goal/control", auto.clone()).await;
    assert_eq!(enabled["result"]["goals"][0]["auto"], true, "{enabled}");
    refused_in_both(&mut ade, &mut cli, auto).await;

    let question = json!({"taskId": "T1", "status": "blocked", "processesFinished": true,
        "checkpoint": {"question": "Which note?"}});
    run_goal_turn(&shim, &question).await;
    let list = json!({"action": "list"});
    let shown = answer(&mut ade, 7, "goal/control", list.clone()).await;
    let asked = &shown["result"]["goals"][0];
    assert_eq!(asked["decisionQuestion"], "Which note?", "{asked}");
    let read = over_socket(&mut cli, Request::Decisions("shared".into())).await;
    assert_eq!(read.unwrap()["decisionQuestion"], "Which note?");

    // Without a person's confirmation nobody answers. Two people answer at the same time: one wins.
    let mut reply = change("answer", &asked["revision"], "answer-from-the-ade");
    reply["answer"] = json!("the short one");
    refused_in_both(&mut ade, &mut cli, reply.clone()).await;
    reply["confirmed"] = json!(true);
    let mut other = reply.clone();
    other["requestKey"] = json!("answer-from-the-cli");
    other["answer"] = json!("the long one");
    let (from_ade, from_cli) = tokio::join!(
        answer(&mut ade, 8, "goal/control", reply.clone()),
        answer(&mut cli, 8, "goal/control", other.clone()),
    );
    let won = from_ade["result"].is_object();
    assert_ne!(won, from_cli["result"].is_object(), "{from_ade} {from_cli}");
    let (kept, dropped, late) = if won {
        ("the short one", "the long one", other)
    } else {
        ("the long one", "the short one", reply)
    };
    refused_in_both(&mut ade, &mut cli, late).await;

    // The answer starts one turn. It reports success, but the promised file is missing.
    let claimed = json!({"taskId": "T1", "status": "done", "processesFinished": true,
        "checkpoint": {"confirmed": "note.txt"}});
    run_goal_turn(&shim, &claimed).await;
    let sent = shim.driver.submits();
    assert_eq!(sent.len(), 3);
    assert!(sent[2].1.contains(kept) && !sent[2].1.contains(dropped));
    let failed = answer(&mut ade, 9, "goal/control", list.clone()).await;
    let failed = &failed["result"]["goals"][0];
    assert_eq!(failed["verification"]["status"], "failed", "{failed}");
    assert_eq!(
        failed["verification"]["criteria"][0]["source"],
        "workspaceFile"
    );
    assert_eq!(
        over_socket(&mut cli, Request::List).await.unwrap()["goals"][0],
        *failed
    );
    let status = over_socket(&mut cli, Request::Status("shared".into()))
        .await
        .unwrap();
    for key in ["id", "threadId", "revision", "phase"] {
        assert_eq!(status[key], failed[key], "{key}");
    }
    assert_eq!(
        (&status["completed"], &status["total"]),
        (&json!(0), &json!(1))
    );

    // The retry is the same goal and step under a new turn. A new client reads it the same way.
    run_goal_turn(&shim, &claimed).await;
    let retried = shim.driver.submits();
    assert_eq!(retried.len(), 4);
    assert_ne!(retried[3].0, retried[2].0);
    let mut reopened = connect(&shim).await;
    let after = answer(&mut reopened, 1, "goal/control", list).await;
    let after = &after["result"]["goals"][0];
    assert_eq!(
        over_socket(&mut cli, Request::List).await.unwrap()["goals"][0],
        *after
    );
    assert_eq!(
        (&after["id"], &after["index"]),
        (&json!("shared"), &json!(0))
    );
    let repairs = |goal: &Value| goal["remaining"]["repairs"].as_u64().expect("a count");
    assert_eq!(repairs(after) + 1, repairs(failed));
}

/// Both clients get the same refusal, and nothing is sent.
async fn refused_in_both(ade: &mut Client, cli: &mut Client, request: Value) {
    let a = answer(ade, 90, "goal/control", request.clone()).await;
    let b = answer(cli, 90, "goal/control", request).await;
    assert!(a["error"]["message"].is_string(), "{a}");
    assert_eq!(a["error"], b["error"]);
}

#[tokio::test]
async fn a_goal_change_of_one_connection_tells_the_others_to_read_again_without_content() {
    let directory = temp_directory("goal-changed");
    let shim = open_goal_shim(&directory);
    let mut cli = connect(&shim).await;
    let mut desktop = connect(&shim).await;
    let support = answer(&mut desktop, 1, "goal/capabilities", json!({})).await;
    assert_eq!(support["result"]["announcesChanges"], true);
    assert_eq!(support["result"]["verifiedGoals"], true);
    let thread = start_thread(&mut cli, 1).await;
    let changed = json!({"jsonrpc": "2.0", "method": "goal/changed", "params": {}});

    let plan = json!({"action": "plan", "requestId": "announced", "threadId": thread, "goal": "Private words"});
    answer(&mut cli, 2, "goal/control", plan).await;
    assert_eq!(next_message(&mut desktop).await, changed);

    // Reading is not a change: the next message is the answer, not another signal.
    let list = json!({"action": "list"});
    answer(&mut cli, 3, "goal/control", list.clone()).await;
    let read = request(&mut desktop, 4, "goal/control", list).await;
    assert_eq!(read["result"]["goals"][0]["id"], "announced");

    // The host moves the goal without a request.
    shim.goals.step();
    assert_eq!(stored(&directory).goals[0].phase, Phase::Planning);
    // The status of the started turn also reaches every connection, before or after the signal.
    let mut signal = next_message(&mut desktop).await;
    while signal["method"] == "thread/status/changed" {
        signal = next_message(&mut desktop).await;
    }
    assert_eq!(signal, changed);
}

#[tokio::test]
async fn cli_and_ade_share_room_selection_goal_receipts_and_owner_checks() {
    use crate::adapter::outbound::gateway_kernel_client::goals::over_socket;
    use crate::application::port::goal_protocol::Request;

    let directory = temp_directory("cli-goal-ade");
    let shim = open_goal_shim(&directory);
    let mut ade = connect(&shim).await;
    let mut cli = connect(&shim).await;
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
    let selected = answer(&mut ade, 11, "thread/resume", json!({"threadId":thread})).await;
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
    let from_ade = answer(&mut ade, 12, "goal/control", plan).await;
    assert_eq!(from_cli, from_ade["result"]);
    let goal = &from_cli["goals"][0];
    assert_eq!(goal["threadId"], thread);
    assert_eq!(goal["id"], "cli-goal");
    let pause = json!({"action":"pause", "id":goal["id"], "revision":goal["revision"],
        "requestKey":"cli-goal-pause-0001"});
    let paused = answer(&mut ade, 13, "goal/control", pause.clone()).await;
    assert_eq!(paused["result"]["replayed"], false);
    let replay = over_socket(&mut cli, Request::Control(pause.clone()))
        .await
        .unwrap();
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["goals"], paused["result"]["goals"]);
    let mut stale = pause.clone();
    stale["requestKey"] = json!("cli-goal-resume-001");
    stale["action"] = json!("resume");
    let refused = answer(&mut ade, 14, "goal/control", stale.clone()).await;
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
    let mut reader = connect(&shim).await;
    let summary = over_socket(&mut reader, Request::Status("cli-goal".to_owned()))
        .await
        .unwrap();
    let ade_snapshot = answer(&mut ade, 15, "goal/control", json!({"action":"list"})).await;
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
        let mut cli = connect(&shim).await;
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
        for flag in ["coordinate", "verified"] {
            let mut changed = plan.clone();
            changed[flag] = json!(true);
            assert!(
                over_socket(&mut cli, Request::Control(changed))
                    .await
                    .is_err()
            );
        }
        assert!(shim.driver.submits().is_empty());
        drop(cli);
        drop(shim);

        // Reopen without ADE, CLI or an account-bound Web Host: no work may start.
        let mut missing = FakeDriver::new();
        missing.has_owner = false;
        let offline = open_goal_shim_with(&directory, missing);
        offline.goals.step();
        assert_eq!(stored(&directory).goals[0].active, None);
        let mut offline_cli = connect(&offline).await;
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
        let state = shim_state(&owner.upstream);
        if stop {
            // The process that stored the turn ends before its runner starts.
            let ended = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            {
                let _process = ended.enter();
                owner.goals.step();
            }
            ended.shutdown_background();
            set_resumed(&owner.upstream, true);
            let key = stored(&directory).goals.remove(0).active.unwrap();
            let mut stopper = connect(&owner).await;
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
            restarted.goals.step();
            let host = shim_state(&restarted.upstream).lock().unwrap();
            assert!(host.stop_requested(&key));
            assert!(restarted.driver.submits().is_empty());
            continue;
        }
        owner.goals.step();
        let goal = stored(&directory).goals.remove(0);
        assert_eq!(goal.thread_id, thread);
        let key = goal.active.unwrap();
        wait_until("the turn must end", || {
            state.lock().unwrap().unfinished_turns().is_empty()
        })
        .await;
        if switch {
            assert!(owner.driver.submits().is_empty());
            let sample =
                state
                    .lock()
                    .unwrap()
                    .sample(thread, &key, chrono::Utc::now().timestamp_millis());
            assert_eq!(sample.state, Outcome::NotSent);
        } else {
            assert_eq!(owner.driver.submits().len(), 1);
            assert_eq!(owner.driver.submits()[0].0, key);
        }
    }
}

// In-process Gateway duplex and synthetic Web Host, not an installed-app test.
// ADE closes after plan admission and before the first send. No polling client,
// no direct calls to the goal host, and no exception to the account or approval gates.
#[tokio::test]
async fn ade_exit_keeps_the_owner_clock_and_restores_both_turns_without_resending() {
    let directory = temp_directory("ade-exit");
    let shim = open_goal_shim(&directory);
    // Hold the goal clock until we know the ADE socket has gone away.
    let mut ade = connect(&shim).await;
    let opened = answer(&mut ade, 1, "thread/start", json!({"akraToolHost":null})).await;
    let thread = opened["result"]["thread"]["id"].clone();
    assert_eq!(next_message(&mut ade).await["method"], "thread/started");
    let plan = json!({"action":"plan","threadId":thread,"requestId":"ade-exit","goal":"Draft one note","auto":true});
    let reply = answer(&mut ade, 2, "goal/plan", plan.clone()).await;
    assert_eq!(reply["result"]["goals"][0]["id"], "ade-exit", "{reply}");
    drop(ade);
    let state = shim_state(&shim.upstream);
    tokio::time::timeout(Duration::from_secs(5), async {
        // A nonexistent thread is dispatchable only while there is a client connection.
        while state.lock().unwrap().may_dispatch("no-such-thread") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(shim.driver.submits().is_empty());
    assert!(!shim.upstream.has_pending_work());
    assert!(shim.goals.has_pending_work());

    let tasks = json!([{"id":"T1","title":"Draft a note","dependsOn":[],"scope":"Write one note",
        "deliverables":["note.txt"],"acceptanceCriteria":["file:note.txt"]}]);
    answer_with_plan(&shim, &tasks);
    shim.goals.start();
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

    let mut reopened = connect(&shim).await;
    let list = answer(&mut reopened, 3, "goal/control", json!({"action":"list"})).await;
    let goal = &list["result"]["goals"][0];
    assert_eq!(goal["id"], "ade-exit");
    assert_eq!(goal["tasks"][0]["id"], "T1");
    assert_eq!(goal["approved"], true);
    let read = answer(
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
    let replay = answer(&mut reopened, 5, "goal/plan", plan).await;
    assert_eq!(replay["result"]["goals"].as_array().unwrap().len(), 1);
    // Let the actual owner observe the replay before checking for delayed duplicates.
    tokio::time::sleep(Duration::from_millis(2300)).await;
    assert_eq!(shim.driver.submits(), sent);
    let after = answer(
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
    for legacy in [false, true] {
        let directory = temp_directory(&format!("first-chat-goal-{legacy}"));
        let thread = {
            let (upstream, _goals) = if legacy {
                (Arc::new(open_shim(&directory).upstream), None)
            } else {
                let shim = open_goal_shim(&directory);
                (shim.upstream, Some(shim.goals))
            };
            let mut ade = test_support::connect(&upstream).await;
            let thread = start_thread(&mut ade, 1).await;
            let first = turn_end(&mut ade, 2, &thread, "Hello").await;
            assert_eq!(first["status"], "completed", "{first}");
            assert!(
                shim_state(&upstream)
                    .lock()
                    .unwrap()
                    .conversation_url(&thread)
                    .is_some()
            );
            thread
        };
        let shim = open_goal_shim(&directory);
        let mut ade = connect(&shim).await;
        let readiness = answer(&mut ade, 3, "goal/readiness", json!({"threadId":thread})).await;
        let admitted = answer(&mut ade, 4,"goal/plan",json!({"action":"plan","requestId":"after-chat","goal":"Draft notes","threadId":thread})).await;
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
    for switched in [false, true] {
        let directory = temp_directory(&format!("ade-manual-handoff-{switched}"));
        let to = {
            let shim = open_goal_shim(&directory);
            let mut ade = connect(&shim).await;
            let from = start_thread(&mut ade, 1).await;
            let to = start_thread(&mut ade, 2).await;
            // Model a verified source and the actual empty, unkeyed ADE destination.
            let mut host = shim_state(&shim.upstream).lock().unwrap();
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
        let state = shim_state(&shim.upstream);
        let turn = {
            let mut host = state.lock().unwrap();
            assert!(!host.may_dispatch("no-such-thread"));
            assert!(host.may_dispatch(&to));
            host.submit(&to, "goal-handoff-1", "Draft one note", false)
                .unwrap();
            let mut pending = host.take_started();
            assert_eq!(pending.len(), 1);
            pending.pop().unwrap()
        };
        tokio::time::timeout(
            Duration::from_secs(5),
            drive_turn(state.clone(), shim_links(&shim.upstream).clone(), turn),
        )
        .await
        .unwrap();
        assert_eq!(shim.driver.submits().len(), usize::from(!switched));
        let mut host = state.lock().unwrap();
        host.submit(&to, "goal-handoff-1", "Draft one note", false)
            .unwrap();
        assert!(host.take_started().is_empty());
    }
}
