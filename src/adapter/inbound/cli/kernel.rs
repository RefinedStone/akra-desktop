//! Machine CLI. The embedded protocol specification owns command names and input fields.

use std::ffi::OsString;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;

use anyhow::{Context, Result, bail, ensure};
use rand::RngCore;
use serde_json::{Map, Value, json};

use crate::application::port::inbound::kernel_command_port::KernelCommandPort;
use crate::composition::production;
use crate::composition::production::gateway_threads::InitialThreadSettings;
use crate::domain::kernel_spec::{CommandEffect, CommandState, KernelCallError};
use crate::domain::pr_review::ReviewMode;
use crate::kernel_protocol::{
    CommandRequest, KernelQuery, TURN_MODEL_ID_PATTERN, valid_turn_model_id,
};

mod workspace;

pub(super) const SPEC: &str = include_str!("../../../../schema/akra-kernel-spec.json");

mod goals;

#[derive(Debug)]
struct Invocation {
    workspace: PathBuf,
    request: Request,
    wait: bool,
}

#[derive(Debug)]
enum Request {
    Command(CommandRequest),
    Query(KernelQuery),
    Conversation(ConversationCommand),
    Workspace(workspace::Operation),
}

#[derive(Debug)]
enum ConversationCommand {
    Create(Option<InitialThreadSettings>),
    List { cursor: Option<String> },
    Read { thread_id: String },
}

pub(super) fn describe(args: &[OsString], stdout: &mut impl Write) -> Result<i32> {
    let result = if args.is_empty() || args == [OsString::from("--json")] {
        serde_json::from_str(SPEC).context("invalid embedded kernel specification")
    } else {
        Err(anyhow::anyhow!("usage: akra describe --json"))
    };
    render(result, None, stdout)
}

pub(super) fn run(args: &[OsString], stdout: &mut impl Write) -> Result<i32> {
    if let [scope, rest @ ..] = args
        && scope == "goal"
    {
        return goals::run(rest, stdout);
    }
    run_with(args, execute, stdout)
}

/// Local operator entry. The machine command and Gateway surfaces expose no setter.
pub(super) fn pr_review_settings(args: &[OsString], stdout: &mut impl Write) -> Result<i32> {
    let result = (|| {
        let (mode, workspace) = match args {
            [mode] => (mode, std::env::current_dir()?),
            [mode, flag, path] if flag == "--workspace" => (mode, PathBuf::from(path)),
            _ => bail!("usage: akra pr-review-settings <off|observe|on> [--workspace <path>]"),
        };
        let mode = match mode.to_str() {
            Some("set-api-key") => {
                use std::io::Read;
                let stdin = std::io::stdin();
                ensure!(
                    !stdin.is_terminal(),
                    "pipe the dedicated API credential on stdin"
                );
                let settings = production::pr_review_settings(&workspace)?;
                let mut key = zeroize::Zeroizing::new(String::new());
                stdin.lock().take(515).read_to_string(&mut key)?;
                ensure!(key.len() < 515, "invalid PR review API credential");
                settings.set_api_key(key.trim_end_matches(['\r', '\n']))?;
                return Ok(json!({"repository":settings.repository(),"credential_saved":true}));
            }
            Some("off") => ReviewMode::Off,
            Some("observe") => ReviewMode::Observe,
            Some("on") => ReviewMode::On,
            _ => bail!("expected off, observe, or on"),
        };
        let stdin = std::io::stdin();
        let mut stderr = std::io::stderr();
        ensure!(
            stdin.is_terminal() && stderr.is_terminal(),
            "PR review settings require an interactive terminal"
        );
        let settings = production::pr_review_settings(&workspace)?;
        let repository = settings.repository();
        let confirmation = format!("{} {repository}", mode.as_str());
        write!(
            stderr,
            "Set PR review to {} for {repository}. Type `{confirmation}` to confirm: ",
            mode.as_str()
        )?;
        stderr.flush()?;
        let mut response = String::new();
        stdin.read_line(&mut response)?;
        ensure!(
            response.trim_end_matches(['\r', '\n']) == confirmation,
            "PR review settings were not changed"
        );
        settings.set_mode(mode)?;
        Ok(json!({ "repository": repository, "pr_review": mode }))
    })();
    render(result, None, stdout)
}

fn run_with(
    args: &[OsString],
    execute: impl FnOnce(Invocation) -> Result<Value>,
    stdout: &mut impl Write,
) -> Result<i32> {
    let invocation = parse(args);
    // A command that fails after it was sent may have run. The output carries its key, so that the
    // caller can send the same command again with that key and the kernel does not run it twice.
    let sent_key = invocation
        .as_ref()
        .ok()
        .and_then(|invocation| match &invocation.request {
            Request::Command(request) => request.idempotency_key.clone(),
            Request::Query(_) | Request::Conversation(_) | Request::Workspace(_) => None,
        });
    let preparing = matches!(
        &invocation,
        Ok(Invocation {
            request: Request::Workspace(workspace::Operation::Prepare(_)),
            ..
        })
    );
    let result = invocation.and_then(execute);
    // A preserved allocation is readable, but is not a successful preparation.
    let incomplete = preparing
        && result
            .as_ref()
            .is_ok_and(|record| record["state"] != "prepared");
    let code = render(result, sent_key.as_deref(), stdout)?;
    Ok(if incomplete { 1 } else { code })
}

fn execute(invocation: Invocation) -> Result<Value> {
    if let Request::Conversation(command) = invocation.request {
        return execute_conversation(command, &invocation.workspace);
    }
    if let Request::Workspace(command) = invocation.request {
        return command.execute(crate::composition::conversation_workspace::build().as_ref());
    }
    let port = production::build_kernel_command_port(&invocation.workspace)?;
    // Resolve and validate the repository before any launch. Never replay a command on a
    // transport error: the caller's idempotency key belongs to a single dispatch.
    let launch = if let Request::Command(request) = &invocation.request {
        let spec = request.command.kind().spec();
        spec.state == CommandState::Runtime && spec.effect != CommandEffect::Read
    } else {
        false
    };
    production::prepare_cli_gateway(launch)?;
    execute_with_port(invocation, port.as_ref())
}

fn execute_with_port(invocation: Invocation, port: &dyn KernelCommandPort) -> Result<Value> {
    match invocation.request {
        Request::Command(request) => port.command(
            request.command.kind(),
            serde_json::to_value(request.command)?,
            request.idempotency_key,
        ),
        Request::Query(query) => port.query(serde_json::to_value(query)?, invocation.wait),
        Request::Conversation(_) => bail!("conversation commands require a Gateway relay"),
        Request::Workspace(_) => bail!("workspace commands require the local workspace service"),
    }
}

fn execute_conversation(
    command: ConversationCommand,
    workspace: &std::path::Path,
) -> Result<Value> {
    use production::gateway_threads::{GatewayThreadCreationUnknown, connect};

    let (gateway, workspace) =
        connect(workspace, matches!(command, ConversationCommand::Create(_)))?;
    let mut applied = None;
    let thread = match command {
        ConversationCommand::Create(settings) => {
            match gateway.create_cli_gateway_thread(&workspace, settings.as_ref()) {
                Ok(thread) => {
                    applied = settings;
                    thread
                }
                Err(error) if settings.is_some() && error.is::<GatewayThreadCreationUnknown>() => {
                    return Ok(json!({
                        "state":"unknown", "turn_submitted":false,
                        "next":"Creation or initial settings unconfirmed. Do not retry creation. Run akra kernel thread list_threads with the same --workspace and choose the intended ID; verify settings before sending."
                    }));
                }
                Err(error) if error.is::<GatewayThreadCreationUnknown>() => {
                    return Ok(json!({
                        "state": "unknown",
                        "next": "Run akra kernel thread list_threads with the same --workspace and choose the intended ID."
                    }));
                }
                Err(error) => return Err(error),
            }
        }
        ConversationCommand::Read { thread_id } => {
            gateway.read_cli_gateway_thread(&workspace, &thread_id)?
        }
        ConversationCommand::List { cursor } => {
            let catalog = gateway.list_cli_gateway_threads(&workspace, cursor)?;
            let threads: Vec<_> = catalog
                .items
                .iter()
                .map(|row| {
                    json!({
                        "thread_id": row.id,
                        "workspace": row.cwd,
                        "title": row.title(),
                        "updated_at": row.updated_at_epoch
                    })
                })
                .collect();
            return Ok(
                json!({ "threads": threads, "warnings": catalog.warnings, "next_cursor": catalog.next_cursor }),
            );
        }
    };
    let mut receipt = json!({ "state": "observed", "thread_id": thread.thread_id, "workspace": thread.cwd, "title": thread.title });
    if let Some(settings) = applied {
        receipt["initial_settings"] = json!({"model":settings.model, "effort":settings.effort});
        receipt["turn_submitted"] = json!(false);
    }
    Ok(receipt)
}

fn render(result: Result<Value>, sent_key: Option<&str>, stdout: &mut impl Write) -> Result<i32> {
    let (output, code) = match result {
        Ok(output) => {
            let code = if !output["rejection"].is_null()
                || output["operation"]["state"] == "rejected"
                || output["state"] == "rejected"
            {
                2
            } else if output["processed"] == false
                || !output["failure"].is_null()
                || output["state"] == "unknown"
            {
                // A stored command that ran and failed is not an acceptance (plan 18 K4-9d).
                1
            } else {
                0
            };
            (output, code)
        }
        Err(error) => {
            let mut output = json!({"error": {"message": format!("{error:#}")}});
            // The code finds the entry in the `errors` list of the specification and its next steps.
            if let Some(kernel_error) = error.downcast_ref::<KernelCallError>() {
                output["error"]["code"] = json!(kernel_error.code);
            }
            if let Some(key) = sent_key {
                output["idempotency_key"] = json!(key);
            }
            (output, 1)
        }
    };
    serde_json::to_writer(&mut *stdout, &output)?;
    writeln!(stdout)?;
    Ok(code)
}

fn parse(args: &[OsString]) -> Result<Invocation> {
    parse_in_thread(args, std::env::var("CODEX_THREAD_ID").ok())
}

/// `codex_thread` 는 이 명령을 실행한 Codex 턴의 thread id 이다 (`CODEX_THREAD_ID`). 없으면 없다.
fn parse_in_thread(args: &[OsString], codex_thread: Option<String>) -> Result<Invocation> {
    let words = args
        .iter()
        .map(|word| {
            word.to_str()
                .context("kernel arguments must be valid UTF-8")
        })
        .collect::<Result<Vec<_>>>()?;
    let spec: Value = serde_json::from_str(SPEC)?;
    let mut positional = Vec::new();
    let mut fields = Map::new();
    let mut workspace = std::env::current_dir()?;
    let mut key = None;
    let mut wait = false;
    let mut seen = std::collections::BTreeSet::new();
    let mut index = 0;
    while index < words.len() {
        let word = words[index];
        if let Some(flag) = word.strip_prefix("--") {
            // A cursor is an ADE request ID. Keep --human, -c, and other option-like IDs
            // inside a single token so neither startup parsing nor this loop reinterprets them.
            let (flag, attached) = match flag.split_once('=') {
                Some((name @ ("request-id" | "after"), value))
                    if positional.first() == Some(&"workspace") =>
                {
                    (name, Some(value))
                }
                _ => (flag, None),
            };
            ensure!(seen.insert(flag), "duplicate option --{flag}");
            match flag {
                "json" => {}
                "wait" => wait = true,
                _ => {
                    let value = if let Some(value) = attached {
                        value
                    } else {
                        index += 1;
                        let value = words.get(index).context("option requires a value")?;
                        ensure!(!value.starts_with("--"), "option --{flag} requires a value");
                        *value
                    };
                    match flag {
                        "workspace" => workspace = PathBuf::from(value),
                        "idempotency-key" => key = Some(value.to_string()),
                        _ => {
                            ensure!(flag != "type", "--type is not an input field");
                            let name = flag.replace('-', "_");
                            ensure!(!fields.contains_key(&name), "duplicate field {name}");
                            fields.insert(name, Value::String(value.to_string()));
                        }
                    }
                }
            }
        } else {
            positional.push(word);
        }
        index += 1;
    }
    if let ["workspace", verb] = positional.as_slice() {
        ensure!(
            seen.contains("workspace") && !workspace.as_os_str().is_empty(),
            "workspace command requires --workspace"
        );
        ensure!(
            !wait && key.is_none(),
            "workspace commands do not accept --wait or --idempotency-key"
        );
        let operation = workspace::parse(verb, &workspace, fields)?;
        return Ok(Invocation {
            workspace,
            request: Request::Workspace(operation),
            wait,
        });
    }
    if let [
        "thread",
        verb @ ("create_thread" | "list_threads" | "read_thread"),
    ] = positional.as_slice()
    {
        ensure!(
            seen.contains("workspace"),
            "thread {verb} requires --workspace"
        );
        ensure!(
            !wait && key.is_none(),
            "thread {verb} does not accept --wait or --idempotency-key"
        );
        let command = match *verb {
            "create_thread" => {
                let settings = match (fields.remove("model"), fields.remove("effort")) {
                    (None, None) => None,
                    (Some(Value::String(model)), Some(Value::String(effort))) => {
                        Some(InitialThreadSettings::new(model, effort)?)
                    }
                    _ => bail!("create_thread requires --model and --effort together"),
                };
                ConversationCommand::Create(settings)
            }
            "list_threads" => ConversationCommand::List {
                cursor: fields
                    .remove("cursor")
                    .and_then(|cursor| cursor.as_str().map(str::to_owned)),
            },
            _ => ConversationCommand::Read {
                thread_id: fields
                    .remove("thread_id")
                    .and_then(|id| {
                        id.as_str()
                            .filter(|id| !id.trim().is_empty())
                            .map(str::to_owned)
                    })
                    .context("read_thread requires --thread-id")?,
            },
        };
        ensure!(fields.is_empty(), "unknown thread {verb} input field");
        return Ok(Invocation {
            workspace,
            request: Request::Conversation(command),
            wait,
        });
    }
    let (section, name, scope) = match positional.as_slice() {
        ["delegation", "submit"] => ("commands", "submit_delegation", Some("delegation")),
        ["delegation", verb @ ("status" | "result" | "wait"), id] => {
            ensure!(!fields.contains_key("id"), "duplicate delegation id");
            fields.insert("id".into(), Value::String((*id).into()));
            wait |= *verb == "wait";
            let name = if *verb == "result" {
                "delegation_result"
            } else {
                "delegation"
            };
            ("queries", name, None)
        }
        ["query", name] => ("queries", *name, None),
        ["history"] => {
            ensure!(fields.contains_key("after"), "history requires --after");
            ("queries", "history", None)
        }
        ["operation", id] => {
            ensure!(!fields.contains_key("op_id"), "duplicate operation id");
            fields.insert("op_id".into(), Value::String((*id).into()));
            ("queries", "operation", None)
        }
        [scope, name] => ("commands", *name, Some(*scope)),
        _ => bail!("usage: akra kernel <scope> <command> [--field value] --json"),
    };
    let entry = spec[section]
        .as_array()
        .context("missing embedded specification entries")?
        .iter()
        .find(|entry| entry["name"] == name)
        .with_context(|| format!("unknown kernel {section} name: {name}"))?;
    if let Some(scope) = scope {
        ensure!(
            entry["scope"] == scope,
            "command {name} does not belong to scope {scope}"
        );
        ensure!(!wait, "--wait is only valid for history and operation");
    } else {
        ensure!(
            key.is_none(),
            "--idempotency-key is only valid for commands"
        );
        ensure!(
            !wait || matches!(name, "history" | "operation" | "delegation"),
            "--wait is only valid for history, operation and delegation"
        );
    }
    let properties = entry["input"]["properties"]
        .as_object()
        .context("missing input properties")?;
    let mut input = Map::new();
    input.insert("type".into(), json!(name));
    if scope == Some("delegation") && name == "submit_delegation" {
        let delegation_key = key.get_or_insert_with(random_key);
        input.insert("idempotency_key".into(), json!(delegation_key));
    }
    for (name, raw) in fields {
        let property = properties
            .get(&name)
            .with_context(|| format!("unknown input field: {name}"))?;
        let property = resolve(property, &spec)?;
        let text = raw.as_str().context("expected argument text")?;
        let string_type = property["type"] == "string"
            || property["type"]
                .as_array()
                .is_some_and(|types| types.contains(&json!("string")));
        let value = if string_type {
            json!(text)
        } else {
            serde_json::from_str(text).with_context(|| format!("{name} requires a JSON value"))?
        };
        input.insert(name, value);
    }
    // plan 45 §5.7: Akra 가 실행한 Codex 턴이 보낸 위임은 그 대화에 묶는다. 대화 글에 식별자를 넣지 않는다.
    if scope == Some("delegation")
        && name == "submit_delegation"
        && !input.contains_key("source_thread_id")
        && let Some(thread) = codex_thread.filter(|thread| !thread.trim().is_empty())
    {
        input.insert("source_thread_id".into(), json!(thread));
        input.entry("origin").or_insert_with(|| json!("agent_turn"));
    }
    let input = Value::Object(input);
    validate(&entry["input"], &input, &spec, name)?;
    let request = if section == "commands" {
        let request: CommandRequest = serde_json::from_value(json!({
            "command": input,
            "idempotency_key": key.unwrap_or_else(random_key)
        }))?;
        request
            .descriptor()
            .map_err(|error| anyhow::anyhow!(error.message))?;
        request
            .command
            .clone()
            .into_input(&workspace.to_string_lossy())
            .map_err(|error| anyhow::anyhow!(error.message))?;
        Request::Command(request)
    } else {
        Request::Query(serde_json::from_value(input)?)
    };
    Ok(Invocation {
        workspace,
        request,
        wait,
    })
}

fn random_key() -> String {
    let mut bytes = [0_u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn resolve<'a>(schema: &'a Value, spec: &'a Value) -> Result<&'a Value> {
    match schema["$ref"].as_str() {
        Some(reference) => spec
            .pointer(
                reference
                    .strip_prefix('#')
                    .context("nonlocal schema reference")?,
            )
            .context("unknown schema reference"),
        None => Ok(schema),
    }
}

fn validate(schema: &Value, value: &Value, spec: &Value, path: &str) -> Result<()> {
    let schema = resolve(schema, spec)?;
    let matches_type = |kind: &str| match kind {
        "string" => value.is_string(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        "null" => value.is_null(),
        _ => false,
    };
    if let Some(kind) = schema.get("type") {
        let valid = kind.as_str().is_some_and(matches_type)
            || kind
                .as_array()
                .is_some_and(|types| types.iter().filter_map(Value::as_str).any(matches_type));
        ensure!(valid, "{path}: expected {kind}");
    }
    if let Some(expected) = schema.get("const") {
        ensure!(expected == value, "{path}: expected {expected}");
    }
    if let Some(allowed) = schema["enum"].as_array() {
        ensure!(allowed.contains(value), "{path}: invalid enum value");
    }
    for keyword in ["oneOf", "anyOf"] {
        if let Some(branches) = schema[keyword].as_array() {
            let count = branches
                .iter()
                .filter(|branch| validate(branch, value, spec, path).is_ok())
                .count();
            ensure!(
                count > 0 && (keyword != "oneOf" || count == 1),
                "{path}: invalid {keyword} value"
            );
        }
    }
    if let Some(text) = value.as_str() {
        let length = text.chars().count() as u64;
        ensure!(
            schema["minLength"].as_u64().is_none_or(|min| length >= min)
                && schema["maxLength"].as_u64().is_none_or(|max| length <= max),
            "{path}: invalid string length"
        );
        if let Some(pattern) = schema["pattern"].as_str() {
            match pattern {
                r"\S" => ensure!(!text.trim().is_empty(), "{path}: must not be blank"),
                TURN_MODEL_ID_PATTERN => {
                    ensure!(valid_turn_model_id(text), "{path}: invalid model ID")
                }
                "^[a-f0-9]{64}$" => ensure!(
                    text.len() == 64
                        && text
                            .bytes()
                            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
                    "{path}: expected 64 lowercase hexadecimal characters"
                ),
                _ => bail!("{path}: unsupported schema pattern"),
            }
        }
    }
    if let Some(number) = value.as_f64() {
        ensure!(
            !schema["minimum"].as_f64().is_some_and(|min| number < min)
                && !schema["maximum"].as_f64().is_some_and(|max| number > max),
            "{path}: number out of range"
        );
    }
    if let Some(fields) = value.as_object() {
        for required in schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            ensure!(fields.contains_key(required), "{path}: missing {required}");
        }
        for (name, field) in fields {
            if let Some(property) = schema["properties"].get(name) {
                validate(property, field, spec, &format!("{path}.{name}"))?;
            } else {
                ensure!(
                    schema["additionalProperties"] != false,
                    "{path}: unknown field {name}"
                );
            }
        }
    }
    if let Some(values) = value.as_array() {
        let length = values.len() as u64;
        ensure!(
            schema["minItems"].as_u64().is_none_or(|min| length >= min)
                && schema["maxItems"].as_u64().is_none_or(|max| length <= max),
            "{path}: invalid array length"
        );
        if let Some(items) = schema.get("items") {
            for (index, item) in values.iter().enumerate() {
                validate(items, item, spec, &format!("{path}[{index}]"))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::kernel_spec::KernelCommandKind;
    use std::sync::Mutex;

    struct FakeKernelPort {
        requests: Mutex<Vec<Value>>,
        answer: Value,
    }

    impl KernelCommandPort for FakeKernelPort {
        fn command(
            &self,
            kind: KernelCommandKind,
            input: Value,
            idempotency_key: Option<String>,
        ) -> Result<Value> {
            assert_eq!(input["type"], kind.name());
            self.requests.lock().unwrap().push(json!({
                "command": input, "idempotency_key": idempotency_key
            }));
            Ok(self.answer.clone())
        }

        fn query(&self, input: Value, wait: bool) -> Result<Value> {
            self.requests
                .lock()
                .unwrap()
                .push(json!({"query": input, "wait": wait}));
            Ok(self.answer.clone())
        }
    }

    fn arguments(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn embedded_description_is_one_json_line_without_a_kernel() {
        let mut output = Vec::new();
        assert_eq!(describe(&arguments(&["--json"]), &mut output).unwrap(), 0);
        let text = String::from_utf8(output).unwrap();
        assert_eq!(text.lines().count(), 1);
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            serde_json::from_str::<Value>(SPEC).unwrap()
        );
    }

    #[test]
    fn empty_thread_cli_requires_explicit_workspace_and_no_turn_or_retry_key() {
        let cwd = std::env::current_dir().unwrap();
        let workspace = cwd.to_string_lossy().into_owned();
        for (words, kind) in [
            (
                vec![
                    "thread",
                    "create_thread",
                    "--workspace",
                    &workspace,
                    "--json",
                ],
                "create",
            ),
            (
                vec![
                    "thread",
                    "list_threads",
                    "--workspace",
                    &workspace,
                    "--json",
                ],
                "list",
            ),
            (
                vec![
                    "thread",
                    "read_thread",
                    "--workspace",
                    &workspace,
                    "--thread-id",
                    "t-1",
                    "--json",
                ],
                "read",
            ),
        ] {
            let parsed = parse(&arguments(&words)).unwrap();
            assert_eq!(parsed.workspace, cwd);
            assert!(matches!(
                (&parsed.request, kind),
                (
                    Request::Conversation(ConversationCommand::Create(None)),
                    "create"
                ) | (
                    Request::Conversation(ConversationCommand::List { .. }),
                    "list"
                ) | (
                    Request::Conversation(ConversationCommand::Read { .. }),
                    "read"
                )
            ));
        }
        for words in [
            vec!["thread", "create_thread", "--json"],
            vec![
                "thread",
                "create_thread",
                "--workspace",
                &workspace,
                "--idempotency-key",
                "retry",
            ],
            vec![
                "thread",
                "create_thread",
                "--workspace",
                &workspace,
                "--wait",
            ],
            vec![
                "thread",
                "create_thread",
                "--workspace",
                &workspace,
                "--unexpected",
                "yes",
            ],
            vec!["thread", "read_thread", "--workspace", &workspace],
            vec![
                "thread",
                "read_thread",
                "--workspace",
                &workspace,
                "--thread-id",
                "",
            ],
        ] {
            assert!(parse(&arguments(&words)).is_err(), "{words:?}");
        }
    }

    #[test]
    fn empty_thread_settings_are_an_explicit_creation_only_pair() {
        let parse_settings = |verb, flags: &[&str]| {
            let mut words = vec!["thread", verb, "--workspace", "."];
            words.extend_from_slice(flags);
            parse(&arguments(&words))
        };
        let pair = ["--model", "gpt-test", "--effort", "ultra"];
        let parsed = parse_settings("create_thread", &pair).unwrap();
        assert!(
            matches!(parsed.request, Request::Conversation(ConversationCommand::Create(Some(s)))
            if s.model == "gpt-test" && s.effort == "ultra")
        );
        for flags in [
            &pair[..2],
            &pair[2..],
            &["--model", "", "--effort", "high"],
            &["--model", "gpt-test", "--effort", "high\n"],
            &[
                "--model",
                "gpt-test",
                "--effort",
                "high",
                "--sandbox",
                "workspace-write",
            ],
            &[
                "--model",
                "gpt-test",
                "--effort",
                "high",
                "--thread-id",
                "existing",
            ],
            &[
                "--model",
                "gpt-test",
                "--effort",
                "high",
                "--prompt",
                "do not send",
            ],
            &[
                "--model",
                "gpt-test",
                "--effort",
                "high",
                "--idempotency-key",
                "retry",
            ],
        ] {
            assert!(parse_settings("create_thread", flags).is_err(), "{flags:?}");
        }
        assert!(parse_settings("list_threads", &pair).is_err());
        assert!(
            parse_settings(
                "read_thread",
                &[
                    "--thread-id",
                    "existing",
                    "--model",
                    "gpt-test",
                    "--effort",
                    "high"
                ]
            )
            .is_err()
        );
    }

    #[test]
    fn lost_creation_response_requires_manual_selection_and_nonzero_exit() {
        let mut output = Vec::new();
        assert_eq!(
            render(
                Ok(json!({"state":"unknown", "next":"Select an ID from the same workspace."})),
                None,
                &mut output
            )
            .unwrap(),
            1
        );
        let value: Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(value["state"], "unknown");
        assert!(value["next"].as_str().unwrap().contains("Select"));
        let spec: Value = serde_json::from_str(SPEC).unwrap();
        let commands = spec["conversation_cli"]["commands"].as_array().unwrap();
        assert_eq!(commands.len(), 3);
        assert_eq!(commands[0]["name"], "create_thread");
        assert!(
            commands[0]["unknown_outcome"]
                .as_str()
                .unwrap()
                .contains("Do not retry")
        );
    }

    #[test]
    fn main_dispatch_keeps_machine_errors_out_of_the_human_error_path() {
        for (words, code) in [
            (vec!["describe", "--json"], 0),
            (vec!["describe"], 0),
            (vec!["describe", "--invalid"], 1),
            (vec!["kernel", "unknown", "unknown", "--json"], 1),
        ] {
            let mut output = Vec::new();
            assert_eq!(
                super::super::run_with_args(words, &mut output).unwrap(),
                Some(code)
            );
            assert_eq!(
                String::from_utf8(output.clone()).unwrap().lines().count(),
                1
            );
            serde_json::from_slice::<Value>(&output).unwrap();
        }
    }

    #[test]
    fn invalid_arguments_are_one_json_line_with_exit_one() {
        for words in [
            vec![
                "thread",
                "submit_prompt",
                "--thread-id",
                "t",
                "--prompt",
                "  ",
                "--json",
            ],
            vec!["thread", "submit_prompt", "--thread-id", "t", "--json"],
            vec!["planning", "reset_planning", "--target", "invalid"],
            vec!["auto_follow", "set_auto_follow_max_turns", "--value", "-1"],
            vec![
                "auto_follow",
                "set_auto_follow_max_turns",
                "--value",
                "18446744073709551616",
            ],
            vec!["query", "history", "--limit", "4294967296"],
            vec!["query", "history", "--limit", "-1"],
            vec!["session", "load_sessions", "--unknown", "x"],
            vec!["thread", "load_sessions"],
            vec!["operation", "not-an-integer"],
            vec!["history"],
            vec!["query", "sessions", "--wait"],
            vec!["session", "load_sessions", "--json", "--json"],
            vec!["session", "load_sessions", "--type", "stop_all"],
            vec!["session", "load_sessions", "--idempotency-key", " "],
        ] {
            let mut output = Vec::new();
            assert_eq!(
                run(&arguments(&words), &mut output).unwrap(),
                1,
                "{words:?}"
            );
            let text = String::from_utf8(output).unwrap();
            assert_eq!(text.lines().count(), 1, "{words:?}");
            assert!(serde_json::from_str::<Value>(&text).unwrap()["error"]["message"].is_string());
        }
    }

    /// A value that the schema accepts: the first enum value, a text, a number, a list of one item, or an object
    /// with its required fields.
    fn sample_value(schema: &Value, spec: &Value) -> Value {
        let schema = resolve(schema, spec).unwrap();
        if let Some(values) = schema["enum"].as_array() {
            return values[0].clone();
        }
        let kind = match &schema["type"] {
            Value::Array(kinds) => kinds[0].as_str().unwrap().to_string(),
            kind => kind.as_str().unwrap_or("object").to_string(),
        };
        match kind.as_str() {
            "string" if schema["pattern"] == "^[a-f0-9]{64}$" => json!("a".repeat(64)),
            "string" => json!("test-value"),
            "boolean" => json!(true),
            // Distinct items satisfy `minItems` and unique option ids.
            "array" => Value::Array(
                (0..schema["minItems"].as_u64().unwrap_or(1).max(1))
                    .map(|index| match sample_value(&schema["items"], spec) {
                        Value::Object(fields) => Value::Object(
                            fields
                                .into_iter()
                                .map(|(name, value)| match value {
                                    Value::String(text) => (name, json!(format!("{text}-{index}"))),
                                    other => (name, other),
                                })
                                .collect(),
                        ),
                        other => other,
                    })
                    .collect(),
            ),
            "object" => Value::Object(
                schema["required"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|name| {
                        (
                            name.to_string(),
                            if name == "workspace_dir" {
                                json!("/workspace")
                            } else {
                                sample_value(&schema["properties"][name], spec)
                            },
                        )
                    })
                    .collect(),
            ),
            _ => json!(1),
        }
    }

    #[test]
    fn schema_owns_the_command_names_and_scopes() {
        let spec: Value = serde_json::from_str(SPEC).unwrap();
        for entry in spec["commands"].as_array().unwrap() {
            let mut words = vec![
                entry["scope"].as_str().unwrap().to_string(),
                entry["name"].as_str().unwrap().to_string(),
                "--workspace".to_string(),
                "/workspace".to_string(),
            ];
            for name in entry["input"]["required"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .filter(|name| *name != "type")
            {
                let sample = sample_value(&entry["input"]["properties"][name], &spec);
                // A string goes as it is. Every other value goes as JSON text.
                let value = match sample.as_str() {
                    Some(text) => text.to_string(),
                    None => sample.to_string(),
                };
                words.extend([format!("--{name}"), value]);
            }
            let parsed = parse(&words.iter().map(OsString::from).collect::<Vec<_>>()).unwrap();
            let Request::Command(request) = parsed.request else {
                panic!("expected command");
            };
            assert_eq!(
                serde_json::to_value(request.command).unwrap()["type"],
                entry["name"]
            );
        }
    }

    #[test]
    fn evidence_tokens_and_page_lengths_are_checked_before_dispatch() {
        let token = "a".repeat(64);
        for candidate in [
            token.clone(),
            "A".repeat(64),
            "g".repeat(64),
            "a".repeat(63),
            "a".repeat(65),
            format!(" {token}"),
            format!("{token}\n"),
        ] {
            let parsed = parse(&arguments(&[
                "planning",
                "prepare_evidence",
                "--request-id",
                "prepare-1",
                "--task-id",
                "task-1",
                "--criterion-id",
                "criterion-1",
                "--scope-id",
                &candidate,
                "--expected-acceptance-revision",
                "1",
            ]));
            assert_eq!(parsed.is_ok(), candidate == token, "{candidate:?}");
        }
        for (length, accepted) in [(0, false), (1, true), (256, true), (257, false)] {
            let ids = (0..length)
                .map(|index| format!("task-{index}"))
                .collect::<Vec<_>>();
            let ids = serde_json::to_string(&ids).unwrap();
            let parsed = parse(&arguments(&["query", "task_evidence", "--task-ids", &ids]));
            assert_eq!(parsed.is_ok(), accepted, "task_ids length {length}");
        }
        assert!(parse(&arguments(&["query", "task_evidence", "--task-ids", "[1]"])).is_err());
        assert!(
            validate(
                &json!({ "pattern": "unknown" }),
                &json!("anything"),
                &json!({}),
                "text"
            )
            .is_err()
        );
    }

    #[test]
    fn a_failed_command_prints_the_error_code_and_the_key_to_send_again() {
        // The command may have run. The same key makes the second send safe.
        let failing = |_: Invocation| -> Result<Value> {
            Err(KernelCallError {
                code: -32013,
                message: "the kernel did not answer in time".to_string(),
            }
            .into())
        };
        let mut output = Vec::new();
        let words = arguments(&["thread", "stop_all", "--idempotency-key", "caller-key"]);
        assert_eq!(run_with(&words, failing, &mut output).unwrap(), 1);
        let printed: Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(printed["error"]["code"], -32013);
        assert_eq!(printed["idempotency_key"], "caller-key");

        // A generated key is printed too. A query has no key, and an error without a code prints none.
        let mut output = Vec::new();
        let words = arguments(&["thread", "stop_all"]);
        assert_eq!(run_with(&words, failing, &mut output).unwrap(), 1);
        let printed: Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(printed["idempotency_key"].as_str().unwrap().len(), 32);
        let mut output = Vec::new();
        let lost = |_: Invocation| -> Result<Value> { bail!("connection lost") };
        let words = arguments(&["query", "planning"]);
        assert_eq!(run_with(&words, lost, &mut output).unwrap(), 1);
        let printed: Value = serde_json::from_slice(&output).unwrap();
        assert!(printed.get("idempotency_key").is_none());
        assert!(printed["error"].get("code").is_none());
    }

    #[test]
    fn caller_keys_are_preserved_and_generated_keys_are_per_invocation() {
        let words = arguments(&[
            "session",
            "load_sessions",
            "--idempotency-key",
            "caller-key",
        ]);
        let Request::Command(request) = parse(&words).unwrap().request else {
            panic!("expected command");
        };
        assert_eq!(request.idempotency_key.as_deref(), Some("caller-key"));
        let words = arguments(&["session", "load_sessions"]);
        let Request::Command(first) = parse(&words).unwrap().request else {
            panic!("expected command");
        };
        let Request::Command(second) = parse(&words).unwrap().request else {
            panic!("expected command");
        };
        assert_eq!(first.idempotency_key.as_ref().unwrap().len(), 32);
        assert_ne!(first.idempotency_key, second.idempotency_key);
    }

    #[test]
    fn typed_queries_preserve_cursor_operation_and_wait() {
        let parsed = parse(&arguments(&[
            "history", "--after", "42", "--limit", "5", "--wait", "--json",
        ]))
        .unwrap();
        assert!(parsed.wait);
        let Request::Query(query) = parsed.request else {
            panic!("expected query");
        };
        assert_eq!(query.history_range(), Some((42, 5)));
        let parsed = parse(&arguments(&["operation", "42", "--wait"])).unwrap();
        assert!(parsed.wait);
        let Request::Query(query) = parsed.request else {
            panic!("expected query");
        };
        assert_eq!(query.operation_id(), Some(42));
    }

    #[test]
    fn receipt_rejections_and_unreachable_results_have_distinct_exit_codes() {
        for (value, expected) in [
            (json!({"processed":true}), 0),
            (
                json!({"processed":true,"rejection":{"reason":"busy","next":[{"step":"stop"}]}}),
                2,
            ),
            (json!({"type":"operation","state":"rejected"}), 2),
            // A successful operation lookup preserves its failure evidence and exit code.
            (
                json!({"type":"operation","state":"failed","records":[
                    {"event":{"kind":"turn_ended","turn_id":"selected-turn-1","outcome":"failed"}},
                    {"event":{"kind":"command_completed","detail":crate::domain::conversation::TURN_SELECTION_RESTORE_FAILED}}
                ]}),
                0,
            ),
            (json!({"processed":false}), 1),
        ] {
            let mut output = Vec::new();
            assert_eq!(
                render(Ok(value.clone()), None, &mut output).unwrap(),
                expected
            );
            assert_eq!(serde_json::from_slice::<Value>(&output).unwrap(), value);
        }
    }

    #[test]
    fn commands_use_the_application_port_and_preserve_the_kernel_receipt() {
        for (receipt, expected_code) in [
            (
                json!({"processed":true,"operation":{"op_id":7,"state":"accepted","next":{"query":"history","after":7}}}),
                0,
            ),
            (
                json!({"processed":true,"rejection":{"reason":"busy","message":"busy","next":[{"step":"wait_for","event":"thread_activity"},{"step":"resend"}]}}),
                2,
            ),
        ] {
            let port = FakeKernelPort {
                requests: Mutex::new(Vec::new()),
                answer: receipt.clone(),
            };
            let invocation = parse(&arguments(&[
                "thread",
                "submit_prompt",
                "--thread-id",
                "thread-1",
                "--prompt",
                "a prompt\nwith two lines",
                "--idempotency-key",
                "explicit-key",
                "--json",
            ]))
            .unwrap();
            let mut output = Vec::new();
            assert_eq!(
                render(execute_with_port(invocation, &port), None, &mut output).unwrap(),
                expected_code
            );
            assert_eq!(serde_json::from_slice::<Value>(&output).unwrap(), receipt);
            assert_eq!(String::from_utf8(output).unwrap().lines().count(), 1);
            assert_eq!(
                *port.requests.lock().unwrap(),
                vec![json!({
                    "command":{"type":"submit_prompt","thread_id":"thread-1","prompt":"a prompt\nwith two lines"},
                    "idempotency_key":"explicit-key"
                })]
            );
        }
    }

    #[test]
    fn submit_prompt_selects_exact_turn_settings_without_changing_the_target_or_key() {
        let port = FakeKernelPort {
            requests: Mutex::default(),
            answer: json!({"processed":true,"operation":{"op_id":42,"state":"accepted"}}),
        };
        let words = [
            "thread",
            "submit_prompt",
            "--thread-id",
            "thread-2",
            "--prompt",
            "hello",
            "--idempotency-key",
            "key-1",
            "--json",
        ];
        let invoke = |extra: &[&str]| parse(&arguments(&[words.as_slice(), extra].concat()));
        let selected = invoke(&["--model", "model-B", "--effort", "xhigh"]).unwrap();
        assert_eq!(execute_with_port(selected, &port).unwrap(), port.answer);
        assert_eq!(
            *port.requests.lock().unwrap(),
            [json!({
                "command":{"type":"submit_prompt","thread_id":"thread-2","prompt":"hello",
                           "model":"model-B","effort":"xhigh"},
                "idempotency_key":"key-1"
            })]
        );
        for effort in ["none", "minimal", "low", "medium", "high", "xhigh", "max"] {
            assert!(invoke(&["--effort", effort]).is_ok(), "{effort}");
        }
        assert!(invoke(&["--model", "model-A"]).is_ok());
        assert!(invoke(&["--model", &"m".repeat(256)]).is_ok());
        assert!(invoke(&["--model", &"m".repeat(257)]).is_err());
        for pair in [
            ["--model", " "],
            ["--model", " A"],
            ["--model", "A B"],
            ["--model", "A\u{0080}B"],
            ["--model", "A\u{00a0}B"],
            ["--model", "A\u{3000}B"],
            ["--model", "x\ny"],
            ["--effort", "ultra"],
            ["--effort", "High"],
            ["--approval-policy", "never"],
            ["--account", "someone-else"],
        ] {
            assert!(invoke(&pair).is_err(), "{pair:?}");
        }
        assert!(invoke(&["--model", "a", "--model", "b"]).is_err());
        assert!(
            parse(&arguments(&[
                "thread",
                "steer_turn",
                "--thread-id",
                "thread-2",
                "--expected-turn-id",
                "a",
                "--prompt",
                "test",
                "--effort",
                "high",
                "--json"
            ]))
            .is_err()
        );
    }

    #[test]
    fn delegation_wait_uses_the_read_query_and_preserves_the_job_id() {
        let port = FakeKernelPort {
            requests: Mutex::new(Vec::new()),
            answer: json!({"type":"delegation","delegation":null}),
        };
        let invocation = parse(&arguments(&["delegation", "wait", "job-1", "--json"])).unwrap();
        execute_with_port(invocation, &port).unwrap();
        assert_eq!(
            *port.requests.lock().unwrap(),
            vec![json!({"query":{"type":"delegation","id":"job-1"},"wait":true})]
        );
    }

    #[test]
    fn a_dot_submit_from_a_codex_turn_is_bound_to_that_thread() {
        use crate::domain::delegation::{DelegationOrigin, DotSettings};

        let submit = |extra: &[&str], thread: Option<&str>| {
            let mut words = vec![
                "delegation",
                "submit",
                "--instruction",
                "Survey",
                "--backend",
                "dot_room",
                "--dot-settings",
                r#"{"effort":"high"}"#,
            ];
            words.extend_from_slice(extra);
            words.push("--json");
            let Request::Command(request) =
                parse_in_thread(&arguments(&words), thread.map(str::to_owned))
                    .unwrap()
                    .request
            else {
                panic!("submit is a command");
            };
            let crate::kernel_protocol::KernelCommand::SubmitDelegation {
                source_thread_id,
                origin,
                dot_settings,
                ..
            } = request.command
            else {
                panic!("submit_delegation");
            };
            (source_thread_id, origin, dot_settings)
        };
        let (thread, origin, settings) = submit(&[], Some("thread-9"));
        assert_eq!(thread.as_deref(), Some("thread-9"));
        assert_eq!(origin, Some(DelegationOrigin::AgentTurn));
        assert_eq!(
            settings,
            Some(DotSettings {
                model: None,
                effort: Some("high".into()),
            })
        );
        // 적은 대화가 먼저이다. Codex 턴 밖에서는 묶지 않는다.
        let (thread, origin, _) = submit(&["--source-thread-id", "thread-1"], Some("thread-9"));
        assert_eq!((thread.as_deref(), origin), (Some("thread-1"), None));
        assert_eq!(submit(&[], None).0, None);
        assert_eq!(submit(&[], Some(" ")).0, None);
    }

    #[test]
    fn wait_is_forwarded_to_the_application_port_not_implemented_by_cli_polling() {
        let port = FakeKernelPort {
            requests: Mutex::new(Vec::new()),
            answer: json!({"type":"operation","op_id":7,"state":"done","records":[]}),
        };
        let invocation = parse(&arguments(&["operation", "7", "--wait"])).unwrap();
        let mut output = Vec::new();
        assert_eq!(
            render(execute_with_port(invocation, &port), None, &mut output).unwrap(),
            0
        );
        assert_eq!(
            *port.requests.lock().unwrap(),
            vec![json!({
                "query":{"type":"operation","op_id":7}, "wait":true
            })]
        );
    }
}
