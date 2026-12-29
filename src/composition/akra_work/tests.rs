//! 요청에서 SQLite 장부와 엔진 설정까지 이은 시험이다. dot 과 시계와 GitHub 저장소만 가짜이다: 실제 계정에는 보내지 않는다.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use anyhow::bail;
use chrono::DateTime;
use serde_json::{Value, json};

use super::*;
use crate::adapter::outbound::db::engine_settings::SqliteEngineSettingsStore;
use crate::application::port::inbound::akra_work_host_port::{
    AkraWorkRequestError, DOTS_THROW_METHOD, DOTS_THROWS_METHOD, EngineSettingsHostPort,
    ThrowRecord, ThrowsResponse, UpdateEnginesRequest,
};
use crate::application::port::outbound::akra_work_store_port::EngineModelCatalogPort;
use crate::application::port::outbound::dots_port::{
    DotActivityItem, DotActivityTopicPage, DotLiveListener, DotMessage, DotMessagePage,
    DotRoomMessages, DotSendReceipt, DotSummary,
};
use crate::application::service::engine_settings::EngineSettingsService;
use crate::configuration::{ConfigPaths, ConfigurationService};
use crate::domain::akra_work::attempt::AttemptState;
use crate::domain::akra_work::engine::{Engine, ModelChoice};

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
            dot_member_ids: Vec::new(),
        })
    }

    fn watch_room(&self, _: &str, _: DotLiveListener) -> Result<Box<dyn Send>> {
        bail!("not used")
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
        self.sends.lock().unwrap().push(request_id.to_owned());
        let on_send = *self.on_send.lock().unwrap();
        if on_send == OnSend::LoseMessage {
            bail!("the answer is lost");
        }
        let created_at = DateTime::from_timestamp_millis(self.clock.load(Ordering::SeqCst))
            .unwrap()
            .to_rfc3339();
        let mut room = self.room.lock().unwrap();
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
            dot_member_ids: Vec::new(),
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

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct World {
    clock: Arc<AtomicI64>,
    dots: Arc<FakeDots>,
    settings: Arc<SqliteEngineSettingsStore>,
    repository_down: Arc<AtomicBool>,
    host: Option<Arc<AkraWorkHost>>,
    home: Home,
}

impl World {
    fn new() -> Self {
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
            }),
            clock,
            settings: Arc::new(SqliteEngineSettingsStore::new(work_directory(&home.0))),
            repository_down: Arc::default(),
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
                expected: None,
            })
            .unwrap();
    }

    /// Gateway 가 다시 켜졌다. 장부의 파일과 방만 남는다.
    fn restart(&mut self) {
        self.host = None;
        self.dots.on_send(OnSend::Answer);
        self.dots.room_down.store(false, Ordering::SeqCst);
        let (clock, repository_down) = (self.clock.clone(), self.repository_down.clone());
        let host = open_host(
            &self.home.0,
            self.dots.clone(),
            self.settings.clone(),
            Box::new(|| Some(ACCOUNT.to_owned())),
            Box::new(move |workspace| {
                if repository_down.load(Ordering::SeqCst) {
                    bail!("akra_repository_unreadable");
                }
                let repository = WorkRepository {
                    id: "repo-sample-1".into(),
                    workspace: workspace.to_owned(),
                    base_branch: "develop".into(),
                };
                Ok(("sample/booking".to_owned(), repository))
            }),
            Arc::new(move || clock.load(Ordering::SeqCst)),
        );
        self.host = Some(host.unwrap());
    }

    fn host(&self) -> Arc<AkraWorkHost> {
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
        Err(AkraWorkRequestError::Refused(reason)) => Err(reason),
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

    let other = ask::<Value>(world.host(), "akra/work/read", json!({})).await;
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
    std::fs::create_dir(&home.0).unwrap();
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
