//! ChatGPT PoC shim host 의 등록이다 (plan 37 A1, §9). shim 을 import 하는 곳은 이 파일 하나이다. 지울 때는 이
//! 파일과 `production.rs` 의 호출 한 줄을 지운다.
//!
//! 켜기 (기본 꺼짐, Gateway 가 시작할 때 한 번 읽는다): 환경 변수 `AKRA_CHATGPT_SHIM` 이 `1`/`true` 이거나,
//! 플래그 파일 `$AKRA_HOME/chatgpt-shim/enabled` 가 있다. 저장소는 같은 폴더의 `store.jsonl` 이다. 꺼져 있으면
//! 폴더를 만들지 않는다.
//!
//! 턴은 local 연결의 Desktop 위임 driver(`Delegations`)로 보내고, 대화 기록은 bearer reader 로 1번 읽는다 (B1).
//!
//! 도구 턴 (C2, 기본 없음): 같은 폴더의 tools.json 이 connector 를 준다.
//! 감사 로그는 읽지 않는다. tools.json 의 `observationDirectory` 가 Tunnel 의 `observation-v1` 폴더를 가리키면
//! 그 관찰 기록만 읽어 도구 요청에 참고용 결과를 붙인다 (D1 결정 가, 2026-12-07).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::future::BoxFuture;

use crate::adapter::outbound::app_server::cloud_chats::CloudChatsRestAdapter;
use crate::adapter::outbound::app_server::cloud_connectors::CloudConnectorsRestAdapter;
use crate::adapter::outbound::app_server::cloud_upstream::chats_auth_path;
use crate::adapter::outbound::chatgpt_shim::{ChatgptShimGatewayUpstream, ChatgptToolSource};
use crate::application::port::inbound::goal_host_port::{
    GoalHostPort, GoalRequest, GoalRequestError,
};
use crate::application::port::inbound::web_conversation_port::{
    WebConversationApprovalRequest, WebConversationPort, WebConversationTarget,
    WebConversationThread, WebConversationTurnReceipt, WebConversationTurnRequest,
};
use crate::application::port::outbound::chat_page_driver_port::ChatPageDriverPort;
use crate::application::port::outbound::chats_port::ChatsPort;
use crate::application::service::conversation_service::ConversationService;
use crate::application::service::goal_host::GoalHost;
use crate::application::service::goals::GoalService;
use crate::domain::goal::STALL_MS;

/// Gateway 의 host id 이다 (`/host/chatgpt-poc`). 사이드바의 "ChatGPT" 칸(`akra/chats`)과 겹치지 않는다.
pub(crate) const CHATGPT_SHIM_HOST_ID: &str = "chatgpt-poc";
const ENABLE_ENV: &str = "AKRA_CHATGPT_SHIM";
/// 계정에서 찾은 tunnel connector 의 마지막 목록이다 (plan 38 S7).
const DISCOVERED_TOOLS_FILE: &str = "discovered-tools.json";
/// 저장한 목록이 없을 때 Gateway 시작이 첫 읽기를 기다리는 최대 시간이다. 보통 1초 안에 끝난다.
const FIRST_DISCOVERY_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

pub(super) fn web_conversation(
    host: Arc<ChatgptShimGatewayUpstream>,
) -> Arc<dyn WebConversationPort> {
    Arc::new(TaskWebConversation(ConversationService::new(host)))
}

struct TaskWebConversation(ConversationService);

impl WebConversationPort for TaskWebConversation {
    fn submit(
        &self,
        mut request: WebConversationTurnRequest,
    ) -> anyhow::Result<WebConversationTurnReceipt> {
        if let WebConversationTarget::New {
            workspace,
            task_id,
            execution_cwd,
            ..
        } = &mut request.target
        {
            anyhow::ensure!(
                Path::new(workspace.as_str()).is_absolute(),
                "expected an absolute workspace"
            );
            let target = super::production::repository_kernel_target(workspace)?;
            super::task_usage::validate_task(&target.workspace_root, task_id)?;
            // The kernel owns the task; the requested worktree stays the execution location.
            *execution_cwd = Some(target.execution_root);
            *workspace = target.workspace_root;
        }
        self.0.submit_web_turn(request)
    }

    fn read(&self, thread_id: &str) -> anyhow::Result<WebConversationThread> {
        self.0.load_web_thread(thread_id)
    }

    fn interrupt(&self, thread_id: &str, turn_id: &str) -> anyhow::Result<()> {
        self.0.request_turn_interrupt(thread_id, turn_id)
    }

    fn request_approval(&self, request: WebConversationApprovalRequest) -> anyhow::Result<()> {
        self.0.request_web_approval(request)
    }
}

/// Gateway 가 받는 shim host 와 그 위에서 목표를 진행하는 목표 호스트이다 (#3927).
#[derive(Default)]
pub(crate) struct ChatgptBackend {
    pub(crate) host: Option<Arc<ChatgptShimGatewayUpstream>>,
    pub(crate) goals: Option<Arc<dyn GoalHostPort>>,
    /// 켜져 있는데 저장한 일을 읽지 못하면 false 이다. 이때 Gateway 는 유휴 종료하지 않는다.
    pub(crate) recovered: bool,
}

/// 목표 저장소를 열지 못한 Gateway 의 답이다. 대화는 계속 쓸 수 있다.
struct MissingGoalJournal;

impl GoalHostPort for MissingGoalJournal {
    fn request(
        self: Arc<Self>,
        _: GoalRequest,
    ) -> BoxFuture<'static, Result<serde_json::Value, GoalRequestError>> {
        Box::pin(async {
            Err(GoalRequestError::Refused(
                "목표 실행 저장소를 사용할 수 없습니다.".into(),
            ))
        })
    }

    fn changes(&self) -> futures_util::stream::BoxStream<'static, ()> {
        Box::pin(futures_util::stream::empty())
    }

    fn has_pending_work(&self) -> bool {
        false
    }
}

/// 켜져 있으면 shim host 를 만든다. 저장소를 열지 못하면 Gateway 는 이 host 없이 시작한다. `chats` 는 사이드바의
/// reader 이다. 있으면 같은 429 재시도 시각을 함께 지킨다. 없으면 shim 이 같은 토큰으로 자기 reader 를 만든다.
pub(crate) fn build_host(
    driver: Arc<dyn ChatPageDriverPort>,
    chats: Option<Arc<dyn ChatsPort>>,
) -> ChatgptBackend {
    let Ok(home) = crate::configuration::akra_home_dir() else {
        return ChatgptBackend::default();
    };
    let directory = shim_directory_in(&home);
    let enabled = if env_enabled() {
        true
    } else {
        let Ok(enabled) = enable_flag_in(&directory).try_exists() else {
            return ChatgptBackend::default();
        };
        enabled
    };
    recovered_host(enabled, || build_enabled_host(directory, driver, chats))
}

/// The host and its goals. The goals are absent when their journal did not open.
type EnabledHost = (Arc<ChatgptShimGatewayUpstream>, Option<Arc<GoalHost>>);

// Intentionally disabled is different from enabled but unable to inspect work.
// A partially initialized host can still serve manual clients.
fn recovered_host(enabled: bool, open: impl FnOnce() -> Option<EnabledHost>) -> ChatgptBackend {
    if !enabled {
        return ChatgptBackend {
            recovered: true,
            ..ChatgptBackend::default()
        };
    }
    let Some((host, goals)) = open() else {
        return ChatgptBackend::default();
    };
    let recovered = goals.is_some();
    let goals: Arc<dyn GoalHostPort> = match goals {
        Some(goals) => goals,
        None => Arc::new(MissingGoalJournal),
    };
    ChatgptBackend {
        host: Some(host),
        goals: Some(goals),
        recovered,
    }
}

fn build_enabled_host(
    directory: std::path::PathBuf,
    driver: Arc<dyn ChatPageDriverPort>,
    chats: Option<Arc<dyn ChatsPort>>,
) -> Option<EnabledHost> {
    let chats = match chats {
        Some(chats) => chats,
        None => match chats_auth_path() {
            Ok(path) => Arc::new(CloudChatsRestAdapter::new(path)),
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "chatgpt shim host is disabled: no Codex auth path");
                return None;
            }
        },
    };
    let discovered = chats_auth_path().ok().map(|auth_path| {
        CloudConnectorsRestAdapter::new(auth_path, directory.join(DISCOVERED_TOOLS_FILE))
    });
    if let Some(discovered) = &discovered
        && !tools_file_present(&directory)
    {
        discovered.wait_for_first_list(FIRST_DISCOVERY_WAIT);
    }
    let tools = tool_source_for(&directory, discovered.as_ref());
    let (host, goals) = host_for(true, &directory, driver, chats, tools, discovered)?;
    host.resume_saved_turns();
    if let Some(goals) = &goals {
        goals.start();
    }
    Some((host, goals))
}

fn host_for(
    enabled: bool,
    directory: &Path,
    driver: Arc<dyn ChatPageDriverPort>,
    chats: Arc<dyn ChatsPort>,
    tools: Option<ChatgptToolSource>,
    discovered: Option<Arc<CloudConnectorsRestAdapter>>,
) -> Option<EnabledHost> {
    if !enabled {
        return None;
    }
    match ChatgptShimGatewayUpstream::open(directory, driver, chats, tools) {
        Ok(upstream) => {
            let tool_directory = directory.to_owned();
            let upstream = upstream.with_tool_source_loader(move || {
                tool_source_for(&tool_directory, discovered.as_ref())
            });
            let Some(service) = goal_service(directory) else {
                return Some((Arc::new(upstream), None));
            };
            let host = Arc::new(upstream.with_goal_guard(service.clone()));
            let goals = GoalHost::new(service, host.clone());
            Some((host, Some(goals)))
        }
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "chatgpt shim host is disabled: its store did not open");
            None
        }
    }
}

fn goal_service(directory: &Path) -> Option<Arc<GoalService>> {
    use crate::adapter::outbound::db::goal_store::SqliteGoals;
    use crate::adapter::outbound::filesystem::goal_verify::WorkspaceVerifier;
    use crate::adapter::outbound::github::goal_publish::GoalPublisher;
    use crate::adapter::outbound::github::pr_validation::{
        GithubPrValidationAdapter, GoalPullReader,
    };
    use crate::application::port::outbound::github_pr_validation_port::GithubPrValidationPort;
    let Ok(journal) = SqliteGoals::open(directory) else {
        tracing::warn!("goal journal unavailable");
        return None;
    };
    let verifier = WorkspaceVerifier::new(
        |workspace, thread_id| {
            super::task_evidence::build(workspace).conversation_snapshot(thread_id)
        },
        |workspace, request| {
            GithubPrValidationAdapter::for_local_github_credentials(workspace)
                .load_validation_snapshot(request)
        },
    );
    let stall = std::env::var("AKRA_GOAL_STALL_SECONDS").ok();
    let service = GoalService::new(Box::new(journal), Box::new(verifier))
        .with_stall_threshold(stall_threshold(stall.as_deref()))
        .with_pulls(Box::new(GoalPullReader::default()))
        .with_publisher(Box::new(GoalPublisher(directory.to_owned())));
    Some(Arc::new(service))
}

fn stall_threshold(value: Option<&str>) -> i64 {
    value
        .and_then(|seconds| seconds.parse::<i64>().ok())
        .filter(|seconds| *seconds > 0)
        .and_then(|seconds| seconds.checked_mul(1_000))
        .unwrap_or(STALL_MS)
}

fn env_enabled() -> bool {
    std::env::var_os(ENABLE_ENV).is_some_and(|value| value == "1" || value == "true")
}

/// `$AKRA_HOME/chatgpt-shim`. shim 전용 폴더이다.
fn shim_directory_in(akra_home: &Path) -> PathBuf {
    akra_home.join("chatgpt-shim")
}

fn enable_flag_in(directory: &Path) -> PathBuf {
    directory.join("enabled")
}

/// `tools.json` 이 있으면 그 목록이다. 없으면 계정의 tunnel connector 이다 (plan 38 S7, 모두 remote). 목록은
/// 뒤에서 읽으므로 처음 몇 번은 `None` 일 수 있다.
fn tool_source_for(
    directory: &Path,
    discovered: Option<&Arc<CloudConnectorsRestAdapter>>,
) -> Option<ChatgptToolSource> {
    if tools_file_present(directory) {
        return tool_source_in(directory);
    }
    ChatgptToolSource::discovered(discovered?.latest()?)
}

/// 있는지 알 수 없으면 있다고 본다: 그 파일을 읽다가 실패를 알리고, 계정 목록으로 바꾸지 않는다.
fn tools_file_present(directory: &Path) -> bool {
    !matches!(directory.join("tools.json").try_exists(), Ok(false))
}

/// `tools.json` 이 없으면 도구 턴이 없다. 읽거나 풀지 못하면 알리고 도구 턴 없이 시작한다.
fn tool_source_in(directory: &Path) -> Option<ChatgptToolSource> {
    let path = directory.join("tools.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            tracing::warn!(error = %error, "chatgpt shim tool turns are off: tools.json is unreadable");
            return None;
        }
    };
    serde_json::from_str(&text)
        .inspect_err(|error| {
            tracing::warn!(error = %error, "chatgpt shim tool turns are off: tools.json is invalid");
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::port::outbound::gateway_upstream_port::GatewayUpstreamPort;

    fn temp_home(name: &str) -> PathBuf {
        let home = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-chatgpt-shim-composition-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        home
    }

    #[test]
    fn a_persisted_dom_goal_result_can_park_without_becoming_an_original() {
        use crate::adapter::outbound::db::goal_store::SqliteGoals;
        use crate::adapter::outbound::filesystem::goal_verify::WorkspaceVerifier;
        use crate::application::port::inbound::goal_host_port::{
            GoalChange, GoalCommand, GoalOperation,
        };
        use crate::application::port::outbound::goal_port::GoalStorePort;
        use crate::domain::goal::{Book, Goal, Outcome, Phase, Task};

        ChatgptShimGatewayUpstream::with_persisted_dom_goal(|host, path, id, key, now| {
            let mut goal = Goal::create(
                "parked".into(),
                "scoped work".into(),
                host.room(id).unwrap(),
                now,
            );
            goal.approved = true;
            goal.auto = true;
            goal.phase = Phase::Running;
            goal.active = Some(key.into());
            goal.tasks = vec![Task {
                id: "T1".into(),
                title: "test".into(),
                ..Task::default()
            }];
            let store = SqliteGoals::open(path).unwrap();
            store
                .save(&mut Book {
                    goals: vec![goal],
                    ..Book::default()
                })
                .unwrap();
            let service = GoalService::new(
                Box::new(SqliteGoals::open(path).unwrap()),
                Box::new(WorkspaceVerifier::new(
                    |_, _| panic!("DOM is not local evidence"),
                    |_, _| panic!("DOM is not GitHub evidence"),
                )),
            );
            service.tick(host, now).unwrap();
            let goal = store.load().unwrap().goals.pop().unwrap();
            assert_eq!(goal.phase, Phase::Verify);
            assert!(goal.human_boundary_pending());
            assert!(!goal.holds_slot());
            assert_eq!(
                goal.checkpoint_field("question").as_deref(),
                Some("Expand scope?")
            );
            let check = GoalCommand::Change(GoalChange {
                id: goal.id,
                revision: goal.revision,
                operation: GoalOperation::Check,
                receipt: None,
            });
            service.execute(host, check, now + 1).unwrap();
            assert!(matches!(
                host.sample(id, key, now + 1).state,
                Outcome::Complete { exact: false, .. }
            ));
            assert_eq!(store.load().unwrap().goals[0].index, 0);
        });
    }

    #[test]
    fn the_goal_stall_threshold_accepts_only_positive_seconds() {
        assert_eq!(stall_threshold(None), STALL_MS);
        assert_eq!(stall_threshold(Some("45")), 45_000);
        for bad in ["0", "-1", "junk", "9223372036854775807"] {
            assert_eq!(stall_threshold(Some(bad)), STALL_MS);
        }
    }

    #[test]
    fn the_shim_lives_in_its_own_folder_under_the_akra_home() {
        let directory = shim_directory_in(Path::new("/home/user/.akra"));
        assert_eq!(directory, Path::new("/home/user/.akra/chatgpt-shim"));
        assert_eq!(
            enable_flag_in(&directory),
            Path::new("/home/user/.akra/chatgpt-shim/enabled")
        );
    }

    fn links() -> (Arc<dyn ChatPageDriverPort>, Arc<dyn ChatsPort>) {
        let delegations = crate::composition::production::build_delegation_desktop(None);
        let chats = CloudChatsRestAdapter::new(PathBuf::from("/nonexistent/auth.json"));
        (Arc::new(delegations), Arc::new(chats))
    }

    #[test]
    fn gateway_recovery_distinguishes_disabled_failed_and_missing_journal() {
        assert!(recovered_host(false, || panic!("must not open")).recovered);
        assert!(!recovered_host(true, || None).recovered);
        let home = temp_home("unobserved-journal");
        let (driver, chats) = links();
        let host = Arc::new(ChatgptShimGatewayUpstream::open(&home, driver, chats, None).unwrap());
        let unobserved = recovered_host(true, || Some((host, None)));
        assert!(unobserved.host.is_some());
        assert!(!unobserved.recovered);
        let goals = unobserved.goals.expect("goal requests still get an answer");
        assert!(!goals.has_pending_work());
        let refused = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(goals.request(GoalRequest::Capabilities));
        assert!(matches!(refused, Err(GoalRequestError::Refused(_))));
        drop(unobserved.host);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn a_disabled_shim_adds_no_host_and_no_files() {
        let home = temp_home("off");
        let (driver, chats) = links();
        assert!(host_for(false, &shim_directory_in(&home), driver, chats, None, None).is_none());
        assert!(!home.exists(), "a disabled shim must not create its folder");
    }

    #[test]
    fn an_enabled_shim_opens_its_store() {
        let home = temp_home("on");
        let (driver, chats) = links();
        let (upstream, goals) =
            host_for(true, &shim_directory_in(&home), driver, chats, None, None)
                .expect("enabled host");
        assert!(goals.is_some_and(|goals| !goals.has_pending_work()));
        assert_eq!(upstream.snapshot().restarts, 0);
        assert!(shim_directory_in(&home).is_dir());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn tool_turns_need_a_valid_tools_file() {
        let home = temp_home("tools");
        let directory = shim_directory_in(&home);
        std::fs::create_dir_all(&directory).unwrap();
        assert_eq!(tool_source_in(&directory), None);
        std::fs::write(directory.join("tools.json"), "{\"connector\": {}}").unwrap();
        assert_eq!(tool_source_in(&directory), None);
        std::fs::write(
            directory.join("tools.json"),
            r#"{"connector": {"name": "Akra Tunnel", "appId": "connector_1"}, "auditDirectory": "C:/tunnel/logs/request-audit"}"#,
        )
        .unwrap();
        let source = tool_source_in(&directory).expect("valid tools.json");
        assert_eq!(source.connector.as_ref().unwrap().app_id, "connector_1");
        assert_eq!(source.tool_hosts[0].id, "default");
        std::fs::write(directory.join("tools.json"), r#"{"version":2,"toolHosts":[{"id":"win","name":"tunnel-win","appId":"app_win","label":"Windows","location":"local","observationDirectory":"C:/audit"},{"id":"mac","name":"tunnel-mac","appId":"app_mac","label":"Mac","location":"remote"}],"defaultToolHost":"mac","ignoredFutureField":true}"#).unwrap();
        let source = tool_source_in(&directory).expect("valid v2 tools.json");
        assert_eq!(source.tool_hosts.len(), 2);
        assert_eq!(source.default_tool_host.as_deref(), Some("mac"));
        assert_eq!(source.connector.as_ref().unwrap().app_id, "app_mac");
        assert_eq!(source.observation_directory, None);
        for invalid in [
            r#"{"version":2,"toolHosts":[{"id":"x","name":"one","appId":"a","label":"A","location":"local"},{"id":"x","name":"two","appId":"b","label":"B","location":"local"}]}"#,
            r#"{"version":2,"toolHosts":[{"id":"x","name":"one","appId":"a","label":"A","location":"remote","observationDirectory":"C:/audit"}]}"#,
            r#"{"version":2,"toolHosts":[{"id":"x","name":"one","appId":"a","label":"A","location":"local"}],"defaultToolHost":"missing"}"#,
            r#"{"version":3,"toolHosts":[]}"#,
        ] {
            std::fs::write(directory.join("tools.json"), invalid).unwrap();
            assert!(
                tool_source_in(&directory).is_none(),
                "invalid config must fail closed: {invalid}"
            );
        }
        std::fs::write(
            directory.join("tools.json"),
            r#"{"version":2,"toolHosts":[]}"#,
        )
        .unwrap();
        let no_default = tool_source_in(&directory).expect("tool-less v2 config");
        assert!(no_default.connector.is_none());
        assert!(no_default.default_tool_host.is_none());
        assert_eq!(source.tool_hosts[0].location, "local");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_tools_file_wins_over_the_account_tunnel_connectors() {
        use crate::application::port::outbound::chat_page_driver_port::ChatPageConnector;
        let home = temp_home("discovered-tools");
        let directory = shim_directory_in(&home);
        std::fs::create_dir_all(&directory).unwrap();
        let discovered = CloudConnectorsRestAdapter::with_connectors(vec![ChatPageConnector {
            name: "tunnel-win".into(),
            app_id: "asdk_app_win".into(),
        }]);

        let source = tool_source_for(&directory, Some(&discovered)).expect("account tunnels");
        assert_eq!(source.tool_hosts[0].id, "tunnel-win");
        assert_eq!(source.tool_hosts[0].location, "remote");
        assert_eq!(tool_source_for(&directory, None), None);

        std::fs::write(directory.join("tools.json"), "{\"connector\": {}}").unwrap();
        assert_eq!(
            tool_source_for(&directory, Some(&discovered)),
            None,
            "an invalid tools.json fails closed instead of using the account list"
        );
        std::fs::write(
            directory.join("tools.json"),
            r#"{"connector": {"name": "Akra Tunnel", "appId": "connector_1"}}"#,
        )
        .unwrap();
        let source = tool_source_for(&directory, Some(&discovered)).expect("tools.json");
        assert_eq!(source.tool_hosts[0].app_id, "connector_1");
        let _ = std::fs::remove_dir_all(&home);
    }
}
