//! ChatGPT connector call requests from the exact completed conversation record (C2).
//! Names and arguments are record evidence only: they do not establish execution or completion.
//! Audit correlation is fail-closed until an independently verified binding contract (D1 / #3215)
//! exists. No local audit directory is opened by this adapter.

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::application::port::outbound::chat_page_driver_port::ChatPageConnector;
use crate::application::port::outbound::chats_port::ChatRecord;

const CALL_TOOL_RECIPIENT: &str = "api_tool.call_tool";
const NOTICE: &str = "ChatGPT 도구 호출 요청입니다. 실행 여부와 결과는 확인되지 않았습니다. 실행되는 경우 Akra 의 승인과 sandbox 밖에서 실행될 수 있습니다.";
const UNANSWERED_NOTICE: &str = "ChatGPT 도구 호출 요청입니다. ChatGPT 기록에 이 요청의 도구 응답이 없습니다: ChatGPT 가 요청을 connector 로 보내지 않았거나 응답을 기록하지 않았습니다. 실행 여부는 확인되지 않았습니다.";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChatgptToolSource {
    pub(crate) connector: ChatPageConnector,
    /// The Tunnel's `observation-v1` folder (D1 decision A). `None` keeps tool results unknown.
    #[serde(default)]
    pub(crate) observation_directory: Option<std::path::PathBuf>,
}

/// D2 presentation hint for a request from the configured Tunnel connector.
/// This is not execution evidence. Names from other connectors are not classified.
fn request_kind(tool: &str, arguments: Option<&Value>) -> Option<&'static str> {
    match tool {
        "exec_command" | "run_script" => Some("command"),
        "apply_patch"
            if arguments
                .and_then(|args| args.get("checkOnly"))
                .and_then(Value::as_bool)
                == Some(true) =>
        {
            None
        }
        "write_file" | "replace_in_file" | "apply_patch" | "upload_file" | "copy_path"
        | "move_path" | "remove_path" | "create_directory" | "make_directory" | "chmod_path" => {
            Some("fileChange")
        }
        _ => None,
    }
}

/// True when the user message opens with this turn's marker. The record stores a selected
/// connector chip first, as `[$<name>](app://<appId>)` (seen 2026-12-07). Only the configured
/// connector's chip may come before the marker line.
pub(super) fn opens_with_marker(
    text: &str,
    marker: &str,
    source: Option<&ChatgptToolSource>,
) -> bool {
    let mut lines = text.lines();
    match lines.next() {
        Some(first) if first == marker => true,
        Some(first) => opens_with_chip(first, source) && lines.next() == Some(marker),
        None => false,
    }
}

/// True when `line` is the configured connector's chip, which binds its name to its exact app ID.
fn opens_with_chip(line: &str, source: Option<&ChatgptToolSource>) -> bool {
    source.is_some_and(|source| {
        line == format!(
            "[${}](app://{})",
            source.connector.name, source.connector.app_id
        )
    })
}

/// Called only after the exact final record and turn marker were verified.
#[cfg(test)]
pub(super) fn record_items(
    record: &ChatRecord,
    marker: &str,
    source: Option<&ChatgptToolSource>,
) -> Vec<Value> {
    record_requests(record, marker, source)
        .into_iter()
        .map(|(item, _)| item)
        .collect()
}

/// Each request with whether it came from the configured connector (exact app ID, or its name
/// bound by this turn's chip).
pub(super) fn record_requests(
    record: &ChatRecord,
    marker: &str,
    source: Option<&ChatgptToolSource>,
) -> Vec<(Value, bool)> {
    if record.truncated {
        return Vec::new();
    }
    let Some(start) = record
        .messages
        .iter()
        .rposition(|message| message.role == "user")
    else {
        return Vec::new();
    };
    if record.messages[start].hidden
        || !opens_with_marker(&record.messages[start].text, marker, source)
    {
        return Vec::new();
    }
    let chip = opens_with_chip(
        record.messages[start]
            .text
            .lines()
            .next()
            .unwrap_or_default(),
        source,
    );
    let mut seen = std::collections::HashSet::new();
    let turn = &record.messages[start + 1..];
    turn.iter()
        .enumerate()
        .filter_map(|(index, message)| {
            if message.role != "assistant" || message.id.trim().is_empty() || message.hidden {
                return None;
            }
            let call = message.tool_call.as_ref()?;
            if call.recipient != CALL_TOOL_RECIPIENT {
                return None;
            }
            let segments: Vec<_> = call
                .path
                .as_deref()?
                .split('/')
                .filter(|s| !s.is_empty())
                .collect();
            if segments.len() < 2 {
                return None;
            }
            let app = segments[0];
            let tool = *segments.last()?;
            if !seen.insert(message.id.as_str()) {
                return None;
            }
            // Match the configured app ID. A live record (2026-12-07) names the connector instead:
            // `/<name>/<link>/<tool>`. The name counts only when this turn's chip bound it to the app ID.
            let matched = source.filter(|source| {
                source.connector.app_id == app || (chip && source.connector.name == app)
            });
            let server = matched.map_or(app, |source| source.connector.name.as_str());
            let kind = matched.and_then(|_| request_kind(tool, call.arguments.as_ref()));
            let mut hash = Sha256::new();
            hash.update(marker.as_bytes());
            hash.update([0]);
            hash.update(message.id.as_bytes());
            let id = format!("chatgpt-tool-request-{:x}", hash.finalize());
            // ChatGPT records the connector's answer as a `tool` message before the next call. A call
            // without one was not sent or not answered: a live record (2026-12-07) ended a blocked call so.
            let answered = turn[index + 1..]
                .iter()
                .take_while(|next| next.tool_call.is_none())
                .any(|next| next.role == "tool");
            let item = json!({
                "type": "mcpToolCall", "id": id, "server": server, "tool": tool,
                "status": "inProgress", "arguments": call.arguments.clone().unwrap_or(Value::Null),
                "result": null, "error": null, "durationMs": null,
                "akraExecution": "chatgptExecutionUnverified",
                "akraNotice": if answered { NOTICE } else { UNANSWERED_NOTICE },
                "akraAudit": null, "akraRequestKind": kind, "akraRecordAnswered": answered,
            });
            Some((item, matched.is_some()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::outbound::app_server::cloud_chats::parse_record_fixture;
    const RECORD: &str = include_str!("fixtures/tool_turn_record.json");
    const MARKER: &str = "[akra-chat:00000000-0000-4000-8000-000000000002]";

    fn source() -> ChatgptToolSource {
        ChatgptToolSource {
            connector: ChatPageConnector {
                name: "Akra Tunnel".into(),
                app_id: "connector_tunnel".into(),
            },
            observation_directory: None,
        }
    }

    #[test]
    fn requests_are_ordered_stable_and_never_claim_execution() {
        let record = parse_record_fixture("conv-tool", RECORD).unwrap();
        let items = record_items(&record, MARKER, Some(&source()));
        assert_eq!(items, record_items(&record, MARKER, Some(&source())));
        let names: Vec<_> = items
            .iter()
            .map(|item| item["tool"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["exec_command", "search", "read_file"]);
        assert_eq!(items[0]["server"], "Akra Tunnel");
        assert_eq!(items[0]["arguments"]["cmd"], "cargo test");
        assert_eq!(items[0]["akraRequestKind"], "command");
        assert!(items[1]["akraRequestKind"].is_null());
        assert!(items[2]["akraRequestKind"].is_null());
        let root: Value = serde_json::from_str(include_str!(
            "../../../../schema/codex_app_server_protocol.v2.schemas.json"
        ))
        .unwrap();
        let schema = json!({"$schema":"http://json-schema.org/draft-07/schema#","$ref":"#/definitions/ThreadItem","definitions":root["definitions"]});
        let validator = jsonschema::draft7::new(&schema).unwrap();
        for item in &items {
            assert!(validator.is_valid(item));
            assert_eq!(item["status"], "inProgress");
            assert_eq!(item["akraExecution"], "chatgptExecutionUnverified");
            assert!(item["akraAudit"].is_null());
            assert!(item["error"].is_null());
        }
    }

    #[test]
    fn only_the_configured_connector_chip_may_precede_the_marker() {
        let chip = "[$Akra Tunnel](app://connector_tunnel)";
        let source = source();
        assert!(opens_with_marker(&format!("{MARKER}\n\nRun"), MARKER, None));
        assert!(opens_with_marker(
            &format!("{chip}\n{MARKER}\n\nRun"),
            MARKER,
            Some(&source)
        ));
        assert!(!opens_with_marker(
            &format!("{chip}\n{MARKER}"),
            MARKER,
            None
        ));
        let other = "[$Akra Tunnel](app://connector_other)";
        assert!(!opens_with_marker(
            &format!("{other}\n{MARKER}"),
            MARKER,
            Some(&source)
        ));
        assert!(!opens_with_marker(
            &format!("{chip}\nRun\n{MARKER}"),
            MARKER,
            Some(&source)
        ));
        assert!(!opens_with_marker("", MARKER, Some(&source)));

        // The live record shape: the chip line, then the marker, still yields the requests.
        let mut record = parse_record_fixture("conv-tool", RECORD).unwrap();
        let user = record
            .messages
            .iter_mut()
            .rfind(|message| message.role == "user")
            .unwrap();
        user.text = format!("{chip}\n{}", user.text);
        assert_eq!(record_items(&record, MARKER, Some(&source)).len(), 3);
    }

    #[test]
    fn a_name_path_matches_the_connector_only_when_this_turn_chip_binds_it() {
        let source = source();
        let mut record = parse_record_fixture("conv-tool", RECORD).unwrap();
        // The live path names the connector and a link: `/<name>/<link>/<tool>`.
        for message in &mut record.messages {
            if let Some(call) = message.tool_call.as_mut()
                && let Some(path) = call.path.as_mut()
            {
                *path = path.replace("/connector_tunnel/", "/Akra Tunnel/");
            }
        }
        let plain = record_requests(&record, MARKER, Some(&source));
        assert!(plain.iter().all(|(_, configured)| !configured));
        assert!(plain[0].0["akraRequestKind"].is_null());

        let user = record
            .messages
            .iter_mut()
            .rfind(|message| message.role == "user")
            .unwrap();
        user.text = format!("[$Akra Tunnel](app://connector_tunnel)\n{}", user.text);
        let bound = record_requests(&record, MARKER, Some(&source));
        assert!(bound[0].1);
        assert_eq!(bound[0].0["server"], "Akra Tunnel");
        assert_eq!(bound[0].0["akraRequestKind"], "command");
    }

    #[test]
    fn unrelated_turns_and_duplicate_record_messages_are_not_published() {
        let mut record = parse_record_fixture("conv-tool", RECORD).unwrap();
        assert!(
            record_items(
                &record,
                "[akra-chat:00000000-0000-4000-8000-000000000001]",
                None
            )
            .is_empty()
        );
        let call = record
            .messages
            .iter()
            .find(|message| message.id == "msg-exec")
            .unwrap()
            .clone();
        record.messages.push(call);
        assert_eq!(record_items(&record, MARKER, None).len(), 3);
        record.truncated = true;
        assert!(record_items(&record, MARKER, None).is_empty());
    }

    #[test]
    fn request_kind_requires_configured_app_id_and_falls_back_for_unknowns() {
        let mut record = parse_record_fixture("conv-tool", RECORD).unwrap();
        let original = record
            .messages
            .iter()
            .find(|m| m.id == "msg-exec")
            .unwrap()
            .clone();
        // Clone one real C2 shape to exercise same-name calls, unknowns and check-only.
        let cases = [
            (
                "connector_tunnel",
                "write_file",
                json!({"path":"fixture.txt"}),
                Some("fileChange"),
            ),
            ("connector_tunnel", "run_script", json!({}), Some("command")),
            ("connector_other", "exec_command", json!({}), None),
            ("connector_other", "write_file", json!({}), None),
            ("Akra Tunnel", "write_file", json!({}), None),
            (
                "connector_tunnel",
                "apply_patch",
                json!({"checkOnly":true}),
                None,
            ),
            (
                "connector_tunnel",
                "apply_patch",
                json!({"checkOnly":false}),
                Some("fileChange"),
            ),
            ("connector_tunnel", "exec_command_other", json!({}), None),
        ];
        let mut expected = Vec::new();
        for (i, (app, tool, args, kind)) in cases.into_iter().enumerate() {
            let mut message = original.clone();
            message.id = format!("review-fixture-{i}");
            let call = message.tool_call.as_mut().unwrap();
            call.path = Some(format!("/{app}/link_1/{tool}"));
            call.arguments = Some(args);
            record.messages.push(message);
            expected.push(json!(kind));
        }
        let items = record_items(&record, MARKER, Some(&source()));
        assert_eq!(items.len(), 3 + expected.len());
        for (item, expected) in items[3..].iter().zip(expected) {
            assert_eq!(item["akraRequestKind"], expected);
            assert_eq!(item["type"], "mcpToolCall");
            assert_eq!(item["akraExecution"], "chatgptExecutionUnverified");
            assert!(item["result"].is_null() && item["akraAudit"].is_null());
        }
        // With no configured connector, every request remains an ordinary tool.
        assert!(
            record_items(&record, MARKER, None)
                .iter()
                .all(|item| item["akraRequestKind"].is_null())
        );
    }

    #[test]
    fn legacy_audit_directory_does_not_enable_log_access() {
        let config: ChatgptToolSource = serde_json::from_value(json!({
            "connector": {"name":"Akra Tunnel","appId":"connector_tunnel"},
            "auditDirectory":"C:/unverified-other-session"
        }))
        .unwrap();
        assert_eq!(config, source());
        let record = parse_record_fixture("conv-tool", RECORD).unwrap();
        let items = record_items(&record, MARKER, Some(&config));
        assert!(items.iter().all(|item| item["akraAudit"].is_null()));
    }
}
