//! ChatGPT connector call requests from the exact completed conversation record (C2).
//! Names and arguments are record evidence only: they do not establish execution or completion.
//! Audit correlation is fail-closed until an independently verified binding contract (D1 / #3215)
//! exists. No local audit directory is opened by this adapter.

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::store::ToolHostSnapshot;
use crate::application::port::outbound::chat_page_driver_port::ChatPageConnector;
use crate::application::port::outbound::chats_port::ChatRecord;
use crate::domain::host_text::HostText;

const CALL_TOOL_RECIPIENT: &str = "api_tool.call_tool";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatgptToolHost {
    pub id: String,
    pub(crate) name: String,
    pub app_id: String,
    pub(crate) label: String,
    pub location: String,
    pub(crate) observation_directory: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatgptToolSource {
    pub tool_hosts: Vec<ChatgptToolHost>,
    pub default_tool_host: Option<String>,
    /// Resolved default connector retained for the existing C2 send path. S4 selects per thread.
    pub connector: Option<ChatPageConnector>,
    /// The default host's local observation directory. Remote paths are rejected at load time.
    pub observation_directory: Option<std::path::PathBuf>,
}

impl ChatgptToolSource {
    /// The account's tunnel connectors, used when `tools.json` is missing (plan 38 S7). Akra cannot
    /// tell which machine runs a tunnel, so every host is `remote` with no observation folder. A
    /// name shared by two connectors is ambiguous and dropped. There is no default: a new thread
    /// starts without tools unless the user picks a host.
    pub fn discovered(mut connectors: Vec<ChatPageConnector>) -> Option<Self> {
        connectors.sort_by(|left, right| left.name.cmp(&right.name));
        let shared = |name: &str| connectors.iter().filter(|c| c.name == name).count() > 1;
        let mut dropped: Vec<&str> = connectors
            .iter()
            .map(|connector| connector.name.as_str())
            .filter(|name| shared(name))
            .collect();
        dropped.dedup();
        for name in dropped {
            tracing::warn!(
                name,
                "chatgpt tunnel connectors share this name; none of them is a tool host"
            );
        }
        let tool_hosts: Vec<ChatgptToolHost> = connectors
            .iter()
            .filter(|connector| !shared(&connector.name))
            .map(|connector| ChatgptToolHost {
                id: connector.name.clone(),
                name: connector.name.clone(),
                app_id: connector.app_id.clone(),
                label: connector.name.clone(),
                location: "remote".into(),
                observation_directory: None,
            })
            .collect();
        (!tool_hosts.is_empty()).then_some(Self {
            tool_hosts,
            default_tool_host: None,
            connector: None,
            observation_directory: None,
        })
    }

    /// One thread's send view: only its snapshot's connector (plan 38 §5.2). `observation_directory`
    /// is the current local host's folder, or `None`.
    pub(super) fn for_thread(
        snapshot: &ToolHostSnapshot,
        observation_directory: Option<std::path::PathBuf>,
    ) -> Self {
        Self {
            tool_hosts: vec![ChatgptToolHost {
                id: snapshot.id.clone(),
                name: snapshot.name.clone(),
                app_id: snapshot.app_id.clone(),
                label: snapshot.label.clone(),
                location: snapshot.location.clone(),
                observation_directory: observation_directory.clone(),
            }],
            default_tool_host: Some(snapshot.id.clone()),
            connector: Some(ChatPageConnector {
                name: snapshot.name.clone(),
                app_id: snapshot.app_id.clone(),
            }),
            observation_directory,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct V1ToolSource {
    connector: ChatPageConnector,
    #[serde(default)]
    observation_directory: Option<std::path::PathBuf>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct V2ToolSource {
    version: u32,
    tool_hosts: Vec<ChatgptToolHostInput>,
    #[serde(default)]
    default_tool_host: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChatgptToolHostInput {
    id: String,
    name: String,
    app_id: String,
    label: String,
    location: String,
    #[serde(default)]
    observation_directory: Option<std::path::PathBuf>,
}

impl<'de> Deserialize<'de> for ChatgptToolSource {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        let value = Value::deserialize(deserializer)?;
        if value.get("version").is_some() {
            let raw: V2ToolSource = serde_json::from_value(value).map_err(D::Error::custom)?;
            if raw.version != 2 {
                return Err(D::Error::custom("unsupported tools.json version"));
            }
            let mut ids = std::collections::HashSet::new();
            let mut names = std::collections::HashSet::new();
            let mut app_ids = std::collections::HashSet::new();
            let mut hosts = Vec::with_capacity(raw.tool_hosts.len());
            for host in raw.tool_hosts {
                if host.id.trim().is_empty()
                    || host.name.trim().is_empty()
                    || host.app_id.trim().is_empty()
                    || host.label.trim().is_empty()
                    || !ids.insert(host.id.clone())
                    || !names.insert(host.name.clone())
                    || !app_ids.insert(host.app_id.clone())
                {
                    return Err(D::Error::custom(
                        "tools.json contains an empty or duplicate tool host identity",
                    ));
                }
                if host.location != "local" && host.location != "remote" {
                    return Err(D::Error::custom(
                        "tool host location must be local or remote",
                    ));
                }
                if host.location == "remote" && host.observation_directory.is_some() {
                    return Err(D::Error::custom(
                        "remote tool hosts cannot declare observationDirectory",
                    ));
                }
                hosts.push(ChatgptToolHost {
                    id: host.id,
                    name: host.name,
                    app_id: host.app_id,
                    label: host.label,
                    location: host.location,
                    observation_directory: host.observation_directory,
                });
            }
            if raw
                .default_tool_host
                .as_ref()
                .is_some_and(|id| !ids.contains(id))
            {
                return Err(D::Error::custom(
                    "defaultToolHost must name a configured tool host",
                ));
            }
            let selected = raw
                .default_tool_host
                .as_ref()
                .and_then(|id| hosts.iter().find(|host| &host.id == id));
            let connector = selected.map(|host| ChatPageConnector {
                name: host.name.clone(),
                app_id: host.app_id.clone(),
            });
            let observation_directory =
                selected.and_then(|host| host.observation_directory.clone());
            return Ok(Self {
                tool_hosts: hosts,
                default_tool_host: raw.default_tool_host,
                connector,
                observation_directory,
            });
        }
        let raw: V1ToolSource = serde_json::from_value(value).map_err(D::Error::custom)?;
        let host = ChatgptToolHost {
            id: "default".into(),
            name: raw.connector.name.clone(),
            app_id: raw.connector.app_id.clone(),
            label: raw.connector.name.clone(),
            location: "local".into(),
            observation_directory: raw.observation_directory.clone(),
        };
        Ok(Self {
            tool_hosts: vec![host],
            default_tool_host: Some("default".into()),
            connector: Some(raw.connector),
            observation_directory: raw.observation_directory,
        })
    }
}

/// Plan 38 §5.5: a remote tool host's requests say that their result is not on this PC.
pub(super) fn mark_remote(requests: &mut [(Value, bool)], source: Option<&ChatgptToolSource>) {
    // The host of the send connector. A pre-S4 resumed turn carries the whole list.
    let remote = source.is_some_and(|source| {
        source.tool_hosts.iter().any(|host| {
            host.location == "remote"
                && source
                    .connector
                    .as_ref()
                    .is_some_and(|connector| connector.app_id == host.app_id)
        })
    });
    if !remote {
        return;
    }
    for (request, _) in requests.iter_mut().filter(|(_, configured)| *configured) {
        let notice = request["akraNotice"].as_str().unwrap_or_default();
        request["akraNotice"] = json!(format!("{notice} {}", HostText::RemoteResult.english()));
        if let Some(texts) = request["akraNoticeText"].as_array_mut() {
            texts.push(json!(HostText::RemoteResult.with(&[])));
        }
    }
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
    source
        .and_then(|source| source.connector.as_ref())
        .is_some_and(|connector| {
            line == ("[$".to_string() + &connector.name + "](app://" + &connector.app_id + ")")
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
                source.connector.as_ref().is_some_and(|connector| {
                    connector.app_id == app || (chip && connector.name == app)
                })
            });
            let server = matched.map_or(app, |source| {
                source
                    .connector
                    .as_ref()
                    .map_or(app, |connector| connector.name.as_str())
            });
            let kind = matched.and_then(|_| request_kind(tool, call.arguments.as_ref()));
            let tool_host = matched.and_then(|source| {
                let connector = source.connector.as_ref()?;
                source
                    .tool_hosts
                    .iter()
                    .find(|host| host.app_id == connector.app_id)
            });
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
            let notice = if answered {
                HostText::ToolRequest
            } else {
                HostText::ToolUnanswered
            };
            let item = json!({
                "type": "mcpToolCall", "id": id, "server": server, "tool": tool,
                "status": "inProgress", "arguments": call.arguments.clone().unwrap_or(Value::Null),
                "result": null, "error": null, "durationMs": null,
                "akraExecution": "chatgptExecutionUnverified",
                "akraNotice": notice.english(), "akraNoticeText": [notice.with(&[])],
                "akraAudit": null, "akraRequestKind": kind, "akraRecordAnswered": answered,
                "akraToolHost": tool_host.map(|host| json!({
                    "id": host.id, "label": host.label, "location": host.location,
                })),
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
        let connector = ChatPageConnector {
            name: "Akra Tunnel".into(),
            app_id: "connector_tunnel".into(),
        };
        ChatgptToolSource {
            tool_hosts: vec![ChatgptToolHost {
                id: "default".into(),
                name: connector.name.clone(),
                app_id: connector.app_id.clone(),
                label: connector.name.clone(),
                location: "local".into(),
                observation_directory: None,
            }],
            default_tool_host: Some("default".into()),
            connector: Some(connector),
            observation_directory: None,
        }
    }

    #[test]
    fn discovered_connectors_become_sorted_remote_hosts_without_a_default() {
        let connector = |name: &str, app_id: &str| ChatPageConnector {
            name: name.into(),
            app_id: app_id.into(),
        };
        let source = ChatgptToolSource::discovered(vec![
            connector("tunnel-win", "asdk_app_win"),
            connector("twin", "asdk_app_twin_1"),
            connector("tunnel-mac", "asdk_app_mac"),
            connector("twin", "asdk_app_twin_2"),
        ])
        .expect("two unambiguous hosts");

        let hosts: Vec<_> = source
            .tool_hosts
            .iter()
            .map(|host| {
                (
                    host.id.as_str(),
                    host.app_id.as_str(),
                    host.location.as_str(),
                )
            })
            .collect();
        assert_eq!(
            hosts,
            [
                ("tunnel-mac", "asdk_app_mac", "remote"),
                ("tunnel-win", "asdk_app_win", "remote"),
            ]
        );
        assert!(source.default_tool_host.is_none() && source.connector.is_none());
        assert!(
            source
                .tool_hosts
                .iter()
                .all(|host| host.observation_directory.is_none())
        );
        assert!(ChatgptToolSource::discovered(Vec::new()).is_none());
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
            "../../../../../../schema/codex_app_server_protocol.v2.schemas.json"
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
    fn a_remote_hosts_requests_say_the_result_is_not_on_this_pc() {
        let record = parse_record_fixture("conv-tool", RECORD).unwrap();
        let mut source = source();
        let mut requests = record_requests(&record, MARKER, Some(&source));
        mark_remote(&mut requests, Some(&source));
        assert!(requests.iter().all(|(item, _)| {
            !item["akraNotice"]
                .as_str()
                .unwrap()
                .contains(HostText::RemoteResult.english())
        }));
        source.tool_hosts[0].location = "remote".into();
        mark_remote(&mut requests, Some(&source));
        let (configured, other): (Vec<_>, Vec<_>) =
            requests.iter().partition(|(_, configured)| *configured);
        assert!(!configured.is_empty());
        assert!(configured.iter().all(|(item, _)| {
            item["akraNotice"]
                .as_str()
                .unwrap()
                .ends_with(HostText::RemoteResult.english())
        }));
        assert!(other.iter().all(|(item, _)| {
            !item["akraNotice"]
                .as_str()
                .unwrap()
                .contains(HostText::RemoteResult.english())
        }));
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
