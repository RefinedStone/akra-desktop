//! Merge eligibility for a current linked PR. A permit is a snapshot, not an instruction to call GitHub.
//! Callers must refresh facts before dispatch and retain repository protection and permission checks.
use super::attempt::{LinkedBy, PullRef};
use super::engine::Engine;
use super::pull_facts::{PullContext, PullContextRejection, PullState, has_text, validate_context};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeTargetKind {
    Development,
    Integration,
    Other,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullReview {
    pub pull: PullRef,
    /// None is unread, failed to read, or otherwise unknown; never approval.
    pub passed: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequiredCheckStatus {
    Passed,
    /// GitHub accepts skipped/neutral checks (A2); do not reinterpret them as failed.
    Skipped,
    NotReported,
    Pending,
    Unknown,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequiredCheck {
    pub name: String,
    pub status: RequiredCheckStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequiredChecks {
    /// The actual artifact SHA, not necessarily the PR head SHA.
    pub sha: String,
    /// A known complete empty list means the repository has no required checks.
    pub checks: Vec<RequiredCheck>,
}

/// The provider's current applicable artifact. Never guess Head when test-merge lookup failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplicableCiCommit {
    Head,
    /// C2/C4 must read this exact commit and verify its actual parents against the current
    /// base and PR head. These fields are observed parents, not copies of the expected refs.
    /// Missing/ambiguous parent data, lookup failure, or a changed current base yields Unknown.
    /// The A2 port's head/check SHA alone does not prove this relationship.
    TestMerge {
        sha: String,
        head_sha: String,
        base_sha: String,
    },
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateState {
    Satisfied,
    Blocked,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SensitiveChange {
    CiConfiguration,
    RepositoryRules,
    Permissions,
    Secrets,
    DependencyInstallScripts,
}

/// Assessment of the complete changed-file set, including old paths of renames.
/// C2/C4 must map failed/incomplete reads and unclassified changes to Unknown, not Ordinary.
/// Ordinary requires all diff pages, both rename paths, and content needed for classification.
/// A harmless filename is not evidence: e.g. package.json can change dependency install scripts.
/// Before wiring, integration fixtures must cover incomplete pagination, a sensitive rename
/// source, unreadable content, and install-script content changes. None may become Ordinary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeRisk {
    Ordinary,
    NeedsPerson(SensitiveChange),
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeFacts {
    /// Identity of the fresh observation supplying CI, changed-file, rule and permission facts.
    pub observed_pull: PullRef,
    pub observed_base_branch: String,
    pub target_kind: MergeTargetKind,
    pub review: Option<PullReview>,
    pub current_base_sha: Option<String>,
    pub applicable_ci: ApplicableCiCommit,
    pub required_checks: Option<RequiredChecks>,
    pub changes: ChangeRisk,
    pub repository_rules: GateState,
    pub permission: GateState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergePermit {
    pub pull: PullRef,
    pub base_branch: String,
    pub base_sha: String,
    pub verification_sha: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PullMergeDecision {
    Allowed(MergePermit),
    NeedsPerson(SensitiveChange),
    Rejected(PullMergeRejection),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PullMergeRejection {
    Context(PullContextRejection),
    NotLinked,
    InvalidLinkProvenance,
    LinkedHeadChanged,
    ChunkLinkMismatch,
    Draft,
    ObservationPullChanged,
    ObservationBaseChanged,
    TargetUnknown,
    TargetNotDevelopment,
    ReviewUnknown,
    ReviewNotPassed,
    ReviewedPullChanged,
    BaseShaUnknown,
    CiArtifactUnknown,
    TestMergeHeadChanged,
    TestMergeBaseChanged,
    ChecksUnknown,
    CheckArtifactChanged,
    CheckNameUnknown,
    RequiredCheck {
        name: String,
        status: RequiredCheckStatus,
    },
    RepositoryRulesUnknown,
    RepositoryRulesBlocked,
    PermissionUnknown,
    PermissionDenied,
    ChangedFilesUnknown,
}

pub fn decide_pull_merge(context: &PullContext<'_>, facts: &MergeFacts) -> PullMergeDecision {
    match validate_merge(context, facts) {
        Err(reason) => PullMergeDecision::Rejected(reason),
        Ok(permit) => match facts.changes {
            ChangeRisk::Ordinary => PullMergeDecision::Allowed(permit),
            ChangeRisk::NeedsPerson(reason) => PullMergeDecision::NeedsPerson(reason),
            ChangeRisk::Unknown => {
                PullMergeDecision::Rejected(PullMergeRejection::ChangedFilesUnknown)
            }
        },
    }
}

fn validate_merge(
    context: &PullContext<'_>,
    facts: &MergeFacts,
) -> Result<MergePermit, PullMergeRejection> {
    use PullMergeRejection as Reject;
    let chunk = validate_context(context).map_err(Reject::Context)?;
    let linked = context.attempt.linked.as_ref().ok_or(Reject::NotLinked)?;
    if (linked.linked_by == LinkedBy::Delivery && context.attempt.engine != Engine::Codex)
        || (matches!(linked.linked_by, LinkedBy::Reply | LinkedBy::Branch)
            && context.attempt.engine != Engine::Dot)
    {
        return Err(Reject::InvalidLinkProvenance);
    }
    if linked.pull != context.pull.pull {
        return Err(Reject::LinkedHeadChanged);
    }
    if chunk.pull.as_ref() != Some(&linked.pull) {
        return Err(Reject::ChunkLinkMismatch);
    }
    if context.pull.state == PullState::Draft {
        return Err(Reject::Draft);
    }
    if facts.observed_pull != context.pull.pull {
        return Err(Reject::ObservationPullChanged);
    }
    if context.pull.base_branch.as_deref() != Some(facts.observed_base_branch.as_str()) {
        return Err(Reject::ObservationBaseChanged);
    }
    match facts.target_kind {
        MergeTargetKind::Development | MergeTargetKind::Integration => {}
        MergeTargetKind::Unknown => return Err(Reject::TargetUnknown),
        MergeTargetKind::Other => return Err(Reject::TargetNotDevelopment),
    }
    let review = facts.review.as_ref().ok_or(Reject::ReviewUnknown)?;
    match review.passed {
        Some(true) => {}
        Some(false) => return Err(Reject::ReviewNotPassed),
        None => return Err(Reject::ReviewUnknown),
    }
    if review.pull != context.pull.pull {
        return Err(Reject::ReviewedPullChanged);
    }
    let base_sha = facts
        .current_base_sha
        .as_deref()
        .filter(|sha| has_text(sha))
        .ok_or(Reject::BaseShaUnknown)?;
    let verification_sha = validate_checks(context, facts, base_sha)?;
    match facts.repository_rules {
        GateState::Satisfied => {}
        GateState::Blocked => return Err(Reject::RepositoryRulesBlocked),
        GateState::Unknown => return Err(Reject::RepositoryRulesUnknown),
    }
    match facts.permission {
        GateState::Satisfied => {}
        GateState::Blocked => return Err(Reject::PermissionDenied),
        GateState::Unknown => return Err(Reject::PermissionUnknown),
    }
    // validate_context already proved the configured branch and its non-empty observed value.
    Ok(MergePermit {
        pull: context.pull.pull.clone(),
        base_branch: context
            .pull
            .base_branch
            .clone()
            .ok_or(Reject::Context(PullContextRejection::BaseUnknown))?,
        base_sha: base_sha.to_owned(),
        verification_sha: verification_sha.to_owned(),
    })
}

fn validate_checks<'a>(
    context: &'a PullContext<'_>,
    facts: &'a MergeFacts,
    base_sha: &str,
) -> Result<&'a str, PullMergeRejection> {
    use PullMergeRejection as Reject;
    let artifact = match &facts.applicable_ci {
        ApplicableCiCommit::Head => context.pull.pull.head_sha.as_str(),
        ApplicableCiCommit::TestMerge {
            sha,
            head_sha,
            base_sha: tested_base,
        } => {
            if !has_text(sha) || !has_text(head_sha) || !has_text(tested_base) {
                return Err(Reject::CiArtifactUnknown);
            }
            if head_sha != &context.pull.pull.head_sha {
                return Err(Reject::TestMergeHeadChanged);
            }
            if tested_base != base_sha {
                return Err(Reject::TestMergeBaseChanged);
            }
            sha.as_str()
        }
        ApplicableCiCommit::Unknown => return Err(Reject::CiArtifactUnknown),
    };
    let checks = facts
        .required_checks
        .as_ref()
        .ok_or(Reject::ChecksUnknown)?;
    if !has_text(&checks.sha) {
        return Err(Reject::ChecksUnknown);
    }
    if checks.sha != artifact {
        return Err(Reject::CheckArtifactChanged);
    }
    for check in &checks.checks {
        if !has_text(&check.name) {
            return Err(Reject::CheckNameUnknown);
        }
        if !matches!(
            check.status,
            RequiredCheckStatus::Passed | RequiredCheckStatus::Skipped
        ) {
            return Err(Reject::RequiredCheck {
                name: check.name.clone(),
                status: check.status,
            });
        }
    }
    Ok(artifact)
}

#[cfg(test)]
#[path = "pull_merge_tests.rs"]
mod tests;
