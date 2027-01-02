//! The same JSON fields as ADE. Goal text, answers and plans stay out of process arguments.
use std::ffi::{OsStr, OsString};
use std::io::{IsTerminal, Read, Write};

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

use crate::application::port::goal_protocol::Request;

pub(super) fn run(args: &[OsString], stdout: &mut impl Write) -> Result<i32> {
    let request = parse(args, &mut std::io::stdin().lock());
    let key = request
        .as_ref()
        .ok()
        .and_then(Request::key)
        .map(str::to_owned);
    let result = request.and_then(|request| {
        if let Request::Control(p) = &request {
            confirm_human_choice(p)?;
        }
        super::production::goal_cli_request(request)
    });
    super::render(result, key.as_deref(), stdout)
}

fn parse(args: &[OsString], stdin: &mut dyn Read) -> Result<Request> {
    let args = args
        .strip_suffix(&[OsString::from("--json")])
        .unwrap_or(args);
    let id = |arg: &OsStr| -> Result<String> {
        Ok(arg
            .to_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 256)
            .context("expected a non-empty identifier")?
            .to_owned())
    };
    Ok(
        match (
            args.first().and_then(|s| s.to_str()),
            args.get(1..).unwrap_or_default(),
        ) {
            (Some("models"), []) => Request::Models,
            (Some("tool_hosts"), []) => Request::ToolHosts,
            (Some("list_threads"), []) => Request::Threads,
            (Some("read_thread"), [thread]) => Request::Thread(id(thread)?),
            (Some("readiness"), [thread]) => Request::Readiness(id(thread)?),
            (Some("list"), []) => Request::List,
            (Some("status"), [goal]) => {
                let goal = id(goal)?;
                // Attached values are not consumed by startup's global output flags.
                let goal = goal.strip_prefix("--id=").unwrap_or(&goal);
                check_goal_id(goal)?;
                Request::Status(goal.to_owned())
            }
            (Some("decisions"), [goal]) => Request::Decisions(id(goal)?),
            (Some("create_thread"), [source]) => {
                let mut p = input(source, stdin)?;
                allow(
                    &p,
                    &["requestKey", "cwd", "akraToolHost", "model", "effort"],
                )?;
                check_key(&p)?;
                let cwd = std::path::Path::new(non_empty(&p, "cwd")?);
                ensure!(
                    cwd.is_absolute() && cwd.is_dir(),
                    "cwd must be an absolute directory"
                );
                for field in ["model", "effort", "akraToolHost"] {
                    if !p[field].is_null() {
                        non_empty(&p, field)?;
                    }
                }
                // An omitted tool host must not silently opt into a configured default.
                if p.get("akraToolHost").is_none() {
                    p["akraToolHost"] = Value::Null;
                }
                Request::CreateThread(p)
            }
            (Some("control"), [source]) => control(input(source, stdin)?)?,
            _ => bail!("see akra describe: conversation_cli.goals"),
        },
    )
}

fn input(source: &OsStr, stdin: &mut dyn Read) -> Result<Value> {
    const LIMIT: u64 = 1 << 20;
    let mut bytes = Vec::new();
    if source == "-" {
        stdin.take(LIMIT + 1).read_to_end(&mut bytes)?;
    } else {
        std::fs::File::open(source)?
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)?;
    }
    ensure!(bytes.len() as u64 <= LIMIT, "goal request exceeds 1 MiB");
    serde_json::from_slice(&bytes).context("expected a JSON goal request")
}

fn non_empty<'a>(p: &'a Value, name: &str) -> Result<&'a str> {
    p[name]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .with_context(|| format!("expected non-empty {name}"))
}

fn check_id(p: &Value, field: &str) -> Result<()> {
    check_goal_id(non_empty(p, field)?)
}

fn check_goal_id(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
        "invalid goal id"
    );
    Ok(())
}

fn check_key(p: &Value) -> Result<()> {
    let key = non_empty(p, "requestKey")?;
    ensure!(
        (16..=128).contains(&key.len())
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_:.".contains(&b)),
        "invalid requestKey"
    );
    Ok(())
}

fn allow(p: &Value, fields: &[&str]) -> Result<()> {
    let object = p.as_object().context("expected a JSON object")?;
    ensure!(
        object.keys().all(|k| fields.contains(&k.as_str())),
        "unknown goal request field"
    );
    Ok(())
}

fn control(p: Value) -> Result<Request> {
    let action = non_empty(&p, "action")?;
    if action == "plan" {
        allow(
            &p,
            &[
                "action",
                "threadId",
                "requestId",
                "goal",
                "backendId",
                "auto",
                "coordinate",
                "verified",
                "project",
            ],
        )?;
        check_id(&p, "requestId")?;
        for field in ["threadId", "goal"] {
            non_empty(&p, field)?;
        }
        ensure!(
            p.get("backendId").is_none_or(|id| id == "chatgpt-poc"),
            "expected chatgpt-poc"
        );
        for flag in ["auto", "coordinate", "verified"] {
            ensure!(
                p.get(flag).is_none_or(Value::is_boolean),
                "expected boolean {flag}"
            );
        }
        return Ok(Request::Control(p));
    }
    check_id(&p, "id")?;
    ensure!(p["revision"].is_u64(), "expected unsigned revision");
    check_key(&p)?;
    let mut fields = vec!["action", "id", "revision", "requestKey"];
    match action {
        "edit" => {
            ensure!(
                p["tasks"].is_array() && p.get("reason").is_none_or(Value::is_string),
                "expected tasks array and optional reason"
            );
            fields.extend(["tasks", "reason"]);
        }
        "answer" => {
            non_empty(&p, "answer")?;
            fields.push("answer");
        }
        "handoff" => {
            non_empty(&p, "threadId")?;
            fields.push("threadId");
        }
        "linkPr" => {
            ensure!(p["link"].is_object(), "expected link");
            fields.push("link");
        }
        "auto" | "autoHandoff" => {
            ensure!(p["enabled"].is_boolean(), "expected boolean enabled");
            fields.push("enabled");
        }
        "pause" | "resume" | "check" | "approve" | "stop" | "cancel" | "confirm" | "rework"
        | "retryNotSent" | "confirmProcesses" => {}
        _ => bail!("unsupported goal control action"),
    }
    if matches!(
        action,
        "answer"
            | "handoff"
            | "linkPr"
            | "stop"
            | "cancel"
            | "confirm"
            | "confirmProcesses"
            | "retryNotSent"
    ) {
        ensure!(p["confirmed"] == true, "explicit confirmed:true required");
        fields.push("confirmed");
    } else if action == "rework" && p["confirmed"] == true {
        fields.push("confirmed");
    }
    if action == "confirm" && p.get("unavailableConfirmed").is_some() {
        ensure!(
            p["unavailableConfirmed"].is_boolean(),
            "expected boolean unavailableConfirmed"
        );
        fields.push("unavailableConfirmed");
    }
    allow(&p, &fields)?;
    Ok(Request::Control(p))
}

// Do not let a piped request assert human guidance or evidence of completed external processes.
fn confirm_human_choice(p: &Value) -> Result<()> {
    if !matches!(
        p["action"].as_str(),
        Some("answer" | "confirm" | "confirmProcesses" | "cancel" | "retryNotSent" | "rework")
    ) || p["confirmed"] != true
    {
        return Ok(());
    }
    let (stdin, mut stderr) = (std::io::stdin(), std::io::stderr());
    ensure!(
        stdin.is_terminal() && stderr.is_terminal(),
        "human confirmation requires a request file and an interactive terminal"
    );
    let phrase = format!(
        "{} {} {}",
        non_empty(p, "action")?,
        non_empty(p, "id")?,
        p["revision"]
    );
    writeln!(
        stderr,
        "Review the exact goal request and independently verify any external process has ended: {p}"
    )?;
    write!(stderr, "Type {phrase:?} to confirm: ")?;
    stderr.flush()?;
    let mut line = String::new();
    stdin.read_line(&mut line)?;
    ensure!(
        line.trim_end_matches(['\r', '\n']) == phrase,
        "goal control not confirmed"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unavailable_file_attestation_requires_the_confirm_action_and_a_boolean() {
        let parse_stdin = |p: &Value| {
            parse(
                &["control".into(), "-".into()],
                &mut p.to_string().as_bytes(),
            )
        };
        let mut p = json!({"action":"confirm","id":"g","revision":7,
            "requestKey":"cli-unavailable-01","confirmed":true,"unavailableConfirmed":true});
        assert!(parse_stdin(&p).is_ok());
        p["unavailableConfirmed"] = json!("true");
        assert!(parse_stdin(&p).is_err());
        p["unavailableConfirmed"] = json!(true);
        p["confirmed"] = json!(false);
        assert!(parse_stdin(&p).is_err());
        p["confirmed"] = json!(true);
        p["action"] = json!("confirmProcesses");
        assert!(parse_stdin(&p).is_err());
    }

    #[test]
    fn status_accepts_only_one_exact_goal_id_and_never_supplies_a_write_key() {
        let spec: Value = serde_json::from_str(super::super::SPEC).unwrap();
        assert!(
            spec["conversation_cli"]["goals"]["query"]
                .as_array()
                .unwrap()
                .contains(&json!("status <id>"))
        );
        let request = parse(
            &["status".into(), "g-1".into(), "--json".into()],
            &mut &b""[..],
        )
        .unwrap();
        assert!(request.key().is_none());
        assert!(matches!(request, Request::Status(id) if id == "g-1"));
        for goal in ["--human", "--json"] {
            let request = parse(
                &["status".into(), format!("--id={goal}").into()],
                &mut &b""[..],
            )
            .unwrap();
            assert!(matches!(request, Request::Status(id) if id == goal));
        }
        for args in [
            vec!["status".into()],
            vec!["status".into(), "".into()],
            vec!["status".into(), "--id=".into()],
            vec!["status".into(), "--id=bad id".into()],
            vec!["status".into(), "bad id".into()],
            vec!["status".into(), "x".repeat(65).into()],
            vec!["status".into(), "g".into(), "other".into()],
        ] {
            assert!(parse(&args, &mut &b""[..]).is_err());
        }
    }

    #[test]
    fn advertised_controls_reach_only_the_named_goal_and_require_their_keys() {
        let spec: Value = serde_json::from_str(super::super::SPEC).unwrap();
        let goals = &spec["conversation_cli"]["goals"];
        assert_eq!(
            goals["version"],
            crate::application::port::goal_protocol::VERSION
        );
        let parse_stdin = |p: &Value| {
            parse(
                &["control".into(), "-".into()],
                &mut p.to_string().as_bytes(),
            )
        };
        let plan = json!({"action":"plan","requestId":"plan-1","threadId":"room","goal":"Review","auto":false});
        assert_eq!(parse_stdin(&plan).unwrap().key(), Some("plan-1"));
        for action in goals["control"]["actions"].as_array().unwrap() {
            let mut p =
                json!({"action":action,"id":"g","revision":7,"requestKey":"cli-goal-change-01"});
            match action.as_str().unwrap() {
                "edit" => {
                    p["tasks"] =
                        json!([{"id":"t","title":"scope","acceptanceCriteria":["checked"]}])
                }
                "answer" => p["answer"] = json!("Continue"),
                "handoff" => p["threadId"] = json!("other"),
                "linkPr" => p["link"] = json!({"number":1}),
                "auto" | "autoHandoff" => p["enabled"] = json!(false),
                _ => {}
            }
            if goals["control"]["confirmedTrue"]
                .as_array()
                .unwrap()
                .contains(action)
            {
                assert!(parse_stdin(&p).is_err(), "{action}");
                p["confirmed"] = json!(true);
            }
            let Request::Control(actual) = parse_stdin(&p).unwrap() else {
                panic!("expected control")
            };
            assert_eq!(actual, p);
            p["requestKey"] = Value::Null;
            assert!(parse_stdin(&p).is_err(), "{action}");
        }
        for extra in [
            "threadId",
            "caller",
            "advice",
            "approved",
            "confirmed",
            "unavailableConfirmed",
        ] {
            let mut p =
                json!({"action":"resume","id":"g","revision":7,"requestKey":"cli-goal-change-01"});
            p[extra] = json!("forged");
            assert!(parse_stdin(&p).is_err());
        }
    }
}
