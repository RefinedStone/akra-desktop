//! Passive, one-shot queries of a running local Gateway. No attach or implicit fallback.
use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::json;

use crate::composition::operation_inspection::{ExistingWorkspace, GatewayRead, Inspection};
use crate::domain::kernel_spec::KernelCallError;

pub(super) const USAGE: &str = "Usage: akra kernel inspect fleet --workspace <path>\nUsage: akra kernel inspect issue-handoff --workspace <repository> --repository <owner/name> --number <issue>";

pub(super) fn run(args: &[OsString], stdout: &mut impl Write) -> Result<i32> {
    let (response, code) = match parse(args).and_then(Inspection::read) {
        Ok(value) => (value, 0),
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
            }
            (json!({"error":failure}), 1)
        }
    };
    serde_json::to_writer(&mut *stdout, &response)?;
    writeln!(stdout)?;
    Ok(code)
}

fn parse(args: &[OsString]) -> Result<Inspection> {
    let mut words = args
        .iter()
        .filter(|s| *s != "--json")
        .map(|s| s.to_str().context(USAGE));
    let verb = words.next().context(USAGE)??;
    let mut directory = None;
    let mut number = None;
    let mut repository = None;
    while let Some(flag) = words.next() {
        let value = words.next().context(USAGE)??;
        ensure!(!value.is_empty() && !value.starts_with("--"), USAGE);
        match flag? {
            "--workspace" if directory.is_none() => directory = Some(value),
            "--repository" if repository.is_none() && verb == "issue-handoff" => {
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
    match verb {
        "fleet" => Ok(Inspection::Fleet { workspace }),
        "issue-handoff" => Ok(Inspection::IssueHandoff {
            workspace,
            number: number.context(USAGE)?,
            repository: repository.context(USAGE)?,
        }),
        _ => bail!(USAGE),
    }
}
