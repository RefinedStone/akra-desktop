use super::{
    DEFAULT_PARALLEL_MODE_INTEGRATION_BRANCH, normalize_parallel_mode_integration_branch,
    resolve_parent_high_risk_opt_in,
};
use crate::configuration::integration_branch::resolve_parallel_mode_integration_branch_strict;

#[test]
fn high_risk_delivery_opt_ins_accept_only_exact_parent_environment_values() {
    for variable in [
        "AKRA_PARALLEL_AUTONOMOUS_DELIVERY",
        "AKRA_PARALLEL_ALLOW_PUBLIC_REPOSITORY",
    ] {
        assert!(!resolve_parent_high_risk_opt_in(variable, None).unwrap());
        assert!(resolve_parent_high_risk_opt_in(variable, Some("1")).unwrap());
        assert!(!resolve_parent_high_risk_opt_in(variable, Some("0")).unwrap());
        for invalid in ["", "true", " 1 ", "01"] {
            assert!(resolve_parent_high_risk_opt_in(variable, Some(invalid)).is_err());
        }
    }
}

#[test]
fn parallel_mode_integration_branch_parser_accepts_git_branch_names() {
    assert_eq!(
        normalize_parallel_mode_integration_branch(Some("pre-release")),
        Some("pre-release".to_string())
    );
    assert_eq!(
        normalize_parallel_mode_integration_branch(Some("release/candidate")),
        Some("release/candidate".to_string())
    );
}

#[test]
fn parallel_mode_integration_branch_resolution_prefers_env_then_repo_config_then_default() {
    assert_eq!(
        resolve_parallel_mode_integration_branch_strict(Some("release/env"), Some("pre-release")),
        Ok("release/env".to_string())
    );
    assert_eq!(
        resolve_parallel_mode_integration_branch_strict(None, Some("pre-release")),
        Ok("pre-release".to_string())
    );
    assert_eq!(
        resolve_parallel_mode_integration_branch_strict(None, None),
        Ok(DEFAULT_PARALLEL_MODE_INTEGRATION_BRANCH.to_string())
    );
}

#[test]
fn explicit_invalid_integration_branch_never_falls_back_to_another_target() {
    assert!(
        resolve_parallel_mode_integration_branch_strict(Some("bad branch"), Some("pre-release"))
            .is_err()
    );
    assert!(resolve_parallel_mode_integration_branch_strict(None, Some("../oops")).is_err());
    assert_eq!(
        resolve_parallel_mode_integration_branch_strict(Some(""), Some("pre-release")),
        Ok("pre-release".to_string())
    );
}

#[test]
fn parallel_mode_integration_branch_parser_rejects_invalid_values() {
    for value in [
        "",
        "HEAD",
        "@",
        "../oops",
        "bad branch",
        "topic.lock",
        "topic@{1}",
        " topic",
        "topic ",
        "topic//child",
        ".hidden",
        "topic/.hidden",
        "topic/part.lock/child",
        "topic/control\u{1f}",
        "topic/delete\u{7f}",
    ] {
        assert_eq!(
            normalize_parallel_mode_integration_branch(Some(value)),
            None,
            "value `{value}` should be rejected"
        );
    }
}
