mod ai_copy;
mod creation;
pub mod jira;
mod readiness;

use crate::application::port::inbound::issue_draft_port::*;
use crate::application::service::issue_automation_policy::IssueAutomationPolicyService;
use crate::application::service::issue_creation::IssueCreationService;
use std::sync::Arc;

use anyhow::Result;

use crate::application::port::inbound::issue_draft_port::{
    IssueDraftApproval, IssueDraftField, IssueDraftIntent, IssueDraftMarker, IssueDraftOpened,
    IssueDraftPort, IssueDraftPreview, IssueDraftPreviewRequest, IssueDraftPublishRequest,
    IssueDraftPublished, IssueDraftRequiredInput, IssueDraftSpan, IssueDraftSpanActions,
    IssueDraftTarget, IssueDraftTemplate, IssueDraftText, IssueDraftUnsupportedInput,
    IssueDraftValidationError,
};
use crate::application::port::outbound::issue_code_validator_runner_port::{
    IssueCodeValidatorCancellation, IssueCodeValidatorNotRun, IssueCodeValidatorRunOutcome,
    IssueCodeValidatorRunnerPort,
};
use crate::application::port::outbound::issue_snapshot_port::{
    IssueSnapshotPort, IssueSnapshotResolveRequest, IssueSnapshotResponse,
};
use crate::application::service::evidence_vault_restore::restorable_fields;
use crate::application::service::evidence_vault_unlock::EvidenceVaultUnlockService;
use crate::application::service::issue_code_validator::{
    IssueCodeValidationRegistry, gate_issue_publish_with_code_validators,
};
use crate::application::service::issue_masking::{
    IssueMaskedSpan, IssueMaskingBlocked, IssueSensitiveSpan, IssueTextField, mask_issue_text,
};
use crate::application::service::issue_policy::{
    IssuePolicyService, issue_policy_version as policy_version,
};
use crate::application::service::issue_publish::{
    IssueApprovedPublishRequest, IssuePublishRefusal,
};
use crate::application::service::issue_publish_journal::{
    IssueJournaledPublishOutcome, IssueJournaledPublishRequest, IssueJournaledPublishService,
};
use crate::application::service::issue_template::IssueTemplateService;
use crate::application::service::issue_validation::{IssuePublishBlocked, gate_issue_publish};
use crate::domain::issue_policy::{IssueDisclosureTarget, IssuePolicy};
use crate::domain::issue_publish_intent::{IssuePublishIntentRecord, IssuePublishIntentState};
use crate::domain::issue_template::{IssueTemplateInputKind, IssueTemplateResolution};
use crate::domain::issue_validation::{
    IssueFieldFormat, IssueFieldRequirement, IssueRequirements, IssueValidationError,
    IssueValidationErrorKind, IssueValidationField, IssueValidationPassed,
};
use crate::domain::issue_work::{
    IssueFieldHash, IssueLocator, IssueProjectScope, IssuePublishApproval, IssueReference,
    IssueWriteApproval, IssueWriteOperation,
};

/*
 * Desktop 의 이슈 초안 화면이 쓰는 서비스이다 (#2426). 앞의 조각을 잇기만 한다: 정책(#2416), 템플릿(#2417),
 * 검증(#2418), 마스킹(#2419), 게시 의도 기록 뒤의 게시(#2424). 규칙을 새로 만들지 않는다.
 *
 * 승인은 클라이언트가 미리보기에서 받은 값(공유본 해시, 정책 판, 템플릿 판)이다. 게시할 때 로컬 글을 다시 가리고
 * 정책과 템플릿을 다시 읽는다. 그 결과가 승인과 다르면 게시 서비스가 거절한다.
 *
 * 미리보기는 필수 규약 관문만 지난다. 게시는 코드 검증기가 있는 관문(#2431)을 지난다: 검증기는 프로그램을
 * 실행하므로 글자를 칠 때마다 돌리지 않는다.
 *
 * 복원 가능 구간은 게시 전에 Vault 에 저장한다 (#2429). 키는 잠금 해제 서비스의 `sealing_key` 이다. 키를 얻지
 * 못하거나 저장하지 못하면 게시는 `Held` 이고 사용자가 공유본만 게시할지 정한다. 게시가 `Confirmed` 가 되면 복원
 * 링크를 확정한다. 확정하지 못한 링크는 다음 `open` 또는 `recheck` 가 다시 확정한다.
 */
pub struct IssueDraftService {
    pub policy: IssuePolicyService,
    pub template: IssueTemplateService,
    pub snapshot: Arc<dyn IssueSnapshotPort>,
    pub publisher: Arc<IssueJournaledPublishService>,
    creator: Option<Arc<IssueCreationService>>,
    jira: Option<jira::JiraDraftRouter>,
    pub automation_policy: Option<Arc<IssueAutomationPolicyService>>,
    pub code_validators: Arc<dyn IssueCodeValidatorRunnerPort>,
    validations: IssueCodeValidationRegistry,
    pub vault_unlock: Arc<EvidenceVaultUnlockService>,
}

/// 프로젝트의 지금 규약이다.
pub struct Conventions {
    jira_fields: Option<crate::application::port::outbound::issue_field_requirement_port::IssueFieldRequirementResponse>,
    pub policy: IssuePolicy,
    policy_version: String,
    template: IssueTemplateResolution,
}

impl Conventions {
    fn resolve(
        policy: &IssuePolicyService,
        template: &IssueTemplateService,
        cwd: &str,
    ) -> Result<Self> {
        let policy = policy.resolve(cwd)?;
        let template = template.resolve(cwd, policy.convention.template.as_deref());
        Ok(Self {
            jira_fields: None,
            policy_version: policy_version(&policy),
            policy,
            template,
        })
    }
}

/// Reuse the ADE GitHub preview without creating an issue writer, journal, Vault
/// or provider. The caller supplies an already-verified primary workspace.
pub fn preview_github_draft(
    policy: &IssuePolicyService,
    template: &IssueTemplateService,
    automation: &IssueAutomationPolicyService,
    workspace: &str,
    text: &IssueDraftText,
    labels: &[String],
) -> Result<IssueDraftPreview> {
    let conventions = Conventions::resolve(policy, template, workspace)?;
    Ok(preview_draft(
        &conventions,
        Some(automation),
        (workspace, crate::domain::issue_work::IssueProvider::GitHub),
        text,
        labels,
    ))
}

fn preview_draft(
    conventions: &Conventions,
    automation: Option<&IssueAutomationPolicyService>,
    target: (&str, crate::domain::issue_work::IssueProvider),
    text: &IssueDraftText,
    labels: &[String],
) -> IssueDraftPreview {
    let mut preview = evaluate(conventions, text, None).0;
    readiness::attach(
        &mut preview,
        readiness::inspect(automation, target, conventions, text, labels),
    );
    preview
}

impl IssueDraftService {
    pub fn new(
        policy: IssuePolicyService,
        template: IssueTemplateService,
        snapshot: Arc<dyn IssueSnapshotPort>,
        publisher: impl Into<Arc<IssueJournaledPublishService>>,
        code_validators: Arc<dyn IssueCodeValidatorRunnerPort>,
        vault_unlock: Arc<EvidenceVaultUnlockService>,
    ) -> Self {
        Self {
            policy,
            template,
            snapshot,
            publisher: publisher.into(),
            creator: None,
            jira: None,
            automation_policy: None,
            code_validators,
            validations: IssueCodeValidationRegistry::default(),
            vault_unlock,
        }
    }

    pub fn with_jira(mut self, router: jira::JiraDraftRouter) -> Self {
        self.jira = Some(router);
        self
    }

    pub fn with_creation(mut self, creator: Arc<IssueCreationService>) -> Self {
        self.creator = Some(creator);
        self
    }

    pub fn with_automation_policy(mut self, policy: Arc<IssueAutomationPolicyService>) -> Self {
        self.automation_policy = Some(policy);
        self
    }

    fn creator(&self) -> Result<&IssueCreationService> {
        self.creator
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("new-issue creation is unavailable"))
    }

    pub fn conventions(&self, cwd: &str) -> Result<Conventions> {
        Conventions::resolve(&self.policy, &self.template, cwd)
    }

    fn workspace_dir(&self, cwd: &str) -> Result<String> {
        match &self.creator {
            Some(creator) => creator.canonical_workspace(cwd),
            None => Ok(cwd.to_string()),
        }
    }

    fn scoped_target(&self, mut target: IssueDraftTarget) -> Result<IssueDraftTarget> {
        target.cwd = self.workspace_dir(&target.cwd)?;
        Ok(target)
    }

    fn jira_endpoints(&self, target: &JiraDraftCoordinate) -> Result<jira::JiraDraftEndpoints> {
        self.jira
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Jira drafts are unavailable"))?(target)
    }

    fn resolve(&self, target: &IssueDraftTarget) -> Result<IssueSnapshotResponse> {
        match &target.location {
            IssueDraftLocation::GitHub {
                owner,
                repository,
                number,
            } => self.snapshot.resolve(IssueSnapshotResolveRequest {
                locator: IssueLocator {
                    owner: owner.clone(),
                    repository: repository.clone(),
                    number: *number,
                },
                project_scope: IssueProjectScope {
                    workspace_dir: target.cwd.clone(),
                },
            }),
            IssueDraftLocation::Jira { jira } => self.jira_endpoints(jira)?.snapshot.read(
                crate::application::port::outbound::issue_snapshot_port::IssueSnapshotReadRequest {
                    issue: jira.reference(&target.cwd),
                },
            ),
        }
    }
    fn publisher_for(
        &self,
        target: &IssueDraftTarget,
    ) -> Result<Arc<IssueJournaledPublishService>> {
        match &target.location {
            IssueDraftLocation::GitHub { .. } => Ok(self.publisher.clone()),
            IssueDraftLocation::Jira { jira } => Ok(self.jira_endpoints(jira)?.publisher),
        }
    }

    /// 이 이슈의 가장 최근 의도이다. 결과를 모르는 의도는 먼저 원격과 맞춘다.
    fn latest_intent(
        &self,
        target: &IssueDraftTarget,
        issue: &IssueReference,
    ) -> Result<Option<IssueDraftIntent>> {
        Ok(self
            .publisher_for(target)?
            .reconcile_issue(&target.cwd, issue)?
            .into_iter()
            .rfind(|record| record.issue.same_remote_issue(issue))
            .map(|record| intent(&self.with_restore_link(record))))
    }

    /// 확인된 게시의 복원 링크를 확정한다. 확정하지 못하면 기록을 그대로 준다: 게시는 이미 확인되었고 다음
    /// `open` 또는 `recheck` 가 다시 확정한다.
    fn with_restore_link(&self, record: IssuePublishIntentRecord) -> IssuePublishIntentRecord {
        if record.state != IssuePublishIntentState::Confirmed
            || record.restore_link_finalized
            || record.pending_vault_fields.is_empty()
        {
            return record;
        }
        let Ok(key) = self.vault_unlock.sealing_key() else {
            return record;
        };
        self.publisher
            .finalize_restore_link(
                &record.issue.project_scope.workspace_dir,
                &record.intent_id,
                key,
            )
            .unwrap_or(record)
    }
}

impl IssueDraftPort for IssueDraftService {
    fn prepare_review_draft(
        &self,
        request: IssueDraftPreviewRequest,
        approval: IssueDraftApproval,
    ) -> Result<PreparedIssueDraftReview> {
        let target = self.scoped_target(request.target)?;
        let conventions = self.target_conventions(&target)?;
        let (preview, passed) = evaluate(&conventions, &request.text, None);
        let (
            IssueDraftPreview::Ready {
                approval: current, ..
            },
            Some((passed, _)),
        ) = (preview, passed)
        else {
            anyhow::bail!("issue draft did not pass masking and validation");
        };
        anyhow::ensure!(
            approval == current,
            "issue draft approval no longer matches"
        );
        let ai_copy = ai_copy::masked(
            &conventions,
            &request.text,
            ai_copy::AiCopyPurpose::ReviewSubmission,
        )
        .map_err(|_| anyhow::anyhow!("AI handoff disclosure is not approved"))?;
        anyhow::ensure!(
            ai_copy == *passed.shared_copy(),
            "AI handoff requires a different masked copy; update the draft preview before review"
        );
        let model = super::issue_review::model_request(&passed);
        Ok(PreparedIssueDraftReview {
            workspace: target.cwd,
            draft_json: model.draft_json,
        })
    }

    fn creation_open(&self, target: IssueCreationTarget) -> Result<IssueCreationOpened> {
        creation::open(self, target)
    }

    fn creation_preview(
        &self,
        request: IssueCreationPreviewRequest,
    ) -> Result<IssueCreationPreview> {
        creation::preview(self, request)
    }

    fn creation_publish(
        &self,
        request: IssueCreationPublishRequest,
    ) -> Result<IssueCreationPublished> {
        creation::publish(self, request)
    }

    fn creation_recheck(&self, request: IssueCreationIntentRequest) -> Result<IssueCreationIntent> {
        creation::recheck(self, request)
    }

    fn creation_confirm(
        &self,
        request: IssueCreationConfirmRequest,
    ) -> Result<IssueCreationIntent> {
        creation::confirm(self, request)
    }

    fn creation_restart(
        &self,
        request: IssueCreationRestartRequest,
    ) -> Result<IssueCreationOpened> {
        creation::restart(self, request)
    }

    fn open(&self, target: IssueDraftTarget) -> Result<IssueDraftOpened> {
        let target = self.scoped_target(target)?;
        let conventions = self.target_conventions(&target)?;
        let remote = self.resolve(&target)?;
        let publish = conventions
            .policy
            .disclosure_for(IssueDisclosureTarget::Publish);
        Ok(IssueDraftOpened {
            title: remote.raw_fields.expose_title().to_string(),
            body: remote.raw_fields.expose_body().to_string(),
            edit_basis: remote.comparison_basis.field_hash,
            template: jira::template(&conventions),
            required_sections: conventions.policy.convention.required_sections.clone(),
            span_actions: IssueDraftSpanActions {
                secret: publish.secret,
                name: publish.name,
                path: publish.path,
                log: publish.log,
            },
            intent: self.latest_intent(&target, &remote.issue)?,
        })
    }

    fn preview(&self, request: IssueDraftPreviewRequest) -> Result<IssueDraftPreview> {
        let target = self.scoped_target(request.target)?;
        let conventions = self.target_conventions(&target)?;
        let provider = match target.location {
            IssueDraftLocation::GitHub { .. } => crate::domain::issue_work::IssueProvider::GitHub,
            IssueDraftLocation::Jira { .. } => crate::domain::issue_work::IssueProvider::Jira,
        };
        Ok(preview_draft(
            &conventions,
            self.automation_policy.as_deref(),
            (&target.cwd, provider),
            &request.text,
            &request.expected_labels,
        ))
    }

    fn publish(&self, request: IssueDraftPublishRequest) -> Result<IssueDraftPublished> {
        let validation = self.validations.start(request.validation_id.as_deref())?;
        let target = self.scoped_target(request.target)?;
        let conventions = self.target_conventions(&target)?;
        let (preview, passed) = evaluate(
            &conventions,
            &request.text,
            Some((self.code_validators.as_ref(), validation.cancellation())),
        );
        let Some((validated, masked_spans)) = passed else {
            return Ok(IssueDraftPublished::Blocked { preview });
        };
        let issue = self.resolve(&target)?.issue;
        let restorable = restorable_fields(&masked_spans);
        // 가릴 구간이 없거나 공유본만 게시하면 키 저장소를 부르지 않는다.
        let vault_key = (!restorable.is_empty() && !request.shared_copy_only)
            .then(|| self.vault_unlock.sealing_key().ok())
            .flatten();
        let outcome = self
            .publisher_for(&target)?
            .publish(IssueJournaledPublishRequest {
                publish: IssueApprovedPublishRequest {
                    issue: issue.clone(),
                    validated,
                    approval: IssuePublishApproval {
                        write: IssueWriteApproval {
                            issue,
                            operation: IssueWriteOperation::Body,
                        },
                        shared_copy_hash: request.approval.shared_copy_hash,
                        policy_version: request.approval.policy_version,
                        template_version: request.approval.template_version,
                    },
                    edit_basis: request.edit_basis,
                    policy_version: conventions.policy_version,
                    template_version: conventions.template.version().map(str::to_string),
                },
                restorable,
                vault_key,
                shared_copy_only: request.shared_copy_only,
            })?;
        Ok(match outcome {
            IssueJournaledPublishOutcome::Confirmed(record) => IssueDraftPublished::Confirmed {
                intent: intent(&self.with_restore_link(record)),
            },
            IssueJournaledPublishOutcome::NeedsConfirmation(record)
            | IssueJournaledPublishOutcome::AlreadyPending(record) => {
                IssueDraftPublished::NeedsConfirmation {
                    intent: intent(&record),
                }
            }
            IssueJournaledPublishOutcome::Held(record) => IssueDraftPublished::Held {
                intent: intent(&record),
            },
            IssueJournaledPublishOutcome::Conflict { .. } => IssueDraftPublished::Conflict,
            IssueJournaledPublishOutcome::Refused(refusal) => IssueDraftPublished::Refused {
                reason: match refusal {
                    IssuePublishRefusal::Target => "target",
                    IssuePublishRefusal::SharedCopy => "shared_copy",
                    IssuePublishRefusal::PolicyVersion => "policy_version",
                    IssuePublishRefusal::TemplateVersion => "template_version",
                },
            },
        })
    }

    fn recheck(&self, target: IssueDraftTarget) -> Result<Option<IssueDraftIntent>> {
        let target = self.scoped_target(target)?;
        let issue = self.resolve(&target)?.issue;
        self.latest_intent(&target, &issue)
    }

    fn abandon(&self, cwd: &str, intent_id: &str) -> Result<IssueDraftIntent> {
        Ok(intent(
            &self
                .publisher
                .abandon(&self.workspace_dir(cwd)?, intent_id)?,
        ))
    }

    fn cancel_validation(&self, validation_id: &str) -> Result<bool> {
        Ok(self.validations.cancel(validation_id))
    }
}

pub fn intent(record: &IssuePublishIntentRecord) -> IssueDraftIntent {
    IssueDraftIntent {
        intent_id: record.intent_id.clone(),
        state: record.state,
    }
}

/// 로컬 글을 가리고 게시 관문으로 검사한다. 통과하면 관문을 지난 글과 가림 구간도 준다.
/// `code_validators` 가 있으면 코드 검증기도 실행한다. 그 취소 상태가 취소를 받으면 게시를 막는다.
fn evaluate(
    conventions: &Conventions,
    text: &IssueDraftText,
    code_validators: Option<(
        &dyn IssueCodeValidatorRunnerPort,
        &IssueCodeValidatorCancellation,
    )>,
) -> (
    IssueDraftPreview,
    Option<(IssueValidationPassed, Vec<IssueMaskedSpan>)>,
) {
    let mut spans = Vec::new();
    for (span_index, span) in text.spans.iter().enumerate() {
        match sensitive_span(text, span) {
            Some(span) => spans.push(span),
            None => {
                return (
                    IssueDraftPreview::InvalidSpan {
                        span_index,
                        readiness: None,
                    },
                    None,
                );
            }
        }
    }
    let disclosure = conventions
        .policy
        .disclosure_for(IssueDisclosureTarget::Publish);
    let masked = match mask_issue_text(&text.title, &text.body, &spans, disclosure) {
        Ok(masked) => masked,
        Err(IssueMaskingBlocked::NeedsUserConfirmation { span_indexes }) => {
            return (
                IssueDraftPreview::NeedsConfirmation {
                    span_indexes,
                    readiness: None,
                },
                None,
            );
        }
        Err(IssueMaskingBlocked::InvalidSpan { span_index }) => {
            return (
                IssueDraftPreview::InvalidSpan {
                    span_index,
                    readiness: None,
                },
                None,
            );
        }
    };
    let requirements = requirements(conventions);
    let gate = match code_validators {
        Some((runner, cancellation)) => gate_issue_publish_with_code_validators(
            &masked.shared_copy,
            requirements.as_ref(),
            &conventions.policy,
            runner,
            cancellation,
        ),
        None => gate_issue_publish(&masked.shared_copy, requirements.as_ref()),
    };
    let (errors, validator_absent) = gate_feedback(&gate);
    let preview = IssueDraftPreview::Ready {
        markers: masked
            .masked_spans
            .iter()
            .map(|span| IssueDraftMarker {
                marker: span.marker.clone(),
                field: match span.field {
                    IssueTextField::Title => IssueDraftField::Title,
                    IssueTextField::Body => IssueDraftField::Body,
                },
            })
            .collect(),
        errors,
        validator_absent,
        publishable: gate.is_ok(),
        approval: IssueDraftApproval {
            shared_copy_hash: IssueFieldHash::of_fields(
                &masked.shared_copy.title,
                &masked.shared_copy.body,
            ),
            policy_version: conventions.policy_version.clone(),
            template_version: conventions.template.version().map(str::to_string),
        },
        shared_copy: masked.shared_copy,
        readiness: None,
    };
    (
        preview,
        gate.ok().map(|passed| (passed, masked.masked_spans)),
    )
}

fn gate_feedback(
    gate: &std::result::Result<IssueValidationPassed, IssuePublishBlocked>,
) -> (Vec<IssueDraftValidationError>, bool) {
    match gate {
        Ok(_) => (Vec::new(), false),
        Err(IssuePublishBlocked::ValidatorAbsent) => (Vec::new(), true),
        Err(IssuePublishBlocked::Invalid(errors)) => {
            (errors.iter().map(validation_error).collect(), false)
        }
        Err(IssuePublishBlocked::CodeValidator(results)) => (
            results
                .iter()
                .map(|result| IssueDraftValidationError {
                    field: "code_validator",
                    label: Some(result.id.clone()),
                    kind: if result.outcome
                        == IssueCodeValidatorRunOutcome::NotRun(
                            IssueCodeValidatorNotRun::IsolationUnavailable,
                        ) {
                        "isolation_unavailable"
                    } else {
                        "failed"
                    },
                })
                .collect(),
            false,
        ),
        Err(IssuePublishBlocked::Cancelled) => (
            vec![IssueDraftValidationError {
                field: "code_validator",
                label: None,
                kind: "cancelled",
            }],
            false,
        ),
    }
}

/// 클라이언트의 구간(UTF-16 위치)을 마스킹의 구간(바이트 위치)으로 옮긴다. 글 밖이나 문자 중간이면 `None` 이다.
fn sensitive_span(text: &IssueDraftText, span: &IssueDraftSpan) -> Option<IssueSensitiveSpan> {
    let (field, value) = match span.field {
        IssueDraftField::Title => (IssueTextField::Title, &text.title),
        IssueDraftField::Body => (IssueTextField::Body, &text.body),
    };
    Some(IssueSensitiveSpan {
        field,
        range: byte_offset(value, span.start)?..byte_offset(value, span.end)?,
        class: span.class,
        user_decision: span.decision,
    })
}

fn byte_offset(text: &str, utf16_offset: usize) -> Option<usize> {
    let mut units = 0;
    for (index, character) in text.char_indices() {
        if units == utf16_offset {
            return Some(index);
        }
        units += character.len_utf16();
    }
    (units == utf16_offset).then_some(text.len())
}

/// 검증기의 입력이다. 템플릿을 읽지 못했으면 `None` 이다: 검증기가 없고 게시를 막는다.
pub fn requirements(conventions: &Conventions) -> Option<IssueRequirements> {
    let mut template_fields = match &conventions.template {
        IssueTemplateResolution::NotConfigured => Vec::new(),
        IssueTemplateResolution::Resolved(convention)
            if !convention.unsupported_required_inputs.is_empty() =>
        {
            return None;
        }
        IssueTemplateResolution::Resolved(convention) => convention
            .required_inputs
            .iter()
            .map(|input| IssueFieldRequirement {
                label: input.label.clone(),
                required: true,
                format: match &input.kind {
                    IssueTemplateInputKind::Input => Some(IssueFieldFormat::SingleLine),
                    IssueTemplateInputKind::Dropdown { options } => {
                        Some(IssueFieldFormat::OneOf(options.clone()))
                    }
                    // shortcut: 체크 상자는 그 섹션에 값이 있는지만 본다, 검증 규칙에 체크 형식이 생기면 그것을 쓴다.
                    IssueTemplateInputKind::Section
                    | IssueTemplateInputKind::Textarea
                    | IssueTemplateInputKind::Checkbox { .. } => None,
                },
            })
            .collect(),
        IssueTemplateResolution::Missing { .. }
        | IssueTemplateResolution::Unreadable { .. }
        | IssueTemplateResolution::Invalid { .. } => return None,
    };
    if let Some(fields) = &conventions.jira_fields {
        if !fields.unsupported_required_fields.is_empty() {
            return None;
        }
        template_fields.extend(fields.required_fields.iter().cloned());
    }
    Some(IssueRequirements {
        template_fields,
        required_sections: conventions.policy.convention.required_sections.clone(),
    })
}

fn validation_error(error: &IssueValidationError) -> IssueDraftValidationError {
    let (field, label) = match &error.field {
        IssueValidationField::Title => ("title", None),
        IssueValidationField::TemplateField(label) => ("template_field", Some(label.clone())),
        IssueValidationField::RequiredSection(title) => ("required_section", Some(title.clone())),
    };
    IssueDraftValidationError {
        field,
        label,
        kind: match error.kind {
            IssueValidationErrorKind::Missing => "missing",
            IssueValidationErrorKind::Empty => "empty",
            IssueValidationErrorKind::InvalidFormat => "invalid_format",
        },
    }
}

fn template_view(template: &IssueTemplateResolution) -> IssueDraftTemplate {
    let view = |status, path: Option<&String>, reason: Option<&String>| IssueDraftTemplate {
        status,
        path: path.cloned(),
        reason: reason.cloned(),
        required_inputs: Vec::new(),
        unsupported_inputs: Vec::new(),
    };
    match template {
        IssueTemplateResolution::NotConfigured => view("not_configured", None, None),
        IssueTemplateResolution::Missing { path } => view("missing", Some(path), None),
        IssueTemplateResolution::Unreadable { path, reason } => {
            view("unreadable", Some(path), Some(reason))
        }
        IssueTemplateResolution::Invalid { path, reason, .. } => {
            view("invalid", Some(path), Some(reason))
        }
        IssueTemplateResolution::Resolved(convention) => IssueDraftTemplate {
            required_inputs: convention
                .required_inputs
                .iter()
                .map(|input| {
                    let (kind, options) = match &input.kind {
                        IssueTemplateInputKind::Section => ("section", Vec::new()),
                        IssueTemplateInputKind::Input => ("input", Vec::new()),
                        IssueTemplateInputKind::Textarea => ("textarea", Vec::new()),
                        IssueTemplateInputKind::Dropdown { options } => {
                            ("dropdown", options.clone())
                        }
                        IssueTemplateInputKind::Checkbox { option } => {
                            ("checkbox", vec![option.clone()])
                        }
                    };
                    IssueDraftRequiredInput {
                        label: input.label.clone(),
                        kind,
                        options,
                    }
                })
                .collect(),
            unsupported_inputs: convention
                .unsupported_required_inputs
                .iter()
                .map(|input| IssueDraftUnsupportedInput {
                    label: input.label.clone(),
                    reason: input.reason.clone(),
                })
                .collect(),
            ..view("resolved", Some(&convention.path), None)
        },
    }
}

#[cfg(test)]
mod tests {

    mod readiness;

    use super::*;

    const CWD: &str = "/work/project";

    #[test]
    fn span_positions_are_utf16_units_of_the_client_text() {
        // "가" 는 UTF-16 한 단위, UTF-8 세 바이트이다. "😀" 는 UTF-16 두 단위이다.
        assert_eq!(byte_offset("가😀b", 1), Some(3));
        assert_eq!(byte_offset("가😀b", 3), Some(7));
        assert_eq!(byte_offset("가😀b", 4), Some(8));
        assert_eq!(byte_offset("가😀b", 2), None);
        assert_eq!(byte_offset("가😀b", 5), None);
    }
}
