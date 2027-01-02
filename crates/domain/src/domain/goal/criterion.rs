//! A borrowed interpretation of the strings in every version of the goal journal.
//! A reserved prefix with a bad argument retains its source, but accepts no evidence.
use super::{CriterionSource, Task, changes::parse_paths};

#[derive(Debug, PartialEq, Eq)]
pub struct FilePredicate<'a> {
    pub path: &'a str,
    pub needle: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum GoalCriterion<'a> {
    File(Option<FilePredicate<'a>>),
    ChangesOnly(Option<Vec<&'a str>>),
    HostCheck(Option<(&'a str, &'a str)>),
    CiCheck(Option<(u64, &'a str)>),
    PrMerge(Option<u64>),
    PrReview(Option<u64>),
    UserReview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManualEvidence {
    None,
    Judgment,
    UnavailableFile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullEvidence {
    None,
    Optional,
    Merge(u64),
    Review(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CriterionPolicy {
    pub source: CriterionSource,
    pub manual: ManualEvidence,
    pub pull: PullEvidence,
    pub valid: bool,
}

impl<'a> GoalCriterion<'a> {
    pub fn parse(text: &'a str) -> Self {
        let Some((kind, value)) = text.split_once(':') else {
            return Self::UserReview;
        };
        match kind {
            "file" => Self::File(valid_path(value).then_some(FilePredicate {
                path: value,
                needle: None,
            })),
            "contains" => Self::File(value.split_once(':').and_then(|(path, needle)| {
                (valid_path(path) && !needle.trim().is_empty()).then_some(FilePredicate {
                    path,
                    needle: Some(needle),
                })
            })),
            "changes-only" => Self::ChangesOnly(parse_paths(value)),
            "host-check" => Self::HostCheck(
                value
                    .split_once(':')
                    .filter(|(task, check)| valid_identity(task) && valid_identity(check)),
            ),
            "ci-check" => Self::CiCheck(value.split_once(':').and_then(|(number, check)| {
                let number: u64 = number.parse().ok()?;
                (number > 0
                    && !check.is_empty()
                    && check.trim() == check
                    && check.len() <= 160
                    && !check.chars().any(char::is_control))
                .then_some((number, check))
            })),
            "pr-merge" => Self::PrMerge(pull_number(value)),
            "pr-review" => Self::PrReview(pull_number(value)),
            _ => Self::UserReview,
        }
    }

    /// Each new kind must say which evidence is acceptable in all three paths.
    pub fn policy(&self) -> CriterionPolicy {
        use CriterionSource::{GithubCheck, HostVerification, UserReview, WorkspaceFile};
        use ManualEvidence::{Judgment, UnavailableFile};
        use PullEvidence::{Merge, Optional, Review};
        let (source, manual, pull, valid) = match self {
            Self::UserReview => (UserReview, Judgment, Optional, true),
            Self::File(Some(_)) => (WorkspaceFile, UnavailableFile, PullEvidence::None, true),
            Self::File(None) => (
                WorkspaceFile,
                ManualEvidence::None,
                PullEvidence::None,
                false,
            ),
            Self::ChangesOnly(paths) => (
                WorkspaceFile,
                ManualEvidence::None,
                PullEvidence::None,
                paths.is_some(),
            ),
            Self::HostCheck(ids) => (
                HostVerification,
                ManualEvidence::None,
                PullEvidence::None,
                ids.is_some(),
            ),
            Self::CiCheck(target) => (
                GithubCheck,
                ManualEvidence::None,
                PullEvidence::None,
                target.is_some(),
            ),
            Self::PrMerge(Some(number)) => {
                (GithubCheck, ManualEvidence::None, Merge(*number), true)
            }
            Self::PrReview(Some(number)) => {
                (GithubCheck, ManualEvidence::None, Review(*number), true)
            }
            Self::PrMerge(None) | Self::PrReview(None) => {
                (GithubCheck, ManualEvidence::None, PullEvidence::None, false)
            }
        };
        CriterionPolicy {
            source,
            manual,
            pull,
            valid,
        }
    }
}

impl CriterionSource {
    pub fn for_criterion(text: &str) -> Self {
        GoalCriterion::parse(text).policy().source
    }
}

impl Task {
    pub fn criteria(&self) -> impl Iterator<Item = GoalCriterion<'_>> {
        self.acceptance_criteria
            .iter()
            .map(|text| GoalCriterion::parse(text))
    }

    pub fn requires_pull(&self) -> bool {
        self.criteria()
            .any(|c| matches!(c, GoalCriterion::PrMerge(_) | GoalCriterion::PrReview(_)))
    }

    pub fn limits_changes(&self) -> bool {
        self.criteria()
            .any(|c| matches!(c, GoalCriterion::ChangesOnly(_)))
    }

    pub fn only_user_review(&self) -> bool {
        self.criteria()
            .all(|c| c.policy().manual == ManualEvidence::Judgment)
    }
}

fn valid_path(path: &str) -> bool {
    !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'))
}

fn valid_identity(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 160
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn pull_number(value: &str) -> Option<u64> {
    let number: u64 = value.parse().ok()?;
    (number > 0 && value == number.to_string()).then_some(number)
}
