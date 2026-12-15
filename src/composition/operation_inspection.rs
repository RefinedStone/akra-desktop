//! Closed read surface: no caller-specified RPC, endpoint, remote, approval or disclosure.
use std::path::Path;

use anyhow::{Context, Result, anyhow, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::adapter::inbound::kernel_protocol::{FleetAttention, METHOD_FLEET_ATTENTION};
use crate::adapter::outbound::gateway_kernel_client::request_inspection;
use crate::adapter::outbound::github::GithubReviewPollerAdapter;
use crate::domain::issue_work::IssueSharedCopy;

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
        f.write_str("handoff needs an existing Akra repository identity and runtime; open the project in ADE first")
    }
}

/// Do not let the journal's publication lease initialize an untouched repository.
fn has_handoff_workspace(workspace: &str) -> bool {
    crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter::resolve_existing_repository_kernel_location(workspace)
        .ok().flatten().is_some_and(|location| Path::new(&location.runtime_dir).is_dir())
}

/// Both the caller and the owner control ingress validate against their own
/// configuration. A different environment or a changed push URL fails closed.
pub(crate) fn handoff_target(workspace: &str, requested: &str) -> Result<String> {
    // Kernel CLI dispatch precedes startup: read the selected project's config
    // explicitly or a TOML push_remote would silently be replaced by origin.
    let path = Path::new(workspace);
    let config = crate::configuration::ConfigurationService::resolve_read_only(path, &[])
        .map_err(|_| anyhow!("cannot read workspace configuration"))?;
    let repository = GithubReviewPollerAdapter::review_repository_for_remote(
        path,
        &config.config.github.push_remote,
    )
    .map_err(|_| anyhow!("cannot resolve the workspace's GitHub push remote"))?;
    ensure!(
        repository.eq_ignore_ascii_case(requested),
        "repository does not match the configured GitHub push remote"
    );
    has_handoff_workspace(workspace)
        .then_some(())
        .context(ExistingWorkspace)?;
    Ok(repository)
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
        !snapshot.kernel.trim().is_empty(),
        "missing fleet repository identity"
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
