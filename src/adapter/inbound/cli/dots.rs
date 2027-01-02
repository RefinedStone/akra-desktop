//! dot 에게 일을 던지고 그 기록을 본다 (plan 65, #4446). Gateway 만 던진다: 여기에는 장부도 계정도 없다.
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::PathBuf;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use crate::application::port::inbound::akra_work_host_port::{
    DOTS_LOOK_METHOD, DOTS_THROW_METHOD, DOTS_THROWS_METHOD, LookRequest, ThrowRecord,
    ThrowRequest, ThrowsResponse,
};
use crate::composition::production::GatewayStartupFailure;
use crate::domain::akra_work::attempt::AttemptState;
use crate::domain::kernel_spec::KernelCallError;

pub(super) const USAGE: &str = "\
Usage: akra dots throw <task|-> [--workspace <path>] [--id <id>]\n\
       akra dots throws\n\
       akra dots look <id>";

const METHOD_NOT_FOUND: i64 = -32601;
const MAX_TASK_BYTES: u64 = 64 << 10;
const UNKNOWN: &str = "It is not known if the message was sent. Look in the dot room, or repeat with the same --id: \
    that only looks for the message. Do not use a new id for the same task.";

pub(super) fn run(args: &[OsString], stdout: &mut impl Write) -> Result<i32> {
    if args == [OsStr::new("--help")] || args == [OsStr::new("-h")] {
        writeln!(stdout, "{USAGE}")?;
        return Ok(0);
    }
    run_with(
        args,
        &mut std::io::stdin().lock(),
        crate::composition::production::dots_cli_request,
        stdout,
        &mut std::io::stderr(),
    )
}

fn run_with(
    args: &[OsString],
    input: &mut dyn Read,
    request: impl Fn(&str, Value) -> Result<Value>,
    stdout: &mut impl Write,
    stderr: &mut dyn Write,
) -> Result<i32> {
    let (code, value) = match args {
        [command] if command == "throws" => {
            let answer = request(DOTS_THROWS_METHOD, json!({})).map_err(|error| {
                if error.is::<KernelCallError>() {
                    readable(error)
                } else {
                    error.context("no Gateway answered; start akra-gateway first")
                }
            })?;
            let answer: ThrowsResponse =
                serde_json::from_value(answer).context("invalid Gateway reply")?;
            let throws: Vec<Value> = answer.throws.iter().map(report).collect();
            (0, json!({"throws": throws}))
        }
        [command, id] if command == "look" => {
            let id = id.to_str().context("the id is not UTF-8")?.to_owned();
            let answer = request(DOTS_LOOK_METHOD, serde_json::to_value(LookRequest { id })?)
                .map_err(readable)?;
            let record: ThrowRecord =
                serde_json::from_value(answer).context("invalid Gateway reply")?;
            (0, report(&record))
        }
        [command, rest @ ..] if command == "throw" => {
            let params = parse_throw(rest, input)?;
            // 답을 기다리다 멈춰도 Gateway 는 계속 던진다. 다시 부를 id 를 보내기 전에 알린다.
            writeln!(
                stderr,
                "If this command stops, repeat it with --id {}",
                params.id
            )?;
            let value = throw(&params, request);
            (i32::from(value["delivery"] != "sent"), value)
        }
        _ => bail!("{USAGE}"),
    };
    serde_json::to_writer(&mut *stdout, &value)?;
    writeln!(stdout)?;
    Ok(code)
}

/// 던진 뒤에는 오류로 끝내지 않는다. 보내지 않은 것과 보냈는지 모르는 것을 나누어 말하고, 다시 부를 id 를 늘 준다.
fn throw(params: &ThrowRequest, request: impl Fn(&str, Value) -> Result<Value>) -> Value {
    let answer = serde_json::to_value(params)
        .map_err(Into::into)
        .and_then(|params| request(DOTS_THROW_METHOD, params));
    let error = match answer.map(serde_json::from_value::<ThrowRecord>) {
        Ok(Ok(record)) => return report(&record),
        Ok(Err(error)) => error.into(),
        Err(error) => error,
    };
    // 답한 Gateway 의 거절과 켜지지 않은 Gateway 만 보내지 않은 것이 분명하다.
    let not_sent = error.is::<KernelCallError>() || error.is::<GatewayStartupFailure>();
    let (delivery, message) = if not_sent {
        // 앞의 요청은 보냈을 수 있다. 새 id 를 권하지 않는다.
        (
            "not_sent",
            "This request sent nothing to the dot. Repeat it with the same --id.",
        )
    } else {
        ("unknown", UNKNOWN)
    };
    json!({"id": params.id, "delivery": delivery, "message": message,
        "reason": format!("{:#}", readable(error))})
}

fn report(record: &ThrowRecord) -> Value {
    let attempt = &record.attempt;
    let first = attempt
        .throw
        .as_ref()
        .and_then(|throw| throw.messages.first());
    let (delivery, message) = if first.is_some_and(|message| message.sent.is_some()) {
        ("sent", "The dot room has the message.")
    } else if attempt.state == AttemptState::Failed {
        (
            "not_sent",
            "Nothing was sent to the dot, and this id is closed. Use a new id to throw the task again.",
        )
    } else {
        ("unknown", UNKNOWN)
    };
    json!({"id": attempt.work_id, "delivery": delivery, "message": message,
        "attempt": attempt, "receipts": record.receipts})
}

fn readable(error: anyhow::Error) -> anyhow::Error {
    match error.downcast::<KernelCallError>() {
        Ok(refusal) if refusal.code == METHOD_NOT_FOUND => anyhow::anyhow!(
            "the running Gateway cannot throw to a dot; turn on Dots in Akra Desktop, then restart the Gateway. \
             If Dots is on, the Gateway could not open its ledger: look at the `akra-work` folder of the Akra home"
        ),
        Ok(refusal) => anyhow::anyhow!(refusal.message),
        Err(error) => error,
    }
}

fn parse_throw(args: &[OsString], input: &mut dyn Read) -> Result<ThrowRequest> {
    let [task, options @ ..] = args else {
        bail!("{USAGE}");
    };
    let task = if task == "-" {
        let mut text = String::new();
        input.take(MAX_TASK_BYTES + 1).read_to_string(&mut text)?;
        ensure!(text.len() as u64 <= MAX_TASK_BYTES, "the task is too long");
        text
    } else {
        let task = task.to_str().context("the task is not UTF-8")?;
        ensure!(!task.starts_with("--"), "{USAGE}");
        task.to_owned()
    };
    let (mut workspace, mut id) = (None, None);
    for option in options.chunks(2) {
        match option {
            [flag, path] if flag == "--workspace" && workspace.is_none() => {
                workspace = Some(PathBuf::from(path));
            }
            [flag, value] if flag == "--id" && id.is_none() => {
                id = Some(value.to_str().context("the id is not UTF-8")?.to_owned());
            }
            _ => bail!("{USAGE}"),
        }
    }
    let workspace = match workspace {
        Some(path) => path,
        None => std::env::current_dir()?,
    };
    // Gateway 의 작업 폴더는 여기와 다르다.
    let workspace = std::fs::canonicalize(&workspace)
        .with_context(|| format!("cannot open the workspace `{}`", workspace.display()))?;
    Ok(ThrowRequest {
        id: id.unwrap_or_else(|| format!("throw-{:032x}", rand::random::<u128>())),
        workspace: workspace
            .to_str()
            .context("the workspace is not UTF-8")?
            .to_owned(),
        task,
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const FIXTURE: &str = include_str!("../../../../tests/fixtures/akra_work_contract_v1.json");

    fn record() -> Value {
        let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
        fixture["methods"]["throw"]["result"].clone()
    }

    fn run_dots(args: &[&str], answer: impl Fn(&str, Value) -> Result<Value>) -> (i32, Value) {
        let args: Vec<OsString> = args.iter().map(Into::into).collect();
        let mut stdout = Vec::new();
        let code = run_with(
            &args,
            &mut "piped task".as_bytes(),
            |method, params| answer(method, params),
            &mut stdout,
            &mut std::io::sink(),
        )
        .unwrap();
        (code, serde_json::from_slice(&stdout).unwrap())
    }

    #[test]
    fn a_throw_tells_sent_not_sent_and_unknown_apart() {
        let mut sent = record();
        sent["attempt"]["throw"]["messages"][0]["sent"] = json!({"messageId": "msg-1", "at": 1});
        let mut failed = record();
        failed["attempt"]["state"] = json!("failed");
        for (answer, code, delivery) in [
            (sent, 0, "sent"),
            (record(), 1, "unknown"),
            (failed, 1, "not_sent"),
        ] {
            let (got, value) =
                run_dots(&["throw", "task", "--id", "w-4"], |_, _| Ok(answer.clone()));
            assert_eq!((got, value["delivery"].as_str()), (code, Some(delivery)));
            assert_eq!(value["id"], "w-4");
        }
    }

    #[test]
    fn a_refusal_is_not_sent_and_a_lost_connection_is_unknown() {
        let refuse = |code, message: &str| {
            let refusal = KernelCallError {
                code,
                message: message.into(),
            };
            run_dots(&["throw", "task", "--id", "w-4"], move |_, _| {
                Err(refusal.clone().into())
            })
        };
        let (code, value) = refuse(-32000, "dot_off");
        assert_eq!((code, value["delivery"].as_str()), (1, Some("not_sent")));
        assert_eq!(value["reason"], "dot_off");
        assert!(value["message"].as_str().unwrap().contains("same --id"));
        let (_, value) = refuse(METHOD_NOT_FOUND, "unknown gateway method");
        assert!(value["reason"].as_str().unwrap().contains("turn on Dots"));

        let (code, value) = run_dots(&["throw", "task", "--id", "w-4"], |_, _| {
            bail!("the Gateway closed the connection before it answered")
        });
        assert_eq!((code, value["delivery"].as_str()), (1, Some("unknown")));
        assert_eq!(value["id"], "w-4");
        assert!(value["message"].as_str().unwrap().contains("same --id"));
    }

    #[test]
    fn a_throw_makes_an_id_and_sends_the_whole_folder_path() {
        let seen = RefCell::new(Vec::new());
        for task in ["task", "-"] {
            run_dots(&["throw", task, "--workspace", "."], |method, params| {
                assert_eq!(method, DOTS_THROW_METHOD);
                seen.borrow_mut()
                    .push(serde_json::from_value::<ThrowRequest>(params)?);
                Ok(record())
            });
        }
        let seen = seen.into_inner();
        assert_eq!([&*seen[0].task, &*seen[1].task], ["task", "piped task"]);
        assert_ne!(seen[0].id, seen[1].id);
        assert!(std::path::Path::new(&seen[0].workspace).is_absolute());
    }

    #[test]
    fn the_throws_are_listed_with_their_delivery() {
        let (code, value) = run_dots(&["throws"], |method, _| {
            assert_eq!(method, DOTS_THROWS_METHOD);
            Ok(json!({"throws": [record()]}))
        });
        assert_eq!(code, 0);
        assert_eq!(value["throws"][0]["delivery"], "unknown");
        assert_eq!(value["throws"][0]["id"], "w-4");
    }

    #[test]
    fn look_reports_the_actual_receipt_and_preserves_delivery() {
        let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
        let mut answer = fixture["methods"]["look"]["result"].clone();
        for state in ["passed", "failed"] {
            answer["attempt"]["state"] = json!(state);
            let (code, value) = run_dots(&["look", "w-4"], |method, params| {
                assert_eq!(method, DOTS_LOOK_METHOD);
                assert_eq!(params, json!({"id":"w-4"}));
                Ok(answer.clone())
            });
            assert_eq!(code, 0);
            assert_eq!(value["delivery"], "sent");
            assert_eq!(value["receipts"][0]["line"], "PR #42, CI 통과");
        }
    }

    #[test]
    fn wrong_arguments_never_reach_the_gateway() {
        for args in [
            &["throw"][..],
            &["throw", "--id", "w-1"],
            &["throw", "task", "--id"],
            &["throw", "task", "--id", "a", "--id", "b"],
            &["throws", "extra"],
            &["send", "task"],
        ] {
            let args: Vec<OsString> = args.iter().map(Into::into).collect();
            let result = run_with(
                &args,
                &mut std::io::empty(),
                |_, _| panic!("no request"),
                &mut Vec::new(),
                &mut std::io::sink(),
            );
            assert!(result.is_err(), "{args:?}");
        }
    }

    #[test]
    fn the_id_is_shown_before_anything_is_sent() {
        let throw = |stderr: &mut dyn Write, request: &dyn Fn(Value) -> Result<Value>| {
            run_with(
                &["throw".into(), "task".into()],
                &mut std::io::empty(),
                |_, params| request(params),
                &mut Vec::new(),
                stderr,
            )
        };
        let mut no_room: &mut [u8] = &mut [];
        assert!(throw(&mut no_room, &|_| panic!("the id is not shown")).is_err());

        let (seen, mut stderr) = (RefCell::new(String::new()), Vec::new());
        throw(&mut stderr, &|params| {
            *seen.borrow_mut() = params["id"].as_str().unwrap().to_owned();
            Ok(record())
        })
        .unwrap();
        let shown = String::from_utf8(stderr).unwrap();
        assert!(
            shown.ends_with(&format!("--id {}\n", seen.borrow())),
            "{shown}"
        );
    }
}
