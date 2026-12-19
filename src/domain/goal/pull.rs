use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PullLink {
    pub repository: String,
    pub number: u64,
    pub base: String,
    pub head: String,
    pub merge_index: usize,
    pub review_index: Option<usize>,
}

impl PullLink {
    pub fn valid(&self) -> bool {
        let name = |s: &str| {
            !s.is_empty()
                && s.len() <= 100
                && !matches!(s, "." | "..")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        };
        self.number > 0
            && self
                .repository
                .split_once('/')
                .is_some_and(|(o, r)| name(o) && name(r))
            && !self.base.is_empty()
            && self.base.len() <= 255
            && self.base.split('/').all(name)
            && self.head.len() == 40
            && self.head.bytes().all(|c| c.is_ascii_hexdigit())
            && self.review_index != Some(self.merge_index)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PullReceipt {
    pub merge_commit: String,
    pub merged_at: i64,
    pub merged_by: String,
    pub reviewer: Option<String>,
    pub reviewed_at: Option<i64>,
    pub checks: Vec<String>,
    #[serde(default)]
    pub failed_checks: Vec<String>,
    pub observed_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GoalPull {
    pub link: PullLink,
    pub task_id: String,
    pub plan_version: u64,
    pub attempt: u64,
    pub linked_at: i64,
    pub receipt: Option<PullReceipt>,
    pub next_check_at: i64,
}

pub(crate) enum PullObservation {
    Loading,
    Unavailable,
    Open,
    Closed,
    Merged(PullReceipt),
}
