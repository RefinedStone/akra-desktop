//! Closed read surface: no caller-specified RPC, endpoint, remote, approval or disclosure.
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::adapter::outbound::gateway_kernel_client::request_inspection;
use crate::adapter::outbound::github::GithubReviewPollerAdapter;
use crate::application::port::inbound::issue_draft_port::{IssueDraftPreview, IssueDraftText};
use crate::domain::issue_work::IssueSharedCopy;
use crate::kernel_protocol::{FleetAttention, METHOD_FLEET_ATTENTION};

const HANDOFF: &str = "akra/issue/handoffCopy";

#[derive(Debug)]
pub(crate) struct GatewayRead(&'static str);

impl std::fmt::Display for GatewayRead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

#[derive(Debug)]
pub(crate) struct ExistingWorkspace;

impl std::fmt::Display for ExistingWorkspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("inspection needs an existing Akra repository identity and runtime; open the project in ADE first")
    }
}

/// Both the caller and the owner control ingress validate against their own
/// configuration. A different environment or a changed push URL fails closed.
pub(crate) fn handoff_target(workspace: &str, requested: &str) -> Result<String> {
    // Kernel CLI dispatch precedes startup: read the selected project's config
    // explicitly or a TOML push_remote would silently be replaced by origin.
    let path = Path::new(workspace);
    let config = crate::configuration::ConfigurationService::resolve_read_only(path, &[])
        .map_err(|_| anyhow!("cannot read workspace configuration"))?;
    let repository = GithubReviewPollerAdapter::inspection_repository_for_remote(
        path,
        &config.config.github.push_remote,
    )
    .context("expected a single GitHub push remote (HTTPS or SSH)")?;
    ensure!(
        repository.eq_ignore_ascii_case(requested),
        "repository does not match the configured GitHub push remote"
    );
    crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter::validate_existing_inspection_runtime(workspace)
        .ok().context(ExistingWorkspace)?;
    Ok(repository)
}

/// The Desktop service resolves policy in the primary checkout. Do not read
/// another worktree's config and silently apply the primary checkout's policy.
pub(crate) fn preview_github_draft(
    workspace: &str,
    requested: &str,
    text: &IssueDraftText,
    labels: &[String],
) -> Result<IssueDraftPreview> {
    use crate::adapter::outbound::filesystem::issue_automation_policy::FilesystemIssueAutomationPolicySourceAdapter;
    use crate::adapter::outbound::filesystem::issue_policy::FilesystemIssuePolicySourceAdapter;
    use crate::adapter::outbound::filesystem::issue_template::FilesystemIssueTemplateSourceAdapter;
    use crate::application::service::issue_automation_policy::IssueAutomationPolicyService;
    use crate::application::service::issue_policy::IssuePolicyService;
    use crate::application::service::issue_template::IssueTemplateService;

    let target = super::production::issue_automation_restart_target(workspace)
        .ok()
        .flatten()
        .context(ExistingWorkspace)?;
    let root = target.workspace_root;
    ensure!(
        std::fs::canonicalize(workspace)
            .ok()
            .is_some_and(|path| path == Path::new(&root)),
        "issue preview requires the primary checkout root"
    );
    handoff_target(&root, requested)?;
    crate::application::service::issue_draft::preview_github_draft(
        &IssuePolicyService::new(Arc::new(FilesystemIssuePolicySourceAdapter::new())),
        &IssueTemplateService::new(Arc::new(FilesystemIssueTemplateSourceAdapter::new())),
        &IssueAutomationPolicyService::new(Arc::new(
            FilesystemIssueAutomationPolicySourceAdapter::new(),
        )),
        &root,
        text,
        labels,
    )
    .map_err(|_| anyhow!("issue draft policy unavailable"))
}

#[derive(Debug)]
pub(crate) struct GitJournalUnavailable;

impl std::fmt::Display for GitJournalUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the Git operation journal is unavailable")
    }
}

impl std::error::Error for GitJournalUnavailable {}

pub(crate) fn inspect_git_operations(workspace: &str) -> Result<(Value, i32)> {
    use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
    use crate::adapter::outbound::filesystem::git_operation_journal::{self, JournalStatus};
    let runtime = SqlitePlanningAuthorityAdapter::existing_inspection_runtime(workspace)
        .ok()
        .context(ExistingWorkspace)?;
    let view = git_operation_journal::inspect(&runtime.directory, workspace)
        .map_err(|_| GitJournalUnavailable)?;
    let exit = match view.status {
        JournalStatus::Complete | JournalStatus::Missing => 0,
        JournalStatus::Partial | JournalStatus::LimitExceeded => 2,
    };
    Ok((
        serde_json::to_value(view).map_err(|_| GitJournalUnavailable)?,
        exit,
    ))
}

pub(crate) enum Inspection {
    Fleet {
        workspace: String,
    },
    IssueHandoff {
        workspace: String,
        repository: String,
        number: u64,
    },
}

#[derive(Deserialize)]
struct Handoff {
    #[serde(rename = "sharedCopy")]
    shared_copy: IssueSharedCopy,
}

impl Inspection {
    pub(crate) fn read(self) -> Result<Value> {
        match self {
            Self::Fleet { workspace } => fleet(&workspace),
            Self::IssueHandoff {
                workspace,
                repository: requested,
                number,
            } => {
                let repository = handoff_target(&workspace, &requested)?;
                handoff(&workspace, &repository, number)
            }
        }
    }
}

fn fleet(workspace: &str) -> Result<Value> {
    let result = request_inspection(METHOD_FLEET_ATTENTION, json!({"workspace": workspace}))
        .context(GatewayRead(
            "fleet unavailable; check the local Gateway and running repository kernel",
        ))?;
    let mut snapshot: FleetAttention =
        serde_json::from_value(result).map_err(|_| anyhow!("invalid fleet response"))?;
    ensure!(
        snapshot
            .kernel
            .as_deref()
            .is_some_and(|kernel| !kernel.trim().is_empty()),
        "missing fleet repository identity: no kernel ran for this folder"
    );
    // Approval command lines, task titles and PR failure text are not machine routing data.
    for item in &mut snapshot.items {
        item.summary = "[redacted]".to_string();
        if let Some(issue) = &mut item.subject.issue {
            issue.project_scope.workspace_dir = "[redacted]".to_string();
        }
    }
    Ok(serde_json::to_value(snapshot)?)
}

fn handoff(cwd: &str, target: &str, number: u64) -> Result<Value> {
    let (owner, repository) = target
        .split_once('/')
        .filter(|(owner, repo)| !owner.is_empty() && !repo.is_empty() && !repo.contains('/'))
        .ok_or_else(|| anyhow!("invalid GitHub repository"))?;
    let result = request_inspection(
        HANDOFF,
        json!({"cwd":cwd,"owner":owner,"repository":repository,"number":number}),
    )
    .context(GatewayRead(
        "shared copy unavailable; check the local Gateway, policy and publication state",
    ))?;
    let response: Handoff =
        serde_json::from_value(result).map_err(|_| anyhow!("invalid shared copy response"))?;
    Ok(json!({"sharedCopy": response.shared_copy}))
}
