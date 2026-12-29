//! Only complete provider observations produce positive merge evidence.
use crate::application::port::outbound::github_pr_validation_port::GithubPrMergeState;
use crate::application::port::outbound::github_pull_request_port::{
    GithubChangedFile, GithubListedPullRequest, GithubPullRequest,
    GithubPullRequestObservation as Observation, GithubRequiredCheckStatus as Status,
};
use crate::domain::akra_work::attempt::PullRef;
use crate::domain::akra_work::pull_facts::{PullFacts, PullState};
use crate::domain::akra_work::pull_merge::{
    ApplicableCiCommit, ChangeRisk, GateState, MergeFacts, MergeTargetKind, PullReview,
    RequiredCheck, RequiredCheckStatus, RequiredChecks, SensitiveChange,
};

pub fn pull_facts(read: &Observation) -> PullFacts {
    let state = match (&read.state, read.draft) {
        (GithubPrMergeState::Open, Some(true)) => PullState::Draft,
        (GithubPrMergeState::Open, None) => PullState::Unknown,
        (state, _) => pull_state(state),
    };
    facts(&read.pull_request, state)
}

/// A listed draft is reported as open: both can be a candidate.
pub fn listed_facts(listed: &GithubListedPullRequest) -> PullFacts {
    facts(&listed.pull_request, pull_state(&listed.state))
}

fn pull_state(state: &GithubPrMergeState) -> PullState {
    match state {
        GithubPrMergeState::Open => PullState::Open,
        GithubPrMergeState::Closed => PullState::Closed,
        GithubPrMergeState::Merged => PullState::Merged,
        GithubPrMergeState::Unknown(_) => PullState::Unknown,
    }
}

fn facts(pr: &GithubPullRequest, state: PullState) -> PullFacts {
    PullFacts {
        pull: PullRef {
            repository_id: pr.repository_id.clone(),
            number: pr.number,
            head_sha: pr.head_sha.as_str().into(),
        },
        base_branch: Some(pr.base_branch.clone()),
        head_repository_id: pr.head_repository_id.clone(),
        opened_at: Some(pr.opened_at.timestamp_millis()),
        state,
    }
}

pub fn merge_facts(
    read: &Observation,
    review: Option<PullReview>,
    target_kind: MergeTargetKind,
) -> MergeFacts {
    let required_checks = read
        .required_checks
        .as_ref()
        .ok()
        .map(|required| RequiredChecks {
            sha: required.sha.as_str().into(),
            checks: required
                .checks
                .iter()
                .map(|c| RequiredCheck {
                    name: c.name.clone(),
                    status: match c.status {
                        Status::Passed => RequiredCheckStatus::Passed,
                        Status::Skipped => RequiredCheckStatus::Skipped,
                        Status::Pending => RequiredCheckStatus::Pending,
                        Status::NotReported => RequiredCheckStatus::NotReported,
                        Status::Unknown => RequiredCheckStatus::Unknown,
                        Status::Failed => RequiredCheckStatus::Failed,
                    },
                })
                .collect(),
        });
    let applicable_ci = match &read.required_checks {
        Ok(r) if r.sha == read.pull_request.head_sha => ApplicableCiCommit::Head,
        Ok(r) => match &read.test_merge {
            Some(test) if r.sha == test.sha => ApplicableCiCommit::TestMerge {
                sha: test.sha.as_str().into(),
                base_sha: test.parents[0].as_str().into(),
                head_sha: test.parents[1].as_str().into(),
            },
            _ => ApplicableCiCommit::Unknown,
        },
        Err(_) => ApplicableCiCommit::Unknown,
    };
    MergeFacts {
        observed_pull: pull_facts(read).pull,
        observed_base_branch: read.pull_request.base_branch.clone(),
        target_kind,
        review,
        current_base_sha: read.base_sha.as_ref().map(|s| s.as_str().into()),
        applicable_ci,
        required_checks,
        changes: read
            .changed_files
            .as_deref()
            .map_or(ChangeRisk::Unknown, change_risk),
        repository_rules: match read.mergeable_state.as_str() {
            "clean" | "unstable" | "has_hooks" => GateState::Satisfied,
            "blocked" | "dirty" | "behind" | "draft" => GateState::Blocked,
            _ => GateState::Unknown,
        },
        permission: match read.can_push {
            Some(true) => GateState::Satisfied,
            Some(false) => GateState::Blocked,
            None => GateState::Unknown,
        },
    }
}

/// Every changed file has readable text. A binary, cut, or missing patch is not evidence.
pub(in crate::application::service::akra_work) fn is_complete(files: &[GithubChangedFile]) -> bool {
    let readable = |file: &GithubChangedFile| {
        let patch = file.patch.as_deref();
        patch.is_some_and(|patch| !patch.trim().is_empty())
    };
    !files.is_empty() && files.iter().all(readable)
}

// The provider proves patch completeness; ordinary code then goes through the
// independent review and CI. Sensitive paths/content still require a person.
fn change_risk(files: &[GithubChangedFile]) -> ChangeRisk {
    use SensitiveChange::*;
    for file in files {
        for path in std::iter::once(&file.path).chain(file.previous_path.iter()) {
            if let Some(reason) = super::risk_paths::sensitive_path(path) {
                return ChangeRisk::NeedsPerson(reason);
            }
        }
        let Some(patch) = file.patch.as_deref() else {
            continue;
        };
        let text = patch.to_lowercase();
        for (reason, markers) in [
            (
                DependencyInstallScripts,
                &[
                    "install",
                    "prepare",
                    "prepublish",
                    "node-gyp",
                    "child_process",
                    "command::new",
                    "lifecycle",
                ][..],
            ),
            (
                Secrets,
                &[
                    "secret",
                    "password",
                    "token",
                    "credential",
                    "private key",
                    "api_key",
                    "apikey",
                ],
            ),
            (
                Permissions,
                &[
                    "permission",
                    "chmod",
                    "chown",
                    "sudo",
                    "privilege",
                    "authorization",
                    "allow_write",
                ],
            ),
            (
                RepositoryRules,
                &["codeowners", "branch protection", "ruleset", "bypass"],
            ),
            (
                CiConfiguration,
                &[
                    "github.workflow",
                    "github_actions",
                    "runs-on:",
                    "workflow_dispatch",
                ],
            ),
        ] {
            if markers.iter().any(|m| text.contains(m)) {
                return ChangeRisk::NeedsPerson(reason);
            }
        }
    }
    if is_complete(files) {
        ChangeRisk::Ordinary
    } else {
        ChangeRisk::Unknown
    }
}
