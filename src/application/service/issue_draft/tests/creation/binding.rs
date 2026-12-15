//! No executable validator, credentials or live provider: observe the creation facade.
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{
    CreationFixture, FAKE_SECRET, IssueCreationIntentState, IssueCreationPublished, IssueDraftPort,
    IssueSensitiveSpanClass, prepare,
};
use crate::application::port::inbound::issue_draft_port::IssueDraftPreview;
use crate::application::port::outbound::issue_code_validator_runner_port::{
    IssueCodeValidatorCancellation, IssueCodeValidatorRunOutcome, IssueCodeValidatorRunRequest,
    IssueCodeValidatorRunnerPort,
};

struct Validator {
    calls: AtomicUsize,
    action: Box<dyn Fn(&IssueCodeValidatorCancellation) + Send + Sync>,
}

impl IssueCodeValidatorRunnerPort for Validator {
    fn run(
        &self,
        request: IssueCodeValidatorRunRequest,
        cancellation: &IssueCodeValidatorCancellation,
    ) -> IssueCodeValidatorRunOutcome {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert!(!request.input_json.contains(FAKE_SECRET));
        (self.action)(cancellation);
        IssueCodeValidatorRunOutcome::Passed
    }
}

fn install(
    fixture: &mut CreationFixture,
    action: impl Fn(&IssueCodeValidatorCancellation) + Send + Sync + 'static,
) -> Arc<Validator> {
    let runner = Arc::new(Validator {
        calls: AtomicUsize::new(0),
        action: Box::new(action),
    });
    fixture.service.code_validators = runner.clone();
    let command = if cfg!(windows) {
        "C:/validators/check.exe"
    } else {
        "/opt/validators/check"
    };
    *fixture.files.user_policy.lock().unwrap() = Some(format!(
        "[approved_code_validators.check]\ncommand = \"{command}\"\nsha256 = \"{}\"\n",
        "a".repeat(64),
    ));
    fixture
        .files
        .policy
        .lock()
        .unwrap()
        .push_str("\n[[code_validators]]\nid = \"check\"\n");
    runner
}

fn assert_unsent(fixture: &CreationFixture) {
    assert_eq!(fixture.creates(), 0);
    assert_eq!(fixture.vault.stage_attempts.load(Ordering::SeqCst), 0);
    let records = fixture.journal.records.lock().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].state, IssueCreationIntentState::Prepared);
    assert!(records[0].approved.is_none());
}

#[test]
fn stale_creation_binding_never_runs_the_code_validator() {
    let mut fixture = CreationFixture::new(false);
    let runner = install(&mut fixture, |_| {});
    let (_, _, original) = prepare(&fixture, IssueSensitiveSpanClass::Log);
    for i in 0..6 {
        let mut request = original.clone();
        match i {
            0 => request.approval.repository.repository_id.push('x'),
            1 => request.approval.intent_id.push('x'),
            2 => request.text.title.push('x'),
            3 => request.text.body.push('x'),
            4 => request.approval.policy_version.push('x'),
            _ => request.approval.template_version = None,
        }
        assert!(matches!(
            fixture.service.creation_publish(request).unwrap(),
            IssueCreationPublished::Refused {
                reason: "approval_mismatch"
            }
        ));
        assert_unsent(&fixture);
        assert_eq!(runner.calls.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn convention_changes_during_validation_refuse_creation_before_staging() {
    for change_policy in [true, false] {
        let mut fixture = CreationFixture::new(false);
        let files = fixture.files.clone();
        let runner = install(&mut fixture, move |_| {
            if change_policy {
                files
                    .policy
                    .lock()
                    .unwrap()
                    .push_str("\n[publish.spans]\nlog = \"remove\"\n");
            } else {
                files
                    .template
                    .lock()
                    .unwrap()
                    .push_str("\n<!-- new revision -->\n");
            }
        });
        let (_, _, request) = prepare(&fixture, IssueSensitiveSpanClass::Log);
        assert!(matches!(
            fixture.service.creation_publish(request).unwrap(),
            IssueCreationPublished::Refused {
                reason: "approval_mismatch"
            }
        ));
        assert_eq!(runner.calls.load(Ordering::SeqCst), 1);
        assert_unsent(&fixture);
    }
}

#[test]
fn cancelled_creation_drops_the_binding_even_if_the_runner_returns_success() {
    let mut fixture = CreationFixture::new(false);
    install(&mut fixture, |cancel| assert!(cancel.cancel()));
    let (_, _, request) = prepare(&fixture, IssueSensitiveSpanClass::Log);
    let IssueCreationPublished::Blocked { preview } =
        fixture.service.creation_publish(request).unwrap()
    else {
        panic!("expected cancellation to block creation")
    };
    assert!(preview.approval.is_none());
    assert!(
        matches!(preview.preview, IssueDraftPreview::Ready { publishable: false, errors, .. }
        if errors.len() == 1 && errors[0].kind == "cancelled")
    );
    assert_unsent(&fixture);
}

#[test]
fn unchanged_bound_copy_runs_once_and_lost_reply_replay_only_recovers() {
    let mut fixture = CreationFixture::new(true);
    let runner = install(&mut fixture, |_| {});
    let (_, copy, request) = prepare(&fixture, IssueSensitiveSpanClass::Log);
    assert_eq!(runner.calls.load(Ordering::SeqCst), 0);
    for _ in 0..2 {
        assert!(matches!(
            fixture.service.creation_publish(request.clone()).unwrap(),
            IssueCreationPublished::NeedsConfirmation { .. }
        ));
    }
    assert_eq!(runner.calls.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.creates(), 1);
    assert_eq!(fixture.remote.posts.lock().unwrap()[0].shared_copy, copy);
}

#[test]
fn failed_validator_keeps_the_existing_non_publishable_preview() {
    let mut fixture = CreationFixture::new(false);
    install(&mut fixture, |_| {});
    fixture.service.code_validators = Arc::new(super::super::IsolationUnavailableRunner);
    let (_, _, request) = prepare(&fixture, IssueSensitiveSpanClass::Log);
    let IssueCreationPublished::Blocked { preview } =
        fixture.service.creation_publish(request).unwrap()
    else {
        panic!("expected unavailable isolation to block creation")
    };
    assert!(preview.approval.is_none());
    assert!(
        matches!(preview.preview, IssueDraftPreview::Ready { publishable: false, errors, .. }
        if errors.len() == 1 && errors[0].kind == "isolation_unavailable"
            && errors[0].label.as_deref() == Some("check"))
    );
    assert_unsent(&fixture);
}
