use super::{
    CriterionSource, CriterionStatus, CriterionVerification, GoalCriterion, PullEvidence, Task,
};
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
            && task.criteria().enumerate().all(|(i, criterion)| {
                let policy = criterion.policy();
                policy.valid
                    && match policy.pull {
                        PullEvidence::Merge(number) => {
                            i == self.merge_index && number == self.number
                        }
                        PullEvidence::Review(number) => {
                            Some(i) == self.review_index && number == self.number
                        }
                        PullEvidence::Optional => true,
                        PullEvidence::None => i != self.merge_index && Some(i) != self.review_index,
                    }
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
        let valid = link.valid_for(task);
        task.criteria()
            .enumerate()
            .map(|(index, criterion)| {
                let policy = criterion.policy();
                let source = policy.source;
                let status = if !valid {
                    return CriterionVerification {
                        index,
                        source,
                        status: Unavailable,
                    };
                } else if matches!(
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
                } else if let GoalCriterion::CiCheck(Some((number, name))) = criterion
                    && number == link.number
                {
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
