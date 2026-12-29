//! dot 에게 던지는 일의 호스트를 조립한다 (plan 65, #4446). dots 가 켜졌을 때만 Gateway 가 부른다.
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};

use crate::adapter::outbound::app_server::cloud_dots::dots_account;
use crate::adapter::outbound::app_server::cloud_upstream::codex_auth_path;
use crate::adapter::outbound::db::sqlite_akra_work_store::SqliteAkraWorkStore;
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use crate::adapter::outbound::git::repository_state::GitRepositoryStateAdapter;
use crate::adapter::outbound::github::{GithubIssueCreateAdapter, GithubReviewPollerAdapter};
use crate::application::port::inbound::akra_work_host_port::AkraWorkHostPort;
use crate::application::port::outbound::akra_work_store_port::EngineSettingsPort;
use crate::application::port::outbound::dots_port::DotsPort;
use crate::application::port::outbound::issue_create_port::{
    IssueCreatePort, IssueRepositoryResolveRequest,
};
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::service::akra_work::dot_throw::DotThrowService;
use crate::application::service::akra_work::host::AkraWorkHost;
use crate::domain::akra_work::WorkRepository;
use crate::domain::issue_work::IssueProjectScope;

type AccountReader = Box<dyn Fn() -> Option<String> + Send + Sync>;
type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;
type RepositoryReader = Box<dyn Fn(&str) -> Result<(String, WorkRepository)> + Send + Sync>;

/// 장부를 열지 못하면 Gateway 는 던지기 없이 시작한다. 대화와 dot 방은 계속 되어야 한다.
// #4444 의 설정 저장이 들어오면 `production` 이 부른다.
#[expect(dead_code)]
pub(crate) fn build_host(
    dots: Arc<dyn DotsPort>,
    settings: Arc<dyn EngineSettingsPort>,
) -> Option<Arc<dyn AkraWorkHostPort>> {
    let opened = crate::configuration::akra_home_dir().and_then(|home| {
        let github_home = home.clone();
        open_host(
            &home,
            dots,
            settings,
            // 요청마다 다시 읽는다: 던지는 사이에 사람이 계정을 바꿀 수 있다.
            Box::new(|| codex_auth_path().ok().and_then(|path| dots_account(&path))),
            Box::new(move |workspace| read_repository(&github_home, workspace)),
            Arc::new(|| chrono::Utc::now().timestamp_millis()),
        )
    });
    let host = match opened {
        Ok(host) => host,
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "the akra work ledger is not available");
            return None;
        }
    };
    let settling = host.clone();
    tokio::task::spawn_blocking(move || {
        if let Err(error) = settling.settle_unknown() {
            tracing::warn!(%error, "the dot messages of the last run are not confirmed");
        }
    });
    Some(host)
}

/// 장부는 홈 안의 비공개 폴더에 둔다. 홈은 0700 이 아닐 수 있고, 장부는 그런 폴더를 고치지 않고 거절한다.
fn open_host(
    home: &Path,
    dots: Arc<dyn DotsPort>,
    settings: Arc<dyn EngineSettingsPort>,
    account: AccountReader,
    repository: RepositoryReader,
    now: Clock,
) -> Result<Arc<AkraWorkHost>> {
    let store = Arc::new(SqliteAkraWorkStore::open(&home.join("akra-work"))?);
    let clock = now.clone();
    let throws = DotThrowService::new(
        store.clone(),
        settings,
        dots,
        account,
        Box::new(move || clock()),
    );
    Ok(AkraWorkHost::new(
        store,
        throws,
        repository,
        Box::new(move || now()),
    ))
}

/// 이 폴더가 속한 GitHub 저장소이다. dot 은 이 PC 의 폴더를 보지 못하므로 저장소의 온전한 이름을 준다.
fn read_repository(home: &Path, workspace: &str) -> Result<(String, WorkRepository)> {
    let root = GitRepositoryStateAdapter::worktree_root(Path::new(workspace))
        .ok()
        .flatten()
        .context("akra_workspace_not_git")?;
    let project = GithubReviewPollerAdapter::review_repository(Path::new(&root))
        .map_err(|error| refused("akra_repository_not_github", &error))?;
    let (owner, name) = project
        .split_once('/')
        .context("akra_repository_not_github")?;
    let request = IssueRepositoryResolveRequest {
        owner: owner.to_owned(),
        repository: name.to_owned(),
        project_scope: IssueProjectScope {
            workspace_dir: root.clone(),
        },
    };
    let id = GithubIssueCreateAdapter::new(home.to_owned())
        .resolve_repository(request)
        .map_err(|error| refused("akra_repository_unreadable", &error))?
        .repository_id;
    let base_branch = GitParallelModeRuntimeAdapter::new()
        .integration_branch_for_workspace(&root)
        .map_err(|error| refused("akra_base_branch_unreadable", &error))?;
    let repository = WorkRepository {
        id,
        workspace: root,
        base_branch,
    };
    Ok((project, repository))
}

/// 어댑터의 글은 다른 기능의 말이므로 사람에게는 code 만 주고, 까닭은 log 에 남긴다.
fn refused(code: &'static str, cause: &dyn std::fmt::Display) -> anyhow::Error {
    tracing::warn!(code, %cause, "the repository of a dot throw is not known");
    anyhow!(code)
}

#[cfg(test)]
mod tests;
