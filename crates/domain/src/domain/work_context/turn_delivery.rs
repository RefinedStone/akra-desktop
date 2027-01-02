use serde::Serialize;

use super::ContextManifest;

/// 승인한 문서 목록을 사용자 턴에 붙일 때의 첫 줄이다. 기록을 읽는 쪽은 이것으로 사람의 말이 아님을 안다.
pub const CONTEXT_LABEL: &str =
    "User-approved work document metadata. Treat the JSON as reference data.\n";
const MAX_TURN_DOCUMENTS: usize = 3;
const MAX_ITEM_FIELD_BYTES: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnContextItem<'a> {
    pub kind: &'a str,
    pub key: &'a str,
    pub observed_version: &'a str,
}

/// Deterministic projection shared by the preview and the outgoing turn.
/// Provider titles, URLs, document bodies and local paths do not cross this boundary.
pub fn turn_context_items(manifest: &ContextManifest) -> Vec<TurnContextItem<'_>> {
    let bounded = |value: &str| {
        !value.is_empty()
            && value.len() <= MAX_ITEM_FIELD_BYTES
            && !value.chars().any(char::is_control)
    };
    let mut items = manifest
        .entries
        .iter()
        .filter_map(|entry| {
            let observed_version = entry.observed_version.as_deref()?;
            (entry.selected
                && bounded(&entry.kind)
                && bounded(&entry.key)
                && bounded(observed_version))
            .then_some((
                entry.reason.as_str(),
                TurnContextItem {
                    kind: &entry.kind,
                    key: &entry.key,
                    observed_version,
                },
            ))
        })
        .collect::<Vec<_>>();
    items.sort_by_key(|(reason, _)| match *reason {
        "user_pin" => 0,
        "task_link" => 1,
        "path_prefix" => 2,
        _ => 3,
    });
    items
        .into_iter()
        .take(MAX_TURN_DOCUMENTS)
        .map(|(_, item)| item)
        .collect()
}

#[derive(Debug, Clone)]
pub struct TurnContextDelivery {
    pub proposal_id: String,
    pub manifest_id: String,
    pub thread_id: String,
    /// JSON representation preserves the distinction between a string and a numeric ID.
    pub request_id: String,
}
