use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};

use crate::application::port::inbound::task_evidence_maintenance_port::TaskEvidenceMaintenancePort;
use crate::application::port::task_evidence_maintenance_contract::{
    MAX_TASK_EVIDENCE_MAINTENANCE_PLAN_BYTES, TaskEvidenceMaintenancePlan,
    TaskEvidenceMaintenanceQuery, TaskEvidenceRetirementHistoryQuery, TaskEvidenceRetirementState,
};

pub(super) const USAGE: &str = "Usage: akra evidence cleanup preview <workspace> [previous-plan-file]\n       akra evidence cleanup apply <workspace> <plan-file>\n       akra evidence cleanup history <workspace> [after-sequence]";

enum Operation {
    Preview { previous: Option<PathBuf> },
    Apply { plan_file: PathBuf },
    History { after_sequence: Option<u64> },
}

struct Request {
    workspace: String,
    operation: Operation,
}

impl Request {
    fn parse(args: &[OsString]) -> Result<Self> {
        let [cleanup, verb, workspace, tail @ ..] = args else {
            bail!("{USAGE}");
        };
        if cleanup != OsStr::new("cleanup") {
            bail!("{USAGE}");
        }
        let workspace = workspace
            .to_str()
            .filter(|value| {
                !value.is_empty()
                    && value.len() <= 4096
                    && value.trim() == *value
                    && !value.chars().any(char::is_control)
            })
            .context("invalid evidence workspace")?;
        let workspace = absolute_workspace(workspace)?;
        let operation = match (verb.to_str(), tail) {
            (Some("preview"), []) => Operation::Preview { previous: None },
            (Some("preview"), [file]) => Operation::Preview {
                previous: Some(plan_path(file)?),
            },
            (Some("apply"), [file]) => Operation::Apply {
                plan_file: plan_path(file)?,
            },
            (Some("history"), []) => Operation::History {
                after_sequence: None,
            },
            (Some("history"), [sequence]) => {
                let sequence = sequence
                    .to_str()
                    .and_then(|value| value.parse::<u64>().ok())
                    .filter(|value| *value > 0 && *value <= i64::MAX as u64)
                    .context("invalid evidence history cursor")?;
                Operation::History {
                    after_sequence: Some(sequence),
                }
            }
            _ => bail!("{USAGE}"),
        };
        Ok(Self {
            workspace,
            operation,
        })
    }
}

pub(super) fn run(args: &[OsString], output: &mut impl Write) -> Result<i32> {
    let input = io::stdin();
    let is_terminal = input.is_terminal() && io::stderr().is_terminal();
    run_with_factory(args, is_terminal, &mut input.lock(), output, |workspace| {
        Ok(crate::composition::task_evidence::maintenance(workspace))
    })
}

fn run_with_factory(
    args: &[OsString],
    terminal: bool,
    input: &mut impl BufRead,
    output: &mut impl Write,
    factory: impl FnOnce(&str) -> Result<Arc<dyn TaskEvidenceMaintenancePort>>,
) -> Result<i32> {
    let request = Request::parse(args)?;
    // This check precedes composition, plan reads, lock files, schemas and native preparation.
    if matches!(request.operation, Operation::Apply { .. }) && !terminal {
        bail!("evidence cleanup apply requires interactive confirmation");
    }
    let maintenance = factory(&request.workspace)?;
    execute(
        maintenance.as_ref(),
        request.operation,
        input,
        output,
        &mut io::stderr(),
    )
}

fn execute(
    maintenance: &dyn TaskEvidenceMaintenancePort,
    operation: Operation,
    input: &mut impl BufRead,
    output: &mut impl Write,
    prompts: &mut impl Write,
) -> Result<i32> {
    match operation {
        Operation::Preview { previous } => {
            let cursor = match previous {
                Some(path) => Some(
                    read_plan(&path)?
                        .next_cursor
                        .context("the previous evidence plan has no next page")?,
                ),
                None => None,
            };
            let query = TaskEvidenceMaintenanceQuery {
                cursor,
                ..TaskEvidenceMaintenanceQuery::default()
            };
            let plan = maintenance.preview(&query)?;
            output.write_all(&plan.to_json()?)?;
            writeln!(output)?;
            Ok(0)
        }
        Operation::Apply { plan_file } => {
            let plan = read_plan(&plan_file)?;
            let report = maintenance.apply(plan, &mut |plan| confirm(plan, input, prompts))?;
            let Some(report) = report else {
                writeln!(
                    output,
                    "{}",
                    serde_json::json!({"error":{"message":"Cancelled; no evidence cleanup was started."}})
                )?;
                return Ok(1);
            };
            let incomplete = report.interrupted.is_some()
                || report.results.iter().any(|result| {
                    !matches!(
                        result.state,
                        TaskEvidenceRetirementState::Retired
                            | TaskEvidenceRetirementState::AlreadyRetired
                    )
                });
            serde_json::to_writer_pretty(&mut *output, &report)?;
            writeln!(output)?;
            Ok(if incomplete { 2 } else { 0 })
        }
        Operation::History { after_sequence } => {
            let query = TaskEvidenceRetirementHistoryQuery {
                after_sequence,
                ..TaskEvidenceRetirementHistoryQuery::default()
            };
            let page = maintenance.history(&query)?;
            serde_json::to_writer_pretty(&mut *output, &page)?;
            writeln!(output)?;
            Ok(0)
        }
    }
}

fn absolute_workspace(value: &str) -> Result<String> {
    let path = Path::new(value);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .context("cannot resolve the evidence working directory")?
            .join(path)
    };
    if !absolute.is_absolute() {
        bail!("evidence workspace must resolve to an absolute path");
    }
    absolute
        .to_str()
        .map(str::to_owned)
        .context("evidence workspace is not UTF-8")
}

fn plan_path(value: &OsString) -> Result<PathBuf> {
    if value.is_empty() {
        bail!("an evidence plan file is required");
    }
    Ok(PathBuf::from(value))
}

fn read_plan(path: &Path) -> Result<TaskEvidenceMaintenancePlan> {
    let mut input = File::open(path).context("cannot open the evidence cleanup plan")?;
    let metadata = input
        .metadata()
        .context("cannot inspect the evidence cleanup plan")?;
    if !metadata.is_file() || metadata.len() > MAX_TASK_EVIDENCE_MAINTENANCE_PLAN_BYTES as u64 {
        bail!("evidence cleanup plan must be a bounded regular file");
    }
    let mut bytes = Vec::new();
    (&mut input)
        .take(MAX_TASK_EVIDENCE_MAINTENANCE_PLAN_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .context("cannot read the evidence cleanup plan")?;
    TaskEvidenceMaintenancePlan::from_json(&bytes)
}

fn confirm(
    plan: &TaskEvidenceMaintenancePlan,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<bool> {
    writeln!(
        output,
        "Evidence workspace: {}",
        plan.binding.canonical_workspace
    )?;
    writeln!(output, "Plan SHA256: {}", plan.plan_sha256)?;
    writeln!(
        output,
        "Candidates: {}; maximum artifact bytes in this plan: {}.",
        plan.candidates.len(),
        plan.candidate_bytes,
    )?;
    writeln!(
        output,
        "Eligible completed/cancelled tasks and receipts must be at least {} days old.",
        plan.policy.terminal_retention_days,
    )?;
    writeln!(
        output,
        "Current evidence, historical fallback, latest human review and active reservations remain protected.",
    )?;
    writeln!(
        output,
        "Original receipts and audit history remain. The 64-attempt limit for one scope/criterion remains.",
    )?;
    if plan.truncated {
        writeln!(
            output,
            "This is one bounded page; additional events remain."
        )?;
    }
    let expected = format!("RETIRE {}", plan.plan_sha256);
    writeln!(output, "Type {expected} to continue.")?;
    output.flush()?;
    let mut answer = String::new();
    input.take(256).read_line(&mut answer)?;
    Ok(answer.trim_end_matches(['\r', '\n']) == expected)
}

#[cfg(test)]
mod tests;
