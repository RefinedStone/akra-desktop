use super::*;
use crate::application::port::outbound::issue_work_execution_port::{
    IssueWorkRecoveryOutcome, IssueWorkRecoveryRequest, issue_work_recovery_command_id,
};
use crate::domain::issue_automation::execution::{
    IssueExecutionTerminalClass, IssueExecutionTerminalRecord,
};
use crate::domain::issue_automation::intervention::{
    IssueInterventionAction, IssueInterventionRequest,
};
use sha2::{Digest, Sha256};

pub(super) fn reconcile(
    service: &IssueCoordinatorService,
    work: &IssueWorkCheckpoint,
    record: &IssueExecutionRecord,
    cancel: &IssueCollectionCancellation,
    now_unix_ms: u64,
    execution_enabled: bool,
    committed: &Reporter<'_>,
) -> Result<()> {
    let Some(terminal) = record.progress.terminal.as_ref() else {
        return Ok(());
    };
    if !current_record_matches(service, work, record)? {
        return Ok(());
    }
    let control = service
        .execution
        .control(&service.workspace, &work.order.work_order_id)?;
    if control.cancelled || !control.tracked || control.taken_over {
        return Ok(());
    }
    if record.progress.requires_human_recovery() {
        // 실행 추적은 이 분기 전에 한도를 닫고 기존 허가를 회수한다.
        if terminal.classification == IssueExecutionTerminalClass::IdentityConflict && !control.held
        {
            let id = format!(
                "issue-identity-hold-{:x}",
                Sha256::digest(serde_json::to_vec(&(
                    &work.order.work_order_id,
                    &terminal.record_id,
                    control.authorization_epoch,
                ))?),
            );
            intervene(service, work, id, IssueInterventionAction::Hold, cancel)?;
        }
        return ensure_recovery_decision(
            service,
            work,
            record,
            terminal,
            cancel,
            now_unix_ms,
            committed,
        );
    }
    if terminal.classification == IssueExecutionTerminalClass::ReworkNeeded {
        // 기존 PR 검증 FSM이 원자 admission으로 보완 task를 계보에 붙인다.
        // 이 조정기는 별도의 구현 task를 만들지 않는다.
        return Ok(());
    }
    if !execution_enabled || !control.allows_automation() || cancel.is_cancelled() {
        return Ok(());
    }
    if record.progress.integration.is_some()
        && terminal.classification == IssueExecutionTerminalClass::QueueRecovery
    {
        return Ok(());
    }
    if !timeout_recovery_observing(service, work)? {
        return Ok(());
    }
    let (item, assessment) = current_assessment(service, &work.order.issue, committed)?;
    let basis = service.approval_basis(&assessment)?;
    let decision = match work.current_authorization_decision_id() {
        Some(id) => service.revoke_on_current_error(
            Some(work),
            service.store.get_issue_decision(&service.workspace, id),
        )?,
        None => None,
    };
    let authorization = match work.current_start_authority() {
        IssueWorkStartAuthority::Policy => Some(StartAuthorization::Policy(
            work.current_authorization_basis(),
        )),
        IssueWorkStartAuthority::Human => decision
            .as_ref()
            .map(|stored| StartAuthorization::Human(&stored.request)),
        IssueWorkStartAuthority::TimeoutDefault => decision
            .as_ref()
            .map(|stored| StartAuthorization::TimeoutDefault(&stored.request)),
        IssueWorkStartAuthority::TimeoutArbiter => decision
            .as_ref()
            .map(|stored| StartAuthorization::TimeoutArbiter(&stored.request)),
    };
    if work.current_authorization_basis() != &basis
        || !authorization.is_some_and(|authorization| {
            matches_approval(&item, &assessment, authorization, &basis)
        })
        || basis.authorization_epoch != control.authorization_epoch
        || service
            .store
            .pending_issue_interventions(&service.workspace)?
            .iter()
            .any(|intent| intent.request.issue == work.order.issue)
    {
        service
            .execution
            .revoke(&service.workspace, &work.order.work_order_id)?;
        return Ok(());
    }
    let request = IssueWorkRecoveryRequest {
        command_id: issue_work_recovery_command_id(&work.order.work_order_id, terminal),
        work_order_id: work.order.work_order_id.clone(),
        terminal: terminal.clone(),
        authorization_epoch: control.authorization_epoch,
        gate_revision: work.permit_revision,
        policy_version: basis.policy_version,
    };
    cancel.commit_if_active(|| {
        if !current_record_matches(service, work, record)?
            || !timeout_recovery_observing(service, work)?
        {
            return Ok(());
        }
        let receipt = service
            .execution
            .recover_execution(&service.workspace, &request)?;
        if receipt.command_id != request.command_id
            || receipt.terminal_record_id != terminal.record_id
        {
            bail!("the validation recovery receipt belongs to another terminal record");
        }
        match receipt.outcome {
            IssueWorkRecoveryOutcome::Registered {
                validation_record_key,
            } => {
                if validation_record_key.trim().is_empty() {
                    bail!("the validation recovery has no successor identity");
                }
            }
            IssueWorkRecoveryOutcome::Blocked { .. } => {}
        }
        Ok(())
    })?;
    Ok(())
}

/// 관측은 Off에서도 보존하지만 자동 마감 승인으로 새 검증을 등록하지 않는다.
/// 관찰 모드 조회 실패도 허가를 닫은 뒤 전파한다. Human/Policy의 기존 복구 의미는 유지한다.
fn timeout_recovery_observing(
    service: &IssueCoordinatorService,
    work: &IssueWorkCheckpoint,
) -> Result<bool> {
    if !matches!(
        work.current_start_authority(),
        IssueWorkStartAuthority::TimeoutDefault | IssueWorkStartAuthority::TimeoutArbiter
    ) {
        return Ok(true);
    }
    let observing = service
        .store
        .get_collection(&service.workspace)
        .map(|collection| {
            collection
                .is_some_and(|collection| collection.config.mode == IssueCollectionMode::Observe)
        });
    if matches!(observing, Ok(true)) {
        return Ok(true);
    }
    if let Err(fence_error) = fence_execution(service, work) {
        return Err(match observing {
            Err(error) => error.context(format!(
                "timeout recovery permits could not be fenced: {fence_error}"
            )),
            Ok(_) => fence_error,
        });
    }
    observing
}

fn ensure_recovery_decision(
    service: &IssueCoordinatorService,
    work: &IssueWorkCheckpoint,
    record: &IssueExecutionRecord,
    terminal: &IssueExecutionTerminalRecord,
    cancel: &IssueCollectionCancellation,
    now_unix_ms: u64,
    committed: &Reporter<'_>,
) -> Result<()> {
    let (_, assessment) = current_assessment(service, &work.order.issue, committed)?;
    let mut basis = IssueDecisionBasis::from_assessment(
        &assessment,
        IssueAutomationGate::Spec,
        Some(work.order.work_order_id.clone()),
    )?;
    basis.authorization_epoch = service
        .store
        .issue_authorization_epoch(&service.workspace, &work.order.issue)?;
    let id = IssueDecisionId::new(format!(
        "issue-recovery-{:x}",
        Sha256::digest(serde_json::to_vec(&(
            &work.order.work_order_id,
            terminal,
            record.progress.attempts_exhausted,
            &basis,
        ))?),
    ))?;
    let option = |id: &str,
                  label: IssueDecisionText,
                  effect: IssueDecisionText|
     -> Result<IssueDecisionOption> {
        Ok(IssueDecisionOption {
            id: id.to_string(),
            label: label.shared()?,
            effect: effect.shared()?,
        })
    };
    let (question, mut options) = if record.progress.attempts_exhausted {
        (
            IssueDecisionText::AttemptsQuestion,
            vec![option(
                "inspect",
                IssueDecisionText::InspectAttempts,
                IssueDecisionText::InspectAttemptsEffect,
            )?],
        )
    } else if terminal.classification == IssueExecutionTerminalClass::PullRequestClosed {
        (
            IssueDecisionText::ClosedPullRequestQuestion,
            vec![
                option(
                    "reopen",
                    IssueDecisionText::ReopenPullRequest,
                    IssueDecisionText::ReopenPullRequestEffect,
                )?,
                option(
                    "new_pull_request",
                    IssueDecisionText::NewPullRequest,
                    IssueDecisionText::NewPullRequestEffect,
                )?,
            ],
        )
    } else if terminal.classification == IssueExecutionTerminalClass::IdentityConflict {
        (
            IssueDecisionText::IdentityQuestion,
            vec![option(
                "inspect",
                IssueDecisionText::InspectIdentity,
                IssueDecisionText::InspectIdentityEffect,
            )?],
        )
    } else {
        (
            IssueDecisionText::ContractQuestion,
            vec![option(
                "inspect",
                IssueDecisionText::InspectContract,
                IssueDecisionText::InspectContractEffect,
            )?],
        )
    };
    options.push(option(
        "wait",
        IssueDecisionText::Wait,
        IssueDecisionText::WaitEffect,
    )?);
    options.push(option(
        "cancel",
        IssueDecisionText::CancelWork,
        IssueDecisionText::CancelWorkEffect,
    )?);
    let definition = IssueDecisionDefinition {
        delivery_review: None,
        subject: IssueDecisionSubject::Issue(work.order.issue.clone()),
        gate: IssueAutomationGate::Spec,
        kind: IssueDecisionKind::FailureRecovery,
        question: question.shared()?,
        options,
        recommended: None,
        basis,
        on_timeout: IssueDecisionTimeout::Wait,
        due_at: None,
        asked_by: "issue-coordinator".into(),
        evidence: vec![format!("terminal:{}", terminal.record_id)],
    };
    let commit = cancel.commit_if_active(|| {
        service
            .decisions
            .ensure_request_at(id, definition, now_unix_ms)
    })?;
    let Some(commit) = commit else {
        return Ok(());
    };
    if commit.changed {
        committed(vec![IssueCoordinatorFact::Decision {
            fact: commit.record.request.fact(),
            revision: commit.catalog_revision,
        }]);
    }
    if commit.record.request.state() == IssueDecisionState::Answered
        && commit.record.request.answer().is_some_and(|answer| {
            answer.by == IssueDecisionAnswerBy::Human && answer.option == "cancel"
        })
        && current_record_matches(service, work, record)?
    {
        let id = format!(
            "issue-recovery-cancel-{:x}",
            Sha256::digest(commit.record.request.id().as_str().as_bytes()),
        );
        intervene(
            service,
            work,
            id,
            IssueInterventionAction::Cancel { confirm: true },
            cancel,
        )?;
    }
    Ok(())
}

fn intervene(
    service: &IssueCoordinatorService,
    work: &IssueWorkCheckpoint,
    command_id: String,
    action: IssueInterventionAction,
    cancel: &IssueCollectionCancellation,
) -> Result<()> {
    let request = IssueInterventionRequest {
        command_id,
        issue: work.order.issue.clone(),
        action,
    };
    if cancel
        .commit_if_active(|| {
            service
                .store
                .begin_issue_intervention(&service.workspace, &request)
        })?
        .is_some()
    {
        super::super::super::issue_intervention::recover_pending_controls(
            &service.workspace,
            service.store.as_ref(),
            service.execution.as_ref(),
        )?;
    }
    Ok(())
}
