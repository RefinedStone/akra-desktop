use serde_json::json;

use super::super::payload::{
    MAX_CONVERSATION_MESSAGES, parse_chat_list, parse_conversation, parse_record,
};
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

const CANARY: &str = "synthetic-private-canary-41c2";

#[test]
fn a_malformed_response_never_echoes_its_content_in_the_error() {
    let malformed = [
        format!(
            r#"{{"current_node":"n1","mapping":{{"n1":{{"parent":null,"message":{{"id":"m1","content":{{"parts":"{CANARY}"}}}}}}}}}}"#
        ),
        format!(
            r#"{{"current_node":"n1","mapping":{{"n1":{{"parent":null,"message":{{"id":"m1","recipient":{{"args":"{CANARY}"}}}}}}}}}}"#
        ),
        format!(r#"{{"items":"{CANARY}"}}"#),
    ];
    for body in &malformed {
        let errors = [
            parse_record("c", body).map(|_| ()),
            parse_conversation("c", body).map(|_| ()),
            parse_chat_list(body).map(|_| ()),
        ];
        for error in errors.into_iter().filter_map(Result::err) {
            let text = error.to_string();
            assert!(!text.contains(CANARY), "the error echoed content: {text}");
            if text.contains("failed to parse") {
                assert!(
                    text.contains("line 1"),
                    "the error keeps its position: {text}"
                );
            }
        }
    }
}

fn chain(count: usize, leaf_parent_of_first: Option<&str>) -> String {
    let nodes: Vec<String> = (0..count)
        .map(|index| {
            let parent = match index {
                0 => leaf_parent_of_first.map_or("null".to_string(), |parent| format!("\"{parent}\"")),
                _ => format!("\"n{}\"", index - 1),
            };
            format!(
                r#""n{index}":{{"parent":{parent},"message":{{"id":"m{index}","author":{{"role":"user"}},"content":{{"content_type":"text","parts":["t{index}"]}}}}}}"#
            )
        })
        .collect();
    format!(
        r#"{{"current_node":"n{}","mapping":{{{}}}}}"#,
        count - 1,
        nodes.join(",")
    )
}

#[test]
fn a_record_at_the_limit_is_complete_and_one_over_is_truncated() {
    let exact = parse_record("c", &chain(MAX_CONVERSATION_MESSAGES, None)).expect("parses");
    assert_eq!(exact.messages.len(), MAX_CONVERSATION_MESSAGES);
    assert!(!exact.truncated);

    let over = parse_record("c", &chain(MAX_CONVERSATION_MESSAGES + 1, None)).expect("parses");
    assert_eq!(over.messages.len(), MAX_CONVERSATION_MESSAGES);
    assert!(over.truncated);
    assert_eq!(over.messages[0].id, "m1");
}

#[test]
fn a_broken_branch_is_an_error_for_the_record_but_best_effort_for_the_sidebar() {
    let missing_current =
        r#"{"current_node":"gone","mapping":{"n0":{"parent":null,"message":null}}}"#;
    let no_current = r#"{"mapping":{"n0":{"parent":null,"message":null}}}"#;
    let missing_parent = chain(2, Some("gone"));
    let cycle = chain(2, Some("n1"));
    for body in [missing_current, no_current, &missing_parent, &cycle] {
        let error = parse_record("c", body).expect_err("a broken branch is not a record");
        assert!(error.to_string().contains("branch"), "{error}");
        parse_conversation("c", body).expect("the sidebar stays best effort");
    }
    assert_eq!(
        parse_conversation("c", &missing_parent)
            .expect("parses")
            .messages
            .len(),
        2
    );
}

#[test]
fn a_tool_result_addressed_to_the_assistant_is_not_a_tool_call() {
    let body = r#"{"current_node":"n2","mapping":{
        "n1":{"parent":null,"message":{"id":"m1","author":{"role":"assistant"},"recipient":"python","content":{"content_type":"code","text":"1+1"}}},
        "n2":{"parent":"n1","message":{"id":"m2","author":{"role":"tool"},"recipient":"assistant","content":{"content_type":"execution_output","text":"2"}}}
    }}"#;
    let record = parse_record("c", body).expect("parses");
    assert!(record.messages[0].tool_call.is_some());
    assert_eq!(record.messages[0].recipient.as_deref(), Some("python"));
    assert!(record.messages[1].tool_call.is_none());
    assert_eq!(record.messages[1].recipient.as_deref(), Some("assistant"));
}
