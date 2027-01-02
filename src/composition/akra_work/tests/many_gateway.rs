//! 숨긴 Desktop이 별도 프로세스로 여는 Gateway이다. 시험 실행 파일에만 들어간다.
//! 실제 저장소 확인·SQLite·순환과 그 끝의 외부 포트 사이에서 요청과 응답을 파일로 잇는다.
use std::fs;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::ensure;
use serde::Deserialize;

use super::*;
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotRequest;
use crate::application::port::outbound::akra_work_code_port::{
    AkraWorkCodePort, CodeFile, LocatedFile, PinnedFile,
};

static WORLD: OnceLock<Arc<WorldPorts>> = OnceLock::new();
const WAIT: Duration = Duration::from_secs(45);

struct WorldPorts {
    directory: PathBuf,
    next: AtomicUsize,
}

fn isolated_root() -> Result<PathBuf> {
    let root = std::env::current_dir()?.canonicalize()?;
    let folder = root.file_name().and_then(|s| s.to_str()).unwrap_or("");
    ensure!(
        folder.starts_with("akc.") && folder.len() == 10,
        "not a contextWorld"
    );
    for (key, folder) in [
        ("AKRA_HOME", "akra"),
        ("CODEX_HOME", "codex"),
        ("HOME", "home"),
        ("CLAUDE_CONFIG_DIR", "claude"),
        (if cfg!(windows) { "TEMP" } else { "TMPDIR" }, "tmp"),
    ] {
        ensure!(
            Path::new(&std::env::var_os(key).context(key)?).canonicalize()? == root.join(folder),
            "check {key}"
        );
    }
    ensure!(std::env::var("AKRA_DOTS_CLOUD").as_deref() == Ok("1"));
    ensure!(std::env::var("HTTPS_PROXY").as_deref() == Ok("http://127.0.0.1:9"));
    for key in [
        "AKRA_CHATS_CODEX_HOME",
        "AKRA_DESKTOP_GATEWAY",
        "GH_CONFIG_DIR",
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
        "GITHUB_TOKEN",
        "GH_TOKEN",
    ] {
        ensure!(std::env::var_os(key).is_none(), "unexpected {key}");
    }
    ensure!(!root.join("codex/auth.json").try_exists()?);
    let path = std::env::var_os("PATH").context("PATH")?;
    ensure!(
        std::env::split_paths(&path)
            .next()
            .context("bin")?
            .canonicalize()?
            == root.join("bin")
    );
    ensure!(
        root.join(if cfg!(windows) {
            "bin/gh.exe"
        } else {
            "bin/gh"
        })
        .is_file()
    );
    ensure!(root.join("home/api").is_file());
    let directory = root.join("effects");
    ensure!(
        directory.canonicalize()? == directory
            && fs::read_to_string(directory.join("fixture"))? == "akra-many-projects-v1"
    );
    Ok(directory)
}

/// 1 프로세스에 이 시험 하나만 골라 실행한다. 환경 변수만으로 켜지지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "desktop/test/e2e/akra-many-projects.mjs의 격리된 임시 홈 전용"]
async fn serve() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    ensure!(
        args.iter().any(|v| v == "--exact")
            && args.iter().any(|v| v.ends_with("::many_gateway::serve"))
    );
    let directory = isolated_root()?;
    crate::install_runtime_roots()?;
    crate::configuration::reject_removed_environment_variables()?;
    let _guards = crate::init_daemon();
    ensure!(
        WORLD
            .set(Arc::new(WorldPorts {
                directory,
                next: AtomicUsize::new(0)
            }))
            .is_ok()
    );
    crate::adapter::inbound::gateway::run_with_args(vec![]).await
}

pub(in crate::composition) fn fixture_directory() -> Option<&'static Path> {
    Some(&WORLD.get()?.directory)
}

pub(in crate::composition) fn dots() -> Option<Arc<dyn DotsPort>> {
    Some(WORLD.get()?.clone())
}

pub(in crate::composition::akra_work) fn code() -> Option<Arc<dyn AkraWorkCodePort>> {
    Some(WORLD.get()?.clone())
}

impl AkraWorkCodePort for WorldPorts {
    fn paths(&self, repository: &WorkRepository) -> Result<Vec<String>> {
        GitAkraWorkCodeAdapter.paths(repository)
    }

    fn read(&self, repository: &WorkRepository, paths: &[String]) -> Result<Vec<CodeFile>> {
        GitAkraWorkCodeAdapter.read(repository, paths)
    }

    fn read_at(&self, workspace: &str, revision: &str, path: &str) -> Result<Option<PinnedFile>> {
        GitAkraWorkCodeAdapter.read_at(workspace, revision, path)
    }

    fn watch_file(
        &self,
        workspace: &str,
        previous_commit: &str,
        previous_path: &str,
    ) -> Result<Option<LocatedFile>> {
        GitAkraWorkCodeAdapter.watch_file(workspace, previous_commit, previous_path)
    }

    fn remote_dev_head(&self, repository: &WorkRepository) -> Result<String> {
        // The JS fake provider verifies the exact repository ID, workspace and
        // branch, then reads the synthetic remote's development branch rather
        // than the (possibly stale) local tracking ref. No network or auth.
        let head: String = serde_json::from_value(
            self.call("github.remoteHead", json!({"repository": repository}))?,
        )?;
        ensure!(
            crate::domain::git_graph::is_git_commit_id(&head),
            "invalid fixture remote HEAD"
        );
        Ok(head)
    }
}

pub(in crate::composition::akra_work) fn connections(home: &Path) -> Option<WorkConnections> {
    let ports = WORLD.get()?.clone();
    let reader = ports.clone();
    Some((
        Arc::new(|| Some(ACCOUNT.into())),
        PullConnections {
            reader: Box::new(move |work| {
                let repo = work.repository.clone().context("missing repository")?;
                Ok(Arc::new(Pulls {
                    ports: reader.clone(),
                    repo,
                }))
            }),
            kernel: ports.clone(),
            cycle: cycle_enabled(home).then(|| ports.clone() as Arc<dyn AkraWorkBotPort>),
        },
        ports,
    ))
}

impl WorldPorts {
    fn call(&self, method: &str, input: Value) -> Result<Value> {
        self.wait(method, input, WAIT, &AtomicBool::new(false))
    }

    // 여러 봇이 동시에 기다려도 응답이 섞이지 않는다. 재시작할 때 남은 파일을 덮어쓰지 않는다.
    fn wait(
        &self,
        method: &str,
        input: Value,
        timeout: Duration,
        canceled: &AtomicBool,
    ) -> Result<Value> {
        ensure!(!canceled.load(Ordering::Acquire), "canceled {method}");
        let start = Instant::now();
        let id = loop {
            let n = self.next.fetch_add(1, Ordering::Relaxed);
            let id = format!("{}-{n}", std::process::id());
            if !self.directory.join(format!("{id}.request")).try_exists()? {
                break id;
            }
        };
        let file = |kind: &str| self.directory.join(format!("{id}.{kind}"));
        let data = json!({"method":method,"input":input});
        fs::write(file("tmp"), serde_json::to_vec(&data)?)?;
        fs::rename(file("tmp"), file("request"))?;
        let response = file("response");
        loop {
            ensure!(!canceled.load(Ordering::Acquire), "canceled {method}");
            ensure!(
                start.elapsed() < timeout.min(WAIT),
                "timed out {method}: {id}"
            );
            match fs::read(&response) {
                Ok(bytes) => {
                    let answer: Value = serde_json::from_slice(&bytes)?;
                    ensure!(
                        answer.get("id") == Some(&Value::String(id.clone())),
                        "wrong response for {id}"
                    );
                    if let Some(error) = answer.get("error") {
                        bail!("{method}: {error}");
                    }
                    return answer.get("result").cloned().context("missing result");
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl AkraWorkBotPort for WorldPorts {
    fn read(
        &self,
        request: AkraWorkBotRequest<'_>,
        cancel: &AtomicBool,
        timeout: Duration,
    ) -> Result<String> {
        let data = json!({"instructions":request.instructions,"data":request.data,"schema":request.output_schema,"model":request.model});
        let result = self.wait("model", data, timeout, cancel)?;
        Ok(result.to_string())
    }
}

impl AkraWorkKernelPort for WorldPorts {
    fn hand_over(&self, r: AkraWorkHandOver<'_>) -> HandOverOutcome {
        let params = json!({"attempt":r.attempt_id,"repository":r.repository,"title":r.title,"task":r.task,
            "start":r.start_commit_sha,"seen":r.seen_projects,"granted":r.granted_projects});
        if r.cancel.load(Ordering::Acquire) {
            return HandOverOutcome::Refused {
                reason: "canceled".into(),
                message: "not handed over".into(),
            };
        }
        match self.wait("kernel.handOver", params, WAIT, r.cancel) {
            Ok(Value::Bool(true)) => HandOverOutcome::Accepted,
            _ => HandOverOutcome::Unknown {
                detail: "no confirmation".into(),
            },
        }
    }

    fn look(&self, repo: &WorkRepository, id: &str) -> Result<KernelWork> {
        let v = self.call("kernel.look", json!({"repository":repo,"attempt":id}))?;
        Ok(match v.as_str() {
            Some("waiting") => KernelWork::Waiting,
            Some("running") => KernelWork::Running,
            Some("unknown") => KernelWork::NotKnown,
            _ => KernelWork::Pull(serde_json::from_value(v)?),
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    id: String,
    created_at: String,
    text: String,
    from_dot: bool,
    reply_to: Option<String>,
    request_id: Option<String>,
}

fn messages(value: Value) -> Result<Vec<DotMessage>> {
    let rows: Vec<Message> = serde_json::from_value(value)?;
    Ok(rows
        .into_iter()
        .map(|m| DotMessage {
            id: m.id,
            created_at: m.created_at,
            from_dot: m.from_dot,
            text: m.text,
            request_id: m.request_id,
            reply_to: m.reply_to,
            sender_id: if m.from_dot { "dot-member" } else { "me" }.into(),
            author: if m.from_dot { "dot" } else { "Me" }.into(),
            thread_attachments: vec![],
        })
        .collect())
}

impl DotsPort for WorldPorts {
    fn list_dots(&self) -> Result<Vec<DotSummary>> {
        let room = self.call("dot.list", json!({}))?;
        Ok(vec![DotSummary {
            id: "dot-1".into(),
            display_name: "dot".into(),
            status: "active".into(),
            kind: "orbit".into(),
            paused: false,
            root_thread_id: None,
            messaging_room_id: Some(room.as_str().context("room")?.into()),
        }])
    }

    fn room_messages(&self, room: &str) -> Result<DotRoomMessages> {
        let rows = self.call("dot.messages", json!({"room":room}))?;
        Ok(DotRoomMessages {
            messages: messages(rows)?,
            dot_read_at: None,
            dot_member_ids: vec!["dot-member".into()],
        })
    }

    fn watch_room(&self, room: &str, listener: DotLiveListener) -> Result<Box<dyn Send>> {
        self.call("dot.watch", json!({"room":room}))?;
        let live = self.directory.join("live");
        let idle = DotLiveState::connected(room);
        let owner = Arc::new(listener);
        let weak = Arc::downgrade(&owner);
        std::thread::spawn(move || {
            let mut signal = None;
            while weak.strong_count() != 0 {
                if let Ok(next) = fs::read(&live)
                    && signal.as_ref() != Some(&next)
                    && let Some(listener) = weak.upgrade()
                {
                    listener(DotLiveState {
                        working: true,
                        ..idle.clone()
                    });
                    listener(idle.clone());
                    signal = Some(next);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        Ok(Box::new(owner))
    }

    fn send_room_request(
        &self,
        room: &str,
        text: &str,
        id: &str,
        account: &str,
    ) -> Result<DotSendReceipt> {
        ensure!(account == ACCOUNT);
        let v = self.call(
            "dot.send",
            json!({"room":room,"text":text,"requestId":id,"account":account}),
        )?;
        Ok(DotSendReceipt {
            message_id: v["id"].as_str().context("message id")?.into(),
            request_id_echoed: v["requestId"] == id,
            created_at: v["createdAt"].as_str().map(String::from),
        })
    }

    fn room_messages_after(&self, room: &str, after: &str) -> Result<DotMessagePage> {
        let rows = self.call("dot.after", json!({"room":room,"after":after}))?;
        Ok(DotMessagePage {
            messages: messages(rows)?,
            next_after: None,
            dot_member_ids: vec!["dot-member".into()],
        })
    }
    fn send_room_message(&self, room: &str, text: &str) -> Result<()> {
        self.call("dot.message", json!({"room":room,"text":text}))?;
        bail!("unexpected message")
    }
    fn activity_topics(&self, dot: &str, cursor: Option<&str>) -> Result<DotActivityTopicPage> {
        self.call("dot.topics", json!({"dot":dot,"cursor":cursor}))?;
        bail!("unexpected activity")
    }
    fn activity_items(&self, dot: &str, topic: &str) -> Result<Vec<DotActivityItem>> {
        self.call("dot.items", json!({"dot":dot,"topic":topic}))?;
        bail!("unexpected items")
    }
}

struct Pulls {
    ports: Arc<WorldPorts>,
    repo: WorkRepository,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    repository_id: String,
    number: u64,
    url: String,
    base_branch: String,
    head_branch: String,
    head_sha: String,
    opened_at: DateTime<chrono::Utc>,
    base_sha: String,
    merge_sha: Option<String>,
    body: String,
    path: String,
    patch: String,
    passed: bool,
}

impl Pull {
    fn observation(self) -> GithubPullRequestObservation {
        let head = GithubCommitSha::new(self.head_sha);
        let merge_sha = self.merge_sha.map(GithubCommitSha::new);
        let state = if merge_sha.is_some() {
            GithubPrMergeState::Merged
        } else {
            GithubPrMergeState::Open
        };
        let checks = GithubRequiredChecks {
            sha: merge_sha.clone().unwrap_or_else(|| head.clone()),
            checks: vec![GithubRequiredCheck {
                name: "CI".into(),
                status: if self.passed {
                    GithubRequiredCheckStatus::Passed
                } else {
                    GithubRequiredCheckStatus::Pending
                },
            }],
        };
        GithubPullRequestObservation {
            pull_request: GithubPullRequest {
                head_repository_id: Some(self.repository_id.clone()),
                repository_id: self.repository_id,
                number: self.number,
                url: self.url,
                base_branch: self.base_branch,
                head_branch: self.head_branch,
                head_sha: head,
                opened_at: self.opened_at,
            },
            state,
            merge_sha,
            body: Some(self.body),
            draft: Some(false),
            mergeable_state: "clean".into(),
            base_sha: Some(GithubCommitSha::new(self.base_sha)),
            can_push: Some(true),
            test_merge: None,
            changed_files: Ok(vec![GithubChangedFile {
                path: self.path,
                previous_path: None,
                patch: Some(self.patch),
            }]),
            required_checks: Ok(checks),
        }
    }
}

type PullResult<T> = Result<T, GithubPrValidationError>;
impl Pulls {
    fn ask<T: serde::de::DeserializeOwned>(&self, method: &str, query: Value) -> PullResult<T> {
        let data = json!({"repository":self.repo,"query":query});
        self.ports
            .call(method, data)
            .and_then(|v| serde_json::from_value(v).map_err(Into::into))
            .map_err(|e| GithubPrValidationError::retryable(e.to_string()))
    }
}

impl GithubPullRequestPort for Pulls {
    fn find_opened_since(
        &self,
        repository: &str,
        since: DateTime<chrono::Utc>,
    ) -> PullResult<GithubPullRequestListing> {
        let rows: Vec<Pull> = self.ask("github.list", json!({"name":repository,"since":since}))?;
        let opened = rows
            .into_iter()
            .filter(|p| p.opened_at >= since)
            .map(Pull::observation)
            .map(|p| GithubListedPullRequest {
                pull_request: p.pull_request,
                state: p.state,
            })
            .collect();
        Ok(GithubPullRequestListing::Complete(opened))
    }
    fn read(&self, target: &GithubPullRequestTarget) -> PullResult<GithubPullRequestObservation> {
        let p: Pull = self.ask(
            "github.read",
            json!({"name":target.repository,"number":target.number}),
        )?;
        Ok(p.observation())
    }
    fn merge_exact_repair_if(
        &self,
        r: &crate::application::port::outbound::github_pull_request_port::GithubExactRepairMergeRequest,
        allowed: &dyn Fn() -> bool,
    ) -> PullResult<GithubPullRequestMergeOutcome> {
        if !allowed() {
            return Ok(GithubPullRequestMergeOutcome::BlockedByRules);
        }
        let query = json!({"name":r.target.repository,"number":r.target.number,
            "head":r.head_sha.as_str(),"baseBranch":r.base_branch,
            "base":[r.repository_id,r.base_sha.as_str()],"method":format!("{:?}",r.method)});
        // A timeout after sending can mean the isolated provider already
        // integrated the commit, so do not classify it as definitely unsent.
        Ok(match self.ask::<String>("github.mergeExactRepair", query) {
            Ok(result) if result == "blocked" => GithubPullRequestMergeOutcome::BlockedByRules,
            Ok(result) if result == "unsupported" => {
                GithubPullRequestMergeOutcome::AtomicBaseUnsupported
            }
            Ok(sha) if sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()) => {
                GithubPullRequestMergeOutcome::Merged {
                    merge_sha: GithubCommitSha::new(sha),
                }
            }
            _ => GithubPullRequestMergeOutcome::Unknown,
        })
    }

    fn merge(
        &self,
        r: &GithubPullRequestMergeRequest,
    ) -> PullResult<GithubPullRequestMergeOutcome> {
        let query = json!({"name":r.target.repository,"number":r.target.number,
            "head":r.expected_head_sha.as_str(),"baseBranch":r.expected_base_branch,
            "base":r.expected_base.as_ref().map(|(id,sha)|(id,sha.as_str())),"method":format!("{:?}",r.method)});
        Ok(match self.ask::<String>("github.merge", query) {
            Ok(sha) if sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()) => {
                GithubPullRequestMergeOutcome::Merged {
                    merge_sha: GithubCommitSha::new(sha),
                }
            }
            _ => GithubPullRequestMergeOutcome::Unknown,
        })
    }
}

#[test]
fn requests_wait_independently_and_a_restart_cannot_receive_an_earlier_response() -> Result<()> {
    let name = format!("akra-many-{:032x}", rand::random::<u128>());
    let dir = Home(crate::test_utils::platform_safe_temp_dir().join(name));
    fs::create_dir(&dir.0)?;
    let ports = Arc::new(WorldPorts {
        directory: dir.0.clone(),
        next: AtomicUsize::new(0),
    });
    let file = |n: usize, kind: &str| dir.0.join(format!("{}-{n}.{kind}", std::process::id()));
    fs::write(file(0, "request"), "old")?;
    fs::write(file(0, "response"), r#"{"result":"stale"}"#)?;
    let call = |method: &'static str| {
        let own = ports.clone();
        std::thread::spawn(move || own.call(method, json!({"id":method})))
    };
    let a = call("first");
    let b = call("second");
    let started = Instant::now();
    for n in [2, 1] {
        while !file(n, "request").try_exists()? {
            ensure!(started.elapsed() < Duration::from_secs(5), "missing {n}");
            std::thread::sleep(Duration::from_millis(10));
        }
        let request: Value = serde_json::from_slice(&fs::read(file(n, "request"))?)?;
        assert_eq!(request["input"]["id"], request["method"]);
        fs::write(
            file(n, "part"),
            json!({"id":format!("{}-{n}",std::process::id()),"result":request["method"]})
                .to_string(),
        )?;
        fs::rename(file(n, "part"), file(n, "response"))?;
    }
    assert_eq!(a.join().unwrap()?, "first");
    assert_eq!(b.join().unwrap()?, "second");
    assert_eq!(fs::read_to_string(file(0, "request"))?, "old");
    assert!(
        ports
            .wait("stopped", Value::Null, WAIT, &AtomicBool::new(true))
            .is_err()
    );
    assert!(!file(3, "request").try_exists()?);
    let canceled = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| ports.wait("waiting", Value::Null, WAIT, &canceled));
        while !file(3, "request").exists() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        canceled.store(true, Ordering::Release);
        assert!(
            waiting
                .join()
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("canceled")
        );
    });
    assert!(file(3, "request").try_exists()?);
    let late = json!({"id":format!("{}-3",std::process::id()),"result":"late"});
    fs::write(file(3, "response"), late.to_string())?;
    fs::write(file(4, "response"), late.to_string())?;
    assert!(
        ports
            .call("later", Value::Null)
            .unwrap_err()
            .to_string()
            .contains("wrong response")
    );
    Ok(())
}

#[test]
fn a_dot_reply_keeps_its_target_and_a_sent_message_keeps_its_request_id() -> Result<()> {
    let at = chrono::Utc::now().to_rfc3339();
    let rows = messages(json!([
        {"id":"first","createdAt":at,"text":"one","fromDot":false,"requestId":"req-1"},
        {"id":"reply","createdAt":at,"text":"two","fromDot":true,"replyTo":"first"}
    ]))?;
    assert_eq!(rows[0].request_id.as_deref(), Some("req-1"));
    assert_eq!(rows[1].reply_to.as_deref(), Some("first"));
    assert_eq!(rows[1].sender_id, "dot-member");
    Ok(())
}

#[test]
fn the_fixture_process_rejects_a_separate_chat_home_before_startup() -> Result<()> {
    let name = format!("akra-many-{:032x}", rand::random::<u128>());
    let base = Home(crate::test_utils::platform_safe_temp_dir().join(name));
    let root = base.0.join("akc.sample");
    let mut child = std::process::Command::new(std::env::current_exe()?);
    child.env_clear().current_dir(&root);
    if let Some(os) = std::env::var_os("SystemRoot") {
        child.env("SystemRoot", os);
    }
    for (key, folder) in [
        ("AKRA_HOME", "akra"),
        ("CODEX_HOME", "codex"),
        ("HOME", "home"),
        ("CLAUDE_CONFIG_DIR", "claude"),
        ("TMPDIR", "tmp"),
        ("TEMP", "tmp"),
    ] {
        fs::create_dir_all(root.join(folder))?;
        child.env(key, root.join(folder));
    }
    let result = child
        .args([
            "--ignored",
            "--exact",
            "composition::akra_work::tests::many_gateway::serve",
            "--nocapture",
        ])
        .env("AKRA_DOTS_CLOUD", "1")
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("AKRA_CHATS_CODEX_HOME", base.0.join("outside"))
        .output()?;
    assert!(!result.status.success());
    let log = String::from_utf8_lossy(&result.stderr).to_string()
        + &String::from_utf8_lossy(&result.stdout);
    assert!(log.contains("unexpected AKRA_CHATS_CODEX_HOME"), "{log}");
    assert!(!log.contains("akra-gateway listening"));
    Ok(())
}
