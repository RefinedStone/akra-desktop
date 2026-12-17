//! Passive one-shot local and Gateway inspections. No attach or implicit fallback.
mod preview;

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::json;

use crate::composition::operation_inspection::{
    ExistingWorkspace, GatewayRead, GitJournalUnavailable, Inspection, inspect_git_operations,
};
use crate::domain::kernel_spec::KernelCallError;

pub(super) const USAGE: &str = "Usage: akra kernel inspect fleet --workspace <path>\nUsage: akra kernel inspect issue-handoff --workspace <repository> --repository <owner/name> --number <issue>\nUsage: akra kernel inspect issue-preview --workspace <primary-checkout> --repository <owner/name> --stdin\nUsage: akra kernel inspect git-operations --workspace <path>";

pub(super) fn run(args: &[OsString], stdout: &mut impl Write) -> Result<i32> {
    let (response, code) = match inspect(args) {
        Ok(result) => result,
        Err(error) => {
            // Keep the RPC code for errors.next but never format the source chain:
            // transport and remote diagnostics may contain local or issue text.
            let mut failure = json!({"kind":"local","message":error.to_string()});
            if let Some(remote) = error.downcast_ref::<KernelCallError>() {
                failure["kind"] = json!("rpc");
                failure["code"] = json!(remote.code);
            } else if error.is::<GatewayRead>() {
                failure["kind"] = json!("gateway_unavailable");
            } else if error.is::<ExistingWorkspace>() {
                failure["kind"] = json!("workspace_unavailable");
            } else if error.is::<GitJournalUnavailable>() {
                failure["kind"] = json!("journal_unavailable");
            }
            (json!({"error":failure}), 1)
        }
    };
    serde_json::to_writer(&mut *stdout, &response)?;
    writeln!(stdout)?;
    Ok(code)
}

fn inspect(args: &[OsString]) -> Result<(serde_json::Value, i32)> {
    let mut words = args
        .iter()
        .filter(|s| *s != "--json")
        .map(|s| s.to_str().context(USAGE));
    let verb = words.next().context(USAGE)??;
    let mut directory = None;
    let mut number = None;
    let mut repository = None;
    let mut stdin = false;
    while let Some(flag) = words.next() {
        let flag = flag?;
        if verb == "issue-preview" && flag == "--stdin" && !stdin {
            stdin = true;
            continue;
        }
        let value = words.next().context(USAGE)??;
        ensure!(!value.is_empty() && !value.starts_with("--"), USAGE);
        match flag {
            "--workspace" if directory.is_none() => directory = Some(value),
            "--repository"
                if repository.is_none() && matches!(verb, "issue-handoff" | "issue-preview") =>
            {
                repository = Some(value.to_owned());
            }
            "--number" if number.is_none() && verb == "issue-handoff" => {
                number = value
                    .parse::<u64>()
                    .ok()
                    .filter(|n| (1..=(i32::MAX as u64)).contains(n));
                ensure!(
                    number.is_some() && value.bytes().all(|b| b.is_ascii_digit()),
                    "expected a positive issue number in the GitHub GraphQL Int range"
                );
            }
            _ => bail!(USAGE),
        }
    }
    let path = std::path::absolute(Path::new(directory.context(USAGE)?))
        .map_err(|_| anyhow!("invalid workspace"))?;
    ensure!(path.is_dir(), "workspace must be a directory");
    let workspace = path.to_str().context("workspace is not UTF-8")?.to_owned();
    let read = match verb {
        "issue-preview" if stdin => {
            return preview::inspect(&workspace, &repository.context(USAGE)?);
        }
        "git-operations" => return inspect_git_operations(&workspace),
        "fleet" => Inspection::Fleet { workspace },
        "issue-handoff" => Inspection::IssueHandoff {
            workspace,
            number: number.context(USAGE)?,
            repository: repository.context(USAGE)?,
        },
        _ => bail!(USAGE),
    };
    Ok((read.read()?, 0))
}
