use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::issue_automation::execution::IssueExecutionAttempts;
use crate::domain::issue_automation::timeline::{
    IssueTimelineCode, IssueTimelineEntry, IssueTimelineProjection,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum IssueTimelineState {
    Ready {
        entries: Vec<IssueTimelineEntryState>,
        has_older: bool,
    },
    Unavailable {},
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueTimelineEntryState {
    pub sequence: i64,
    pub recorded_at: String,
    pub kind: String,
    /// `code` 를 모르는 화면을 위한 영어이다.
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<IssueTimelineCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempts: Option<IssueExecutionAttempts>,
}

impl From<&IssueTimelineProjection> for IssueTimelineState {
    fn from(projection: &IssueTimelineProjection) -> Self {
        match projection {
            IssueTimelineProjection::Ready { entries, has_older } => Self::Ready {
                entries: entries.iter().map(Into::into).collect(),
                has_older: *has_older,
            },
            IssueTimelineProjection::Unavailable => Self::Unavailable {},
        }
    }
}

impl From<&IssueTimelineEntry> for IssueTimelineEntryState {
    fn from(entry: &IssueTimelineEntry) -> Self {
        Self {
            sequence: entry.sequence,
            recorded_at: entry.recorded_at.clone(),
            kind: entry.kind.clone(),
            summary: match entry.attempts {
                Some(attempts) => format!(
                    "{} Runs: {} · Verifications: {}",
                    entry.code.english(),
                    attempts.execution,
                    attempts.verification
                ),
                None => entry.code.english().to_owned(),
            },
            code: Some(entry.code),
            attempts: entry.attempts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_sends_its_code_and_an_english_text_with_separate_counts() {
        for code in IssueTimelineCode::ALL {
            assert!(code.english().is_ascii());
        }
        let entry = IssueTimelineEntryState::from(&IssueTimelineEntry {
            sequence: 1,
            recorded_at: "2026-12-28T00:00:00Z".into(),
            kind: "issue_execution_progressed".into(),
            code: IssueTimelineCode::InReview,
            attempts: Some(IssueExecutionAttempts {
                execution: 2,
                verification: 7,
                publication: 99,
            }),
        });
        assert_eq!(entry.code, Some(IssueTimelineCode::InReview));
        assert_eq!(
            entry.summary,
            "The PR verification is in progress. Runs: 2 · Verifications: 7"
        );
    }

    #[test]
    fn issue_timeline_wire_distinguishes_empty_history_from_unavailable() {
        let empty = IssueTimelineState::from(&IssueTimelineProjection::Ready {
            entries: Vec::new(),
            has_older: false,
        });
        assert_eq!(
            serde_json::to_value(empty).unwrap(),
            serde_json::json!({"status": "ready", "entries": [], "has_older": false})
        );
        let unavailable = IssueTimelineState::from(&IssueTimelineProjection::Unavailable);
        assert_eq!(
            serde_json::to_value(unavailable).unwrap(),
            serde_json::json!({"status": "unavailable"})
        );
    }
}
