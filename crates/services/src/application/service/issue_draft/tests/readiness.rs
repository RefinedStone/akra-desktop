//! The two preview facades share the pure evaluator while Publish keeps its own approval boundary.
use super::*;

#[test]
fn older_preview_requests_default_to_no_assumed_labels() {
    let request: IssueDraftPreviewRequest = serde_json::from_value(serde_json::json!({
        "target": {"cwd": CWD, "owner": "sample", "repository": "widgets", "number": 7},
        "text": {"title": "title", "body": "body"}
    }))
    .unwrap();
    assert!(request.expected_labels.is_empty());
    let creation: IssueCreationPreviewRequest = serde_json::from_value(serde_json::json!({
        "target": {"cwd": CWD, "owner": "sample", "repository": "widgets"},
        "intentId": "intent", "text": {"title": "title", "body": "body"}
    }))
    .unwrap();
    assert!(creation.expected_labels.is_empty());
}
