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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChatgptToolSource {
    pub(crate) connector: ChatPageConnector,
}

/// Called only after the exact final record and turn marker were verified.
pub(super) fn record_items(
    record: &ChatRecord,
    marker: &str,
    source: Option<&ChatgptToolSource>,
) -> Vec<Value> {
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
    if record.messages[start].hidden || record.messages[start].text.lines().next() != Some(marker) {
        return Vec::new();
    }
    let mut seen = std::collections::HashSet::new();
    record.messages[start + 1..]
        .iter()
        .filter_map(|message| {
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
            let server = source
                .filter(|source| source.connector.app_id == app)
                .map_or(app, |source| source.connector.name.as_str());
            let mut hash = Sha256::new();
            hash.update(marker.as_bytes());
            hash.update([0]);
            hash.update(message.id.as_bytes());
            let id = format!("chatgpt-tool-request-{:x}", hash.finalize());
            Some(json!({
                "type": "mcpToolCall", "id": id, "server": server, "tool": tool,
                "status": "inProgress", "arguments": call.arguments.clone().unwrap_or(Value::Null),
                "result": null, "error": null, "durationMs": null,
                "akraExecution": "chatgptExecutionUnverified", "akraNotice": NOTICE,
                "akraAudit": null,
            }))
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
