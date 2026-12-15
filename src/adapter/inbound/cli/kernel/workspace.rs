//! The same local preparation service and repository reservation as the ADE Gateway.
//! This is not a turn, a pool lease, or an authorization to delete a worktree.
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Map, Value, to_value};

use crate::application::port::inbound::conversation_workspace_port::ConversationWorkspacePort;
use crate::domain::conversation_workspace::{
    ConversationWorkspaceInventoryQuery, ConversationWorkspaceQuery,
    PrepareConversationWorkspaceRequest, validate_request_id,
};

#[derive(Debug)]
pub(super) enum Operation {
    Prepare(PrepareConversationWorkspaceRequest),
    Get(ConversationWorkspaceQuery),
    Inventory(ConversationWorkspaceInventoryQuery),
}

pub(super) fn parse(
    verb: &str,
    workspace: &Path,
    mut fields: Map<String, Value>,
) -> Result<Operation> {
    let cwd = std::path::absolute(workspace).map_err(|_| anyhow!("invalid workspace directory"))?;
    ensure!(cwd.is_dir(), "workspace must be a directory");
    let cwd = cwd.to_str().context("workspace is not UTF-8")?.to_owned();
    let mut take = |name: &str| {
        fields
            .remove(name)
            .and_then(|value| value.as_str().map(str::to_owned))
    };
    let operation = match verb {
        "prepare" => {
            let request = PrepareConversationWorkspaceRequest {
                cwd,
                request_id: take("request_id").context("prepare requires --request-id")?,
                base_commit: take("base_commit").context("prepare requires --base-commit")?,
            };
            request.validate()?;
            Operation::Prepare(request)
        }
        "get" => {
            let request_id = take("request_id").context("get requires --request-id")?;
            validate_request_id(&request_id)?;
            Operation::Get(ConversationWorkspaceQuery { cwd, request_id })
        }
        "inventory" => {
            let after = take("after");
            if let Some(cursor) = &after {
                validate_request_id(cursor)?;
            }
            Operation::Inventory(ConversationWorkspaceInventoryQuery { cwd, after })
        }
        _ => bail!("expected workspace prepare, get or inventory"),
    };
    ensure!(fields.is_empty(), "unexpected workspace input field");
    Ok(operation)
}

impl Operation {
    pub(super) fn execute(self, service: &dyn ConversationWorkspacePort) -> Result<Value> {
        // Do not relay subprocess diagnostics or private runtime paths on failure.
        match self {
            Self::Prepare(request) => {
                let record = service.prepare(request).map_err(|_| {
                    anyhow!("workspace preparation failed; check get for the same request ID and verify the repository and base commit")
                })?;
                Ok(to_value(record)?)
            }
            Self::Get(query) => {
                let record = service
                    .get(query)
                    .map_err(|_| anyhow!("workspace lookup failed"))?;
                Ok(to_value(record)?)
            }
            Self::Inventory(query) => {
                let page = service
                    .inventory(query)
                    .map_err(|_| anyhow!("workspace inventory failed"))?;
                Ok(to_value(page)?)
            }
        }
    }
}
