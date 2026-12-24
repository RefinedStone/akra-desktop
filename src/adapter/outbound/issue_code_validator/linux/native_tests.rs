//! Native capability evidence; an unavailable namespace is a failure, never a skip.
use super::super::SandboxedIssueCodeValidatorRunnerAdapter;
use crate::adapter::outbound::issue_code_validator::linux_test_support::*;
use crate::application::port::outbound::issue_code_validator_runner_port::IssueCodeValidatorCancellation;
use crate::application::port::outbound::issue_code_validator_runner_port::IssueCodeValidatorNotRun as NotRun;
use crate::application::port::outbound::issue_code_validator_runner_port::IssueCodeValidatorRunOutcome as Outcome;
use crate::application::service::issue_code_validator::gate_issue_publish_with_code_validators;
use crate::application::service::issue_validation::IssuePublishBlocked;
use crate::domain::issue_policy::{
    IssueApprovedCodeValidator, IssueCodeValidatorSelection, IssueDisclosureTarget, IssuePolicy,
};
use crate::domain::issue_validation::IssueRequirements;
use crate::domain::issue_work::IssueSharedCopy;

#[test]
#[ignore = "requires native Linux, system bubblewrap, Python 3 and all declared namespaces"]
fn native_profile_real_service_blocks_required_failure_and_allows_only_pass() {
    let shared = IssueSharedCopy {
        title: "Title".into(),
        body: "## Steps\n\n[masked-1]".into(),
    };
    let requirements = IssueRequirements {
        template_fields: vec![],
        required_sections: vec!["Steps".into()],
    };
    let runner = SandboxedIssueCodeValidatorRunnerAdapter::new();
    for (script, outcome) in [
        ("#!/bin/sh\nexit 0\n", Outcome::Passed),
        (
            "#!/bin/sh\nprintf 'required rejected'\nexit 1\n",
            Outcome::Rejected {
                message: "required rejected".into(),
            },
        ),
        ("#!/bin/sh\nexit 7\n", Outcome::NotRun(NotRun::Crashed)),
        (
            "#!/bin/sh\nexec sleep 30\n",
            Outcome::NotRun(NotRun::TimedOut),
        ),
    ] {
        let (_fixture, request) = fixture(script);
        let mut policy = IssuePolicy::builtin();
        policy.code_validators = vec![IssueCodeValidatorSelection {
            id: "native-fixture".into(),
            targets: vec![IssueDisclosureTarget::Publish],
            required: true,
        }];
        policy.approved_code_validators = vec![IssueApprovedCodeValidator {
            id: "native-fixture".into(),
            command: request.command,
            sha256: request.sha256,
            timeout_seconds: 1,
        }];
        let result = gate_issue_publish_with_code_validators(
            &shared,
            Some(&requirements),
            &policy,
            &runner,
            &IssueCodeValidatorCancellation::new(),
        );
        if outcome == Outcome::Passed {
            assert_eq!(result.unwrap().shared_copy(), &shared);
        } else {
            let Err(IssuePublishBlocked::CodeValidator(blocked)) = result else {
                panic!("required native validator did not block publication");
            };
            assert_eq!(blocked.len(), 1);
            assert_eq!(blocked[0].outcome, outcome);
            assert!(blocked[0].required);
        }
        policy.approved_code_validators[0].sha256 = "0".repeat(64);
        let Err(IssuePublishBlocked::CodeValidator(blocked)) =
            gate_issue_publish_with_code_validators(
                &shared,
                Some(&requirements),
                &policy,
                &runner,
                &IssueCodeValidatorCancellation::new(),
            )
        else {
            panic!("changed validator hash did not block publication");
        };
        assert_eq!(blocked[0].outcome, Outcome::NotRun(NotRun::HashMismatch));
    }
}
