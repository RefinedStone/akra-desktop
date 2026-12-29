//! 저장소 kernel 이 Akra 의 일 조각을 받고, 그것이 어떻게 되었는지 답한다 (plan 65 C5, #4450).
//! 받은 일은 보통의 병렬 작업이다. 시도 id 가 work order id 라서 두 번 받아도 작업은 하나이다.
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use chrono::Utc;

use crate::application::port::inbound::stored_command_port::StoredCommandRejection;
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::port::outbound::planning_work_order_repository_port::PlanningWorkOrderRepositoryPort;
use crate::application::service::planning::task_mutation::PlanningTaskCreateInput;
use crate::application::service::planning::{PlanningWorkOrderRequest, PlanningWorkOrderService};
use crate::domain::handed_work::{
    HANDED_WORK_ORIGIN, HandedWork, HandedWorkDelivery, HandedWorkRecords, HandedWorkRequest,
    HandedWorkState,
};
use crate::domain::kernel_spec::ReasonCode;
use crate::domain::parallel_mode::{
    ParallelModeAutomationTrigger, ParallelModeDispatchCommandSnapshot,
};
use crate::domain::planning::PriorityQueueService;

pub struct HandedWorkService {
    repository: Arc<dyn PlanningWorkOrderRepositoryPort>,
    authority: Arc<dyn PlanningAuthorityPort>,
    runtime: Arc<dyn ParallelModeRuntimePort>,
    work_orders: PlanningWorkOrderService,
}

impl HandedWorkService {
    pub fn new(
        repository: Arc<dyn PlanningWorkOrderRepositoryPort>,
        authority: Arc<dyn PlanningAuthorityPort>,
        runtime: Arc<dyn ParallelModeRuntimePort>,
    ) -> Self {
        Self {
            work_orders: PlanningWorkOrderService::new(repository.clone(), PriorityQueueService),
            repository,
            authority,
            runtime,
        }
    }

    /// 이미 받은 시도이면 처음 받은 그대로 두고 그 작업의 id 를 돌려준다. 그 뒤에 바뀐 설정으로 거절하지 않는다.
    pub fn hand_over(&self, workspace: &str, request: &HandedWorkRequest) -> Result<String> {
        if self
            .work_orders
            .load_work_order(workspace, &request.attempt_id)?
            .is_none()
        {
            self.require_base_branch(workspace, &request.terms.base_branch)?;
            self.repository.store_handed_work_terms(
                workspace,
                &request.attempt_id,
                &request.terms,
            )?;
        }
        let admission = self
            .work_orders
            .register_work_order(PlanningWorkOrderRequest {
                workspace_directory: workspace.to_owned(),
                work_order_id: request.attempt_id.clone(),
                origin: HANDED_WORK_ORIGIN.to_owned(),
                link_reference: None,
                input: PlanningTaskCreateInput {
                    direction_id: None,
                    direction_relation_note: None,
                    title: request.title.clone(),
                    description: Some(request.task.clone()),
                    acceptance: None,
                    status: None,
                    base_priority: None,
                    dynamic_priority_delta: None,
                    priority_reason: None,
                    depends_on: Vec::new(),
                    blocked_by: Vec::new(),
                },
            })?;
        self.wake_pool(workspace, &request.attempt_id)?;
        Ok(admission.task_id)
    }

    /// 읽지 못하면 오류이다. 모르는 것을 `NotKnown` 이나 `Waiting` 으로 답하지 않는다.
    pub fn look(&self, workspace: &str, attempt_id: &str) -> Result<HandedWorkState> {
        let Some(order) = self.work_orders.load_work_order(workspace, attempt_id)? else {
            return Ok(HandedWorkState::NotKnown);
        };
        order.ensure_origin(HANDED_WORK_ORIGIN)?;
        let task_id = order.initial_task_id()?;
        let read = || {
            self.authority
                .handed_work_for_task(workspace, task_id)?
                .context("handed work terms are unavailable")
        };
        let mut work = read()?;
        // 정해진 끝과 배달의 줄을 따로 읽는다. 그사이에 끝이 정해졌으면 옛 줄로 답하지 않고 다시 읽는다.
        loop {
            let state = self.state_now(workspace, task_id, &work)?;
            let latest = read()?;
            if latest == work {
                return Ok(state);
            }
            work = latest;
        }
    }

    fn state_now(
        &self,
        workspace: &str,
        task_id: &str,
        work: &HandedWork,
    ) -> Result<HandedWorkState> {
        let task = self
            .repository
            .load_task_authority_snapshot(workspace)?
            .context("planning task authority is unavailable")?
            .task_authority
            .tasks
            .into_iter()
            .find(|task| task.id == task_id)
            .map(|task| task.status);
        let runtime = self.authority.load_runtime_projections(workspace)?;
        Ok(HandedWorkState::from_records(HandedWorkRecords {
            work,
            task,
            leased: runtime
                .slot_leases
                .values()
                .any(|lease| lease.task_id == task_id),
            session: runtime
                .session_details
                .iter()
                .filter(|session| session.task_id == task_id)
                .max_by(|left, right| left.lease_started_at.cmp(&right.lease_started_at)),
            delivery: runtime
                .distributor_queue_records
                .iter()
                .rfind(|record| record.task_id == task_id)
                .map(|record| HandedWorkDelivery {
                    state: record.queue_state,
                    waits: record.evidence_wait.is_some() || record.retry_not_before.is_some(),
                }),
        }))
    }

    /// kernel 의 통합 브랜치는 저장소에 하나이다. 다른 브랜치로 여는 PR 은 만들 수 없으므로 받지 않는다.
    fn require_base_branch(&self, workspace: &str, requested: &str) -> Result<()> {
        let current = match self.runtime.integration_branch_for_workspace(workspace) {
            Ok(branch) => branch,
            Err(error) => bail!("the integration branch is unavailable: {error}"),
        };
        if current == requested {
            return Ok(());
        }
        Err(StoredCommandRejection {
            reason: ReasonCode::BaseBranchMismatch,
            message: format!(
                "the kernel of this repository opens pull requests to `{current}`, not to `{requested}`"
            ),
            planning_revision: None,
        }
        .into())
    }

    /// 풀은 저장된 배정 명령이 있어야 깬다 (#3506). 두 번 깨워도 작업은 하나이다.
    fn wake_pool(&self, workspace: &str, attempt_id: &str) -> Result<()> {
        let now = Utc::now();
        self.authority.enqueue_runtime_dispatch_command(
            workspace,
            &ParallelModeDispatchCommandSnapshot::dispatch_ready_queue(
                ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
                Some(format!(
                    "{HANDED_WORK_ORIGIN}-{attempt_id}-{}",
                    now.timestamp_nanos_opt().unwrap_or_default()
                )),
                None,
                now.to_rfc3339(),
            ),
        )?;
        Ok(())
    }
}
