//! 요청에서 SQLite 장부와 엔진 설정까지 이은 시험이다. dot 과 시계와 GitHub 저장소만 가짜이다: 실제 계정에는 보내지 않는다.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};

use anyhow::bail;
use chrono::DateTime;
use serde_json::{Value, json};

use super::*;
use crate::adapter::outbound::db::engine_settings::SqliteEngineSettingsStore;
use crate::application::port::inbound::akra_work_host_port::{
    AkraWorkRequestError, DOTS_LOOK_METHOD, DOTS_THROW_METHOD, DOTS_THROWS_METHOD,
    EngineSettingsHostPort, ThrowRecord, ThrowsResponse, UpdateEnginesRequest,
};
use crate::application::port::outbound::akra_work_kernel_port::{
    AkraWorkHandOver, HandOverOutcome, KernelWork,
};
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStorePort, EngineModelCatalogPort,
};
use crate::application::port::outbound::dots_port::{
    DotActivityItem, DotActivityTopicPage, DotLiveListener, DotLiveState, DotMessage,
    DotMessagePage, DotRoomMessages, DotSendReceipt, DotSummary,
};
use crate::application::port::outbound::github_pr_validation_port::{
    GithubPrMergeState, GithubPrValidationError,
};
use crate::application::port::outbound::github_pull_request_port::*;
use crate::application::service::engine_settings::EngineSettingsService;
use crate::configuration::{ConfigPaths, ConfigurationService};
use crate::domain::akra_work::attempt::{AttemptState, PullRef, ReceiptResult};
use crate::domain::akra_work::engine::{Engine, ModelChoice};
use crate::domain::github_review::{GithubCommitSha, GithubPullRequestTarget};

const START: i64 = 1_798_506_000_000;
const MINUTE: i64 = 60_000;
const ACCOUNT: &str = "sample-account-digest";

#[derive(Clone, Copy, PartialEq)]
enum OnSend {
    Answer,
    /// 메시지는 방에 갔고 답을 잃었다.
    LoseAnswer,
    /// 가지 않았고 답도 없다.
    LoseMessage,
    /// 메시지가 간 뒤에 이 프로세스가 멈췄다.
    Crash,
}

struct FakeDots {
    clock: Arc<AtomicI64>,
    on_send: Mutex<OnSend>,
    room: Mutex<Vec<DotMessage>>,
    /// 보내 본 `request_id` 이다.
    sends: Mutex<Vec<String>>,
    room_down: AtomicBool,
    listener: Mutex<Option<std::sync::Weak<DotLiveListener>>>,
}

impl FakeDots {
    fn sends(&self) -> usize {
        self.sends.lock().unwrap().len()
    }

    fn on_send(&self, next: OnSend) {
        *self.on_send.lock().unwrap() = next;
    }
}

impl DotsPort for FakeDots {
    fn list_dots(&self) -> Result<Vec<DotSummary>> {
        Ok(vec![DotSummary {
            id: "dot-1".into(),
            display_name: "dot".into(),
            status: "active".into(),
            kind: "orbit".into(),
            paused: false,
            root_thread_id: None,
            messaging_room_id: Some("room-1".into()),
        }])
    }

    fn room_messages(&self, _: &str) -> Result<DotRoomMessages> {
        if self.room_down.load(Ordering::SeqCst) {
            bail!("the room cannot be read");
        }
        Ok(DotRoomMessages {
            messages: self.room.lock().unwrap().clone(),
            dot_read_at: None,
            dot_member_ids: vec!["dot-member".into()],
        })
    }

    fn watch_room(&self, _: &str, listener: DotLiveListener) -> Result<Box<dyn Send>> {
        let listener = Arc::new(listener);
        *self.listener.lock().unwrap() = Some(Arc::downgrade(&listener));
        Ok(Box::new(listener))
    }

    fn send_room_message(&self, _: &str, _: &str) -> Result<()> {
        bail!("not used")
    }

    fn send_room_request(
        &self,
        _: &str,
        text: &str,
        request_id: &str,
        account: &str,
    ) -> Result<DotSendReceipt> {
        assert_eq!(account, ACCOUNT);
        let on_send = *self.on_send.lock().unwrap();
        let created_at = DateTime::from_timestamp_millis(self.clock.load(Ordering::SeqCst))
            .unwrap()
            .to_rfc3339();
        // 시험은 보낸 수를 보자마자 시계를 옮기고 방을 읽는다. 그래서 시계를 읽고 방을 잡은 뒤에 센다.
        let mut room = self.room.lock().unwrap();
        self.sends.lock().unwrap().push(request_id.to_owned());
        if on_send == OnSend::LoseMessage {
            bail!("the answer is lost");
        }
        let id = format!("msg-{}", room.len() + 1);
        room.push(DotMessage {
            id: id.clone(),
            created_at: created_at.clone(),
            author: "Me".into(),
            from_dot: false,
            text: text.into(),
            reply_to: None,
            thread_attachments: Vec::new(),
            sender_id: "me".into(),
            request_id: Some(request_id.to_owned()),
        });
        drop(room);
        match on_send {
            OnSend::Crash => panic!("the process stops after the message is sent"),
            OnSend::LoseAnswer => bail!("the answer is lost"),
            OnSend::Answer | OnSend::LoseMessage => Ok(DotSendReceipt {
                message_id: id,
                request_id_echoed: true,
                created_at: Some(created_at),
            }),
        }
    }

    fn room_messages_after(&self, room_id: &str, after: &str) -> Result<DotMessagePage> {
        let messages = self.room_messages(room_id)?.messages;
        let known = messages.iter().position(|message| message.id == after);
        Ok(DotMessagePage {
            messages: messages[known.unwrap() + 1..].to_vec(),
            next_after: None,
            dot_member_ids: vec!["dot-member".into()],
        })
    }

    fn activity_topics(&self, _: &str, _: Option<&str>) -> Result<DotActivityTopicPage> {
        bail!("not used")
    }

    fn activity_items(&self, _: &str, _: &str) -> Result<Vec<DotActivityItem>> {
        bail!("not used")
    }
}

/// 고른 모델은 이 시험의 일이 아니다.
struct AnyModel;

impl EngineModelCatalogPort for AnyModel {
    fn supports(&self, _: &ModelChoice) -> Result<bool> {
        Ok(true)
    }
}

#[derive(Default)]
struct FakeKernel {
    /// 받은 것마다 시도의 id 이다.
    jobs: Mutex<Vec<String>>,
    /// 지금 아는 시도 하나이다.
    known: Mutex<Option<String>>,
    /// 그 시도가 연 PR 이다. 없으면 도는 중이다.
    pull: Mutex<Option<PullRef>>,
}

impl AkraWorkKernelPort for FakeKernel {
    fn hand_over(&self, request: AkraWorkHandOver<'_>) -> HandOverOutcome {
        self.jobs.lock().unwrap().push(request.attempt_id.into());
        *self.known.lock().unwrap() = Some(request.attempt_id.into());
        HandOverOutcome::Accepted
    }
    fn look(&self, _: &WorkRepository, id: &str) -> Result<KernelWork> {
        if self.known.lock().unwrap().as_deref() != Some(id) {
            return Ok(KernelWork::NotKnown);
        }
        let pull = self.pull.lock().unwrap().clone();
        Ok(pull.map_or(KernelWork::Running, KernelWork::Pull))
    }
}

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

mod context;
mod conversation;
mod cycle;
mod listen;
pub(super) mod many_gateway;
mod plan;
mod watch_identity;
mod watch_recurrence;
use cycle::FakeReviewBot;

pub(crate) struct World {
    clock: Arc<AtomicI64>,
    dots: Arc<FakeDots>,
    settings: Arc<SqliteEngineSettingsStore>,
    github: Arc<FakeGithub>,
    repository_down: Arc<AtomicBool>,
    github_down: Arc<AtomicBool>,
    repository_changed: Arc<AtomicBool>,
    branch_changed: Arc<AtomicBool>,
    workspace_changed: Arc<AtomicBool>,
    account_changed: Arc<AtomicBool>,
    repository_reads: Arc<AtomicUsize>,
    bot: Arc<FakeReviewBot>,
    kernel: Arc<FakeKernel>,
    cycle_on: bool,
    context: Option<Arc<ProjectContext>>,
    host: Option<Arc<AkraWorkHost>>,
    home: Home,
}

impl World {
    pub(crate) fn new() -> Self {
        let name = format!("akra-work-host-{:032x}", rand::random::<u128>());
        let home = Home(crate::test_utils::platform_safe_temp_dir().join(name));
        // 진짜 Akra 홈처럼 이미 있고, 장부만의 폴더가 아니다.
        std::fs::create_dir(&home.0).unwrap();
        let clock = Arc::new(AtomicI64::new(START));
        let mut world = Self {
            dots: Arc::new(FakeDots {
                clock: clock.clone(),
                on_send: Mutex::new(OnSend::Answer),
                room: Mutex::default(),
                sends: Mutex::default(),
                room_down: AtomicBool::new(false),
                listener: Mutex::default(),
            }),
            clock,
            github: Arc::new(FakeGithub::default()),
            settings: Arc::new(SqliteEngineSettingsStore::new(work_directory(&home.0))),
            repository_down: Arc::default(),
            github_down: Arc::default(),
            repository_changed: Arc::default(),
            branch_changed: Arc::default(),
            workspace_changed: Arc::default(),
            account_changed: Arc::default(),
            repository_reads: Arc::default(),
            bot: Arc::default(),
            kernel: Arc::default(),
            cycle_on: false,
            context: None,
            host: None,
            home,
        };
        world.turn_dot(true);
        world.restart();
        world
    }

    /// 사람이 설정 창에서 dot 을 켜거나 끈다. 설정의 호스트와 던지기는 저장소 하나를 함께 쓴다.
    fn turn_dot(&self, on: bool) {
        let models = Arc::new(AnyModel);
        EngineSettingsService::new(self.settings.clone(), models, Some(self.dots.clone()))
            .update(UpdateEnginesRequest {
                on: if on { vec![Engine::Dot] } else { Vec::new() },
                dot_id: Some("dot-1".into()),
                plan: None,
                stages: Default::default(),
                expected: None,
            })
            .unwrap();
    }

    /// Gateway 를 끄고, 하던 일이 끝날 때까지 기다린다. 기다리지 않으면 앞의 것과 다음 것이 함께 장부를 쓴다.
    async fn stop(&mut self) {
        let old = Arc::downgrade(&self.host.take().unwrap());
        while old.strong_count() > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    /// Gateway 가 다시 켜졌다. 장부의 파일과 방만 남는다.
    pub(crate) fn restart(&mut self) {
        self.host = None;
        self.dots.on_send(OnSend::Answer);
        self.dots.room_down.store(false, Ordering::SeqCst);
        let (clock, repository_down) = (self.clock.clone(), self.repository_down.clone());
        let repository_changed = self.repository_changed.clone();
        let branch_changed = self.branch_changed.clone();
        let workspace_changed = self.workspace_changed.clone();
        let account_changed = self.account_changed.clone();
        let repository_reads = self.repository_reads.clone();
        let host = open_host(
            &self.home.0,
            self.dots.clone(),
            self.settings.clone(),
            Arc::new(move || {
                Some(
                    if account_changed.load(Ordering::SeqCst) {
                        "other-account"
                    } else {
                        ACCOUNT
                    }
                    .to_owned(),
                )
            }),
            PullConnections {
                reader: {
                    let (github, down) = (self.github.clone(), self.github_down.clone());
                    Box::new(move |_| {
                        anyhow::ensure!(!down.load(Ordering::SeqCst), "no credentials");
                        Ok(github.clone())
                    })
                },
                cycle: self
                    .cycle_on
                    .then(|| self.bot.clone() as Arc<dyn AkraWorkBotPort>),
                kernel: self.kernel.clone(),
            },
            Box::new(move |workspace| {
                repository_reads.fetch_add(1, Ordering::SeqCst);
                match workspace {
                    "/work/not-git" => return Err(RepositoryIssue::NotGit.into()),
                    "/work/no-remote" => return Err(RepositoryIssue::NotGitHub.into()),
                    "/work/no-base" => return Err(RepositoryIssue::BranchUnreadable.into()),
                    #[cfg(unix)]
                    "/work/gh-process" => {
                        return listen::read_fixture_repository(
                            workspace,
                            repository_down.load(Ordering::SeqCst),
                        );
                    }
                    _ => {}
                }
                if workspace == "/work/login-needed" {
                    return Err(repository_issue(
                        anyhow::Error::new(GithubApiAccessError::LoginRequired)
                            .context("private-provider-detail"),
                    )
                    .into());
                }
                if workspace == "/work/cli-missing" {
                    return Err(
                        repository_issue(GithubApiAccessError::CliUnavailable.into()).into(),
                    );
                }
                if repository_down.load(Ordering::SeqCst) {
                    bail!("akra_repository_unreadable");
                }
                let repository = WorkRepository {
                    id: if repository_changed.load(Ordering::SeqCst) {
                        "other-id"
                    } else {
                        "repo-sample-1"
                    }
                    .into(),
                    workspace: if workspace_changed.load(Ordering::SeqCst) {
                        "/other/workspace"
                    } else {
                        workspace
                    }
                    .into(),
                    base_branch: if branch_changed.load(Ordering::SeqCst) {
                        "release"
                    } else {
                        "develop"
                    }
                    .into(),
                };
                Ok(("sample/booking".to_owned(), repository))
            }),
            Arc::new(move || clock.load(Ordering::SeqCst)),
            self.context.clone(),
            many_projects_enabled(&self.home.0, self.context.as_deref()).unwrap(),
        );
        self.host = Some(host.unwrap());
    }

    pub(crate) fn host(&self) -> Arc<AkraWorkHost> {
        self.host.clone().unwrap()
    }

    async fn throw(&self, id: &str) -> Result<ThrowRecord, String> {
        let params = json!({"id": id, "workspace": "/work/sample-booking",
            "task": "목록에 쪽 나누기를 더한다\n한 쪽은 20개이다."});
        ask(self.host(), DOTS_THROW_METHOD, params).await
    }

    async fn throws(&self) -> Vec<ThrowRecord> {
        let answer: Result<ThrowsResponse, String> =
            ask(self.host(), DOTS_THROWS_METHOD, json!({})).await;
        answer.unwrap().throws
    }
}

async fn ask<T: serde::de::DeserializeOwned>(
    host: Arc<AkraWorkHost>,
    method: &str,
    params: Value,
) -> Result<T, String> {
    match host.request(method.to_owned(), params).await {
        Ok(answer) => Ok(serde_json::from_value(answer).unwrap()),
        Err(
            AkraWorkRequestError::Refused(reason) | AkraWorkRequestError::InvalidParams(reason),
        ) => Err(reason),
        Err(AkraWorkRequestError::Unsupported) => Err("unsupported".into()),
    }
}

/// 보냈다고 확인한 메시지이다. 없으면 보냈는지 모른다.
fn sent(record: &ThrowRecord) -> Option<&str> {
    let message = &record.attempt.throw.as_ref().unwrap().messages[0];
    message.sent.as_ref().map(|sent| sent.message_id.as_str())
}

#[tokio::test]
async fn a_throw_is_sent_once_and_kept_in_the_ledger() {
    let world = World::new();
    let thrown = world.throw("w-1").await.unwrap();
    assert_eq!(sent(&thrown), Some("msg-1"));
    assert_eq!(thrown.attempt.work_id, "w-1");

    let text = world.dots.room.lock().unwrap()[0].text.clone();
    assert!(text.contains("sample/booking") && text.contains("develop"));
    assert_eq!(text.matches("목록에 쪽 나누기를 더한다").count(), 1);

    // 같은 id 는 다시 던지지 않고 있는 기록을 준다. 함께 와도 같다.
    world.clock.fetch_add(MINUTE, Ordering::SeqCst);
    assert_eq!(world.throw("w-1").await.unwrap(), thrown);
    let (left, right) = tokio::join!(world.throw("w-2"), world.throw("w-2"));
    assert_eq!(left.unwrap(), right.unwrap());
    assert_eq!(world.dots.sends(), 2);
    assert_eq!(world.throws().await.len(), 2);
}

#[tokio::test]
async fn a_lost_answer_is_found_in_the_room() {
    let world = World::new();
    world.dots.on_send(OnSend::LoseAnswer);
    world.dots.room_down.store(true, Ordering::SeqCst);
    let unknown = world.throw("w-1").await.unwrap();
    assert_eq!(sent(&unknown), None);
    // 방을 읽지 못하는 동안에도 있는 기록으로 답한다: 보냈을 수 있으므로 거절이 아니다.
    assert_eq!(world.throw("w-1").await.unwrap(), unknown);

    world.dots.room_down.store(false, Ordering::SeqCst);
    let found = world.throw("w-1").await.unwrap();
    assert_eq!(sent(&found), Some("msg-1"));
    assert_eq!(found.attempt.state, AttemptState::Thrown);
    assert_eq!(world.throws().await, vec![found]);
    assert_eq!(world.dots.sends(), 1);
}

#[tokio::test]
async fn a_message_that_is_not_in_the_room_is_never_sent_again() {
    let mut world = World::new();
    world.dots.on_send(OnSend::LoseMessage);
    assert_eq!(sent(&world.throw("w-1").await.unwrap()), None);
    world.restart();
    world.host().settle_unknown().unwrap();
    world.clock.fetch_add(MINUTE, Ordering::SeqCst);
    assert_eq!(sent(&world.throw("w-1").await.unwrap()), None);
    assert_eq!(world.dots.sends(), 1);
}

#[tokio::test]
async fn a_restart_reads_the_room_and_sends_nothing() {
    let mut world = World::new();
    world.dots.on_send(OnSend::Crash);
    world.dots.room_down.store(true, Ordering::SeqCst);
    // 보낸 뒤에 멈춘 요청은 거절이 아니다. 적은 기록을 주고, 보냈는지 모른다고 한다.
    assert_eq!(sent(&world.throw("w-1").await.unwrap()), None);

    world.restart();
    assert_eq!(sent(&world.throws().await[0]), None);
    world.host().settle_unknown().unwrap();
    assert_eq!(sent(&world.throws().await[0]), Some("msg-1"));
    assert_eq!(sent(&world.throw("w-1").await.unwrap()), Some("msg-1"));
    assert_eq!(world.dots.sends(), 1);
}

#[tokio::test]
async fn nothing_is_sent_or_written_when_a_throw_is_refused() {
    let world = World::new();
    world.turn_dot(false);
    assert_eq!(world.throw("w-1").await.unwrap_err(), "dot_off");
    world.turn_dot(true);
    world.repository_down.store(true, Ordering::SeqCst);
    let refusal = world.throw("w-1").await.unwrap_err();
    assert_eq!(refusal, "akra_repository_unreadable");
    world.repository_down.store(false, Ordering::SeqCst);
    assert_eq!(world.throw("").await.unwrap_err(), "akra_work_id_invalid");
    let blank = json!({"id": "w-1", "workspace": "/work/sample-booking", "task": " \n"});
    let refusal = ask::<Value>(world.host(), DOTS_THROW_METHOD, blank).await;
    assert_eq!(refusal.unwrap_err(), "akra_task_missing");
    assert_eq!(world.dots.sends(), 0);
    assert_eq!(world.throws().await, Vec::new());

    // 거절은 id 를 쓰지 않는다. 고친 뒤에 같은 id 로 던진다.
    assert_eq!(sent(&world.throw("w-1").await.unwrap()), Some("msg-1"));
    let soon = world.throw("w-2").await.unwrap_err();
    assert_eq!(soon, "dot_too_soon");
    assert_eq!(world.throws().await.len(), 1);

    let other = ask::<Value>(world.host(), "akra/work/unknown", json!({})).await;
    assert_eq!(other.unwrap_err(), "unsupported");
}

#[tokio::test]
async fn turning_dot_off_in_the_settings_stops_the_next_throw() {
    let mut world = World::new();
    world.throw("w-1").await.unwrap();
    world.clock.fetch_add(MINUTE, Ordering::SeqCst);
    world.turn_dot(false);
    assert_eq!(world.throw("w-2").await.unwrap_err(), "dot_off");
    // 다시 켜진 Gateway 도 저장한 설정을 읽는다. 앞의 기록은 남는다.
    world.restart();
    world.clock.fetch_add(MINUTE, Ordering::SeqCst);
    assert_eq!(world.throw("w-2").await.unwrap_err(), "dot_off");
    assert_eq!(world.throws().await.len(), 1);
    assert_eq!(world.dots.sends(), 1);

    world.turn_dot(true);
    assert_eq!(sent(&world.throw("w-2").await.unwrap()), Some("msg-2"));
}

#[test]
fn a_folder_without_a_github_repository_is_refused_before_the_network() {
    let home = Home(
        crate::test_utils::platform_safe_temp_dir()
            .join(format!("akra-work-folder-{:032x}", rand::random::<u128>())),
    );
    let folder = home.0.join("folder");
    assert_eq!(
        read_repository(&home.0, folder.to_str().unwrap())
            .unwrap_err()
            .to_string(),
        "akra_workspace_not_git"
    );
    std::fs::create_dir_all(&folder).unwrap();
    let made = crate::test_utils::git_command()
        .args(["init", "--quiet"])
        .current_dir(&folder)
        .status()
        .unwrap();
    assert!(made.success());
    assert_eq!(
        read_repository(&home.0, folder.to_str().unwrap())
            .unwrap_err()
            .to_string(),
        "akra_repository_not_github"
    );
}

#[test]
fn only_a_branch_that_a_person_set_is_the_base() {
    let name = format!("akra-work-base-{:032x}", rand::random::<u128>());
    let home = Home(crate::test_utils::platform_safe_temp_dir().join(name));
    // 전체 설정은 이 사용자만의 폴더에서만 읽는다. Gateway 도 켜질 때 홈을 이렇게 만든다.
    crate::private_directory::ensure_private_directory(&home.0).unwrap();
    let project = home.0.join("project.toml");
    let chosen = |text: &str| {
        std::fs::write(&project, text).unwrap();
        let paths = ConfigPaths {
            global: home.0.join("config.toml"),
            project: Some(project.clone()),
            workspace_root: Some(home.0.clone()),
        };
        chosen_branch(ConfigurationService::resolve_with_paths(paths, &[]).unwrap())
    };
    assert_eq!(chosen("schema_version = 1\n"), None);
    let set = "schema_version = 1\n[parallel]\nintegration_branch = \"develop\"\n";
    assert_eq!(chosen(set).as_deref(), Some("develop"));
}

#[derive(Default)]
struct FakeGithub {
    pulls: Mutex<Vec<GithubPullRequestObservation>>,
    reads: std::sync::atomic::AtomicUsize,
    listings: std::sync::atomic::AtomicUsize,
    merges: Mutex<Vec<GithubPullRequestMergeRequest>>,
    allow_merge: AtomicBool,
    merge_outcome: Mutex<Option<GithubPullRequestMergeOutcome>>,
}
impl GithubPullRequestPort for FakeGithub {
    fn find_opened_since(
        &self,
        repo: &str,
        since: DateTime<chrono::Utc>,
    ) -> Result<GithubPullRequestListing, GithubPrValidationError> {
        assert_eq!(repo, "sample/booking");
        self.listings.fetch_add(1, Ordering::SeqCst);
        Ok(GithubPullRequestListing::Complete(
            self.pulls
                .lock()
                .unwrap()
                .iter()
                .filter(|pr| pr.pull_request.opened_at >= since)
                .map(|pr| GithubListedPullRequest {
                    pull_request: pr.pull_request.clone(),
                    state: pr.state.clone(),
                })
                .collect(),
        ))
    }
    fn read(
        &self,
        target: &GithubPullRequestTarget,
    ) -> Result<GithubPullRequestObservation, GithubPrValidationError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.pulls
            .lock()
            .unwrap()
            .iter()
            .find(|pr| pr.pull_request.number == target.number)
            .cloned()
            .ok_or_else(|| GithubPrValidationError::retryable("not found"))
    }
    fn merge(
        &self,
        request: &GithubPullRequestMergeRequest,
    ) -> Result<GithubPullRequestMergeOutcome, GithubPrValidationError> {
        assert!(
            self.allow_merge.load(Ordering::SeqCst),
            "a cycle that is off must not merge"
        );
        self.merges.lock().unwrap().push(request.clone());
        let outcome = self
            .merge_outcome
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| GithubPullRequestMergeOutcome::Merged {
                merge_sha: GithubCommitSha::new(format!("{:c>40}", request.target.number)),
            });
        if let GithubPullRequestMergeOutcome::Merged { merge_sha }
        | GithubPullRequestMergeOutcome::Reconciled { merge_sha }
        | GithubPullRequestMergeOutcome::AlreadyMerged { merge_sha, .. } = &outcome
        {
            let mut pulls = self.pulls.lock().unwrap();
            let pull = pulls
                .iter_mut()
                .find(|p| p.pull_request.number == request.target.number)
                .unwrap();
            pull.state = GithubPrMergeState::Merged;
            pull.merge_sha = Some(merge_sha.clone());
        }
        Ok(outcome)
    }
}
impl World {
    fn reply(&self, text: &str, reply_to: &str) {
        let mut room = self.dots.room.lock().unwrap();
        let id = format!("msg-{}", room.len() + 1);
        room.push(DotMessage {
            id,
            created_at: DateTime::from_timestamp_millis(self.clock.load(Ordering::SeqCst))
                .unwrap()
                .to_rfc3339(),
            author: "dot".into(),
            from_dot: true,
            text: text.into(),
            reply_to: Some(reply_to.into()),
            thread_attachments: vec![],
            sender_id: "dot-member".into(),
            request_id: None,
        });
    }
    fn pull(&self, number: u64) {
        let sha = GithubCommitSha::new("a".repeat(40));
        self.github
            .pulls
            .lock()
            .unwrap()
            .push(GithubPullRequestObservation {
                pull_request: GithubPullRequest {
                    repository_id: "repo-sample-1".into(),
                    number,
                    url: format!("https://github.com/sample/booking/pull/{number}"),
                    base_branch: "develop".into(),
                    head_repository_id: Some("repo-sample-1".into()),
                    head_branch: "work/42".into(),
                    head_sha: sha.clone(),
                    opened_at: DateTime::from_timestamp_millis(self.clock.load(Ordering::SeqCst))
                        .unwrap(),
                },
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
                required_checks: Ok(GithubRequiredChecks {
                    sha,
                    checks: vec![GithubRequiredCheck {
                        name: "CI".into(),
                        status: GithubRequiredCheckStatus::Passed,
                    }],
                }),
            });
    }
    fn live(&self, state: DotLiveState) {
        let listener = self
            .dots
            .listener
            .lock()
            .unwrap()
            .as_ref()
            .and_then(std::sync::Weak::upgrade);
        if let Some(listener) = listener {
            listener(state);
        }
    }
    async fn wait_for_watch(&self) {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while self
                .dots
                .listener
                .lock()
                .unwrap()
                .as_ref()
                .and_then(std::sync::Weak::upgrade)
                .is_none()
            {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
    async fn wait_for_receipts(&self, count: usize) -> ThrowRecord {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let mut throws = self.throws().await;
                if throws[0].receipts.len() >= count {
                    return throws.remove(0);
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn person_look_and_live_reply_wake_only_this_ledger_and_report_pr_ci() {
    let world = World::new();
    world.throw("w-1").await.unwrap();
    world.host().start_observing();
    world.wait_for_watch().await;
    assert!(world.host().has_pending_work());
    let mut live = DotLiveState::connected("room-1");
    live.working = true;
    world.live(live.clone());
    world.clock.fetch_add(MINUTE * 2, Ordering::SeqCst);
    world.pull(42);
    world.reply("https://github.com/sample/booking/pull/42", "msg-1");
    live.working = false;
    live.finished_turn_started_at = Some(START);
    world.live(live.clone());
    let found = world.wait_for_receipts(1).await;
    assert_eq!(found.receipts[0].line, "PR #42, CI 통과");
    assert_eq!(found.receipts[0].result, ReceiptResult::Done);
    assert_eq!(found.attempt.state, AttemptState::Passed);
    world.live(live); // duplicate frame does not observe again
    let manual: ThrowRecord = ask(world.host(), DOTS_LOOK_METHOD, json!({"id":"w-1"}))
        .await
        .unwrap();
    assert_eq!(manual.receipts, found.receipts, "nothing new to write");
    assert_eq!(world.dots.sends(), 1);
}

#[tokio::test]
async fn restart_consumes_missed_deadlines_once_without_polling_or_resending() {
    let mut world = World::new();
    world.throw("w-1").await.unwrap();
    world.clock.fetch_add(MINUTE * 46, Ordering::SeqCst);
    world.pull(42);
    world.reply("#42", "msg-1");
    world.restart();
    world.host().start_observing();
    let result = world.wait_for_receipts(1).await;
    assert_eq!(result.attempt.observation.unwrap().deadlines_seen, 3);
    assert_eq!(result.receipts.len(), 1);
    assert!(!world.host().has_pending_work());
    assert_eq!(world.github.listings.load(Ordering::SeqCst), 1);
    assert_eq!(world.dots.sends(), 1);
    world.restart();
    world.host().start_observing();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(world.throws().await[0].receipts.len(), 1);
    assert_eq!(world.github.listings.load(Ordering::SeqCst), 1);
}

/// 영수증을 새로 적지 않고 재촉만 적은 채로 꺼져도, 파일의 장부에서 읽어 한 번만 묻는다.
#[tokio::test]
async fn a_question_without_a_new_receipt_survives_restarts_and_is_asked_once() {
    async fn until(what: impl Fn() -> bool) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !what() {
            assert!(std::time::Instant::now() < end);
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }
    let mut world = World::new();
    world.throw("w-1").await.unwrap();
    world.reply("맡기겠습니다", "msg-1");
    let look = json!({ "id": "w-1" });
    let first: ThrowRecord = ask(world.host(), DOTS_LOOK_METHOD, look).await.unwrap();
    assert_eq!(first.receipts.len(), 1);
    // 같은 방에 방금 다른 말을 했으므로 묻는 것은 1분 뒤로 밀린다.
    let started = world.clock.fetch_add(MINUTE * 16, Ordering::SeqCst);
    world.throw("w-2").await.unwrap();
    world.host().start_observing();
    let store = SqliteAkraWorkStore::open(&work_directory(&world.home.0)).unwrap();
    let pending = || {
        let attempts = store.attempts(Some("w-1")).unwrap();
        let state = attempts[0].observation.clone().unwrap();
        state.pending_nudge.is_some()
    };
    until(pending).await;
    assert_eq!(world.dots.sends(), 2);
    for minutes in [18, 50] {
        world
            .clock
            .store(started + MINUTE * minutes, Ordering::SeqCst);
        world.stop().await;
        world.restart();
        world.host().start_observing();
        until(|| !pending() && world.dots.sends() >= 3).await;
    }
    until(|| {
        store.attempts(Some("w-1")).unwrap()[0]
            .observation
            .as_ref()
            .unwrap()
            .deadlines_seen
            == 3
    })
    .await;
    let asked = store.attempts(Some("w-1")).unwrap()[0]
        .throw
        .clone()
        .unwrap();
    assert_eq!(asked.messages.len(), 2);
    assert_eq!(store.receipts("w-1").unwrap(), first.receipts);
}

#[tokio::test]
async fn first_live_state_can_observe_a_reply_without_a_working_frame_and_not_revisit_passed_throws()
 {
    let world = World::new();
    for i in 1..=4 {
        let id = format!("w-{i}");
        let record = world.throw(&id).await.unwrap();
        world.clock.fetch_add(2 * MINUTE, Ordering::SeqCst);
        world.pull(40 + i);
        world.reply(&format!("#{}", 40 + i), sent(&record).unwrap());
        let looked: ThrowRecord = ask(world.host(), DOTS_LOOK_METHOD, json!({"id":id}))
            .await
            .unwrap();
        assert_eq!(looked.receipts.last().unwrap().result, ReceiptResult::Done);
    }
    let fifth = world.throw("w-5").await.unwrap();
    world.clock.fetch_add(2 * MINUTE, Ordering::SeqCst);
    world.pull(45);
    world.reply("#45", sent(&fifth).unwrap());
    let before = world.github.listings.load(Ordering::SeqCst);
    world.host().start_observing();
    world.wait_for_watch().await;
    let mut live = DotLiveState::connected("room-1");
    live.finished_turn_started_at = Some(fifth.attempt.started_at);
    world.live(live);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if world
                .throws()
                .await
                .iter()
                .any(|r| r.attempt.work_id == "w-5" && r.attempt.state == AttemptState::Passed)
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(world.github.listings.load(Ordering::SeqCst), before + 1);
    assert!(world.throws().await.iter().all(|r| r.receipts.len() == 1));
    assert_eq!(world.dots.sends(), 5);
}

#[test]
fn a_missing_multi_project_connection_cannot_grant_execution() {
    let world = World::new();
    let host = world.host();
    assert!(host.many_projects().is_none());
    assert!(host.connect_many_projects(true, None).is_err());
    assert!(host.many_projects().is_none());
}
