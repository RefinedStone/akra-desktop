use super::*;
use crate::adapter::outbound::vault_key_store::FakeVaultKeyStoreAdapter;
use crate::application::port::inbound::issue_draft_port::*;
use crate::application::port::outbound::evidence_vault_port::{
    EvidenceVaultStorePort, VaultPlaintext, VaultRecordLoadRequest, VaultRecordSaveRequest,
    VaultStoreError,
};
use crate::application::port::outbound::issue_code_validator_runner_port::{
    IssueCodeValidatorCancellation, IssueCodeValidatorNotRun, IssueCodeValidatorRunOutcome,
    IssueCodeValidatorRunRequest, IssueCodeValidatorRunnerPort,
};
use crate::application::port::outbound::issue_policy_source_port::IssuePolicySourcePort;
use crate::application::port::outbound::issue_publish_intent_journal_port::IssuePublishIntentJournalPort;
use crate::application::port::outbound::issue_snapshot_port::{
    IssueRawFields, IssueSnapshotPort, IssueSnapshotReadRequest, IssueSnapshotResolveRequest,
    IssueSnapshotResponse,
};
use crate::application::port::outbound::issue_template_source_port::IssueTemplateSourcePort;
use crate::application::port::outbound::issue_update_port::{
    IssueUpdatePort, IssueUpdateRequest, IssueUpdateResponse,
};
use crate::application::port::outbound::vault_key_store_port::VaultKeyStoreError;
use crate::application::service::evidence_vault_unlock::EvidenceVaultUnlockService;
use crate::application::service::issue_policy::IssuePolicyService;
use crate::application::service::issue_publish_journal::IssueJournaledPublishService;
use crate::application::service::issue_template::IssueTemplateService;
use crate::domain::issue_masking::IssueTextField;
use crate::domain::issue_policy::{IssueDisclosureTarget, IssueSensitiveSpanClass};
use crate::domain::issue_publish_intent::{IssuePublishIntentRecord, IssuePublishIntentState};
use crate::domain::issue_work::{
    IssueComparisonBasis, IssueFieldHash, IssueProvider, IssueReference, IssueSharedCopy,
};
use anyhow::{Result, bail};
use std::sync::{Arc, Mutex};
mod filesystem_template;

mod creation;
mod readiness;

const CWD: &str = "/work/project";
const TEMPLATE_PATH: &str = ".github/ISSUE_TEMPLATE/bug.md";
// 시험용 가짜 값이다. 실제 비밀이 아니다.
const FAKE_SECRET: &str = "synthetic-secret-0000";

/// 프로젝트의 정책 파일과 템플릿 파일이다. 시험 중에 바꿀 수 있다.
struct FakeProjectFiles {
    user_policy: Mutex<Option<String>>,
    policy: Mutex<String>,
    template: Mutex<String>,
}

impl IssuePolicySourcePort for FakeProjectFiles {
    fn load_user_policy_toml(&self) -> Result<Option<String>> {
        Ok(self.user_policy.lock().unwrap().clone())
    }

    fn load_project_policy_toml(&self, _: &str) -> Result<Option<String>> {
        Ok(Some(self.policy.lock().unwrap().clone()))
    }
}

impl IssueTemplateSourcePort for FakeProjectFiles {
    fn load_template(&self, _: &str, _: &str) -> Result<Option<String>> {
        Ok(Some(self.template.lock().unwrap().clone()))
    }
}

/// 메모리에 원격 이슈 한 건을 가진 가짜이다. 네트워크가 없다.
struct FakeRemoteIssue {
    fields: Mutex<IssueSharedCopy>,
    writes: Mutex<usize>,
    lose_answer: bool,
}

impl FakeRemoteIssue {
    fn snapshot(&self, issue: IssueReference) -> IssueSnapshotResponse {
        let fields = self.fields.lock().unwrap().clone();
        let raw_fields = IssueRawFields::new(fields.title, fields.body);
        IssueSnapshotResponse {
            issue,
            comparison_basis: IssueComparisonBasis {
                field_hash: raw_fields.field_hash(),
                provider_updated_at: "2026-11-19T07:19:56Z".to_string(),
            },
            raw_fields,
        }
    }
}

impl IssueSnapshotPort for FakeRemoteIssue {
    fn resolve(&self, request: IssueSnapshotResolveRequest) -> Result<IssueSnapshotResponse> {
        Ok(self.snapshot(IssueReference {
            provider: IssueProvider::GitHub,
            server_id: "github.com".to_string(),
            repository_id: "R_1".to_string(),
            issue_id: format!("I_{}", request.locator.number),
            project_scope: request.project_scope,
        }))
    }

    fn read(&self, request: IssueSnapshotReadRequest) -> Result<IssueSnapshotResponse> {
        Ok(self.snapshot(request.issue))
    }
}

impl IssueUpdatePort for FakeRemoteIssue {
    fn update_title_and_body(&self, request: IssueUpdateRequest) -> Result<IssueUpdateResponse> {
        request.ensure_authorized()?;
        *self.writes.lock().unwrap() += 1;
        if self.lose_answer {
            // 쓰기가 되었는지 모르는 경우이다: 원격은 바뀌지 않았고 답도 없다.
            bail!("the connection closed before the answer")
        }
        *self.fields.lock().unwrap() = request.shared_copy.clone();
        Ok(IssueUpdateResponse {
            issue: request.issue,
            published_copy: request.shared_copy,
        })
    }
}

#[derive(Default)]
struct FakeJournal {
    records: Mutex<Vec<IssuePublishIntentRecord>>,
}

impl IssuePublishIntentJournalPort for FakeJournal {
    fn save(&self, _: &str, record: &IssuePublishIntentRecord) -> Result<()> {
        let mut records = self.records.lock().unwrap();
        records.retain(|existing| existing.intent_id != record.intent_id);
        records.push(record.clone());
        Ok(())
    }

    fn load(&self, _: &str) -> Result<Vec<IssuePublishIntentRecord>> {
        Ok(self.records.lock().unwrap().clone())
    }
}

/// 시험의 키 저장소는 키를 주지 않는다. Vault 를 부르면 시험이 실패한다.
struct UnusedVault;

impl EvidenceVaultStorePort for UnusedVault {
    fn begin_binding(
        &self,
        _request: VaultRecordLoadRequest,
    ) -> std::result::Result<
        Box<
            dyn crate::application::port::outbound::evidence_vault_port::VaultBindingTransaction
                + '_,
        >,
        VaultStoreError,
    > {
        unreachable!("this test does not use Vault binding transactions")
    }

    fn save(&self, _: VaultRecordSaveRequest) -> std::result::Result<(), VaultStoreError> {
        unreachable!("no vault key is wired")
    }

    fn load(
        &self,
        _: VaultRecordLoadRequest,
    ) -> std::result::Result<VaultPlaintext, VaultStoreError> {
        unreachable!("no vault key is wired")
    }
}

/// 시험의 정책은 코드 검증기를 고르지 않는다. 실행하면 시험이 실패한다.
struct NoCodeValidators;

impl IssueCodeValidatorRunnerPort for NoCodeValidators {
    fn run(
        &self,
        _: IssueCodeValidatorRunRequest,
        _: &IssueCodeValidatorCancellation,
    ) -> IssueCodeValidatorRunOutcome {
        unreachable!("the policy selects no code validator")
    }
}

struct IsolationUnavailableRunner;
impl IssueCodeValidatorRunnerPort for IsolationUnavailableRunner {
    fn run(
        &self,
        _: IssueCodeValidatorRunRequest,
        _: &IssueCodeValidatorCancellation,
    ) -> IssueCodeValidatorRunOutcome {
        IssueCodeValidatorRunOutcome::NotRun(IssueCodeValidatorNotRun::IsolationUnavailable)
    }
}

/// 시작을 알리고 취소를 받을 때까지 기다린 뒤 통과로 끝난다: 취소와 겹친 늦은 성공이다.
struct PassesAfterCancel {
    started: Mutex<std::sync::mpsc::Sender<()>>,
}

impl IssueCodeValidatorRunnerPort for PassesAfterCancel {
    fn run(
        &self,
        _: IssueCodeValidatorRunRequest,
        cancellation: &IssueCodeValidatorCancellation,
    ) -> IssueCodeValidatorRunOutcome {
        self.started.lock().unwrap().send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !cancellation.is_cancelled() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        IssueCodeValidatorRunOutcome::Passed
    }
}

struct Fixture {
    files: Arc<FakeProjectFiles>,
    remote: Arc<FakeRemoteIssue>,
    service: IssueDraftService,
}

fn fixture(lose_answer: bool) -> Fixture {
    fixture_with_runner(lose_answer, Arc::new(NoCodeValidators))
}

fn fixture_with_runner(
    lose_answer: bool,
    code_validators: Arc<dyn IssueCodeValidatorRunnerPort>,
) -> Fixture {
    let files = Arc::new(FakeProjectFiles {
        user_policy: Mutex::new(None),
        policy: Mutex::new(format!(
            "[convention]\ntemplate = \"{TEMPLATE_PATH}\"\nrequired_sections = [\"Impact\"]\n"
        )),
        template: Mutex::new("## Steps\n\n## Expected\n".to_string()),
    });
    let remote = Arc::new(FakeRemoteIssue {
        fields: Mutex::new(IssueSharedCopy {
            title: "Old title".to_string(),
            body: "Old body".to_string(),
        }),
        writes: Mutex::new(0),
        lose_answer,
    });
    let key_store = FakeVaultKeyStoreAdapter::new();
    key_store.fail_with(Some(VaultKeyStoreError::Unsupported));
    let service = IssueDraftService::new(
        IssuePolicyService::new(files.clone()),
        IssueTemplateService::new(files.clone()),
        remote.clone(),
        IssueJournaledPublishService::new(
            remote.clone(),
            remote.clone(),
            Arc::new(FakeJournal::default()),
            Arc::new(UnusedVault),
        ),
        code_validators,
        Arc::new(EvidenceVaultUnlockService::new(Arc::new(key_store))),
    );
    Fixture {
        files,
        remote,
        service,
    }
}

fn target() -> IssueDraftTarget {
    IssueDraftTarget {
        cwd: CWD.to_string(),
        location: IssueDraftLocation::GitHub {
            owner: "sample".to_string(),
            repository: "widgets".to_string(),
            number: 7,
        },
    }
}

fn valid_body() -> String {
    format!("## Steps\nRun with {FAKE_SECRET}\n\n## Expected\nNo crash\n\n## Impact\nLogin\n")
}

/// 본문의 가짜 비밀값을 `class` 의 구간으로 지정한 글이다.
fn text_with_span(class: Option<IssueSensitiveSpanClass>) -> IssueDraftText {
    let body = valid_body();
    let start = body.find(FAKE_SECRET).unwrap();
    IssueDraftText {
        title: "New title".to_string(),
        spans: vec![IssueDraftSpan {
            field: IssueDraftField::Body,
            start,
            end: start + FAKE_SECRET.len(),
            class,
            decision: None,
        }],
        body,
    }
}

fn ready(preview: IssueDraftPreview) -> (IssueSharedCopy, IssueDraftApproval, bool) {
    match preview {
        IssueDraftPreview::Ready {
            shared_copy,
            approval,
            publishable,
            ..
        } => (shared_copy, approval, publishable),
        other => panic!("the preview is not ready: {other:?}"),
    }
}

fn publish_request(
    fixture: &Fixture,
    text: IssueDraftText,
    approval: IssueDraftApproval,
) -> IssueDraftPublishRequest {
    IssueDraftPublishRequest {
        target: target(),
        text,
        approval,
        edit_basis: fixture.service.open(target()).unwrap().edit_basis,
        shared_copy_only: false,
        validation_id: None,
    }
}

#[test]
fn unavailable_isolation_blocks_publish_with_actionable_reason() {
    let fixture = fixture_with_runner(false, Arc::new(IsolationUnavailableRunner));
    let command = if cfg!(windows) {
        "C:/validators/team-rules.exe"
    } else {
        "/opt/validators/team-rules"
    };
    *fixture.files.user_policy.lock().unwrap() = Some(format!(
        "[approved_code_validators.team-rules]\ncommand = \"{command}\"\nsha256 = \"{}\"\n",
        "a".repeat(64)
    ));
    fixture
        .files
        .policy
        .lock()
        .unwrap()
        .push_str("\n[[code_validators]]\nid = \"team-rules\"\n");
    let text = text_with_span(Some(IssueSensitiveSpanClass::Secret));
    let (_, approval, publishable) = ready(
        fixture
            .service
            .preview(IssueDraftPreviewRequest {
                expected_labels: Vec::new(),
                target: target(),
                text: text.clone(),
            })
            .unwrap(),
    );
    assert!(publishable);
    let published = fixture
        .service
        .publish(publish_request(&fixture, text, approval))
        .unwrap();
    let IssueDraftPublished::Blocked {
        preview:
            IssueDraftPreview::Ready {
                errors,
                publishable,
                ..
            },
    } = published
    else {
        panic!("expected blocked publish")
    };
    assert!(!publishable);
    assert_eq!(
        errors,
        [IssueDraftValidationError {
            field: "code_validator",
            label: Some("team-rules".into()),
            kind: "isolation_unavailable",
        }]
    );
    assert_eq!(*fixture.remote.writes.lock().unwrap(), 0);
}

#[test]
fn a_cancelled_publish_validation_never_writes_even_when_the_validator_passes_late() {
    let (started, validator_started) = std::sync::mpsc::channel();
    let fixture = fixture_with_runner(
        false,
        Arc::new(PassesAfterCancel {
            started: Mutex::new(started),
        }),
    );
    let command = if cfg!(windows) {
        "C:/validators/team-rules.exe"
    } else {
        "/opt/validators/team-rules"
    };
    *fixture.files.user_policy.lock().unwrap() = Some(format!(
        "[approved_code_validators.team-rules]\ncommand = \"{command}\"\nsha256 = \"{}\"\n",
        "a".repeat(64)
    ));
    fixture
        .files
        .policy
        .lock()
        .unwrap()
        .push_str("\n[[code_validators]]\nid = \"team-rules\"\n");
    let text = text_with_span(Some(IssueSensitiveSpanClass::Secret));
    let (_, approval, publishable) = ready(
        fixture
            .service
            .preview(IssueDraftPreviewRequest {
                expected_labels: Vec::new(),
                target: target(),
                text: text.clone(),
            })
            .unwrap(),
    );
    assert!(publishable, "the preview does not run code validators");
    let mut request = publish_request(&fixture, text, approval);
    request.validation_id = Some("v1".to_string());

    let published = std::thread::scope(|scope| {
        let publishing = scope.spawn(|| fixture.service.publish(request));
        validator_started
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the validator started");
        assert!(fixture.service.cancel_validation("v1").unwrap());
        publishing.join().unwrap().unwrap()
    });

    let IssueDraftPublished::Blocked {
        preview:
            IssueDraftPreview::Ready {
                errors,
                publishable,
                ..
            },
    } = published
    else {
        panic!("a cancelled validation must block publish: {published:?}");
    };
    assert!(!publishable);
    assert_eq!(
        errors,
        [IssueDraftValidationError {
            field: "code_validator",
            label: None,
            kind: "cancelled",
        }]
    );
    assert_eq!(*fixture.remote.writes.lock().unwrap(), 0);
    // 끝난 검증은 다시 취소할 수 없다.
    assert!(!fixture.service.cancel_validation("v1").unwrap());
}

#[test]
fn open_gives_the_remote_text_its_basis_and_the_requirements() {
    let fixture = fixture(false);

    let opened = fixture.service.open(target()).unwrap();

    assert_eq!(opened.title, "Old title");
    assert_eq!(
        opened.edit_basis,
        IssueFieldHash::of_fields("Old title", "Old body")
    );
    assert_eq!(opened.template.status, "resolved");
    let labels: Vec<_> = opened
        .template
        .required_inputs
        .iter()
        .map(|input| input.label.as_str())
        .collect();
    assert_eq!(labels, ["Steps", "Expected"]);
    assert_eq!(opened.required_sections, ["Impact"]);
    assert_eq!(opened.intent, None);
}

#[test]
fn preview_removes_a_secret_and_reports_each_missing_requirement() {
    let fixture = fixture(false);
    let mut text = text_with_span(Some(IssueSensitiveSpanClass::Secret));
    text.body = text.body.replace("## Impact\nLogin\n", "");

    let preview = fixture
        .service
        .preview(IssueDraftPreviewRequest {
            expected_labels: Vec::new(),
            target: target(),
            text,
        })
        .unwrap();

    let IssueDraftPreview::Ready {
        shared_copy,
        markers,
        errors,
        publishable,
        ..
    } = preview
    else {
        panic!("the preview is not ready")
    };
    assert!(!shared_copy.body.contains(FAKE_SECRET));
    assert!(shared_copy.body.contains("[removed]"));
    assert!(markers.is_empty());
    assert_eq!(
        errors,
        [IssueDraftValidationError {
            field: "required_section",
            label: Some("Impact".to_string()),
            kind: "missing",
        }]
    );
    assert!(!publishable);
}

#[test]
fn review_refuses_an_approved_publication_with_an_unmarked_ai_secret() {
    let fixture = fixture(false);
    let mut text = text_with_span(Some(IssueSensitiveSpanClass::Secret));
    text.body.push_str("\npassword=synthetic-only-for-test");
    let draft = IssueDraftPreviewRequest {
        target: target(),
        text,
        expected_labels: Vec::new(),
    };
    let (copy, approval, publishable) = ready(fixture.service.preview(draft.clone()).unwrap());
    assert!(publishable && copy.body.contains("synthetic-only-for-test"));
    assert!(
        fixture
            .service
            .prepare_review_draft(draft, approval)
            .is_err()
    );
}

#[test]
fn codex_thread_review_receives_only_the_approved_masked_draft() {
    let fixture = fixture(false);
    let mut request = IssueDraftPreviewRequest {
        target: target(),
        text: text_with_span(Some(IssueSensitiveSpanClass::Secret)),
        expected_labels: Vec::new(),
    };
    let IssueDraftPreview::Ready { approval, .. } =
        fixture.service.preview(request.clone()).unwrap()
    else {
        panic!("expected reviewable draft");
    };
    let prepared = fixture
        .service
        .prepare_review_draft(request.clone(), approval.clone())
        .unwrap();
    assert!(!prepared.draft_json.contains(FAKE_SECRET));
    assert!(prepared.draft_json.contains("[removed]"));
    request.text.title.push_str(" changed");
    assert!(
        fixture
            .service
            .prepare_review_draft(request, approval)
            .is_err()
    );
}

#[test]
fn preview_lists_the_markers_that_stay_and_asks_about_an_unclassified_span() {
    let fixture = fixture(false);

    let masked = fixture
        .service
        .preview(IssueDraftPreviewRequest {
            expected_labels: Vec::new(),
            target: target(),
            text: text_with_span(Some(IssueSensitiveSpanClass::Log)),
        })
        .unwrap();
    let IssueDraftPreview::Ready {
        shared_copy,
        markers,
        ..
    } = masked
    else {
        panic!("the preview is not ready")
    };
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].field, IssueDraftField::Body);
    assert!(shared_copy.body.contains(&markers[0].marker));
    assert!(!shared_copy.body.contains(FAKE_SECRET));

    let unclassified = fixture
        .service
        .preview(IssueDraftPreviewRequest {
            expected_labels: Vec::new(),
            target: target(),
            text: text_with_span(None),
        })
        .unwrap();
    assert!(matches!(
        unclassified,
        IssueDraftPreview::NeedsConfirmation { span_indexes, .. } if span_indexes == vec![0]
    ));
}

#[test]
fn an_approved_preview_publishes_and_the_publish_is_confirmed() {
    let fixture = fixture(false);
    let text = text_with_span(Some(IssueSensitiveSpanClass::Secret));
    let (shared_copy, approval, publishable) = ready(
        fixture
            .service
            .preview(IssueDraftPreviewRequest {
                expected_labels: Vec::new(),
                target: target(),
                text: text.clone(),
            })
            .unwrap(),
    );
    assert!(publishable);

    let published = fixture
        .service
        .publish(publish_request(&fixture, text, approval))
        .unwrap();

    assert!(matches!(
        &published,
        IssueDraftPublished::Confirmed { intent }
            if intent.state == IssuePublishIntentState::Confirmed
    ));
    assert_eq!(*fixture.remote.fields.lock().unwrap(), shared_copy);
    let reopened = fixture.service.open(target()).unwrap();
    assert_eq!(
        reopened.intent.map(|intent| intent.state),
        Some(IssuePublishIntentState::Confirmed)
    );
}

#[test]
fn an_approval_of_other_text_or_of_an_older_policy_does_not_publish() {
    let fixture = fixture(false);
    let text = text_with_span(Some(IssueSensitiveSpanClass::Secret));
    let (_, approval, _) = ready(
        fixture
            .service
            .preview(IssueDraftPreviewRequest {
                expected_labels: Vec::new(),
                target: target(),
                text: text.clone(),
            })
            .unwrap(),
    );

    let mut edited = text.clone();
    edited.title = "Another title".to_string();
    let other_text = fixture
        .service
        .publish(publish_request(&fixture, edited, approval.clone()))
        .unwrap();
    assert_eq!(
        other_text,
        IssueDraftPublished::Refused {
            reason: "shared_copy"
        }
    );

    fixture
        .files
        .policy
        .lock()
        .unwrap()
        .push_str("\n[publish.spans]\nlog = \"remove\"\n");
    let older_policy = fixture
        .service
        .publish(publish_request(&fixture, text.clone(), approval.clone()))
        .unwrap();
    assert_eq!(
        older_policy,
        IssueDraftPublished::Refused {
            reason: "policy_version"
        }
    );

    // 정책은 그대로 두고 템플릿만 바꾼다.
    let (_, approval, _) = ready(
        fixture
            .service
            .preview(IssueDraftPreviewRequest {
                expected_labels: Vec::new(),
                target: target(),
                text: text.clone(),
            })
            .unwrap(),
    );
    fixture
        .files
        .template
        .lock()
        .unwrap()
        .push_str("\n<!-- note -->\n");
    let older_template = fixture
        .service
        .publish(publish_request(&fixture, text, approval))
        .unwrap();
    assert_eq!(
        older_template,
        IssueDraftPublished::Refused {
            reason: "template_version"
        }
    );
    assert_eq!(*fixture.remote.writes.lock().unwrap(), 0);
}

#[test]
fn an_invalid_draft_is_blocked_without_a_remote_write() {
    let fixture = fixture(false);
    let mut text = text_with_span(Some(IssueSensitiveSpanClass::Secret));
    let (_, approval, _) = ready(
        fixture
            .service
            .preview(IssueDraftPreviewRequest {
                expected_labels: Vec::new(),
                target: target(),
                text: text.clone(),
            })
            .unwrap(),
    );
    text.title = " ".to_string();

    let published = fixture
        .service
        .publish(publish_request(&fixture, text, approval))
        .unwrap();

    assert!(matches!(published, IssueDraftPublished::Blocked { .. }));
    assert_eq!(*fixture.remote.writes.lock().unwrap(), 0);
}

#[test]
fn an_external_edit_after_open_is_a_conflict_without_a_write() {
    let fixture = fixture(false);
    let text = text_with_span(Some(IssueSensitiveSpanClass::Secret));
    let (_, approval, _) = ready(
        fixture
            .service
            .preview(IssueDraftPreviewRequest {
                expected_labels: Vec::new(),
                target: target(),
                text: text.clone(),
            })
            .unwrap(),
    );
    let request = publish_request(&fixture, text, approval);
    fixture.remote.fields.lock().unwrap().body = "Edited by someone else".to_string();

    let published = fixture.service.publish(request).unwrap();

    assert_eq!(published, IssueDraftPublished::Conflict);
    assert_eq!(*fixture.remote.writes.lock().unwrap(), 0);
}

#[test]
fn a_lost_answer_needs_confirmation_blocks_a_second_write_and_can_be_abandoned() {
    let fixture = fixture(true);
    let text = text_with_span(Some(IssueSensitiveSpanClass::Secret));
    let (_, approval, _) = ready(
        fixture
            .service
            .preview(IssueDraftPreviewRequest {
                expected_labels: Vec::new(),
                target: target(),
                text: text.clone(),
            })
            .unwrap(),
    );

    let first = fixture
        .service
        .publish(publish_request(&fixture, text.clone(), approval.clone()))
        .unwrap();
    let IssueDraftPublished::NeedsConfirmation { intent } = first else {
        panic!("the first publish must need confirmation: {first:?}")
    };
    let second = fixture
        .service
        .publish(publish_request(&fixture, text, approval))
        .unwrap();
    assert_eq!(
        second,
        IssueDraftPublished::NeedsConfirmation {
            intent: intent.clone()
        }
    );
    assert_eq!(*fixture.remote.writes.lock().unwrap(), 1);
    assert_eq!(
        fixture.service.recheck(target()).unwrap(),
        Some(intent.clone())
    );

    let abandoned = fixture.service.abandon(CWD, &intent.intent_id).unwrap();
    assert_eq!(abandoned.state, IssuePublishIntentState::Abandoned);
}

#[test]
fn a_restorable_mask_is_held_until_the_user_publishes_the_shared_copy_only() {
    let fixture = fixture(false);
    let text = text_with_span(Some(IssueSensitiveSpanClass::Log));
    let (shared_copy, approval, _) = ready(
        fixture
            .service
            .preview(IssueDraftPreviewRequest {
                expected_labels: Vec::new(),
                target: target(),
                text: text.clone(),
            })
            .unwrap(),
    );

    let mut request = publish_request(&fixture, text, approval);
    let held = fixture.service.publish(request.clone()).unwrap();
    assert!(matches!(held, IssueDraftPublished::Held { .. }));
    assert_eq!(*fixture.remote.writes.lock().unwrap(), 0);

    request.shared_copy_only = true;
    let published = fixture.service.publish(request).unwrap();
    assert!(matches!(published, IssueDraftPublished::Confirmed { .. }));
    assert_eq!(*fixture.remote.fields.lock().unwrap(), shared_copy);
}
#[test]
fn unsupported_required_form_inputs_and_invalid_forms_block_every_write() {
    for form in [
        "body:\n  - type: dropdown\n    attributes:\n      label: Systems\n      multiple: true\n      options: [Windows, macOS]\n    validations:\n      required: true\n",
        "body:\n  - type: upload\n    attributes:\n      label: Attachment\n    validations:\n      required: true\n",
        "body:\n  - type: checkboxes\n    attributes:\n      label: Checks\n      options:\n        - label: I checked\n          required: true\n",
        "body: [unterminated",
    ] {
        let fixture = fixture(false);
        let updated_policy = fixture
            .files
            .policy
            .lock()
            .unwrap()
            .replace(TEMPLATE_PATH, ".github/ISSUE_TEMPLATE/bug.yml");
        *fixture.files.policy.lock().unwrap() = updated_policy;
        *fixture.files.template.lock().unwrap() = form.to_string();
        let text = text_with_span(Some(IssueSensitiveSpanClass::Secret));
        let preview = fixture
            .service
            .preview(IssueDraftPreviewRequest {
                expected_labels: Vec::new(),
                target: target(),
                text: text.clone(),
            })
            .unwrap();
        assert!(matches!(
            &preview,
            IssueDraftPreview::Ready {
                validator_absent: true,
                publishable: false,
                ..
            }
        ));
        let (_, approval, _) = ready(preview);
        let result = fixture
            .service
            .publish(publish_request(&fixture, text, approval))
            .unwrap();
        assert!(matches!(result, IssueDraftPublished::Blocked { .. }));
        assert_eq!(*fixture.remote.writes.lock().unwrap(), 0);
    }
}
