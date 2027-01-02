use super::{GitCommandStep, run_git_sequence};
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;

#[test]
fn git_sequence_stops_at_first_failed_step_and_keeps_diagnostic() {
    /*
     * 실제 cleanup/recovery sequence에서 중간 단계가 실패하면 이후 destructive step을
     * 실행하면 안 된다. 이 테스트는 실패 직전까지의 report가 남고, unreached step은 실행되지 않으며,
     * operator-facing failure summary가 실패 label을 포함하는지 고정한다.
     */
    let report = run_git_sequence(
        &GitParallelModeRuntimeAdapter::new(),
        "invalid sequence",
        vec![
            GitCommandStep::new("git version", ["--version"]),
            GitCommandStep::new("invalid subcommand", ["definitely-not-a-git-command"]),
            GitCommandStep::new("unreached", ["--version"]),
        ],
    );

    assert!(!report.succeeded());
    assert_eq!(report.steps.len(), 2);
    assert_eq!(report.steps[0].label, "git version");
    assert_eq!(report.steps[1].label, "invalid subcommand");
    assert!(
        report
            .failure_summary()
            .expect("failed sequence should have summary")
            .contains("invalid subcommand failed")
    );
}
