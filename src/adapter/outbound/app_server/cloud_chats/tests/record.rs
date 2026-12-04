use serde_json::json;

use super::super::payload::{parse_conversation, parse_record};
use crate::application::port::outbound::chats_port::{ChatContentKind, ChatRecord};

const TEXT_TURN: &str = include_str!("fixtures/text_turn.json");
const THINKING_TURN: &str = include_str!("fixtures/thinking_turn.json");
const TOOL_CALL_TURN: &str = include_str!("fixtures/tool_call_turn.json");
const BRANCHED: &str = include_str!("fixtures/branched.json");

fn record(body: &str) -> ChatRecord {
    parse_record("conv-synthetic", body).expect("parses the record fixture")
}

fn ids(record: &ChatRecord) -> Vec<&str> {
    record
        .messages
        .iter()
        .map(|message| message.id.as_str())
        .collect()
}

#[test]
fn a_text_turn_keeps_every_message_with_its_end_of_turn_marker() {
    let record = record(TEXT_TURN);
    assert_eq!(record.id, "conv-synthetic");
    assert_eq!(record.title, "Synthetic text turn");
    assert_eq!(ids(&record), ["msg-system", "msg-user", "msg-answer"]);
    let [system, user, answer] = &record.messages[..] else {
        panic!("three messages");
    };
    assert!(system.hidden);
    assert_eq!(system.role, "system");
    assert_eq!(user.end_turn, None);
    assert_eq!(answer.role, "assistant");
    assert_eq!(answer.kind, ChatContentKind::Text);
    assert_eq!(answer.text, "**Four.**");
    assert_eq!(answer.end_turn, Some(true));
    assert!(answer.tool_call.is_none());
}

#[test]
fn a_thinking_turn_keeps_thoughts_the_recap_and_unknown_kinds() {
    let record = record(THINKING_TURN);
    assert_eq!(
        ids(&record),
        [
            "msg-user",
            "msg-thoughts",
            "msg-recap",
            "msg-future",
            "msg-answer"
        ]
    );
    let kinds: Vec<_> = record.messages.iter().map(|message| message.kind).collect();
    assert_eq!(
        kinds,
        [
            ChatContentKind::MultimodalText,
            ChatContentKind::Thoughts,
            ChatContentKind::ReasoningRecap,
            ChatContentKind::Unknown,
            ChatContentKind::Text,
        ]
    );
    assert_eq!(record.messages[0].text, "Explain the picture.");
    let thoughts = &record.messages[1].thoughts;
    assert_eq!(thoughts.len(), 2);
    assert_eq!(thoughts[0].summary, "Reading the image");
    assert_eq!(thoughts[1].content, "Describe the shape.");
    assert_eq!(record.messages[1].end_turn, Some(false));
    assert_eq!(record.messages[2].text, "Thought for 4 seconds");
    assert_eq!(record.messages[3].text, "kept");
    assert_eq!(
        serde_json::to_value(ChatContentKind::Unknown).expect("serializes"),
        json!("unknown")
    );
}

#[test]
fn a_tool_call_turn_extracts_the_recipient_path_and_arguments() {
    let record = record(TOOL_CALL_TURN);
    assert_eq!(
        ids(&record),
        [
            "msg-user",
            "msg-call",
            "msg-python",
            "msg-output",
            "msg-memory",
            "msg-answer"
        ]
    );
    let call = record.messages[1]
        .tool_call
        .as_ref()
        .expect("api tool call");
    assert_eq!(record.messages[1].kind, ChatContentKind::Code);
    assert_eq!(call.recipient, "api_tool.call_tool");
    assert_eq!(call.path.as_deref(), Some("/app-synthetic/list_issues"));
    assert_eq!(call.arguments, Some(json!({"state": "open", "limit": 5})));

    let python = record.messages[2].tool_call.as_ref().expect("python call");
    assert_eq!(python.recipient, "python");
    assert_eq!(python.input, "print(1 + 1)");
    assert_eq!(python.path, None);
    assert_eq!(python.arguments, None);

    assert_eq!(record.messages[3].kind, ChatContentKind::ExecutionOutput);
    assert_eq!(record.messages[3].role, "tool");
    assert_eq!(record.messages[3].text, "2");
    assert!(record.messages[3].tool_call.is_none());
    assert!(record.messages[4].hidden);
    assert_eq!(
        record.messages[4]
            .tool_call
            .as_ref()
            .map(|call| call.recipient.as_str()),
        Some("bio")
    );
}

#[test]
fn a_branched_conversation_returns_only_the_current_branch() {
    let record = record(BRANCHED);
    assert_eq!(
        ids(&record),
        ["msg-user", "msg-new-answer", "msg-new-follow-up"]
    );
}

#[test]
fn the_sidebar_read_of_the_fixtures_stays_filtered() {
    let tool = parse_conversation("c", TOOL_CALL_TURN).expect("parses");
    let tool_ids: Vec<_> = tool
        .messages
        .iter()
        .map(|message| message.id.as_str())
        .collect();
    assert_eq!(tool_ids, ["msg-user", "msg-answer"]);

    let thinking = parse_conversation("c", THINKING_TURN).expect("parses");
    let thinking_ids: Vec<_> = thinking
        .messages
        .iter()
        .map(|message| message.id.as_str())
        .collect();
    assert_eq!(thinking_ids, ["msg-user", "msg-answer"]);
}
