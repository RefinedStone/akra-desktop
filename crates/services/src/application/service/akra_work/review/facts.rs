//! Only complete provider observations produce positive merge evidence.
use crate::application::port::outbound::github_pr_validation_port::GithubPrMergeState;
use crate::application::port::outbound::github_pull_request_port::{
    GithubChangedFile, GithubPullRequestObservation as Observation,
    GithubRequiredCheckStatus as Status,
};
use crate::domain::akra_work::attempt::PullRef;
use crate::domain::akra_work::pull_facts::{PullFacts, PullState};
use crate::domain::akra_work::pull_merge::{
    ApplicableCiCommit, ChangeRisk, GateState, MergeFacts, MergeTargetKind, PullReview,
    RequiredCheck, RequiredCheckStatus, RequiredChecks, SensitiveChange,
};

pub fn pull_facts(read: &Observation) -> PullFacts {
    let pr = &read.pull_request;
    PullFacts {
        pull: PullRef {
            repository_id: pr.repository_id.clone(),
            number: pr.number,
            head_sha: pr.head_sha.as_str().into(),
        },
        base_branch: Some(pr.base_branch.clone()),
        head_repository_id: pr.head_repository_id.clone(),
        opened_at: Some(pr.opened_at.timestamp_millis()),
        state: match read.state {
            GithubPrMergeState::Open => match read.draft {
                Some(true) => PullState::Draft,
                Some(false) => PullState::Open,
                None => PullState::Unknown,
            },
            GithubPrMergeState::Closed => PullState::Closed,
            GithubPrMergeState::Merged => PullState::Merged,
            GithubPrMergeState::Unknown(_) => PullState::Unknown,
        },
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

// Keep automatic classification narrow. Unrecognized formats and incomplete
// content must never become ordinary by the absence of a sensitive keyword.
fn change_risk(files: &[GithubChangedFile]) -> ChangeRisk {
    use SensitiveChange::*;
    let mut known = !files.is_empty();
    for file in files {
        for path in std::iter::once(&file.path).chain(file.previous_path.iter()) {
            let path = path.to_lowercase();
            let name = path.rsplit('/').next().unwrap_or_default();
            let sensitive = if path.contains(".github/workflows/")
                || path.contains(".github/actions/")
                || name.contains("gitlab-ci")
                || name == "jenkinsfile"
            {
                Some(CiConfiguration)
            } else if path.starts_with(".github/")
                || path.contains("ruleset")
                || matches!(name, "codeowners" | ".gitattributes" | ".gitmodules")
            {
                Some(RepositoryRules)
            } else if ["secret", "credential", ".env", ".pem", ".key"]
                .iter()
                .any(|s| path.contains(s))
            {
                Some(Secrets)
            } else if ["permission", "auth", "policy", "access", "privilege"]
                .iter()
                .any(|s| path.contains(s))
            {
                Some(Permissions)
            } else if matches!(
                name,
                "build.rs" | "setup.py" | "cargo.toml" | "pyproject.toml" | ".npmrc" | "makefile"
            ) || path.contains("install")
            {
                Some(DependencyInstallScripts)
            } else {
                None
            };
            if let Some(reason) = sensitive {
                return ChangeRisk::NeedsPerson(reason);
            }
            // No code or configuration is classified by extension alone.
            // Only literal prose files under docs/ can pass this first policy.
            known &= path.starts_with("docs/")
                && (path.ends_with(".md") || path.ends_with(".txt"))
                && path.split('/').all(|part| {
                    !part.is_empty()
                        && !part.starts_with('.')
                        && part
                            .chars()
                            .all(|c| c.is_alphanumeric() || "-_.".contains(c))
                });
        }
        let Some(patch) = file.patch.as_deref().filter(|p| !p.trim().is_empty()) else {
            known = false;
            continue;
        };
        let mut prose = false;
        for line in patch.lines() {
            if line.starts_with("@@ ") || line.starts_with(' ') {
                continue;
            }
            let Some(body) = line.strip_prefix(['+', '-']) else {
                known = false;
                continue;
            };
            // Exclude markup, directives, front matter and executable text.
            known &= body
                .chars()
                .all(|c| c.is_alphabetic() || " .,?!".contains(c));
            prose |= body.chars().any(char::is_alphabetic);
        }
        known &= prose && patch.starts_with("@@ ");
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
    if known {
        ChangeRisk::Ordinary
    } else {
        ChangeRisk::Unknown
    }
}
