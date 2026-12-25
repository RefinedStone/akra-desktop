use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use crate::application::port::web_conversation_protocol::{
    INTERRUPT, READ, REQUEST_APPROVAL, STATUS, SUBMIT,
};
use crate::domain::kernel_spec::KernelCallError;

pub(super) const USAGE: &str = "\
Usage: akra web status\n\
       akra web describe\n\
       akra web submit <request.json|->\n\
       akra web read <thread-id>\n\
       akra web watch <thread-id> <turn-id> [timeout-seconds]\n\
       akra web interrupt <thread-id> <turn-id>\n\
       akra web request-approval <thread-id> <turn-id> <approval-id> <allow_once|deny>";

const MAX_SUBMISSION_BYTES: u64 = 73 << 20;

pub(super) fn run(args: &[OsString], stdout: &mut impl Write) -> Result<i32> {
    if args == [OsStr::new("--help")] || args == [OsStr::new("-h")] {
        writeln!(stdout, "{USAGE}")?;
        return Ok(0);
    }
    run_with(
        args,
        &mut std::io::stdin().lock(),
        crate::composition::production::web_conversation_cli_request,
        stdout,
    )
}

fn run_with(
    args: &[OsString],
    input: &mut dyn Read,
    request: impl Fn(&str, Value, Duration) -> Result<Value>,
    stdout: &mut impl Write,
) -> Result<i32> {
    let args = args
        .strip_suffix(&[OsString::from("--json")])
        .unwrap_or(args);
    if args == [OsStr::new("describe")] {
        let mut spec: Value = serde_json::from_str(super::kernel::SPEC)
            .context("invalid embedded kernel specification")?;
        emit(stdout, &spec["web_runtime"].take())?;
        return Ok(0);
    }
    if args.first().is_some_and(|arg| arg == "watch") {
        return watch(&args[1..], request, stdout, emit);
    }
    let result = parse(args, input).and_then(|(method, params)| {
        let mut value = request(method, params, Duration::from_secs(20))?;
        if method == STATUS {
            value["nextAction"] = if value["driver"].is_null() {
                json!({"command":"akra web-runtime start-web"})
            } else if value["account"] == "auth_required" {
                json!({"command":"akra web-runtime manual"})
            } else {
                Value::Null
            };
        }
        Ok(value)
    });
    let (code, value) = match result {
        Ok(value) => (0, value),
        Err(error) => (
            1,
            json!({"error":{"code":"web_request_failed","message":format!("{error:#}")}}),
        ),
    };
    serde_json::to_writer(&mut *stdout, &value)?;
    writeln!(stdout)?;
    Ok(code)
}

pub(super) fn human_watch(args: &[OsString], stdout: &mut impl Write) -> Result<i32> {
    watch(
        args,
        crate::composition::production::web_conversation_cli_request,
        stdout,
        |out, value| {
            super::output::human_value(out, value)?;
            out.flush()?;
            Ok(())
        },
    )
}

fn watch<W: Write>(
    args: &[OsString],
    request: impl Fn(&str, Value, Duration) -> Result<Value>,
    stdout: &mut W,
    emit: impl Fn(&mut W, &Value) -> Result<()>,
) -> Result<i32> {
    let (thread_id, turn_id, seconds) = match args {
        [thread, turn] => (identifier(thread)?, identifier(turn)?, 30),
        [thread, turn, timeout] => (
            identifier(thread)?,
            identifier(turn)?,
            timeout
                .to_str()
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|seconds| (1..=300).contains(seconds))
                .context("expected a timeout from 1 to 300 seconds")?,
        ),
        _ => bail!("{USAGE}"),
    };
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut previous = None;
    let mut lost_connection = false;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        match request(
            READ,
            json!({"threadId":thread_id}),
            remaining.min(Duration::from_secs(20)),
        ) {
            Ok(snapshot) => {
                let turn = snapshot["turns"]
                    .as_array()
                    .and_then(|turns| {
                        turns
                            .iter()
                            .find(|turn| turn["turnId"].as_str() == Some(turn_id))
                    })
                    .context("this turn does not belong to the requested web conversation")?;
                let state = turn["state"]
                    .as_str()
                    .context("web turn state is missing")?;
                let pending = &snapshot["pendingApproval"];
                // The remaining-time counter changes without a new approval request.
                let marker = json!({"turn":turn, "approvalId":pending["approvalId"]});
                if lost_connection || previous.as_ref() != Some(&marker) {
                    emit(
                        stdout,
                        &json!({
                            "event": if lost_connection { "resynced" } else { "snapshot" },
                            "repositoryWorkspace": snapshot["repositoryWorkspace"],
                            "taskId": snapshot["taskId"], "turn":turn, "pendingApproval":pending,
                            "nextAction": if turn["actionRequired"] == "sign_in" {
                                json!({"command":"akra web-runtime manual"})
                            } else if pending["turnId"].as_str() == Some(turn_id) {
                                json!({"command":"akra web request-approval","threadId":thread_id,
                                    "turnId":turn_id,"approvalId":pending["approvalId"],"choices":["allow_once","deny"]})
                            } else { Value::Null },
                        }),
                    )?;
                    previous = Some(marker);
                }
                lost_connection = false;
                match state {
                    "running" => {}
                    "completed" => return Ok(0),
                    "failed" | "interrupted" => return Ok(1),
                    _ => bail!("unknown web turn state"),
                }
            }
            // The Gateway answered. Only a lost connection is worth another try.
            Err(error) if error.is::<KernelCallError>() => return Err(error),
            Err(_) if !lost_connection => {
                emit(
                    stdout,
                    &json!({"event":"connection_lost","threadId":thread_id,"turnId":turn_id}),
                )?;
                lost_connection = true;
            }
            Err(_) => {}
        }
        std::thread::sleep(
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(500)),
        );
    }
    emit(
        stdout,
        &json!({"event":"watch_expired","threadId":thread_id,"turnId":turn_id}),
    )?;
    Ok(1)
}

fn emit(stdout: &mut impl Write, value: &Value) -> Result<()> {
    serde_json::to_writer(&mut *stdout, value)?;
    writeln!(stdout)?;
    stdout.flush()?;
    Ok(())
}

fn parse(args: &[OsString], input: &mut dyn Read) -> Result<(&'static str, Value)> {
    let method = args.first().and_then(|arg| arg.to_str());
    Ok(match (method, args.get(1..).unwrap_or_default()) {
        (Some("status"), []) => (STATUS, json!({})),
        (Some("submit"), [source]) => (SUBMIT, submission(source, input)?),
        (Some("read"), [thread]) => (READ, json!({"threadId":identifier(thread)?})),
        (Some("interrupt"), [thread, turn]) => (
            INTERRUPT,
            json!({"threadId":identifier(thread)?,"turnId":identifier(turn)?}),
        ),
        (Some("request-approval"), [thread, turn, approval, choice]) => {
            let choice = choice
                .to_str()
                .filter(|choice| matches!(*choice, "allow_once" | "deny"))
                .context("expected allow_once or deny")?;
            (
                REQUEST_APPROVAL,
                json!({
                    "threadId":identifier(thread)?, "turnId":identifier(turn)?,
                    "approvalId":identifier(approval)?, "choice":choice,
                }),
            )
        }
        _ => bail!("{USAGE}"),
    })
}

fn identifier(arg: &OsStr) -> Result<&str> {
    arg.to_str()
        .filter(|value| !value.is_empty() && value.len() <= 256)
        .context("expected a non-empty UTF-8 identifier")
}

fn submission(source: &OsStr, input: &mut dyn Read) -> Result<Value> {
    let mut bytes = Vec::new();
    if source == "-" {
        input
            .take(MAX_SUBMISSION_BYTES + 1)
            .read_to_end(&mut bytes)?;
    } else {
        std::fs::File::open(Path::new(source))
            .context("cannot open the web request file")?
            .take(MAX_SUBMISSION_BYTES + 1)
            .read_to_end(&mut bytes)?;
    }
    ensure!(
        bytes.len() as u64 <= MAX_SUBMISSION_BYTES,
        "the web request exceeds the input limit"
    );
    let value: Value = serde_json::from_slice(&bytes).context("expected a JSON web request")?;
    ensure!(value.is_object(), "expected a JSON web request object");
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn web_cli_and_local_control_use_the_methods_in_the_embedded_spec() {
        let spec: Value = serde_json::from_str(super::super::kernel::SPEC).unwrap();
        let commands = spec["web_runtime"]["commands"].as_array().unwrap();
        assert_eq!(
            commands
                .iter()
                .map(|command| command["method"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [STATUS, SUBMIT, READ, READ, INTERRUPT, REQUEST_APPROVAL]
        );
    }

    #[test]
    fn web_submit_and_approval_use_only_the_local_web_contract() {
        let mut input = br#"{"requestId":"fixture-request-id","target":{"mode":"existing","threadId":"T"},"prompt":"fixture"}"#.as_slice();
        let mut output = Vec::new();
        let result = run_with(
            &["submit".into(), "-".into()],
            &mut input,
            |method, params, _| {
                assert_eq!(method, "akra/web-conversation/submit");
                assert_eq!(params["requestId"], "fixture-request-id");
                Ok(json!({"threadId":"T","turnId":"U","state":"running"}))
            },
            &mut output,
        )
        .unwrap();
        assert_eq!(result, 0);
        assert_eq!(
            serde_json::from_slice::<Value>(&output).unwrap()["turnId"],
            "U"
        );
        let (method, params) = parse(
            &[
                "request-approval".into(),
                "T".into(),
                "U".into(),
                "A".into(),
                "deny".into(),
            ],
            &mut std::io::empty(),
        )
        .unwrap();
        assert_eq!(method, "akra/web-conversation/request-approval");
        assert_eq!(
            params,
            json!({"threadId":"T","turnId":"U","approvalId":"A","choice":"deny"})
        );
    }

    #[test]
    fn web_watch_returns_a_refusal_at_once() {
        let mut output = Vec::new();
        let refusal = KernelCallError {
            code: -32001,
            message: "web conversations are disabled".into(),
        };
        let error = watch(
            &["T".into(), "U".into(), "2".into()],
            |_, _, _| Err(refusal.clone().into()),
            &mut output,
            emit,
        )
        .unwrap_err();
        assert_eq!(error.downcast_ref::<KernelCallError>(), Some(&refusal));
        assert!(output.is_empty());
    }

    #[test]
    fn web_watch_reconnects_with_a_read_and_returns_the_same_turn() {
        let calls = Cell::new(0);
        let mut output = Vec::new();
        let result = watch(&["T".into(), "U".into(), "3".into()], |method, params, _| {
            assert_eq!(method, "akra/web-conversation/read");
            assert_eq!(params["threadId"], "T");
            let request = calls.get();
            calls.set(request + 1);
            if request == 1 {
                bail!("fixture disconnect");
            }
            Ok(json!({"taskId":"task-fixture","turns":[{
                "threadId":"T","turnId":"U","state": if request == 0 { "running" } else { "completed" },
            }]}))
        }, &mut output, emit).unwrap();
        assert_eq!(result, 0);
        let values: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(
            values
                .iter()
                .map(|value| value["event"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["snapshot", "connection_lost", "resynced"]
        );
        assert_eq!(values[2]["turn"]["turnId"], "U");
    }
}
