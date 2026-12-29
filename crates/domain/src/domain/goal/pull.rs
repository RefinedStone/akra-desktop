use super::{CriterionSource, CriterionStatus, CriterionVerification, Task};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PullLink {
    pub repository: String,
    pub number: u64,
    pub base: String,
    pub head: String,
    pub merge_index: usize,
    pub review_index: Option<usize>,
}

impl Task {
    pub fn requires_pull(&self) -> bool {
        self.acceptance_criteria
            .iter()
            .any(|text| text.starts_with("pr-merge:") || text.starts_with("pr-review:"))
    }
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

    /// Only a qualitative criterion can be reassigned. Explicit PR criteria pin both role and number.
    pub fn valid_for(&self, task: &Task) -> bool {
        let criteria = &task.acceptance_criteria;
        self.valid()
            && self.merge_index < criteria.len()
            && self.review_index.is_none_or(|i| i < criteria.len())
            && criteria.iter().enumerate().all(|(i, text)| {
                if let Some(number) = text.strip_prefix("pr-merge:") {
                    return i == self.merge_index && number == self.number.to_string();
                }
                if let Some(number) = text.strip_prefix("pr-review:") {
                    return Some(i) == self.review_index && number == self.number.to_string();
                }
                (i != self.merge_index && Some(i) != self.review_index)
                    || CriterionSource::for_criterion(text) == CriterionSource::UserReview
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullReceipt {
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

impl PullReceipt {
    pub fn approved_before_merge(&self) -> bool {
        self.reviewer.is_some() && self.reviewed_at.is_some_and(|at| at <= self.merged_at)
    }

    /// Overlay a validated binding on fresh evidence, keeping each other row's original source.
    pub fn criteria(
        &self,
        link: &PullLink,
        task: &Task,
        facts: &[CriterionVerification],
    ) -> Vec<CriterionVerification> {
        use CriterionStatus::{Failed, Passed, Unavailable};
        let ci = format!("ci-check:{}:", link.number);
        task.acceptance_criteria
            .iter()
            .enumerate()
            .map(|(index, text)| {
                let source = CriterionSource::for_criterion(text);
                let status = if matches!(
                    source,
                    CriterionSource::WorkspaceFile | CriterionSource::HostVerification
                ) {
                    return facts
                        .iter()
                        .find(|r| r.index == index && r.source == source)
                        .cloned()
                        .unwrap_or(CriterionVerification {
                            index,
                            source,
                            status: Unavailable,
                        });
                } else if index == link.merge_index {
                    Passed
                } else if Some(index) == link.review_index {
                    if self.approved_before_merge() {
                        Passed
                    } else {
                        Unavailable
                    }
                } else if let Some(name) = text.strip_prefix(&ci) {
                    if self.failed_checks.iter().any(|check| check == name) {
                        Failed
                    } else if self.checks.iter().any(|check| check == name) {
                        Passed
                    } else {
                        Unavailable
                    }
                } else {
                    return CriterionVerification {
                        index,
                        source,
                        status: Unavailable,
                    };
                };
                CriterionVerification {
                    index,
                    source: CriterionSource::GithubCheck,
                    status,
                }
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalPull {
    pub link: PullLink,
    pub task_id: String,
    pub plan_version: u64,
    pub attempt: u64,
    pub linked_at: i64,
    pub receipt: Option<PullReceipt>,
    pub next_check_at: i64,
}

pub enum PullObservation {
    Loading,
    Unavailable,
    Open,
    Closed,
    Merged(PullReceipt),
}
