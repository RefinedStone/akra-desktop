//! dot 에게 던지는 일의 호스트를 조립한다 (plan 65, #4446). dots 가 켜졌을 때만 Gateway 가 부른다.
mod projects;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};

use crate::adapter::outbound::app_server::cloud_dots::dots_account;
use crate::adapter::outbound::app_server::cloud_upstream::codex_auth_path;
use crate::adapter::outbound::app_server::codex_thread::CodexThreadBackend;
use crate::adapter::outbound::db::sqlite_akra_work_store::SqliteAkraWorkStore;
use crate::adapter::outbound::db::sqlite_project_context_store::SqliteProjectContextStore;
use crate::adapter::outbound::git::akra_work_code::GitAkraWorkCodeAdapter;
use crate::adapter::outbound::git::repository_state::GitRepositoryStateAdapter;
use crate::adapter::outbound::github::issue_snapshot::GithubApiAccessError;
use crate::adapter::outbound::github::pull_request::GithubPullRequestAdapter;
use crate::adapter::outbound::github::{GithubReviewPollerAdapter, repository};
use crate::application::port::inbound::akra_work_host_port::AkraWorkHostPort;
use crate::application::port::inbound::project_context_port::ProjectContextPort;
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotPort;
use crate::application::port::outbound::akra_work_kernel_port::AkraWorkKernelPort;
use crate::application::port::outbound::akra_work_store_port::EngineSettingsPort;
use crate::application::port::outbound::dots_port::DotsPort;
use crate::application::service::akra_work::dot_throw::DotThrowService;
use crate::application::service::akra_work::host::{AkraWorkHost, CycleConnection};
use crate::application::service::akra_work::listen::RepositoryIssue;
use crate::application::service::akra_work::look::{LookService, PullReader};
use crate::configuration::{
    ResolvedAkraConfig, SettingKey, SettingOrigin, current_process_config_for_workspace,
};
use crate::domain::akra_work::WorkRepository;

use super::project_context::ProjectContext;

type AccountReader = Arc<dyn Fn() -> Option<String> + Send + Sync>;
type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;
type RepositoryReader = Box<dyn Fn(&str) -> Result<(String, WorkRepository)> + Send + Sync>;

struct PullConnections {
    reader: PullReader,
    /// Codex 에게 넘긴 시도의 PR 은 저장소 kernel 이 연다.
    kernel: Arc<dyn AkraWorkKernelPort>,
    /// 검토하는 봇이다. 순환을 켰을 때만 있다: 없으면 스스로 던지거나 검토하거나 합치지 않는다.
    cycle: Option<Arc<dyn AkraWorkBotPort>>,
}

/// 일의 장부와 엔진 설정의 폴더이다. 홈은 0700 이 아닐 수 있고, 둘은 비공개가 아닌 폴더를 고치지 않고 거절한다.
pub(crate) fn work_directory(home: &Path) -> PathBuf {
    home.join("akra-work")
}

/// 순환을 켜는 곳은 이 파일 하나이다 (기본 꺼짐). 스스로 던지고, Codex 로 검토하고, 개발 브랜치에 합치므로 dot 이나 Codex 를 켠
/// 것만으로는 돌지 않는다. dots 의 `cloud-enabled` 처럼 Gateway 가 켜질 때 한 번 본다.
fn cycle_enabled(home: &Path) -> bool {
    work_directory(home).join("cycle-enabled").exists()
}

fn many_projects_enabled(home: &Path, context: Option<&ProjectContext>) -> Result<bool> {
    if !work_directory(home).join("many-projects-enabled").is_file() {
        return Ok(false);
    }
    Ok(context
        .context("akra_many_projects_not_connected")?
        .status()?
        .enabled)
}

/// 단일 폴더와 V2 는 장부를 열지 못해도 대화와 dot 방을 계속 쓴다.
/// V3 가 필요한데 연결을 만들지 못하면 Gateway 가 시작 오류를 알린다.
pub(crate) fn build_host(
    home: &Path,
    dots: Option<Arc<dyn DotsPort>>,
    settings: Arc<dyn EngineSettingsPort>,
    context: Arc<ProjectContext>,
) -> Result<Option<Arc<dyn AkraWorkHostPort>>> {
    let many = many_projects_enabled(home, Some(&context))?;
    let Some(dots) = dots else {
        anyhow::ensure!(!many, "akra_many_projects_not_connected");
        return Ok(None);
    };
    let github_home = home.to_path_buf();
    let (account, pulls, bot) = work_connections(home);
    let opened = open_host(
        home,
        dots,
        settings.clone(),
        account,
        pulls,
        Box::new(move |workspace| read_repository(&github_home, workspace)),
        Arc::new(|| chrono::Utc::now().timestamp_millis()),
        Some(context),
        many,
    );
    let host = match opened {
        Ok(host) => host,
        Err(error) if many => return Err(error),
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "the akra work ledger is not available");
            return Ok(None);
        }
    };
    let settling = host.clone();
    tokio::task::spawn_blocking(move || {
        if let Err(error) = settling.settle_unknown() {
            tracing::warn!(%error, "the dot messages of the last run are not confirmed");
        }
    });
    host.start_observing();
    let code: Arc<dyn crate::application::port::outbound::akra_work_code_port::AkraWorkCodePort> =
        Arc::new(GitAkraWorkCodeAdapter);
    #[cfg(test)]
    let code = tests::many_gateway::code().unwrap_or(code);
    host.start_planning(bot.clone(), settings.clone(), code);
    host.start_listening(bot, settings);
    Ok(Some(host))
}

type WorkConnections = (AccountReader, PullConnections, Arc<dyn AkraWorkBotPort>);

fn work_connections(home: &Path) -> WorkConnections {
    #[cfg(test)]
    if let Some(connections) = tests::many_gateway::connections(home) {
        return connections;
    }
    (
        // 요청마다 다시 읽는다: 던지는 사이에 사람이 계정을 바꿀 수 있다.
        Arc::new(|| codex_auth_path().ok().and_then(|path| dots_account(&path))),
        PullConnections {
            cycle: cycle_enabled(home)
                .then(|| Arc::new(CodexThreadBackend::default()) as Arc<dyn AkraWorkBotPort>),
            kernel: Arc::new(super::akra_work_kernel::AkraWorkKernelAdapter::new()),
            reader: Box::new(|work| {
                let repo = work
                    .repository
                    .as_ref()
                    .context("akra_repository_missing")?;
                Ok(Arc::new(
                    GithubPullRequestAdapter::from_local_github_credentials(Path::new(
                        &repo.workspace.0,
                    ))?,
                ))
            }),
        },
        Arc::new(CodexThreadBackend::default()),
    )
}

/// `context` 는 시작하기 전에 꽂는다. 꺼져 있으면 듣기, 던지기, 관찰은 지금과 같다.
#[allow(clippy::too_many_arguments)]
fn open_host(
    home: &Path,
    dots: Arc<dyn DotsPort>,
    settings: Arc<dyn EngineSettingsPort>,
    account: AccountReader,
    pulls: PullConnections,
    repository: RepositoryReader,
    now: Clock,
    context: Option<Arc<ProjectContext>>,
    many: bool,
) -> Result<Arc<AkraWorkHost>> {
    let store = Arc::new(SqliteAkraWorkStore::open_with_context(
        &work_directory(home),
        Arc::new(SqliteProjectContextStore::new(home)),
    )?);
    let clock = now.clone();
    let throw_account = account.clone();
    let throws = Arc::new(DotThrowService::new(
        store.clone(),
        settings.clone(),
        dots.clone(),
        Box::new(move || throw_account()),
        Box::new(move || clock()),
    ));
    // A private per-repository grant is separate from the existing build permission.
    let grant = work_directory(home).join("specialist-dot.json");
    if grant.is_file() {
        throws.enable_specialists(&std::fs::read_to_string(grant)?)?;
    }
    let look_clock = now.clone();
    let look = LookService::new(
        store.clone(),
        dots,
        pulls.reader,
        throws.clone(),
        Box::new(move || account()),
        Box::new(move || look_clock()),
    )
    .with_codex(settings.clone(), pulls.kernel.clone());
    if let Some(context) = &context {
        context.connect_said(store.clone());
        let _ = throws.connect_project_context(context.clone());
        let _ = look.connect_project_context(context.clone());
    }
    let host = AkraWorkHost::new(
        store,
        throws,
        look,
        repository,
        Box::new(move || now()),
        pulls.cycle.map(|bot| CycleConnection {
            bot,
            settings,
            kernel: pulls.kernel,
        }),
    );
    let projects = if many {
        let context = context
            .as_ref()
            .context("akra_many_projects_not_connected")?;
        Some(Arc::new(projects::Projects {
            context: context.clone(),
            home: home.to_path_buf(),
        })
            as Arc<
                dyn crate::application::port::outbound::akra_work_project_port::AkraWorkProjectPort,
            >)
    } else {
        None
    };
    if let Some(context) = context {
        let _ = host.connect_project_context(context);
    }
    host.connect_many_projects(many, projects)?;
    Ok(host)
}

/// 이 폴더가 속한 GitHub 저장소이다. dot 은 이 PC 의 폴더를 보지 못하므로 저장소의 온전한 이름을 준다.
fn read_repository(home: &Path, workspace: &str) -> Result<(String, WorkRepository)> {
    let root = GitRepositoryStateAdapter::worktree_root(Path::new(workspace))
        .ok()
        .flatten()
        .ok_or(RepositoryIssue::NotGit)?;
    let project = GithubReviewPollerAdapter::review_repository(Path::new(&root))
        .map_err(|_| RepositoryIssue::NotGitHub)?;
    let github = repository::read_repository(home, &project).map_err(repository_issue)?;
    Ok(work_repository(root, github)?)
}

fn work_repository(
    root: String,
    github: repository::GithubRepository,
) -> Result<(String, WorkRepository), RepositoryIssue> {
    // 사람이 개발 브랜치를 정하지 않았으면 GitHub 의 기본 브랜치이다.
    let config = current_process_config_for_workspace(Path::new(&root))
        .map_err(|_| RepositoryIssue::BranchUnreadable)?;
    let base_branch = config
        .and_then(chosen_branch)
        .unwrap_or(github.default_branch);
    let repository = WorkRepository {
        id: github.id.into(),
        workspace: root.into(),
        base_branch: base_branch.into(),
    };
    Ok((github.full_name, repository))
}

/// Akra 가 처음부터 가진 값은 다른 저장소에 없는 이름이므로 정한 것으로 보지 않는다.
fn chosen_branch(config: ResolvedAkraConfig) -> Option<String> {
    let origin = config.origin_for(SettingKey::ParallelIntegrationBranch);
    (*origin != SettingOrigin::Builtin).then_some(config.config.parallel.integration_branch)
}

fn repository_issue(error: anyhow::Error) -> RepositoryIssue {
    match error.downcast_ref::<GithubApiAccessError>() {
        Some(GithubApiAccessError::LoginRequired) => RepositoryIssue::LoginRequired,
        Some(GithubApiAccessError::CliUnavailable) => RepositoryIssue::CliUnavailable,
        None => RepositoryIssue::ReadFailed,
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::World as AkraWorkTestWorld;

#[cfg(test)]
pub(super) use tests::many_gateway::{dots as fixture_dots, fixture_directory};
