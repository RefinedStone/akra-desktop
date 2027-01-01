//! Real C2 host + SQLite + CLI binary over an owner-local fake Gateway transport. No live provider/model.
use akra_domain::domain::akra_work::{
    WorkRepository,
    engine::{Engine, EngineSettings},
};
use akra_domain::domain::github_review::{GithubCommitSha, GithubPullRequestTarget};
use akra_outbound::adapter::outbound::db::sqlite_akra_work_store::SqliteAkraWorkStore;
use akra_ports::application::port::inbound::akra_work_host_port::{
    AkraWorkHostPort, DOTS_LOOK_METHOD, DOTS_THROW_METHOD, DOTS_THROWS_METHOD,
};
use akra_ports::application::port::outbound::{
    akra_work_store_port::EngineSettingsPort,
    dots_port::*,
    github_pr_validation_port::{GithubPrMergeState, GithubPrValidationError},
    github_pull_request_port::*,
};
use akra_services::application::service::akra_work::{
    dot_throw::DotThrowService, host::AkraWorkHost, look::LookService,
};
use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicI64, AtomicUsize, Ordering},
};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

struct Home(PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const START: i64 = 1_798_506_000_000;
const REPO: &str = "sample/booking";

struct FakeSettings;
impl EngineSettingsPort for FakeSettings {
    fn load(&self) -> EngineSettings {
        EngineSettings {
            on: vec![Engine::Dot],
            dot_id: Some("dot".into()),
            plan: None,
            stages: Default::default(),
        }
    }
    fn save(&self, _: &EngineSettings) -> anyhow::Result<()> {
        unreachable!()
    }
}
struct FakeRoom {
    now: Arc<AtomicI64>,
    messages: Mutex<Vec<DotMessage>>,
    sends: AtomicUsize,
}
fn provider_time(at: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(at)
        .unwrap()
        .to_rfc3339()
}
impl DotsPort for FakeRoom {
    fn list_dots(&self) -> anyhow::Result<Vec<DotSummary>> {
        Ok(vec![DotSummary {
            id: "dot".into(),
            display_name: "dot".into(),
            status: "active".into(),
            kind: "orbit".into(),
            paused: false,
            root_thread_id: None,
            messaging_room_id: Some("room".into()),
        }])
    }
    fn room_messages(&self, room: &str) -> anyhow::Result<DotRoomMessages> {
        assert_eq!(room, "room");
        Ok(DotRoomMessages {
            messages: self.messages.lock().unwrap().clone(),
            dot_read_at: None,
            dot_member_ids: vec!["member".into()],
        })
    }
    fn room_messages_after(&self, room: &str, after: &str) -> anyhow::Result<DotMessagePage> {
        let messages = self.room_messages(room)?.messages;
        let offset = messages
            .iter()
            .position(|message| message.id == after)
            .unwrap();
        Ok(DotMessagePage {
            messages: messages[offset + 1..].to_vec(),
            next_after: None,
            dot_member_ids: vec!["member".into()],
        })
    }
    fn send_room_request(
        &self,
        room: &str,
        text: &str,
        id: &str,
        account: &str,
    ) -> anyhow::Result<DotSendReceipt> {
        assert_eq!((room, account), ("room", "fake-account"));
        assert_eq!(
            self.sends.fetch_add(1, Ordering::SeqCst),
            0,
            "no duplicate send or nudge after the actual reply"
        );
        let created_at = provider_time(self.now.load(Ordering::SeqCst));
        self.messages.lock().unwrap().push(DotMessage {
            id: "sent-1".into(),
            created_at: created_at.clone(),
            author: "Me".into(),
            from_dot: false,
            text: text.into(),
            reply_to: None,
            thread_attachments: vec![],
            sender_id: "me".into(),
            request_id: Some(id.into()),
        });
        Ok(DotSendReceipt {
            message_id: "sent-1".into(),
            request_id_echoed: true,
            created_at: Some(created_at),
        })
    }
    fn watch_room(&self, _: &str, _: DotLiveListener) -> anyhow::Result<Box<dyn Send>> {
        unreachable!()
    }
    fn send_room_message(&self, _: &str, _: &str) -> anyhow::Result<()> {
        unreachable!()
    }
    fn activity_topics(&self, _: &str, _: Option<&str>) -> anyhow::Result<DotActivityTopicPage> {
        unreachable!()
    }
    fn activity_items(&self, _: &str, _: &str) -> anyhow::Result<Vec<DotActivityItem>> {
        unreachable!()
    }
}
struct FakePull;
impl FakePull {
    fn pull() -> GithubPullRequest {
        GithubPullRequest {
            repository_id: "repo-sample-1".into(),
            number: 42,
            url: format!("https://github.com/{REPO}/pull/42"),
            base_branch: "dev".into(),
            head_repository_id: Some("repo-sample-1".into()),
            head_branch: "work/42".into(),
            head_sha: GithubCommitSha::new("a".repeat(40)),
            opened_at: DateTime::from_timestamp_millis(START + 60_000).unwrap(),
        }
    }
}
impl GithubPullRequestPort for FakePull {
    fn find_opened_since(
        &self,
        repository: &str,
        since: DateTime<Utc>,
    ) -> Result<GithubPullRequestListing, GithubPrValidationError> {
        assert_eq!(repository, REPO);
        assert_eq!(since.timestamp_millis(), START);
        Ok(GithubPullRequestListing::Complete(vec![
            GithubListedPullRequest {
                pull_request: Self::pull(),
                state: GithubPrMergeState::Open,
            },
        ]))
    }
    fn read(
        &self,
        target: &GithubPullRequestTarget,
    ) -> Result<GithubPullRequestObservation, GithubPrValidationError> {
        assert_eq!((target.repository.as_str(), target.number), (REPO, 42));
        let pull_request = Self::pull();
        Ok(GithubPullRequestObservation {
            required_checks: Ok(GithubRequiredChecks {
                sha: pull_request.head_sha.clone(),
                checks: vec![GithubRequiredCheck {
                    name: "CI".into(),
                    status: GithubRequiredCheckStatus::Passed,
                }],
            }),
            pull_request,
            state: GithubPrMergeState::Open,
            merge_sha: None,
            body: None,
            draft: Some(false),
            mergeable_state: "clean".into(),
            base_sha: Some(GithubCommitSha::new("b".repeat(40))),
            can_push: Some(true),
            test_merge: None,
            changed_files: Ok(vec![GithubChangedFile {
                path: "src/lib.rs".into(),
                previous_path: None,
                patch: Some("@@ -1 +1 @@\n-old\n+new".into()),
            }]),
        })
    }
    fn merge(
        &self,
        _: &GithubPullRequestMergeRequest,
    ) -> Result<GithubPullRequestMergeOutcome, GithubPrValidationError> {
        panic!("observation cannot merge")
    }
}
fn host(home: &Home, room: Arc<FakeRoom>) -> Arc<AkraWorkHost> {
    let store = Arc::new(SqliteAkraWorkStore::open(&home.0.join("akra-work")).unwrap());
    let now = room.now.clone();
    let throws = Arc::new(DotThrowService::new(
        store.clone(),
        Arc::new(FakeSettings),
        room.clone(),
        Box::new(|| Some("fake-account".into())),
        Box::new(move || now.load(Ordering::SeqCst)),
    ));
    let look_now = room.now.clone();
    let look = LookService::new(
        store.clone(),
        room.clone(),
        Box::new(|_| Ok(Arc::new(FakePull))),
        throws.clone(),
        Box::new(|| Some("fake-account".into())),
        Box::new(move || look_now.load(Ordering::SeqCst)),
    );
    let now = room.now.clone();
    AkraWorkHost::new(
        store,
        throws,
        look,
        Box::new(|workspace| {
            Ok((
                REPO.into(),
                WorkRepository {
                    id: "repo-sample-1".into(),
                    workspace: workspace.into(),
                    base_branch: "dev".into(),
                },
            ))
        }),
        Box::new(move || now.load(Ordering::SeqCst)),
        None,
    )
}
async fn observed_host(home: &Home) -> Arc<AkraWorkHost> {
    let room = Arc::new(FakeRoom {
        now: Arc::new(AtomicI64::new(START)),
        messages: Mutex::default(),
        sends: AtomicUsize::new(0),
    });
    let owner = host(home, room.clone());
    let thrown = owner
        .clone()
        .request(
            DOTS_THROW_METHOD.into(),
            json!({"id":"w-42","workspace":"fake-workspace","task":"sample build"}),
        )
        .await
        .unwrap();
    assert_eq!(
        thrown["attempt"]["throw"]["messages"][0]["sent"]["messageId"],
        "sent-1"
    );
    room.now.store(START + 2 * 60_000, Ordering::SeqCst);
    room.messages.lock().unwrap().push(DotMessage {
        id: "reply-42".into(),
        created_at: provider_time(START + 2 * 60_000),
        author: "dot".into(),
        from_dot: true,
        text: "#42".into(),
        reply_to: Some("sent-1".into()),
        thread_attachments: vec![],
        sender_id: "member".into(),
        request_id: None,
    });
    let observed = owner
        .request(DOTS_LOOK_METHOD.into(), json!({"id":"w-42"}))
        .await
        .unwrap();
    assert_eq!(observed["receipts"][0]["line"], "PR #42, CI 통과");
    assert_eq!(room.sends.load(Ordering::SeqCst), 1);
    // Reopen the real ledger: the CLI must see the durable receipt, not a static reply fixture.
    host(home, room)
}

#[tokio::test]
async fn real_dots_cli_displays_the_observed_pr_ci_receipt() {
    let home = Home(std::env::temp_dir().join(format!("ad-{:x}", rand::random::<u64>())));
    std::fs::create_dir(&home.0).unwrap();
    std::fs::create_dir(home.0.join("run")).unwrap();
    let owner = observed_host(&home).await;
    let address = tokio::process::Command::new(env!("CARGO_BIN_EXE_akra-gateway"))
        .env("AKRA_HOME", &home.0)
        .env_remove("AKRA_GATEWAY_ENDPOINT")
        .arg("--print-endpoint")
        .output()
        .await
        .unwrap();
    assert!(address.status.success(), "{address:?}");
    let name = String::from_utf8(address.stdout).unwrap();
    #[cfg(unix)]
    let listener = tokio::net::UnixListener::bind(name.trim()).unwrap();
    #[cfg(windows)]
    let listener = tokio::net::windows::named_pipe::ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(name.trim())
        .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_akra"));
    command
        .env("AKRA_HOME", &home.0)
        .env_remove("AKRA_GATEWAY_ENDPOINT")
        .env("AKRA_GATEWAY_BIN", home.0.join("no-external-gateway"))
        .args(["dots", "throws"])
        .stdin(Stdio::null());
    let cli = tokio::task::spawn_blocking(move || command.output().unwrap());
    tokio::time::timeout(Duration::from_secs(15), async {
        #[cfg(unix)]
        let connection = listener.accept().await.unwrap().0;
        #[cfg(windows)]
        let connection = {
            listener.connect().await.unwrap();
            listener
        };
        let mut socket = tokio_tungstenite::accept_async(connection).await.unwrap();
        let frame = socket.next().await.unwrap().unwrap();
        let rpc: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        assert_eq!(rpc["method"], "akra/dots/throws");
        assert_eq!(rpc["params"], json!({}));
        let records = owner
            .request(DOTS_THROWS_METHOD.into(), rpc["params"].clone())
            .await
            .unwrap();
        socket
            .send(Message::text(
                json!({"jsonrpc":"2.0", "id":rpc["id"], "result":records}).to_string(),
            ))
            .await
            .unwrap();
        let output = cli.await.unwrap();
        assert!(output.status.success(), "{output:?}");
        let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(answer["throws"][0]["delivery"], "sent");
        assert_eq!(
            answer["throws"][0]["receipts"][0]["line"],
            "PR #42, CI 통과"
        );
        assert_eq!(
            answer["throws"][0]["receipts"][0]["target"]["pull"]["number"],
            42
        );
    })
    .await
    .expect("the isolated fake Gateway should answer the CLI");
}
