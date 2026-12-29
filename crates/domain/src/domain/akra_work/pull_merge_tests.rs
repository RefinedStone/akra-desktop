use super::*;
use crate::domain::akra_work::attempt::AttemptState;
use crate::domain::akra_work::pull_facts::PullAssignments;
use crate::domain::akra_work::pull_test_support::Fixture;

fn decide(f: &Fixture) -> PullMergeDecision {
    decide_pull_merge(&f.context(), &f.merge)
}

#[test]
fn reviewed_head_and_current_head_checks_yield_an_exact_permit() {
    let mut f = Fixture::new();
    f.link();
    assert_eq!(
        decide(&f),
        PullMergeDecision::Allowed(MergePermit {
            pull: f.pull.pull.clone(),
            base_branch: "dev".into(),
            base_sha: "base-a".into(),
            verification_sha: "head-a".into(),
        })
    );
    f.merge.target_kind = MergeTargetKind::Integration;
    assert!(matches!(decide(&f), PullMergeDecision::Allowed(_)));
}

#[test]
fn test_merge_checks_are_not_required_to_equal_pr_head() {
    let mut f = Fixture::new();
    f.link();
    f.test_merge();
    assert_eq!(
        decide(&f),
        PullMergeDecision::Allowed(MergePermit {
            pull: f.pull.pull.clone(),
            base_branch: "dev".into(),
            base_sha: "base-a".into(),
            verification_sha: "test-merge-a".into(),
        })
    );
}

#[test]
fn each_test_merge_relation_and_exact_checked_artifact_must_still_match() {
    use PullMergeRejection as R;
    type Case = (fn(&mut Fixture), R);
    let cases: &[Case] = &[
        (
            |f| f.merge.current_base_sha = Some("base-b".into()),
            R::TestMergeBaseChanged,
        ),
        (
            |f| {
                if let ApplicableCiCommit::TestMerge { head_sha, .. } = &mut f.merge.applicable_ci {
                    *head_sha = "old-head".into();
                }
            },
            R::TestMergeHeadChanged,
        ),
        (
            |f| {
                if let ApplicableCiCommit::TestMerge { sha, .. } = &mut f.merge.applicable_ci {
                    *sha = "new-test-merge".into();
                }
            },
            R::CheckArtifactChanged,
        ),
        (
            |f| f.merge.required_checks.as_mut().unwrap().sha = "head-a".into(),
            R::CheckArtifactChanged,
        ),
        (
            |f| {
                if let ApplicableCiCommit::TestMerge { base_sha, .. } = &mut f.merge.applicable_ci {
                    base_sha.clear();
                }
            },
            R::CiArtifactUnknown,
        ),
        (
            |f| f.merge.applicable_ci = ApplicableCiCommit::Unknown,
            R::CiArtifactUnknown,
        ),
    ];
    for (mutate, expected) in cases {
        let mut f = Fixture::new();
        f.link();
        f.test_merge();
        mutate(&mut f);
        assert_eq!(
            decide(&f),
            PullMergeDecision::Rejected(expected.clone()),
            "{expected:?}"
        );
    }
}

#[test]
fn unknowns_and_unsafe_states_never_produce_merge_permission() {
    use PullMergeRejection as R;
    type Case = (fn(&mut Fixture), R);
    let cases: &[Case] = &[
        (|f| f.attempt.linked = None, R::NotLinked),
        (
            |f| f.attempt.linked.as_mut().unwrap().linked_by = LinkedBy::Delivery,
            R::InvalidLinkProvenance,
        ),
        (
            |f| {
                f.attempt.linked.as_mut().unwrap().linked_by = LinkedBy::Branch;
                f.attempt.engine = Engine::Codex;
            },
            R::InvalidLinkProvenance,
        ),
        (
            |f| f.pull.pull.head_sha = "new-head".into(),
            R::LinkedHeadChanged,
        ),
        (|f| f.work.chunks[0].pull = None, R::ChunkLinkMismatch),
        (|f| f.pull.state = PullState::Draft, R::Draft),
        (
            |f| f.merge.target_kind = MergeTargetKind::Other,
            R::TargetNotDevelopment,
        ),
        (
            |f| f.merge.target_kind = MergeTargetKind::Unknown,
            R::TargetUnknown,
        ),
        (|f| f.merge.review = None, R::ReviewUnknown),
        (
            |f| f.merge.review.as_mut().unwrap().passed = None,
            R::ReviewUnknown,
        ),
        (
            |f| f.merge.review.as_mut().unwrap().passed = Some(false),
            R::ReviewNotPassed,
        ),
        (
            |f| f.merge.review.as_mut().unwrap().pull.head_sha = "old-head".into(),
            R::ReviewedPullChanged,
        ),
        (
            |f| f.merge.review.as_mut().unwrap().pull.number += 1,
            R::ReviewedPullChanged,
        ),
        (|f| f.merge.current_base_sha = None, R::BaseShaUnknown),
        (
            |f| f.merge.applicable_ci = ApplicableCiCommit::Unknown,
            R::CiArtifactUnknown,
        ),
        (|f| f.merge.required_checks = None, R::ChecksUnknown),
        (
            |f| f.merge.required_checks.as_mut().unwrap().sha.clear(),
            R::ChecksUnknown,
        ),
        (
            |f| f.merge.required_checks.as_mut().unwrap().sha = "old-head".into(),
            R::CheckArtifactChanged,
        ),
        (
            |f| {
                f.merge.required_checks.as_mut().unwrap().checks[0]
                    .name
                    .clear()
            },
            R::CheckNameUnknown,
        ),
        (
            |f| f.merge.repository_rules = GateState::Unknown,
            R::RepositoryRulesUnknown,
        ),
        (
            |f| f.merge.repository_rules = GateState::Blocked,
            R::RepositoryRulesBlocked,
        ),
        (
            |f| f.merge.permission = GateState::Unknown,
            R::PermissionUnknown,
        ),
        (
            |f| f.merge.permission = GateState::Blocked,
            R::PermissionDenied,
        ),
        (
            |f| f.merge.changes = ChangeRisk::Unknown,
            R::ChangedFilesUnknown,
        ),
    ];
    for (mutate, expected) in cases {
        let mut f = Fixture::new();
        f.link();
        mutate(&mut f);
        assert_eq!(
            decide(&f),
            PullMergeDecision::Rejected(expected.clone()),
            "{expected:?}"
        );
    }
}

#[test]
fn every_non_success_required_check_is_rejected_with_its_name_and_status() {
    for status in [
        RequiredCheckStatus::NotReported,
        RequiredCheckStatus::Pending,
        RequiredCheckStatus::Unknown,
        RequiredCheckStatus::Failed,
    ] {
        let mut f = Fixture::new();
        f.link();
        f.merge.required_checks.as_mut().unwrap().checks[0].status = status;
        assert_eq!(
            decide(&f),
            PullMergeDecision::Rejected(PullMergeRejection::RequiredCheck {
                name: "Dev Gate".into(),
                status
            })
        );
    }
}

#[test]
fn known_empty_and_skipped_checks_follow_the_a2_contract() {
    let mut f = Fixture::new();
    f.link();
    f.merge.required_checks.as_mut().unwrap().checks[0].status = RequiredCheckStatus::Skipped;
    assert!(matches!(decide(&f), PullMergeDecision::Allowed(_)));
    f.merge.required_checks.as_mut().unwrap().checks.clear();
    assert!(matches!(decide(&f), PullMergeDecision::Allowed(_)));
    f.merge.required_checks = None;
    assert_eq!(
        decide(&f),
        PullMergeDecision::Rejected(PullMergeRejection::ChecksUnknown)
    );
}

#[test]
fn duplicate_success_does_not_hide_a_failed_required_check() {
    let mut f = Fixture::new();
    f.link();
    f.merge
        .required_checks
        .as_mut()
        .unwrap()
        .checks
        .push(RequiredCheck {
            name: "Dev Gate".into(),
            status: RequiredCheckStatus::Failed,
        });
    assert_eq!(
        decide(&f),
        PullMergeDecision::Rejected(PullMergeRejection::RequiredCheck {
            name: "Dev Gate".into(),
            status: RequiredCheckStatus::Failed
        })
    );
}

#[test]
fn sensitive_diffs_require_a_person_even_after_all_technical_checks_pass() {
    for risk in [
        SensitiveChange::CiConfiguration,
        SensitiveChange::RepositoryRules,
        SensitiveChange::Permissions,
        SensitiveChange::Secrets,
        SensitiveChange::DependencyInstallScripts,
    ] {
        let mut f = Fixture::new();
        f.link();
        f.test_merge();
        f.merge.changes = ChangeRisk::NeedsPerson(risk);
        assert_eq!(decide(&f), PullMergeDecision::NeedsPerson(risk));
    }
}

#[test]
fn late_commits_need_new_link_snapshot_review_and_ci_not_old_success() {
    let mut f = Fixture::new();
    f.link();
    f.pull.pull.head_sha = "head-b".into();
    assert_eq!(
        decide(&f),
        PullMergeDecision::Rejected(PullMergeRejection::LinkedHeadChanged)
    );
    f.attempt.linked.as_mut().unwrap().pull = f.pull.pull.clone();
    f.work.chunks[0].pull = Some(f.pull.pull.clone());
    assert_eq!(
        decide(&f),
        PullMergeDecision::Rejected(PullMergeRejection::ObservationPullChanged)
    );
    f.merge.observed_pull = f.pull.pull.clone();
    assert_eq!(
        decide(&f),
        PullMergeDecision::Rejected(PullMergeRejection::ReviewedPullChanged)
    );
    f.merge.review.as_mut().unwrap().pull = f.pull.pull.clone();
    assert_eq!(
        decide(&f),
        PullMergeDecision::Rejected(PullMergeRejection::CheckArtifactChanged)
    );
    f.merge.required_checks.as_mut().unwrap().sha = "head-b".into();
    assert!(matches!(decide(&f), PullMergeDecision::Allowed(_)));
}

#[test]
fn current_attempt_revision_and_repository_rules_are_rechecked_at_merge() {
    use PullContextRejection as R;
    type Case = (fn(&mut Fixture), R);
    let cases: &[Case] = &[
        (|f| f.attempt.state = AttemptState::Moved, R::AttemptClosed),
        (
            |f| f.attempt.state = AttemptState::Dropped,
            R::AttemptClosed,
        ),
        (|f| f.attempt.state = AttemptState::Failed, R::AttemptClosed),
        (
            |f| f.work.chunks[0].attempt_id = Some("replacement".into()),
            R::NotCurrentAttempt,
        ),
        (|f| f.work.chunks[0].revision += 1, R::RevisionChanged),
        (
            |f| f.pull.base_branch = Some("main".into()),
            R::BaseMismatch,
        ),
        (
            |f| f.pull.head_repository_id = None,
            R::HeadRepositoryUnknown,
        ),
        (
            |f| f.pull.head_repository_id = Some("fork".into()),
            R::ForkNotSupported,
        ),
        (|f| f.pull.state = PullState::Closed, R::PullNotOpen),
        (|f| f.pull.state = PullState::Merged, R::PullNotOpen),
    ];
    for (mutate, expected) in cases {
        let mut f = Fixture::new();
        f.link();
        mutate(&mut f);
        assert_eq!(
            decide(&f),
            PullMergeDecision::Rejected(PullMergeRejection::Context(*expected))
        );
    }
    let mut f = Fixture::new();
    f.link();
    let mut context = f.context();
    context.assignments = PullAssignments::Unknown;
    assert_eq!(
        decide_pull_merge(&context, &f.merge),
        PullMergeDecision::Rejected(PullMergeRejection::Context(R::AssignmentsUnknown))
    );
}

#[test]
fn candidate_cannot_merge_even_with_good_review_and_ci() {
    let f = Fixture::new();
    assert_eq!(
        decide(&f),
        PullMergeDecision::Rejected(PullMergeRejection::NotLinked)
    );
}

#[test]
fn observed_base_change_requires_fresh_diff_and_policy_assessment() {
    let mut f = Fixture::new();
    f.link();
    // The configured target moves with the PR, but the CI/diff/rule snapshot still belongs to dev.
    f.work.repository.as_mut().unwrap().base_branch = "integration".into();
    f.pull.base_branch = Some("integration".into());
    f.merge.target_kind = MergeTargetKind::Integration;
    assert_eq!(
        decide(&f),
        PullMergeDecision::Rejected(PullMergeRejection::ObservationBaseChanged)
    );
    f.merge.observed_base_branch = "integration".into();
    f.merge.changes = ChangeRisk::NeedsPerson(SensitiveChange::CiConfiguration);
    assert_eq!(
        decide(&f),
        PullMergeDecision::NeedsPerson(SensitiveChange::CiConfiguration)
    );
}
