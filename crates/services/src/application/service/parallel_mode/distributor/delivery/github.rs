use super::*;
use crate::application::port::outbound::github_automation_port::GithubAutomationCapabilities;
use crate::application::service::parallel_mode::pool::git_command_directory;
use crate::domain::project_context::locked_names::LockedNames;
use crate::domain::project_context::rules::project_at;

const AKRA_GITHUB_PR_MODE_ENV: &str = "AKRA_GITHUB_PR_MODE";
const AKRA_GITHUB_PR_MODE_CONFIG_KEY: &str = "akra.githubPrMode";

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PullRequestDeliveryMode {
    Auto,
    Required,
    Disabled,
}

impl PullRequestDeliveryMode {
    fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Required => "required",
            Self::Disabled => "disabled",
        }
    }
}

/*
distributor delivery의 첫 GitHub 단계는 slot agent branch를 원격에 push하는
것이다. PR 생성과 원격 리뷰 흐름은 push된 branch가 있어야 가능하므로, capability를 먼저
검사하고 queue record를 Pushing으로 저장한 뒤 push를 시도한다.

push 실패나 remote 미준비는 block record로 전환한다. 이때 session detail도 pushing으로
기록해 supervisor가 "현재 통합 큐가 remote push 단계에서 멈췄다"는 사실을 보여 준다.
*/
#[allow(clippy::too_many_arguments)]
pub(super) fn distributor_push_source_branch(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    resolution: &WorkspaceSlotLeaseResolution,
    record: &mut ParallelModeDistributorQueueRecord,
    github_automation: &dyn GithubAutomationPort,
    evidence_gate: &dyn TaskDeliveryEvidenceGatePort,
    automation_permit: Option<&ParallelModeAutomationPermit>,
    claim_permit: &DistributorQueueHeadClaimPermit,
) -> Result<String, String> {
    // capability snapshot을 record에 보관해 blocked supervisor 화면이 "왜 push 불가인지" 즉시 설명하게 한다.
    let repo_root = resolution.context.repo_root.clone();
    let source_branch = record.effective_source_branch();
    let source_commit_sha = record.effective_source_commit_sha();
    let push_remote = record
        .delivery_target
        .as_ref()
        .map(|target| target.push_remote.clone())
        .unwrap_or_else(|| "unknown".to_string());
    let credential_redacted_push_url = record
        .delivery_target
        .as_ref()
        .and_then(|target| target.credential_redacted_push_url.clone())
        .unwrap_or_default();
    claim_permit.renew("source push capability inspection")?;
    let capabilities = github_automation.inspect_capabilities(&repo_root);
    record.github_capabilities = Some(capabilities.clone());
    if !capabilities.push_ready() {
        // push가 준비되지 않은 경우는 일시 장애일 수 있으므로 queue record를 blocked retry 지점으로 남긴다.
        return block_distributor_queue_record(
            planning_authority,
            runtime,
            &resolution.context.repo_root,
            &resolution.context.pool_root,
            Some(&resolution.lease),
            record,
            format!(
                "push capability is unavailable for distributor delivery: {}",
                capabilities.push_remote.summary()
            ),
        );
    }

    record.queue_state = ParallelModeQueueItemState::Pushing;
    record.integration_note = format!(
        "distributor is pushing `{}` to `{}`",
        source_branch, push_remote
    );
    record.updated_at = current_timestamp();
    write_distributor_queue_record(
        planning_authority,
        runtime,
        &resolution.context.repo_root,
        &resolution.context.pool_root,
        record,
    )?;
    // session detail은 queue record보다 operator-facing timeline에 가깝기 때문에 실패해도 delivery를 중단하지 않는다.
    let _ = record_pushing_session_detail(
        planning_authority,
        runtime,
        &resolution.context.repo_root,
        &resolution.context.pool_root,
        &resolution.lease,
        &record.integration_note,
    );

    if let Some(notice) = block_if_automation_epoch_closed(
        planning_authority,
        runtime,
        resolution,
        record,
        automation_permit,
        "source branch push",
    )? {
        return Ok(notice);
    }
    if let Some(notice) = block_if_delivery_target_changed(
        planning_authority,
        runtime,
        resolution,
        record,
        github_automation,
        claim_permit,
        "source branch push",
    )? {
        return Ok(notice);
    }
    if let Some(notice) = block_if_work_link_invalid(
        planning_authority,
        runtime,
        resolution,
        record,
        github_automation,
    )? {
        return Ok(notice);
    }
    claim_permit.renew("exact frozen source push")?;
    if let Some(notice) = block_if_delivery_gates_denied(
        planning_authority,
        runtime,
        evidence_gate,
        resolution,
        record,
        TaskEvidenceDeliveryStage::Push,
        None,
        automation_permit,
        claim_permit,
    )? {
        return Ok(notice);
    }
    if let Err(error) = github_automation.push_frozen_commit_to_delivery_target(
        &repo_root,
        &push_remote,
        &credential_redacted_push_url,
        &source_commit_sha,
        &source_branch,
    ) {
        // 실제 push 실패는 remote/auth/network 상태와 연결되므로 같은 block path로 복구 가능하게 만든다.
        return block_distributor_queue_record(
            planning_authority,
            runtime,
            &resolution.context.repo_root,
            &resolution.context.pool_root,
            Some(&resolution.lease),
            record,
            format!(
                "source branch `{}` could not be pushed to `{}`: {error}",
                source_branch, push_remote
            ),
        );
    }

    record.integration_note = format!(
        "source branch pushed to `{}` and delivery policy is selecting the pull request workflow",
        push_remote
    );
    record.updated_at = current_timestamp();
    write_distributor_queue_record(
        planning_authority,
        runtime,
        &resolution.context.repo_root,
        &resolution.context.pool_root,
        record,
    )?;

    Ok(format!(
        "distributor pushed source branch / agent: {} / branch: {}",
        record.agent_id, source_branch
    ))
}

/*
PR workflow는 push와 독립적인 delivery 선택지다.

`required`는 기존 동작처럼 gh/인증이 없으면 block한다. `auto`는 push가 가능하지만 PR surface만
불가능한 환경에서 direct integration으로 진행하고, `disabled`는 PR 가능 여부와 상관없이 direct
integration을 선택한다. 이 분기를 source branch push 뒤에 두어 "git push는 되지만 PR은 안 되는"
환경을 실제 배포 가능한 상태로 취급한다.
*/
#[allow(clippy::too_many_arguments)]
pub(super) fn distributor_prepare_pull_request_or_skip(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    resolution: &WorkspaceSlotLeaseResolution,
    record: &mut ParallelModeDistributorQueueRecord,
    github_automation: &dyn GithubAutomationPort,
    evidence_gate: &dyn TaskDeliveryEvidenceGatePort,
    automation_permit: Option<&ParallelModeAutomationPermit>,
    claim_permit: &DistributorQueueHeadClaimPermit,
    autonomous_delivery_allowed: &Result<bool, String>,
    project_locks: Option<&dyn ProjectContextStorePort>,
) -> Result<Vec<String>, String> {
    claim_permit.renew("pull request delivery policy inspection")?;
    let repo_root = resolution.context.repo_root.clone();
    let mode = match resolve_pull_request_delivery_mode(runtime, &repo_root) {
        Ok(mode) => mode,
        Err(detail) => {
            return Ok(vec![block_distributor_queue_record(
                planning_authority,
                runtime,
                &resolution.context.repo_root,
                &resolution.context.pool_root,
                Some(&resolution.lease),
                record,
                detail,
            )?]);
        }
    };
    let autonomous_delivery = match autonomous_delivery_allowed {
        Ok(allowed) => *allowed,
        Err(detail) => {
            return Ok(vec![block_distributor_queue_record(
                planning_authority,
                runtime,
                &resolution.context.repo_root,
                &resolution.context.pool_root,
                Some(&resolution.lease),
                record,
                detail.clone(),
            )?]);
        }
    };

    // A per-task review condition narrows the parent process opt-in even on PR fallback paths.
    let integration_permit = match work_order_permit_decision(
        planning_authority,
        &repo_root,
        record,
        PlanningWorkPermitStage::Integrate,
    ) {
        Ok(decision) => decision,
        Err(detail) => {
            return Ok(vec![block_distributor_queue_record(
                planning_authority,
                runtime,
                &resolution.context.repo_root,
                &resolution.context.pool_root,
                Some(&resolution.lease),
                record,
                detail,
            )?]);
        }
    };
    let requires_human_review = integration_permit.requires_human_review();
    let requires_auto_delivery = integration_permit.requires_auto_delivery();
    let requires_provider_link = record
        .link_reference
        .as_ref()
        .is_some_and(|link| link.close_on_merge);
    let autonomous_delivery =
        autonomous_delivery && !requires_human_review && !requires_provider_link;

    if mode == PullRequestDeliveryMode::Disabled {
        if !autonomous_delivery || requires_auto_delivery {
            return Ok(vec![block_distributor_queue_record(
                planning_authority,
                runtime,
                &resolution.context.repo_root,
                &resolution.context.pool_root,
                Some(&resolution.lease),
                record,
                if requires_auto_delivery {
                    "issue Auto integration requires a pull request with current required checks"
                        .to_string()
                } else if requires_provider_link {
                    "close.when: provider_link requires a pull request workflow".to_string()
                } else if requires_human_review {
                    "work-order integration requires human review through a pull request"
                        .to_string()
                } else {
                    "direct integration is disabled unless AKRA_PARALLEL_AUTONOMOUS_DELIVERY=1 is set in the parent process".to_string()
                },
            )?]);
        }
        return Ok(vec![distributor_skip_pull_request_workflow(
            planning_authority,
            runtime,
            resolution,
            record,
            mode,
            "disabled by PR delivery mode".to_string(),
        )?]);
    }

    let capabilities = recorded_or_inspected_capabilities(record, &repo_root, github_automation);
    if !capabilities.pull_request_workflow_ready() {
        return match mode {
            PullRequestDeliveryMode::Auto if autonomous_delivery && !requires_auto_delivery => {
                Ok(vec![distributor_skip_pull_request_workflow(
                    planning_authority,
                    runtime,
                    resolution,
                    record,
                    mode,
                    format!(
                        "unavailable in explicitly enabled autonomous mode: {}",
                        pull_request_workflow_unavailable_summary(&capabilities)
                    ),
                )?])
            }
            PullRequestDeliveryMode::Auto => Ok(vec![block_distributor_queue_record(
                planning_authority,
                runtime,
                &resolution.context.repo_root,
                &resolution.context.pool_root,
                Some(&resolution.lease),
                record,
                format!(
                    "{}; pull request workflow is unavailable: {}",
                    if requires_auto_delivery {
                        "issue Auto integration requires a pull request"
                    } else {
                        "automatic PR fallback requires explicit autonomous delivery opt-in"
                    },
                    pull_request_workflow_unavailable_summary(&capabilities)
                ),
            )?]),
            PullRequestDeliveryMode::Required => Ok(vec![block_distributor_queue_record(
                planning_authority,
                runtime,
                &resolution.context.repo_root,
                &resolution.context.pool_root,
                Some(&resolution.lease),
                record,
                format!(
                    "pull request workflow is required but unavailable: {}",
                    pull_request_workflow_unavailable_summary(&capabilities)
                ),
            )?]),
            PullRequestDeliveryMode::Disabled => {
                unreachable!("disabled mode returns before capability inspection")
            }
        };
    }

    let mut notices = Vec::new();
    notices.push(distributor_ensure_pull_request(
        planning_authority,
        runtime,
        resolution,
        record,
        github_automation,
        evidence_gate,
        automation_permit,
        claim_permit,
        project_locks,
    )?);
    if record.queue_state == ParallelModeQueueItemState::Blocked {
        return Ok(notices);
    }

    notices.push(distributor_check_pull_request_merge_readiness(
        planning_authority,
        runtime,
        resolution,
        record,
        github_automation,
        autonomous_delivery,
        claim_permit,
    )?);
    Ok(notices)
}

/*
source branch가 원격에 올라간 뒤에는 integration branch를 대상으로 하는 PR을
보장한다. GitHub CLI/auth 준비 상태를 별도로 검사하는 이유는 push 가능성과 PR 조작 가능성이
다른 capability이기 때문이다. push는 되었지만 GitHub automation이 없으면 record를 blocked로
남겨, 이후 auth가 복구되었을 때 retryable block으로 다시 queue에 올릴 수 있다.

ensure_pull_request는 새 PR을 만들 수도 있고 기존 PR을 재사용할 수도 있다. 성공하면
PR 번호와 URL을 queue record에 저장해 이후 readiness 검사와 closing 단계가 같은 PR을 추적한다.
*/
#[allow(clippy::too_many_arguments)]
pub(super) fn distributor_ensure_pull_request(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    resolution: &WorkspaceSlotLeaseResolution,
    record: &mut ParallelModeDistributorQueueRecord,
    github_automation: &dyn GithubAutomationPort,
    evidence_gate: &dyn TaskDeliveryEvidenceGatePort,
    automation_permit: Option<&ParallelModeAutomationPermit>,
    claim_permit: &DistributorQueueHeadClaimPermit,
    project_locks: Option<&dyn ProjectContextStorePort>,
) -> Result<String, String> {
    // PR 조작은 push와 다른 capability지만, 직전 push 단계에서 갱신한 snapshot이 있으면 재사용한다.
    let repo_root = resolution.context.repo_root.clone();
    let capabilities = recorded_or_inspected_capabilities(record, &repo_root, github_automation);
    if !capabilities.pull_request_workflow_ready() {
        // binary 부재와 auth 부재 중 더 직접적인 원인을 골라 block note를 짧고 실행 가능하게 만든다.
        return block_distributor_queue_record(
            planning_authority,
            runtime,
            &resolution.context.repo_root,
            &resolution.context.pool_root,
            Some(&resolution.lease),
            record,
            format!(
                "source branch was pushed but pull request workflow is unavailable: {}",
                pull_request_workflow_unavailable_summary(&capabilities)
            ),
        );
    }

    record.queue_state = ParallelModeQueueItemState::PrPending;
    record.integration_note =
        "source branch pushed and pull request ensure is in progress".to_string();
    record.updated_at = current_timestamp();
    write_distributor_queue_record(
        planning_authority,
        runtime,
        &resolution.context.repo_root,
        &resolution.context.pool_root,
        record,
    )?;
    // PR pending detail은 "remote branch는 있음, GitHub PR 표면을 만드는 중"인 중간 상태를 노출한다.
    let _ = record_pr_pending_session_detail(
        planning_authority,
        runtime,
        &resolution.context.repo_root,
        &resolution.context.pool_root,
        &resolution.lease,
        &record.integration_note,
    );

    let integration_branch = record
        .delivery_target
        .as_ref()
        .map(|target| target.integration_branch.clone())
        .unwrap_or_else(|| "unknown".to_string());
    let push_remote = record
        .delivery_target
        .as_ref()
        .map(|target| target.push_remote.clone())
        .unwrap_or_else(|| "unknown".to_string());
    let credential_redacted_push_url = record
        .delivery_target
        .as_ref()
        .and_then(|target| target.credential_redacted_push_url.clone())
        .unwrap_or_default();
    if let Some(notice) = block_if_automation_epoch_closed(
        planning_authority,
        runtime,
        resolution,
        record,
        automation_permit,
        "pull request ensure",
    )? {
        return Ok(notice);
    }
    if let Some(notice) = block_if_delivery_target_changed(
        planning_authority,
        runtime,
        resolution,
        record,
        github_automation,
        claim_permit,
        "pull request ensure",
    )? {
        return Ok(notice);
    }
    if let Some(notice) = block_if_work_link_invalid(
        planning_authority,
        runtime,
        resolution,
        record,
        github_automation,
    )? {
        return Ok(notice);
    }
    // ensure는 열린 PR만 찾는다. 사람이 닫은 PR을 새 PR로 바꾸지 않도록 기록된 PR을 먼저 확인한다.
    if let Some(pr_number) = record.pull_request_number {
        claim_permit.renew("recorded pull request inspection")?;
        let detail = match github_automation.inspect_pull_request_for_delivery_target(
            &repo_root,
            &push_remote,
            &credential_redacted_push_url,
            pr_number,
        ) {
            Ok(pull_request) if pull_request.state.eq_ignore_ascii_case("open") => None,
            Ok(pull_request) => Some(format!(
                "pull request #{pr_number} is not open (`{}`)",
                pull_request.state
            )),
            Err(error) => Some(format!(
                "pull request #{pr_number} could not be inspected: {error}"
            )),
        };
        if let Some(detail) = detail {
            return block_distributor_queue_record(
                planning_authority,
                runtime,
                &resolution.context.repo_root,
                &resolution.context.pool_root,
                Some(&resolution.lease),
                record,
                detail,
            );
        }
    }
    claim_permit.renew("pull request ensure")?;
    if let Some(notice) = block_if_delivery_gates_denied(
        planning_authority,
        runtime,
        evidence_gate,
        resolution,
        record,
        TaskEvidenceDeliveryStage::PullRequest,
        None,
        automation_permit,
        claim_permit,
    )? {
        return Ok(notice);
    }
    // 장부의 경로에는 Windows 의 앞부분 (`\\?\`) 이 없다.
    let shown = git_command_directory(&resolution.context.canonical_repo_root)
        .map_err(anyhow::Error::msg)
        .and_then(|own_root| without_locked_names(record, project_locks, &own_root));
    let pull_request = match shown.and_then(|shown| {
        github_automation.ensure_pull_request_for_delivery_target(
            &repo_root,
            &push_remote,
            &credential_redacted_push_url,
            &integration_branch,
            &record.branch_name,
            &build_distributor_pull_request_title(&shown),
            &build_distributor_pull_request_body(&shown),
        )
    }) {
        Ok(pull_request) => pull_request,
        Err(error) => {
            return block_distributor_queue_record(
                planning_authority,
                runtime,
                &resolution.context.repo_root,
                &resolution.context.pool_root,
                Some(&resolution.lease),
                record,
                format!(
                    "pull request ensure failed for `{}`: {error}",
                    record.branch_name
                ),
            );
        }
    };

    record.pull_request_number = Some(pull_request.number);
    record.pull_request_url = Some(pull_request.url.clone());
    record.integration_note = format!(
        "pull request #{} is open for `{}`",
        pull_request.number, record.branch_name
    );
    record.updated_at = current_timestamp();
    write_distributor_queue_record(
        planning_authority,
        runtime,
        &resolution.context.repo_root,
        &resolution.context.pool_root,
        record,
    )?;
    super::super::super::pr_validation::register_distributor_pr_validation_with_ports(
        planning_authority,
        runtime,
        &resolution.context.repo_root,
        &resolution.context.pool_root,
        record,
    )?;

    Ok(format!(
        "distributor ensured pull request / agent: {} / pr: #{}",
        record.agent_id, pull_request.number
    ))
}

/*
PR readiness 검사는 cherry-pick 전에 사람이 볼 수 있는 GitHub 상태가 기대와
맞는지 확인하는 gate이다. PR이 열려 있어야 하고, draft가 아니어야 하며, base branch가
integration branch이고 head branch가 queue record의 source branch와 같아야 한다.

이 검사는 GitHub의 실제 merge 버튼을 누르기 위한 준비가 아니라, distributor가 로컬에서
integration branch에 반영하기 전에 remote 협업 표면이 drift하지 않았는지 검증하는 단계이다.
*/
pub(super) fn distributor_check_pull_request_merge_readiness(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    resolution: &WorkspaceSlotLeaseResolution,
    record: &mut ParallelModeDistributorQueueRecord,
    github_automation: &dyn GithubAutomationPort,
    autonomous_delivery: bool,
    claim_permit: &DistributorQueueHeadClaimPermit,
) -> Result<String, String> {
    let Some(pr_number) = record.pull_request_number else {
        // PR 번호가 없다면 이전 ensure 단계의 durable write가 깨진 것이므로 operator recovery로 넘긴다.
        return block_distributor_queue_record(
            planning_authority,
            runtime,
            &resolution.context.repo_root,
            &resolution.context.pool_root,
            Some(&resolution.lease),
            record,
            "pull request metadata is missing after PR ensure".to_string(),
        );
    };

    record.queue_state = ParallelModeQueueItemState::MergePending;
    record.integration_note =
        format!("pull request #{pr_number} is open and merge readiness is being checked");
    record.updated_at = current_timestamp();
    write_distributor_queue_record(
        planning_authority,
        runtime,
        &resolution.context.repo_root,
        &resolution.context.pool_root,
        record,
    )?;
    // merge pending detail은 이후 local integration/cherry-pick 단계로 넘어가기 전의 원격 검증 상태이다.
    let _ = record_merge_pending_session_detail(
        planning_authority,
        runtime,
        &resolution.context.repo_root,
        &resolution.context.pool_root,
        &resolution.lease,
        &record.integration_note,
    );

    let repo_root = resolution.context.repo_root.clone();
    let push_remote = record
        .delivery_target
        .as_ref()
        .map(|target| target.push_remote.clone())
        .unwrap_or_else(|| "unknown".to_string());
    let credential_redacted_push_url = record
        .delivery_target
        .as_ref()
        .and_then(|target| target.credential_redacted_push_url.clone())
        .unwrap_or_default();
    // readiness는 queue record의 저장 값이 아니라 GitHub 현재 상태를 다시 읽어 drift를 잡는다.
    claim_permit.renew("pull request readiness inspection")?;
    let pull_request = match github_automation.inspect_pull_request_for_delivery_target(
        &repo_root,
        &push_remote,
        &credential_redacted_push_url,
        pr_number,
    ) {
        Ok(pull_request) => pull_request,
        Err(error) => {
            return block_distributor_queue_record(
                planning_authority,
                runtime,
                &resolution.context.repo_root,
                &resolution.context.pool_root,
                Some(&resolution.lease),
                record,
                format!("pull request #{pr_number} could not be inspected: {error}"),
            );
        }
    };

    let integration_branch = record
        .delivery_target
        .as_ref()
        .map(|target| target.integration_branch.clone())
        .unwrap_or_else(|| "unknown".to_string());
    record.pull_request_url = Some(pull_request.url.clone());
    let requires_human_review = match work_order_delivery_gate(
        planning_authority,
        &resolution.context.repo_root,
        record,
        PlanningWorkPermitStage::Integrate,
    ) {
        Ok(permit) => permit.requires_human_review(),
        Err(detail) => {
            return block_distributor_queue_record(
                planning_authority,
                runtime,
                &resolution.context.repo_root,
                &resolution.context.pool_root,
                Some(&resolution.lease),
                record,
                detail,
            );
        }
    };
    let autonomous_delivery = autonomous_delivery && !requires_human_review;
    if let Some(detail) = pull_request_readiness_error(
        &pull_request,
        record,
        &integration_branch,
        autonomous_delivery,
    ) {
        return block_distributor_queue_record(
            planning_authority,
            runtime,
            &resolution.context.repo_root,
            &resolution.context.pool_root,
            Some(&resolution.lease),
            record,
            detail,
        );
    }

    record.integration_note = format!(
        "pull request #{} is open and ready for integration into `{}`",
        pull_request.number, integration_branch
    );
    record.updated_at = current_timestamp();
    write_distributor_queue_record(
        planning_authority,
        runtime,
        &resolution.context.repo_root,
        &resolution.context.pool_root,
        record,
    )?;

    Ok(format!(
        "distributor verified pull request readiness / agent: {} / pr: #{}",
        record.agent_id, pull_request.number
    ))
}

pub(super) enum IntegrationPushReadiness {
    Ready { requires_human_review: bool },
    Blocked(String),
}

pub(super) fn distributor_recheck_pull_request_before_integration_push(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    resolution: &WorkspaceSlotLeaseResolution,
    record: &mut ParallelModeDistributorQueueRecord,
    github_automation: &dyn GithubAutomationPort,
    claim_permit: &DistributorQueueHeadClaimPermit,
    autonomous_delivery_allowed: &Result<bool, String>,
) -> Result<IntegrationPushReadiness, String> {
    // Direct integration has no PR reinspection, but still requires a current task permit.
    let Some(pr_number) = record.pull_request_number else {
        if let Some(notice) = block_if_delivery_target_changed(
            planning_authority,
            runtime,
            resolution,
            record,
            github_automation,
            claim_permit,
            "final integration push target verification",
        )? {
            return Ok(IntegrationPushReadiness::Blocked(notice));
        }
        let detail = match work_order_delivery_gate(
            planning_authority,
            &resolution.context.repo_root,
            record,
            PlanningWorkPermitStage::Integrate,
        ) {
            Ok(permit) if !permit.requires_human_review() => {
                return Ok(IntegrationPushReadiness::Ready {
                    requires_human_review: false,
                });
            }
            Ok(_) => {
                "work-order integration requires human review through a pull request".to_string()
            }
            Err(detail) => detail,
        };
        return block_distributor_queue_record(
            planning_authority,
            runtime,
            &resolution.context.repo_root,
            &resolution.context.pool_root,
            Some(&resolution.lease),
            record,
            detail,
        )
        .map(IntegrationPushReadiness::Blocked);
    };
    claim_permit.renew("pre-push autonomous delivery policy inspection")?;
    let target = record
        .delivery_target
        .as_ref()
        .expect("validated delivery target must be present")
        .clone();
    let autonomous_delivery = match autonomous_delivery_allowed {
        Ok(allowed) => *allowed,
        Err(detail) => {
            return block_distributor_queue_record(
                planning_authority,
                runtime,
                &resolution.context.repo_root,
                &resolution.context.pool_root,
                Some(&resolution.lease),
                record,
                detail.clone(),
            )
            .map(IntegrationPushReadiness::Blocked);
        }
    };

    claim_permit.renew("pre-push pull request readiness reinspection")?;
    let credential_redacted_push_url = target
        .credential_redacted_push_url
        .as_deref()
        .expect("validated delivery target must contain a credential-redacted push URL");
    let pull_request = match github_automation.inspect_pull_request_for_delivery_target(
        &resolution.context.repo_root,
        &target.push_remote,
        credential_redacted_push_url,
        pr_number,
    ) {
        Ok(pull_request) => pull_request,
        Err(error) => {
            return block_distributor_queue_record(
                planning_authority,
                runtime,
                &resolution.context.repo_root,
                &resolution.context.pool_root,
                Some(&resolution.lease),
                record,
                format!(
                    "pull request #{pr_number} could not be reinspected immediately before integration push: {error}"
                ),
            )
            .map(IntegrationPushReadiness::Blocked);
        }
    };
    record.pull_request_url = Some(pull_request.url.clone());
    // PR 조회 사이에 visibility/원격이 변했는지 확인한 뒤, 마지막 현재 허가를 읽는다.
    // 이 허가의 사람 리뷰 조건은 방금 읽은 PR 사실에 적용한다.
    if let Some(notice) = block_if_delivery_target_changed(
        planning_authority,
        runtime,
        resolution,
        record,
        github_automation,
        claim_permit,
        "final integration push target verification",
    )? {
        return Ok(IntegrationPushReadiness::Blocked(notice));
    }
    let requires_human_review = match work_order_delivery_gate(
        planning_authority,
        &resolution.context.repo_root,
        record,
        PlanningWorkPermitStage::Integrate,
    ) {
        Ok(permit) => permit.requires_human_review(),
        Err(detail) => {
            return block_distributor_queue_record(
                planning_authority,
                runtime,
                &resolution.context.repo_root,
                &resolution.context.pool_root,
                Some(&resolution.lease),
                record,
                detail,
            )
            .map(IntegrationPushReadiness::Blocked);
        }
    };
    let autonomous_delivery = autonomous_delivery && !requires_human_review;
    if let Some(detail) = pull_request_readiness_error(
        &pull_request,
        record,
        &target.integration_branch,
        autonomous_delivery,
    ) {
        return block_distributor_queue_record(
            planning_authority,
            runtime,
            &resolution.context.repo_root,
            &resolution.context.pool_root,
            Some(&resolution.lease),
            record,
            format!("pre-push pull request gate changed: {detail}"),
        )
        .map(IntegrationPushReadiness::Blocked);
    }
    Ok(IntegrationPushReadiness::Ready {
        requires_human_review,
    })
}

fn pull_request_readiness_error(
    pull_request: &GithubAutomationPullRequest,
    record: &ParallelModeDistributorQueueRecord,
    integration_branch: &str,
    autonomous_delivery: bool,
) -> Option<String> {
    if !pull_request.state.eq_ignore_ascii_case("open") {
        return Some(format!(
            "pull request #{} is not open (`{}`)",
            pull_request.number, pull_request.state
        ));
    }
    if pull_request.is_draft {
        return Some(format!(
            "pull request #{} is still a draft",
            pull_request.number
        ));
    }
    if pull_request.base_branch != integration_branch {
        return Some(format!(
            "pull request #{} targets `{}` instead of `{}`",
            pull_request.number, pull_request.base_branch, integration_branch
        ));
    }
    let source_branch = record.effective_source_branch();
    if pull_request.head_branch != source_branch {
        return Some(format!(
            "pull request #{} head drifted from `{}` to `{}`",
            pull_request.number, source_branch, pull_request.head_branch
        ));
    }
    let source_commit_sha = record.effective_source_commit_sha();
    if pull_request.head_commit_sha.as_deref() != Some(source_commit_sha.as_str()) {
        return Some(format!(
            "pull request #{} head commit does not match frozen source commit `{}`",
            pull_request.number,
            short_sha(&source_commit_sha)
        ));
    }
    if !autonomous_delivery && pull_request.review_decision.as_deref() != Some("APPROVED") {
        return Some(format!(
            "pull request #{} has not received an explicit APPROVED review decision",
            pull_request.number
        ));
    }
    if !autonomous_delivery
        && !pull_request
            .approved_review_commit_shas
            .iter()
            .any(|approved_sha| approved_sha == &source_commit_sha)
    {
        return Some(format!(
            "pull request #{} has no APPROVED review bound to frozen source commit `{}`",
            pull_request.number,
            short_sha(&source_commit_sha)
        ));
    }
    // Every autonomous integration path requires explicit provider mergeability and
    // passing required checks; this is also the pre-push gate for the legacy fallback.
    if pull_request.merge_state_status.as_deref() != Some("CLEAN") {
        return Some(format!(
            "pull request #{} merge state is not explicitly CLEAN",
            pull_request.number
        ));
    }
    if pull_request.required_checks_passed != Some(true) {
        return Some(format!(
            "pull request #{} required checks are failing or unknown",
            pull_request.number
        ));
    }
    None
}

/// GitHub 는 이 PC 의 밖이다. 배정한 뒤에 잠근 이름도 나가지 않게, PR 을 여는 바로 앞에서 잠금을 읽는다 (#4740). 이 저장소의
/// 이름은 가리지 않는다. 브랜치, 작업 id, 이슈의 주소는 찾아가는 자리이므로 그대로 둔다.
fn without_locked_names(
    record: &ParallelModeDistributorQueueRecord,
    project_locks: Option<&dyn ProjectContextStorePort>,
    own_root: &str,
) -> anyhow::Result<ParallelModeDistributorQueueRecord> {
    let mut shown = record.clone();
    let Some(locks) = project_locks else {
        return Ok(shown);
    };
    let projects = locks
        .projects()
        .map_err(|error| anyhow::anyhow!("the project locks are unavailable: {error}"))?;
    let own = project_at(&projects, &[own_root]).map(|project| project.id.as_str());
    let names = LockedNames::new(&projects, own, &[]);
    for text in [
        &mut shown.task_title,
        &mut shown.validation_summary,
        &mut shown.authority_refresh_outcome,
    ] {
        *text = names.mask(text);
    }
    Ok(shown)
}

/*
PR 제목은 distributor가 만든 자동 PR임을 짧게 드러내고 task title을 중심에 둔다.
queue record의 task_id보다 title을 쓰는 이유는 GitHub PR 목록에서 사람이 어떤 작업 결과인지
빠르게 구분해야 하기 때문이다.
*/
fn build_distributor_pull_request_title(record: &ParallelModeDistributorQueueRecord) -> String {
    match record.link_reference.as_ref().and_then(|link| {
        link.jira_issue_key()
            .or_else(|| link.linear_issue_identifier())
    }) {
        Some(key) => format!("[{key}] supersession: {}", record.task_title.trim()),
        None => format!("supersession: {}", record.task_title.trim()),
    }
}

/*
PR body에는 distributor가 나중에 복구하거나 사람이 확인할 수 있는 provenance를
넣는다. agent, task id, branch, commit, validation, official refresh 결과를 남기면
queue record 없이 GitHub 화면만 봐도 이 PR이 어떤 slot 결과를 대변하는지 추적할 수 있다.
*/
fn build_distributor_pull_request_body(record: &ParallelModeDistributorQueueRecord) -> String {
    let body = format!(
        "Automated distributor delivery for a supersession result.\n\n- Agent: {}\n- Task ID: {}\n- Branch: `{}`\n- Commit: `{}`\n- Validation: {}\n- Official refresh: {}",
        record.agent_id,
        record.task_id,
        record.effective_source_branch(),
        record.effective_source_commit_sha(),
        record.validation_summary.trim(),
        record.authority_refresh_outcome.trim()
    );
    append_work_link_reference(body, record.link_reference.as_ref())
}

fn append_work_link_reference(
    mut body: String,
    reference: Option<&crate::application::port::outbound::planning_work_order_repository_port::PlanningWorkLinkReference>,
) -> String {
    if let Some(reference) = reference {
        body.push_str("\n\nIssue: ");
        body.push_str(&reference.url);
        if reference.close_on_merge {
            body.push_str("\n\nCloses ");
            body.push_str(&reference.url);
        }
    }
    body
}

fn block_if_work_link_invalid(
    authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    resolution: &WorkspaceSlotLeaseResolution,
    record: &mut ParallelModeDistributorQueueRecord,
    github: &dyn GithubAutomationPort,
) -> Result<Option<String>, String> {
    let check = (|| {
        let current = authority
            .work_order_link_reference_for_task(&resolution.context.repo_root, &record.task_id)
            .map_err(|_| "work-order publication reference is unavailable".to_string())?;
        if current != record.link_reference {
            return Err(
                "work-order publication reference differs from the frozen queue".to_string(),
            );
        }
        if let Some(reference) = &record.link_reference {
            let target = record.delivery_target.as_ref().ok_or_else(|| {
                "work-order publication has no frozen delivery target".to_string()
            })?;
            crate::application::service::parallel_mode::work_link::validate_delivery_target(
                github,
                &resolution.context.repo_root,
                target,
                reference,
            )?;
        }
        Ok(())
    })();
    match check {
        Ok(()) => Ok(None),
        Err(detail) => block_distributor_queue_record(
            authority,
            runtime,
            &resolution.context.repo_root,
            &resolution.context.pool_root,
            Some(&resolution.lease),
            record,
            detail,
        )
        .map(Some),
    }
}

fn resolve_pull_request_delivery_mode(
    runtime: &dyn ParallelModeRuntimePort,
    repo_root: &str,
) -> Result<PullRequestDeliveryMode, String> {
    if let Some(config) =
        crate::configuration::current_process_config_for_workspace(std::path::Path::new(repo_root))
            .map_err(|error| {
                format!(
                    "failed to resolve configuration for target workspace `{repo_root}`: {error:#}"
                )
            })?
    {
        return parse_pull_request_delivery_mode(&config.config.github.pull_request_mode)
            .ok_or_else(|| "resolved github.pull_request_mode is invalid".to_string());
    }
    if let Some(value) = runtime.environment_variable(AKRA_GITHUB_PR_MODE_ENV)? {
        return parse_pull_request_delivery_mode(&value).ok_or_else(|| {
            format!("{AKRA_GITHUB_PR_MODE_ENV} is invalid; expected required, auto, or disabled")
        });
    }

    let config_value = runtime.run_command(
        "git",
        &[
            "-C",
            repo_root,
            "config",
            "--get",
            AKRA_GITHUB_PR_MODE_CONFIG_KEY,
        ],
        None,
    );
    match config_value {
        Some(value) => parse_pull_request_delivery_mode(&value).ok_or_else(|| {
            format!(
                "{AKRA_GITHUB_PR_MODE_CONFIG_KEY} is invalid; expected required, auto, or disabled"
            )
        }),
        None => Ok(PullRequestDeliveryMode::Required),
    }
}

fn parse_pull_request_delivery_mode(value: &str) -> Option<PullRequestDeliveryMode> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(PullRequestDeliveryMode::Auto),
        "required" | "require" => Some(PullRequestDeliveryMode::Required),
        "disabled" | "disable" | "off" | "false" | "none" => {
            Some(PullRequestDeliveryMode::Disabled)
        }
        _ => None,
    }
}

fn pull_request_workflow_unavailable_summary(
    capabilities: &GithubAutomationCapabilities,
) -> String {
    if capabilities.gh_binary.state
        != crate::domain::parallel_mode::ParallelModeCapabilityState::Ready
    {
        capabilities.gh_binary.summary()
    } else {
        capabilities.gh_auth.summary()
    }
}

fn recorded_or_inspected_capabilities(
    record: &mut ParallelModeDistributorQueueRecord,
    repo_root: &str,
    github_automation: &dyn GithubAutomationPort,
) -> GithubAutomationCapabilities {
    if let Some(capabilities) = record.github_capabilities.clone() {
        capabilities
    } else {
        let capabilities = github_automation.inspect_capabilities(repo_root);
        record.github_capabilities = Some(capabilities.clone());
        capabilities
    }
}

fn distributor_skip_pull_request_workflow(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    resolution: &WorkspaceSlotLeaseResolution,
    record: &mut ParallelModeDistributorQueueRecord,
    mode: PullRequestDeliveryMode,
    reason: String,
) -> Result<String, String> {
    record.queue_state = ParallelModeQueueItemState::MergePending;
    record.integration_note = format!(
        "pull request workflow skipped ({reason}); queued branch will be integrated directly into `{}`",
        record
            .delivery_target
            .as_ref()
            .map(|target| target.integration_branch.as_str())
            .unwrap_or("unknown")
    );
    record.updated_at = current_timestamp();
    write_distributor_queue_record(
        planning_authority,
        runtime,
        &resolution.context.repo_root,
        &resolution.context.pool_root,
        record,
    )?;
    let _ = record_merge_pending_session_detail(
        planning_authority,
        runtime,
        &resolution.context.repo_root,
        &resolution.context.pool_root,
        &resolution.lease,
        &record.integration_note,
    );

    Ok(format!(
        "distributor skipped pull request workflow / mode: {} / agent: {} / branch: {}",
        mode.label(),
        record.agent_id,
        record.branch_name
    ))
}
