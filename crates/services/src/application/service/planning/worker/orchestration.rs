use std::collections::HashSet;
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
#[path = "orchestration/logging.rs"]
mod logging;
mod prompts;
use self::logging::{operation_label, orchestration_event_detail};
use self::prompts::{
    build_planning_official_completion_prompt, build_planning_queue_idle_derive_prompt,
    build_planning_queue_refresh_prompt,
};
use crate::application::port::outbound::planning_authority_port::{
    PlanningAuthorityOfficialRefreshClaimStatus, PlanningAuthorityPort,
};
use crate::application::port::outbound::planning_task_repository_port::{
    PlanningDirectionAuthoritySnapshot, PlanningTaskAuthoritySnapshot, PlanningTaskRepositoryPort,
    load_consistent_planning_authority_snapshots,
};

use crate::application::port::outbound::planning_worker_port::{
    PlanningWorkerOperation, PlanningWorkerPort, PlanningWorkerRequest, PlanningWorkerResponse,
};
use crate::application::service::planning::repair::reconciliation::{
    PlanningReconciliationResult, PlanningRepairPromptHandoff, PlanningRepairRequest,
    PlanningRepairRetryReason, build_planning_repair_prompt,
};
use crate::application::service::planning::runtime::facade::{
    PlanningRuntimeFacadeService, PlanningTaskHandoff,
};
use crate::application::service::planning::runtime::prompt::PlanningRuntimeProjection;
use crate::application::service::planning::shared::handed_work::remove_handed_work;
use crate::application::service::planning::shared::prompt_sections::PlanningWorkerAuthorityPromptContext;
use crate::application::service::planning::task_mutation::{
    MAX_REVISION_CONFLICT_RETRIES, PlanningTaskCommandExtraction, PlanningTaskCreateInput,
    PlanningTaskMutationCommand, PlanningTaskMutationRequest, PlanningTaskMutationService,
    PlanningTaskMutationSource, PlanningTaskUpdateInput, extract_planning_task_commands,
};
use crate::diagnostics::event_log;
use crate::domain::planning::{
    OriginSessionKind, PlanningMutationRefusal, PlanningOfficialCompletionRefreshContract,
    PostTurnContinuationPermit, PriorityQueueTask, TaskMutationProvenance, TaskStatus,
};
use anyhow::Result;
use serde_json::json;

/*
 * worker orchestration은 free-form worker planning output과 accepted planning authority 사이의 bridge다.
 * DB authority context를 넣어 prompt를 만들고, planning worker를 실행한 뒤, structured task command만
 * repository mutation으로 바꾼다. 마지막으로 runtime facade가 protected file과 queue projection side effect를
 * reconcile하게 하여 worker 출력이 곧바로 authority 전체를 덮어쓰지 못하게 한다.
 */
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanningQueueRefreshRequest<'a> {
    // completed turn id는 hidden worker mutation을 유발한 visible turn을 provenance로 남길 때 쓴다.
    pub workspace_directory: &'a str,
    pub parent_thread_id: Option<&'a str>,
    pub completed_turn_id: &'a str,
    pub latest_user_message: Option<&'a str>,
    pub latest_main_reply: &'a str,
    pub previous_handoff_task: Option<&'a PlanningTaskHandoff>,
    pub mode: PlanningQueueRefreshMode<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanningOfficialCompletionRefreshRequest<'a> {
    // official completion refresh는 monotonic refresh_order를 가진 contract를 싣는다. 여러 client가 같은 완료 turn을
    // 관찰해도 이 order가 중복 queue derivation을 막는 기준이 된다.
    pub workspace_directory: &'a str,
    pub parent_thread_id: Option<&'a str>,
    pub latest_user_message: Option<&'a str>,
    pub latest_main_reply: &'a str,
    pub previous_handoff_task: Option<&'a PlanningTaskHandoff>,
    pub contract: &'a PlanningOfficialCompletionRefreshContract,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanningQueueRefreshMode<'a> {
    FromLatestMainReply,
    // queue-idle derivation은 이 service에 hard-code하지 않고 direction authority supporting file의 prompt로 조정한다.
    DeriveQueueHeadWhenQueueIdle { queue_idle_prompt_markdown: &'a str },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanningLedgerRepairRequest<'a> {
    // repair attempt도 worker call이지만, prompt는 latest user/main-turn exchange가 아니라 capture된 rejection packet에서 만든다.
    pub workspace_directory: &'a str,
    pub parent_thread_id: Option<&'a str>,
    pub completed_turn_id: &'a str,
    pub repair_request: &'a PlanningRepairRequest,
    pub previous_handoff_task: Option<&'a PlanningTaskHandoff>,
    pub attempt_number: usize,
    pub max_attempts: usize,
    pub retry_reason: Option<PlanningRepairRetryReason>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanningWorkerRunOutcome {
    // outcome은 worker response보다 일부러 넓다. caller는 refreshed runtime projection, reconciliation notice,
    // repair packet, accepted task authority가 실제로 바뀌었는지까지 함께 알아야 한다.
    pub runtime_projection: PlanningRuntimeProjection,
    pub notices: Vec<String>,
    pub repair_request: Option<PlanningRepairRequest>,
    pub worker_summary: Option<String>,
    pub worker_response: Option<String>,
    pub rejected_summary: Option<String>,
    pub task_authority_changed: bool,
}

#[derive(Clone)]
pub struct PlanningWorkerOrchestrationService {
    // port는 trust boundary별로 갈라진다. worker_port는 hidden worker를 실행하고, authority/task repository는 accepted state를
    // 저장하며, runtime_facade는 workspace-facing aftermath를 검증한다.
    planning_worker_port: Arc<dyn PlanningWorkerPort>,
    runtime_facade: PlanningRuntimeFacadeService,
    planning_authority: Arc<dyn PlanningAuthorityPort>,
    planning_task_repository_port: Arc<dyn PlanningTaskRepositoryPort>,
    task_mutation_service: PlanningTaskMutationService,
    #[cfg(any(test, feature = "test-support"))]
    pub before_result_application: Option<Arc<dyn Fn() + Send + Sync>>,
}

pub struct OfficialCompletionRefreshPermit {
    // official completion refresh claim을 위한 RAII permit이다. Only an explicit successful
    // host apply may consume the order; every unfinished permit cancels without advancing it.
    planning_authority: Arc<dyn PlanningAuthorityPort>,
    workspace_directory: String,
    refresh_order: u64,
    owner_token: String,
    heartbeat_stop: Option<mpsc::Sender<()>>,
    heartbeat_thread: Option<JoinHandle<()>>,
    claim_active: bool,
    drop_disposition: OfficialRefreshClaimDisposition,
}

#[derive(Clone, Copy)]
enum OfficialRefreshClaimDisposition {
    Cancel,
    Complete,
}

#[derive(Debug, Clone, Copy)]
struct WorkerParentProvenance<'a> {
    thread_id: Option<&'a str>,
    turn_id: Option<&'a str>,
}

#[derive(Clone, Copy)]
struct WorkerRunContext<'a> {
    previous_handoff: Option<&'a PlanningTaskHandoff>,
    parent_provenance: WorkerParentProvenance<'a>,
    command_policy: WorkerTaskCommandPolicy,
    continuation_permit: Option<&'a PostTurnContinuationPermit>,
    official_refresh_permit: Option<&'a OfficialCompletionRefreshPermit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkerTaskCommandPolicy {
    ApplyAll,
    IgnoreDeliveryOnlyFollowUps,
}

impl OfficialCompletionRefreshPermit {
    fn new(
        planning_authority: Arc<dyn PlanningAuthorityPort>,
        workspace_directory: &str,
        refresh_order: u64,
        owner_token: String,
    ) -> Result<Self> {
        let workspace_directory = workspace_directory.to_string();
        let heartbeat_authority = planning_authority.clone();
        let heartbeat_workspace = workspace_directory.clone();
        let heartbeat_owner = owner_token.clone();
        let (heartbeat_stop, heartbeat_receiver) = mpsc::channel();
        let heartbeat_thread = std::thread::Builder::new()
            .name(format!("akra-official-refresh-{refresh_order}"))
            .spawn(move || {
                loop {
                    match heartbeat_receiver.recv_timeout(Duration::from_secs(30)) {
                        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            let _ = heartbeat_authority.renew_official_refresh_claim(
                                &heartbeat_workspace,
                                refresh_order,
                                &heartbeat_owner,
                            );
                        }
                    }
                }
            })
            .map_err(|error| {
                anyhow::anyhow!("failed to start official refresh heartbeat: {error}")
            })?;
        Ok(Self {
            planning_authority,
            // permit을 만든 request 값이 scope 밖으로 나간 뒤에도 release call이 유효하도록 owned data를 보관한다.
            workspace_directory,
            refresh_order,
            owner_token,
            heartbeat_stop: Some(heartbeat_stop),
            heartbeat_thread: Some(heartbeat_thread),
            claim_active: true,
            drop_disposition: OfficialRefreshClaimDisposition::Cancel,
        })
    }

    fn renew_and_verify(&self) -> Result<()> {
        if !self.planning_authority.renew_official_refresh_claim(
            &self.workspace_directory,
            self.refresh_order,
            &self.owner_token,
        )? {
            anyhow::bail!(
                "official completion refresh order {} lost its authority claim before result application",
                self.refresh_order
            );
        }
        Ok(())
    }

    fn complete(mut self) -> Result<()> {
        self.drop_disposition = OfficialRefreshClaimDisposition::Complete;
        self.settle_claim(OfficialRefreshClaimDisposition::Complete)
    }

    fn cancel(mut self) -> Result<()> {
        self.settle_claim(OfficialRefreshClaimDisposition::Cancel)
    }

    fn settle_claim(&mut self, disposition: OfficialRefreshClaimDisposition) -> Result<()> {
        let heartbeat_result = self.stop_heartbeat();
        let claim_result = if !self.claim_active {
            Ok(())
        } else {
            match disposition {
                OfficialRefreshClaimDisposition::Cancel => {
                    self.planning_authority.cancel_official_refresh_claim(
                        &self.workspace_directory,
                        self.refresh_order,
                        &self.owner_token,
                    )
                }
                OfficialRefreshClaimDisposition::Complete => {
                    self.planning_authority.release_official_refresh_claim(
                        &self.workspace_directory,
                        self.refresh_order,
                        &self.owner_token,
                    )
                }
            }
        };
        if claim_result.is_ok() {
            self.claim_active = false;
        }
        combine_official_refresh_cleanup_results(heartbeat_result, claim_result, disposition)
    }

    fn stop_heartbeat(&mut self) -> Result<()> {
        if let Some(stop) = self.heartbeat_stop.take() {
            // A disconnected receiver implies the heartbeat already exited; join below reports a
            // panic if that exit was abnormal.
            let _ = stop.send(());
        }
        let Some(thread) = self.heartbeat_thread.take() else {
            return Ok(());
        };
        thread.join().map_err(|_| {
            anyhow::anyhow!(
                "official completion refresh order {} heartbeat thread panicked",
                self.refresh_order
            )
        })
    }
}
impl Drop for OfficialCompletionRefreshPermit {
    fn drop(&mut self) {
        // Explicit settlement returns cleanup errors to the caller. Unwinding and early returns use
        // this best-effort fallback, preserving the same complete/cancel disposition on retry.
        let _ = self.settle_claim(self.drop_disposition);
    }
}

fn combine_official_refresh_cleanup_results(
    heartbeat_result: Result<()>,
    claim_result: Result<()>,
    disposition: OfficialRefreshClaimDisposition,
) -> Result<()> {
    let action = match disposition {
        OfficialRefreshClaimDisposition::Cancel => "cancel",
        OfficialRefreshClaimDisposition::Complete => "complete",
    };
    match (heartbeat_result, claim_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(heartbeat_error), Ok(())) => Err(heartbeat_error),
        (Ok(()), Err(claim_error)) => Err(claim_error),
        (Err(heartbeat_error), Err(claim_error)) => Err(anyhow::anyhow!(
            "{heartbeat_error:#}; official refresh claim {action} also failed: {claim_error:#}"
        )),
    }
}
impl PlanningWorkerOrchestrationService {
    pub fn new(
        planning_worker_port: Arc<dyn PlanningWorkerPort>,
        runtime_facade: PlanningRuntimeFacadeService,
        planning_authority: Arc<dyn PlanningAuthorityPort>,
        planning_task_repository_port: Arc<dyn PlanningTaskRepositoryPort>,
    ) -> Self {
        // mutation service는 worker-authored task command를 받아들이는 유일한 경로다.
        // task repository port와 queue projection service를 재사용해 worker output도 user edit와 같은 검증을 거치게 한다.
        let task_mutation_service = PlanningTaskMutationService::new(
            planning_task_repository_port.clone(),
            crate::domain::planning::PriorityQueueService::new(),
        );
        Self {
            planning_worker_port,
            runtime_facade,
            planning_authority,
            planning_task_repository_port,
            task_mutation_service,
            #[cfg(any(test, feature = "test-support"))]
            before_result_application: None,
        }
    }
    #[tracing::instrument(level = "trace", skip(self, request))]
    pub fn refresh_queue_from_reply(
        &self,
        request: PlanningQueueRefreshRequest<'_>,
    ) -> Result<PlanningWorkerRunOutcome> {
        self.refresh_queue_from_reply_with_optional_permit(request, None)
    }

    pub fn refresh_queue_from_reply_with_permit(
        &self,
        request: PlanningQueueRefreshRequest<'_>,
        continuation_permit: &PostTurnContinuationPermit,
    ) -> Result<PlanningWorkerRunOutcome> {
        self.refresh_queue_from_reply_with_optional_permit(request, Some(continuation_permit))
    }

    fn refresh_queue_from_reply_with_optional_permit(
        &self,
        request: PlanningQueueRefreshRequest<'_>,
        continuation_permit: Option<&PostTurnContinuationPermit>,
    ) -> Result<PlanningWorkerRunOutcome> {
        // normal queue refresh는 latest main reply를 evidence로 쓰고, previous handoff를 함께 넘겨 worker가 닫거나 갱신할 수 있게 한다.
        let prompt = self.render_refresh_queue_prompt(&request);
        let previous_handoff = request.previous_handoff_task.cloned();
        self.run_worker_and_reconcile(
            request.workspace_directory,
            &format!("planning-worker-refresh-{}", request.completed_turn_id),
            PlanningWorkerOperation::RefreshQueue,
            prompt,
            WorkerRunContext {
                previous_handoff: previous_handoff.as_ref(),
                parent_provenance: WorkerParentProvenance {
                    thread_id: request.parent_thread_id,
                    turn_id: Some(request.completed_turn_id),
                },
                command_policy: WorkerTaskCommandPolicy::ApplyAll,
                continuation_permit,
                official_refresh_permit: None,
            },
        )
    }

    pub fn main_session_task<'a>(
        &self,
        workspace_directory: &str,
        projection: &'a PlanningRuntimeProjection,
    ) -> Option<&'a PriorityQueueTask> {
        self.runtime_facade
            .main_session_task(workspace_directory, projection)
            .ok()
            .flatten()
    }

    pub fn load_runtime_projection_or_invalid(
        &self,
        workspace_directory: &str,
    ) -> PlanningRuntimeProjection {
        self.runtime_facade
            .load_runtime_projection_or_invalid(workspace_directory)
    }

    #[tracing::instrument(level = "trace", skip(self, request))]
    pub fn refresh_queue_from_official_completion(
        &self,
        request: PlanningOfficialCompletionRefreshRequest<'_>,
    ) -> Result<PlanningWorkerRunOutcome> {
        self.refresh_queue_from_official_completion_with_optional_permit(request, None)
    }

    pub fn refresh_queue_from_official_completion_with_permit(
        &self,
        request: PlanningOfficialCompletionRefreshRequest<'_>,
        continuation_permit: &PostTurnContinuationPermit,
    ) -> Result<PlanningWorkerRunOutcome> {
        self.refresh_queue_from_official_completion_with_optional_permit(
            request,
            Some(continuation_permit),
        )
    }

    fn refresh_queue_from_official_completion_with_optional_permit(
        &self,
        request: PlanningOfficialCompletionRefreshRequest<'_>,
        continuation_permit: Option<&PostTurnContinuationPermit>,
    ) -> Result<PlanningWorkerRunOutcome> {
        // 맡긴 일이면 글을 만들지 않는다. 맡긴 일인지 읽지 못한 오류는 순번을 넘긴 뒤에 돌려준다.
        let prompt = self
            .planning_task_repository_port
            .handed_task_ids(request.workspace_directory)
            .map(|handed| {
                (!handed.contains(&request.contract.completion.task_id))
                    .then(|| self.render_official_completion_refresh_prompt(&request))
            });
        // permit은 worker/reconcile sequence 전체 동안 유지된다. 이 refresh가 진행 중일 때 다른 client가 같은 official
        // completion order로 task를 다시 derive하지 못하게 한다.
        let permit = self.acquire_official_refresh_permit(
            request.workspace_directory,
            request.contract.refresh_order,
            continuation_permit,
        )?;
        let worker_result = match prompt {
            Err(error) => Err(error),
            Ok(None) => self.finish_handed_work(&request, continuation_permit, &permit),
            Ok(Some(prompt)) => self.run_worker_and_reconcile(
                request.workspace_directory,
                &format!(
                    "planning-worker-refresh-{}",
                    request.contract.completed_turn_id
                ),
                PlanningWorkerOperation::RefreshQueue,
                prompt,
                WorkerRunContext {
                    previous_handoff: request.previous_handoff_task,
                    parent_provenance: WorkerParentProvenance {
                        thread_id: request.parent_thread_id,
                        turn_id: Some(request.contract.completed_turn_id.as_str()),
                    },
                    command_policy: WorkerTaskCommandPolicy::IgnoreDeliveryOnlyFollowUps,
                    continuation_permit,
                    official_refresh_permit: Some(&permit),
                },
            ),
        };
        match worker_result {
            Ok(outcome) => {
                permit.complete().map_err(|error| {
                    anyhow::anyhow!(
                        "official completion host result was applied but refresh order {} could not be completed: {error:#}",
                        request.contract.refresh_order
                    )
                })?;
                Ok(outcome)
            }
            Err(worker_error) => {
                // 대체된 실행만 같은 순번을 다시 쓴다. 다른 실패는 재시도하지 않으므로 다음 순번이 기다리지 않게 넘긴다.
                let superseded = continuation_permit.is_some_and(|permit| !permit.is_current());
                let settlement = if superseded {
                    permit.cancel()
                } else {
                    permit.complete()
                };
                match settlement {
                    Ok(()) => Err(worker_error),
                    Err(settle_error) => Err(anyhow::anyhow!(
                        "{worker_error:#}; official refresh claim settlement also failed: {settle_error:#}"
                    )),
                }
            }
        }
    }
    /// 판단에 쓴 revision 으로만 적는다. 그 사이에 장부가 바뀌었으면 `RevisionStale` 이다.
    fn record_handed_work_done(
        &self,
        request: &PlanningOfficialCompletionRefreshRequest<'_>,
    ) -> Result<bool> {
        let task_id = &request.contract.completion.task_id;
        let Some(snapshot) = self
            .planning_task_repository_port
            .load_task_authority_snapshot(request.workspace_directory)?
        else {
            return Ok(false);
        };
        let open = snapshot.task_authority.tasks.iter().any(|task| {
            let judged_by_person = task.acceptance.iter().any(|item| item.essential);
            task.id == *task_id && !task.status.is_terminal() && !judged_by_person
        });
        if !open {
            return Ok(false);
        }
        let done = PlanningTaskUpdateInput {
            task_id: task_id.clone(),
            status: Some(TaskStatus::Done),
            expected_planning_revision: Some(snapshot.planning_revision),
            ..Default::default()
        };
        let recorded = self
            .task_mutation_service
            .apply_commands(PlanningTaskMutationRequest {
                workspace_directory: request.workspace_directory.to_string(),
                source: PlanningTaskMutationSource::System,
                legacy_source_turn_id: None,
                provenance: TaskMutationProvenance::new(OriginSessionKind::System).with_parent(
                    request.parent_thread_id.map(str::to_string),
                    Some(request.contract.completed_turn_id.clone()),
                ),
                commands: vec![PlanningTaskMutationCommand::UpdateTask(done)],
            })?;
        Ok(recorded.task_authority_changed)
    }

    /// 맡긴 일이 끝나도 계획 작업자를 부르지 않는다 (#4713). 답에는 다른 프로젝트에서 빌린 글이 있을 수 있고, 다음에 할 일은
    /// Gateway 가 정하므로 새 작업을 만들 까닭이 없다. 공식 완료는 턴이 끝나고 커밋이 있는 실행만 여기까지 오므로 kernel 이
    /// 스스로 끝났다고 적는다. 사람이 닫거나 지운 작업은 그대로 둔다. 맡긴 일에는 완료 기준이 없다. 사람이 필수 기준을
    /// 더했으면 검사가 실패했어도 여기까지 올 수 있으므로, 끝났다고 말하지 않고 사람에게 남긴다.
    fn finish_handed_work(
        &self,
        request: &PlanningOfficialCompletionRefreshRequest<'_>,
        continuation_permit: Option<&PostTurnContinuationPermit>,
        refresh_permit: &OfficialCompletionRefreshPermit,
    ) -> Result<PlanningWorkerRunOutcome> {
        refresh_permit.renew_and_verify()?;
        let finish = || {
            let mut retries = MAX_REVISION_CONFLICT_RETRIES;
            let task_authority_changed = loop {
                match self.record_handed_work_done(request) {
                    // 판단한 뒤에 장부가 바뀌었다. 사람이 그 작업을 고쳤을 수 있으므로 다시 읽고 다시 판단한다.
                    Err(error)
                        if retries > 0
                            && matches!(
                                PlanningMutationRefusal::find_in(&error),
                                Some(PlanningMutationRefusal::RevisionStale { .. })
                            ) =>
                    {
                        retries -= 1;
                    }
                    recorded => break recorded?,
                }
            };
            Ok(PlanningWorkerRunOutcome {
                runtime_projection: self
                    .runtime_facade
                    .load_runtime_projection_or_invalid(request.workspace_directory),
                notices: Vec::new(),
                repair_request: None,
                worker_summary: None,
                worker_response: None,
                rejected_summary: None,
                task_authority_changed,
            })
        };
        match continuation_permit {
            Some(permit) => permit.with_current(finish).unwrap_or_else(|| {
                Err(anyhow::anyhow!(
                    "post-turn continuation was superseded before handed work was finished"
                ))
            }),
            None => finish(),
        }
    }

    /// 계획 작업자에게 주는 장부이다. 맡긴 일은 없다. 끝났다고 적을 일도 없으므로 (`finish_handed_work`) 줄째로 뺀다.
    fn load_authority_for_worker(
        &self,
        workspace_directory: &str,
    ) -> Result<(
        Option<PlanningDirectionAuthoritySnapshot>,
        Option<PlanningTaskAuthoritySnapshot>,
    )> {
        let repository = self.planning_task_repository_port.as_ref();
        let (directions, mut tasks) =
            load_consistent_planning_authority_snapshots(repository, workspace_directory)?;
        if let Some(snapshot) = &mut tasks {
            remove_handed_work(repository, workspace_directory, snapshot)?;
        }
        Ok((directions, tasks))
    }

    #[tracing::instrument(level = "trace", skip(self, request))]
    pub fn repair_task_authority(
        &self,
        request: PlanningLedgerRepairRequest<'_>,
    ) -> Result<PlanningWorkerRunOutcome> {
        self.repair_task_authority_with_optional_permit(request, None)
    }

    pub fn repair_task_authority_with_permit(
        &self,
        request: PlanningLedgerRepairRequest<'_>,
        continuation_permit: &PostTurnContinuationPermit,
    ) -> Result<PlanningWorkerRunOutcome> {
        self.repair_task_authority_with_optional_permit(request, Some(continuation_permit))
    }

    fn repair_task_authority_with_optional_permit(
        &self,
        request: PlanningLedgerRepairRequest<'_>,
        continuation_permit: Option<&PostTurnContinuationPermit>,
    ) -> Result<PlanningWorkerRunOutcome> {
        // repair mode는 accepted authority와 rejected payload context를 worker에게 주고, valid planning_task_commands만 내라고 요구한다.
        let prompt = self.render_repair_task_authority_prompt(&request);
        self.run_worker_and_reconcile(
            request.workspace_directory,
            &format!(
                "planning-worker-repair-{}-{}",
                request.completed_turn_id, request.attempt_number
            ),
            PlanningWorkerOperation::RepairTaskAuthority,
            prompt,
            WorkerRunContext {
                previous_handoff: request.previous_handoff_task,
                parent_provenance: WorkerParentProvenance {
                    thread_id: request.parent_thread_id,
                    turn_id: Some(request.completed_turn_id),
                },
                command_policy: WorkerTaskCommandPolicy::ApplyAll,
                continuation_permit,
                official_refresh_permit: None,
            },
        )
    }
    #[tracing::instrument(level = "trace", skip(self, request))]
    pub fn render_refresh_queue_prompt(&self, request: &PlanningQueueRefreshRequest<'_>) -> String {
        // prompt rendering은 항상 가능한 최신 accepted authority snapshot을 포함하지만, rendering 자체는 state를 mutate하지 않는다.
        let authority_context = self.load_worker_authority_context(request.workspace_directory);
        match &request.mode {
            PlanningQueueRefreshMode::FromLatestMainReply => build_planning_queue_refresh_prompt(
                request.latest_user_message,
                request.latest_main_reply,
                request.previous_handoff_task,
                &authority_context,
            ),
            PlanningQueueRefreshMode::DeriveQueueHeadWhenQueueIdle {
                queue_idle_prompt_markdown,
            } => build_planning_queue_idle_derive_prompt(
                request.latest_user_message,
                request.latest_main_reply,
                request.previous_handoff_task,
                queue_idle_prompt_markdown,
                &authority_context,
            ),
        }
    }
    #[tracing::instrument(level = "trace", skip(self, request))]
    pub fn render_official_completion_refresh_prompt(
        &self,
        request: &PlanningOfficialCompletionRefreshRequest<'_>,
    ) -> String {
        // official completion prompt는 completion contract를 포함한다. worker가 latest visible text만 보지 않고
        // authoritative completion order를 기준으로 판단하게 하기 위해서다.
        let authority_context = self.load_worker_authority_context(request.workspace_directory);
        build_planning_official_completion_prompt(
            request.latest_user_message,
            request.latest_main_reply,
            request.previous_handoff_task,
            request.contract,
            &authority_context,
        )
    }
    #[tracing::instrument(level = "trace", skip(self, request))]
    pub fn render_repair_task_authority_prompt(
        &self,
        request: &PlanningLedgerRepairRequest<'_>,
    ) -> String {
        // repair prompt는 previous handoff를 작은 borrowed view로 변환한다. 전체 runtime handoff object를 clone할 필요를 없앤다.
        build_planning_repair_prompt(
            request.repair_request,
            request
                .previous_handoff_task
                .map(|task| PlanningRepairPromptHandoff {
                    task_id: task.task_id.as_str(),
                    task_title: task.task_title.as_str(),
                    updated_at: task.updated_at.as_str(),
                    status_label: task.status_label.as_str(),
                }),
            request.attempt_number,
            request.max_attempts,
            request.retry_reason,
        )
    }
    #[tracing::instrument(level = "trace", skip(self))]
    pub fn acquire_official_refresh_permit(
        &self,
        workspace_directory: &str,
        refresh_order: u64,
        continuation_permit: Option<&PostTurnContinuationPermit>,
    ) -> Result<OfficialCompletionRefreshPermit> {
        // owner token에는 process/time entropy를 넣는다. 같은 order에 대한 반복 refresh loop도 authority store에서 구분된다.
        let owner_token = authority_claim_owner_token(
            self.planning_authority.as_ref(),
            "official-refresh",
            refresh_order,
        )?;
        loop {
            if continuation_permit.is_some_and(|permit| !permit.is_current()) {
                anyhow::bail!(
                    "post-turn continuation was superseded while waiting for official refresh order {refresh_order}"
                );
            }
            match self.planning_authority.acquire_official_refresh_claim(
                workspace_directory,
                refresh_order,
                &owner_token,
            )? {
                PlanningAuthorityOfficialRefreshClaimStatus::Acquired => {
                    let permit = OfficialCompletionRefreshPermit::new(
                        self.planning_authority.clone(),
                        workspace_directory,
                        refresh_order,
                        owner_token.clone(),
                    );
                    return match permit {
                        Ok(permit) => Ok(permit),
                        Err(error) => {
                            let cancellation =
                                self.planning_authority.cancel_official_refresh_claim(
                                    workspace_directory,
                                    refresh_order,
                                    &owner_token,
                                );
                            match cancellation {
                                Ok(()) => Err(error),
                                Err(cancel_error) => Err(anyhow::anyhow!(
                                    "{error}; official refresh claim cancellation also failed: {cancel_error}"
                                )),
                            }
                        }
                    };
                }
                PlanningAuthorityOfficialRefreshClaimStatus::Waiting => {
                    // authority store가 refresh order별로 직렬화한다. caller는 이미 background planning refresh path에 있으므로
                    // 짧고 명시적인 wait을 수행한다.
                    std::thread::sleep(Duration::from_millis(10));
                }
                PlanningAuthorityOfficialRefreshClaimStatus::AlreadyCompleted => {
                    anyhow::bail!(
                        "official completion refresh order {refresh_order} already completed for `{workspace_directory}`"
                    );
                }
            }
        }
    }
    #[tracing::instrument(level = "trace", skip(self, prompt, run_context))]
    fn run_worker_and_reconcile(
        &self,
        workspace_directory: &str,
        orchestration_id: &str,
        operation: PlanningWorkerOperation,
        prompt: String,
        run_context: WorkerRunContext<'_>,
    ) -> Result<PlanningWorkerRunOutcome> {
        // worker execution 전에 execution snapshot을 capture한다. protected file reconciliation이 worker file change를
        // orchestration 시작 시점의 상태와 비교할 수 있게 하기 위해서다.
        event_log::emit_lazy("planning_worker_orchestration_started", || {
            orchestration_event_detail(
                workspace_directory,
                orchestration_id,
                operation,
                "started",
                Some("capture_execution_snapshot"),
                None,
                [
                    ("prompt_chars", json!(prompt.chars().count())),
                    (
                        "has_previous_handoff",
                        json!(run_context.previous_handoff.is_some()),
                    ),
                ],
            )
        });
        let execution_snapshot = match self
            .runtime_facade
            .load_execution_snapshot(workspace_directory)
        {
            Ok(snapshot) => snapshot,
            Err(error) => {
                event_log::emit_lazy("planning_worker_orchestration_failed", || {
                    orchestration_event_detail(
                        workspace_directory,
                        orchestration_id,
                        operation,
                        "load_execution_snapshot",
                        Some("abort"),
                        None,
                        [("error", json!(error.to_string()))],
                    )
                });
                return Err(error);
            }
        };
        if run_context
            .continuation_permit
            .is_some_and(|permit| !permit.is_current())
        {
            anyhow::bail!("post-turn continuation was superseded before planning worker launch");
        }
        // worker는 changed planning file과 final message를 모두 돌려줄 수 있다. accepted task authority를 mutate할 수 있는 것은
        // final message 안의 structured planning_task_commands뿐이다.
        let worker_response =
            match self
                .planning_worker_port
                .run_planning_session(PlanningWorkerRequest {
                    operation,
                    workspace_directory: workspace_directory.to_string(),
                    prompt,
                    parent_thread_id: run_context.parent_provenance.thread_id.map(str::to_string),
                    parent_turn_id: run_context.parent_provenance.turn_id.map(str::to_string),
                    continuation_permit: run_context.continuation_permit.cloned(),
                }) {
                Ok(response) => response,
                Err(error) => {
                    event_log::emit_lazy("planning_worker_orchestration_failed", || {
                        orchestration_event_detail(
                            workspace_directory,
                            orchestration_id,
                            operation,
                            "run_planning_session",
                            Some("abort"),
                            None,
                            [("error", json!(error.to_string()))],
                        )
                    });
                    return Err(error);
                }
            };
        if run_context
            .continuation_permit
            .is_some_and(|permit| !permit.is_current())
        {
            self.runtime_facade.reconcile_after_turn(
                workspace_directory,
                orchestration_id,
                &worker_response.changed_planning_file_paths,
                &execution_snapshot,
            )?;
            anyhow::bail!("post-turn continuation was superseded during planning worker execution");
        }
        if let Some(permit) = run_context.official_refresh_permit
            && let Err(error) = permit.renew_and_verify()
        {
            self.runtime_facade.reconcile_after_turn(
                workspace_directory,
                orchestration_id,
                &worker_response.changed_planning_file_paths,
                &execution_snapshot,
            )?;
            return Err(error);
        }
        if let Err(error) = validate_planning_worker_runtime_envelope(&worker_response, operation) {
            self.runtime_facade.reconcile_after_turn(
                workspace_directory,
                orchestration_id,
                &worker_response.changed_planning_file_paths,
                &execution_snapshot,
            )?;
            return Err(error);
        }
        #[cfg(any(test, feature = "test-support"))]
        if let Some(hook) = self.before_result_application.as_ref() {
            hook();
        }
        let apply_worker_result = || -> Result<PlanningWorkerRunOutcome> {
            let mut reconciliation_snapshot = execution_snapshot.clone();
            let task_provenance = TaskMutationProvenance::new(OriginSessionKind::Planner)
                .with_thread_turn(
                    worker_response.thread_id.clone(),
                    worker_response.turn_id.clone(),
                )
                .with_parent(
                    run_context.parent_provenance.thread_id.map(str::to_string),
                    run_context.parent_provenance.turn_id.map(str::to_string),
                );
            let mut authority_result = PlanningReconciliationResult::default();
            let mut task_authority_changed = false;
            if let Some(final_message) = worker_response.final_agent_message.as_deref() {
                // accepted path는 command 기반이라 validation, conflict handling, queue projection rebuild가
                // PlanningTaskMutationService에 중앙화된다.
                match extract_planning_task_commands(final_message) {
                    PlanningTaskCommandExtraction::Commands(commands) => {
                        let (commands, ignored_delivery_only_follow_up_count) =
                            filter_worker_task_commands(commands, run_context.command_policy);
                        if ignored_delivery_only_follow_up_count > 0 {
                            authority_result.notices.push(format!(
                            "planning worker ignored {ignored_delivery_only_follow_up_count} delivery-only follow-up task command(s) during official completion"
                        ));
                        }
                        if commands.is_empty() && ignored_delivery_only_follow_up_count > 0 {
                            event_log::emit_lazy("planning_worker_task_commands_ignored", || {
                                orchestration_event_detail(
                                    workspace_directory,
                                    orchestration_id,
                                    operation,
                                    "task_commands_ignored",
                                    Some("delivery_only_follow_up"),
                                    None,
                                    [(
                                        "ignored_delivery_only_follow_up_count",
                                        json!(ignored_delivery_only_follow_up_count),
                                    )],
                                )
                            });
                        } else if !commands.is_empty() {
                            match self.task_mutation_service.apply_commands(
                                PlanningTaskMutationRequest {
                                    workspace_directory: workspace_directory.to_string(),
                                    source: PlanningTaskMutationSource::Worker,
                                    legacy_source_turn_id: worker_response.turn_id.clone(),
                                    provenance: task_provenance.clone(),
                                    commands,
                                },
                            ) {
                                Ok(mutation_result) => {
                                    task_authority_changed = mutation_result.task_authority_changed;
                                    // Only our own CAS from captured authority can advance the
                                    // restore expectation. Operator commits before or after
                                    // this mutation must still block restoration.
                                    if execution_snapshot.planning_revision
                                        == Some(mutation_result.observed_planning_revision)
                                    {
                                        reconciliation_snapshot.planning_revision =
                                            Some(mutation_result.committed_planning_revision);
                                    }
                                    if mutation_result.task_authority_changed {
                                        // mutation service가 projection을 이미 다시 만들었다. reconciliation result는 downstream notice를 위해 그 사실만 기록한다.
                                        authority_result.queue_projection_action = Some(crate::application::service::planning::repair::reconciliation::PlanningQueueProjectionAction::RebuiltFromAcceptedPlanning);
                                        authority_result.notices.push(format!(
                                            "planning worker committed {} task command(s)",
                                            mutation_result.applied_command_count
                                        ));
                                    }
                                }
                                Err(error) => {
                                    authority_result = self.build_rejected_command_result(
                                    workspace_directory,
                                    &format!(
                                        "planning worker task commands failed validation: {error}"
                                    ),
                                    None,
                                )?;
                                }
                            }
                        }
                    }
                    PlanningTaskCommandExtraction::InvalidCommands {
                        error,
                        rejected_json,
                    } => {
                        // invalid command JSON은 조용히 사라지지 않고 repair request가 된다. planning ledger drift가 operator와 retry loop에 보이게 한다.
                        authority_result = self.build_rejected_command_result(
                            workspace_directory,
                            &format!(
                                "planning worker returned invalid planning_task_commands: {error}"
                            ),
                            rejected_json,
                        )?;
                    }
                    PlanningTaskCommandExtraction::None => {}
                }
            }
            // command handling 뒤에도 file-level reconciliation은 실행된다. worker가 task command를 내지 않았어도 planning workspace file을
            // 건드렸을 수 있기 때문이다.
            let reconciliation_result = match self.runtime_facade.reconcile_after_turn(
                workspace_directory,
                orchestration_id,
                &worker_response.changed_planning_file_paths,
                &reconciliation_snapshot,
            ) {
                Ok(result) => result,
                Err(error) => {
                    event_log::emit_lazy("planning_worker_orchestration_failed", || {
                        orchestration_event_detail(
                            workspace_directory,
                            orchestration_id,
                            operation,
                            "reconcile_after_turn",
                            Some("abort"),
                            None,
                            [
                                (
                                    "changed_planning_file_count",
                                    json!(worker_response.changed_planning_file_paths.len()),
                                ),
                                ("error", json!(error.to_string())),
                            ],
                        )
                    });
                    return Err(error);
                }
            };
            let reconciliation_result =
                merge_reconciliation_results(authority_result, reconciliation_result);
            let runtime_projection = if let Some(block_reason) =
                reconciliation_result.auto_follow_block_reason.clone()
            {
                // reconciliation block은 reload로 가리지 않고 즉시 invalid runtime projection으로 표면화한다.
                PlanningRuntimeProjection::invalid(block_reason)
            } else {
                self.runtime_facade
                    .load_runtime_projection_or_invalid(workspace_directory)
            };
            let worker_summary = worker_response
                .final_agent_message
                .as_deref()
                .and_then(first_non_empty_line)
                .map(str::to_string);
            // UI caller는 full repair request를 풀지 않고도 짧은 줄이 필요하므로 rejected summary를 outcome에도 복제한다.
            let rejected_summary = reconciliation_result
                .repair_request
                .as_ref()
                .map(|request| request.failure_summary.clone());
            let mut notices = reconciliation_result.notices;
            if let Some(worker_summary) = worker_summary.as_deref() {
                notices.push(format!(
                    "planning worker {} summary: {}",
                    operation_label(operation),
                    worker_summary
                ));
            }
            event_log::emit_lazy("planning_worker_orchestration_completed", || {
                orchestration_event_detail(
                    workspace_directory,
                    orchestration_id,
                    operation,
                    "completed",
                    Some("return_outcome"),
                    Some(&runtime_projection),
                    [
                        (
                            "changed_planning_file_count",
                            json!(worker_response.changed_planning_file_paths.len()),
                        ),
                        ("task_authority_changed", json!(task_authority_changed)),
                        (
                            "repair_requested",
                            json!(reconciliation_result.repair_request.is_some()),
                        ),
                        (
                            "auto_followup_blocked",
                            json!(reconciliation_result.auto_follow_block_reason.is_some()),
                        ),
                        ("notices_count", json!(notices.len())),
                        ("has_worker_summary", json!(worker_summary.is_some())),
                    ],
                )
            });
            Ok(PlanningWorkerRunOutcome {
                runtime_projection,
                notices,
                repair_request: reconciliation_result.repair_request,
                worker_summary,
                worker_response: worker_response.final_agent_message,
                rejected_summary,
                task_authority_changed,
            })
        };
        match run_context.continuation_permit {
            Some(permit) => permit.with_current(apply_worker_result).unwrap_or_else(|| {
                Err(anyhow::anyhow!(
                    "post-turn continuation was superseded before worker result application"
                ))
            }),
            None => apply_worker_result(),
        }
    }
    fn load_worker_authority_context(
        &self,
        workspace_directory: &str,
    ) -> PlanningWorkerAuthorityPromptContext {
        // prompt authority context는 read-only이고 best-effort다. 두 DB snapshot이 모두 있으면 worker는 정확한 accepted
        // authority와 queue projection을 받고, 아니면 명시적인 load status를 받는다.
        match self.load_authority_for_worker(workspace_directory) {
            Ok((Some(direction_snapshot), Some(task_snapshot))) => PlanningWorkerAuthorityPromptContext {
                status_lines: vec![
                    "source_of_truth=accepted DB direction authority, accepted DB task authority, and DB queue projection below".to_string(),
                    format!("direction_revision={}", direction_snapshot.planning_revision),
                    format!("task_revision={}", task_snapshot.planning_revision),
                ],
                direction_authority_json: serde_json::to_string_pretty(&direction_snapshot.directions)
                    .ok(),
                task_authority_json: serde_json::to_string_pretty(&task_snapshot.task_authority)
                    .ok(),
                queue_projection_json: serde_json::to_string_pretty(&task_snapshot.queue_projection)
                    .ok(),
            },
            Ok((direction_snapshot, task_snapshot)) => {
                // section을 생략하는 것보다 status-only context가 낫다. worker가 workspace file에서 authority를 추론하지 않게 알려 준다.
                let direction_status = authority_load_status(Ok(direction_snapshot));
                let task_status = authority_load_status(Ok(task_snapshot));
                PlanningWorkerAuthorityPromptContext {
                    status_lines: vec![
                        "source_of_truth=accepted DB authority only".to_string(),
                        format!("direction_authority={direction_status}"),
                        format!("task_authority={task_status}"),
                    ],
                    direction_authority_json: None,
                    task_authority_json: None,
                    queue_projection_json: None,
                }
            }
            Err(error) => PlanningWorkerAuthorityPromptContext {
                status_lines: vec![
                    "source_of_truth=accepted DB authority only".to_string(),
                    format!("direction_authority=error: {error}"),
                    format!("task_authority=error: {error}"),
                ],
                direction_authority_json: None,
                task_authority_json: None,
                queue_projection_json: None,
            },
        }
    }
    fn build_rejected_command_result(
        &self,
        workspace_directory: &str,
        failure_summary: &str,
        rejected_payload: Option<String>,
    ) -> Result<PlanningReconciliationResult> {
        // rejection packet은 accepted authority와 rejected payload를 함께 싣는다. repair worker가 둘을 비교해 ledger 전체
        // rewrite 대신 더 작은 valid command set을 낼 수 있게 한다.
        let mut result = PlanningReconciliationResult {
            rejected_task_authority: true,
            ..PlanningReconciliationResult::default()
        };
        // repair 품질은 현재 accepted authority에 의존하므로 이 load는 실패 가능성을 그대로 전파한다.
        // misleading empty context로 repair prompt를 만드는 것보다 명확하다.
        let (direction_snapshot, task_snapshot) =
            self.load_authority_for_worker(workspace_directory)?;
        let direction_authority_json = direction_snapshot
            .as_ref()
            .map(|snapshot| serde_json::to_string_pretty(&snapshot.directions))
            .transpose()?
            .unwrap_or_default();
        let accepted_task_authority_json = task_snapshot
            .as_ref()
            .map(|snapshot| serde_json::to_string_pretty(&snapshot.task_authority))
            .transpose()?
            .unwrap_or_default();
        let accepted_queue_projection_json = task_snapshot
            .as_ref()
            .map(|snapshot| serde_json::to_string_pretty(&snapshot.queue_projection))
            .transpose()?
            .unwrap_or_default();
        result.repair_request = Some(PlanningRepairRequest {
            failure_summary: failure_summary.to_string(),
            validation_errors: vec![failure_summary.to_string()],
            direction_authority_json,
            accepted_task_authority_json,
            accepted_queue_projection_json,
            rejected_task_authority_json: rejected_payload,
            rejected_archive_path: None,
        });
        result.notices.push(failure_summary.to_string());
        Ok(result)
    }
}

fn validate_planning_worker_runtime_envelope(
    response: &PlanningWorkerResponse,
    expected_operation: PlanningWorkerOperation,
) -> Result<()> {
    if response.operation != expected_operation {
        anyhow::bail!("planning worker response operation did not match its request");
    }
    if response
        .thread_id
        .as_deref()
        .is_none_or(|thread_id| thread_id.is_empty())
    {
        anyhow::bail!("planning worker response omitted its prepared thread identity");
    }
    if response
        .turn_id
        .as_deref()
        .is_none_or(|turn_id| turn_id.is_empty())
    {
        anyhow::bail!("planning worker response omitted its started turn identity");
    }
    let Some(envelope) = response.runtime_envelope.as_ref() else {
        anyhow::bail!("planning worker response omitted its runtime envelope");
    };
    if envelope.turn_request.is_none() {
        anyhow::bail!("planning worker response omitted its runtime turn request");
    }
    if envelope.projection_gap.is_some() {
        anyhow::bail!("planning worker response retained a runtime envelope observation gap");
    }
    Ok(())
}

fn authority_load_status<T>(result: Result<Option<T>>) -> String {
    // compact status string은 prompt에 직접 들어간다. worker는 authority가 loaded/missing/unavailable 중 무엇인지 알아야 한다.
    match result {
        Ok(Some(_)) => "loaded".to_string(),
        Ok(None) => "missing".to_string(),
        Err(error) => format!("error: {error}"),
    }
}

pub fn authority_claim_owner_token(
    planning_authority: &dyn PlanningAuthorityPort,
    prefix: &str,
    nonce: u64,
) -> Result<String> {
    // token은 security-sensitive하지 않다. local concurrent refresh attempt 사이에서 claim/release bookkeeping을 위한
    // collision-resistant owner id다.
    let (pid, identity) = planning_authority.current_process_claim_identity()?;
    let unique_suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    Ok(format!(
        "{prefix}-{pid}-{nonce}-{unique_suffix}-process-start:{identity}"
    ))
}

fn first_non_empty_line(text: &str) -> Option<&str> {
    // notice는 첫 non-empty worker line만 사용한다. full final agent message로 UI가 과도하게 길어지는 것을 막는다.
    text.lines().map(str::trim).find(|line| !line.is_empty())
}

fn merge_reconciliation_results(
    mut primary: PlanningReconciliationResult,
    secondary: PlanningReconciliationResult,
) -> PlanningReconciliationResult {
    // command reconciliation과 file reconciliation은 별도로 만들어진다. merge는 첫 non-empty repair/blocking decision을 보존하고,
    // 양쪽의 additive notice와 protected-file restoration detail은 함께 누적한다.
    primary.notices.extend(secondary.notices);
    primary
        .restored_protected_files
        .extend(secondary.restored_protected_files);
    primary.rejected_task_authority |= secondary.rejected_task_authority;
    primary.rejected_archive_path = primary
        .rejected_archive_path
        .or(secondary.rejected_archive_path);
    primary.queue_projection_action = primary
        .queue_projection_action
        .or(secondary.queue_projection_action);
    primary.repair_request = primary.repair_request.or(secondary.repair_request);
    primary.auto_follow_block_reason = primary
        .auto_follow_block_reason
        .or(secondary.auto_follow_block_reason);
    primary
}

fn filter_worker_task_commands(
    commands: Vec<PlanningTaskMutationCommand>,
    policy: WorkerTaskCommandPolicy,
) -> (Vec<PlanningTaskMutationCommand>, usize) {
    if policy == WorkerTaskCommandPolicy::ApplyAll {
        return (commands, 0);
    }

    let mut accepted_commands = Vec::with_capacity(commands.len());
    let mut ignored_delivery_only_follow_up_count = 0;
    for command in commands {
        match &command {
            PlanningTaskMutationCommand::CreateTask(input)
                if is_delivery_only_follow_up_task(input) =>
            {
                ignored_delivery_only_follow_up_count += 1;
            }
            _ => accepted_commands.push(command),
        }
    }
    (accepted_commands, ignored_delivery_only_follow_up_count)
}

fn is_delivery_only_follow_up_task(input: &PlanningTaskCreateInput) -> bool {
    let search_text = normalize_task_search_text([
        Some(input.title.as_str()),
        input.description.as_deref(),
        input.priority_reason.as_deref(),
        input.direction_relation_note.as_deref(),
    ]);
    let search_words = task_search_words(&search_text);
    (search_text.contains("delivery-only")
        || search_text.contains("delivery only")
        || has_delivery_boundary_action(&search_text, &search_words))
        && !has_non_delivery_work_signal(&search_text, &search_words)
}

fn normalize_task_search_text<'a>(parts: impl IntoIterator<Item = Option<&'a str>>) -> String {
    let mut result = String::new();
    for part in parts.into_iter().flatten() {
        for word in part.split_whitespace() {
            if !result.is_empty() {
                result.push(' ');
            }
            result.push_str(word);
        }
    }
    result.make_ascii_lowercase();
    result
}

fn task_search_words(text: &str) -> HashSet<&str> {
    text.split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .filter(|word| !word.is_empty())
        .collect()
}

fn has_delivery_boundary_action(text: &str, words: &HashSet<&str>) -> bool {
    text.contains("pull request")
        || text.contains("open pr")
        || text.contains("create pr")
        || text.contains("ensure pr")
        || text.contains("gh pr")
        || text.contains("pr automation")
        || text.contains("distributor delivery")
        || text.contains("github delivery")
        || text.contains("worktree cleanup")
        || text.contains("cleanup merged worktree")
        || (contains_word(words, "push") || contains_word(words, "pushed"))
            && has_git_delivery_context(text, words)
        || contains_word(words, "rebase")
            && (contains_word(words, "prerelease") || text.contains("shared branch"))
        || contains_word(words, "merge")
            && (contains_word(words, "prerelease")
                || text.contains("integration branch")
                || text.contains("shared branch"))
}

fn has_git_delivery_context(text: &str, words: &HashSet<&str>) -> bool {
    contains_word(words, "branch")
        || contains_word(words, "origin")
        || contains_word(words, "pr")
        || contains_word(words, "prerelease")
        || contains_word(words, "remote")
        || text.contains("delivery")
        || text.contains("pull request")
}

fn has_non_delivery_work_signal(text: &str, words: &HashSet<&str>) -> bool {
    const WORD_SIGNALS: &[&str] = &[
        "code",
        "coverage",
        "db",
        "doc",
        "fix",
        "hardening",
        "implement",
        "investigate",
        "parser",
        "prompt",
        "refactor",
        "repair",
        "review",
        "runtime",
        "sqlite",
        "test",
        "tui",
    ];
    const PHRASE_SIGNALS: &[&str] = &[
        "planning behavior",
        "validate implementation",
        "validation gap",
    ];

    WORD_SIGNALS
        .iter()
        .any(|signal| contains_word(words, signal))
        || PHRASE_SIGNALS.iter().any(|signal| text.contains(signal))
}

fn contains_word(words: &HashSet<&str>, word: &str) -> bool {
    words.contains(word)
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests {
    use super::test_support::*;

    use std::sync::Arc;

    use anyhow::anyhow;

    use super::*;
    use crate::application::port::outbound::planning_authority_port::NoopPlanningAuthorityPort;
    use crate::application::port::outbound::planning_task_repository_port::{
        NoopPlanningTaskRepositoryPort, PlanningDirectionAuthorityCommit,
        PlanningTaskAuthorityCommit, PlanningTaskRepositoryPort,
    };
    use crate::application::port::outbound::planning_worker_port::{
        PlanningWorkerResponse, test_planning_worker_runtime_envelope,
    };
    use crate::application::port::outbound::planning_workspace_port::{
        PlanningWorkspaceLoadRecord, PlanningWorkspacePort,
    };

    use crate::diagnostics::trace_event_log::AKRA_EVENT_TARGET;
    use crate::domain::planning::RESULT_OUTPUT_FILE_PATH;
    use crate::domain::planning::{
        OriginSessionKind, PostTurnContinuationGate, TaskAcceptanceChannel,
        TaskAcceptanceCriterion, TaskActor,
    };
    use tracing_subscriber::EnvFilter;
    use tracing_subscriber::prelude::*;

    fn with_akra_event_trace<T>(body: impl FnOnce() -> T) -> T {
        let subscriber = tracing_subscriber::registry()
            .with(EnvFilter::new(format!("{AKRA_EVENT_TARGET}=debug")))
            .with(tracing_subscriber::fmt::layer().with_writer(std::io::sink));
        tracing::subscriber::with_default(subscriber, body)
    }

    #[test]
    fn application_rejects_missing_incomplete_and_gapped_worker_runtime_envelopes() {
        let response = |runtime_envelope| PlanningWorkerResponse {
            operation: PlanningWorkerOperation::RefreshQueue,
            thread_id: Some("worker-thread".to_string()),
            turn_id: Some("worker-turn".to_string()),
            runtime_envelope,
            final_agent_message: Some("must not be trusted".to_string()),
            changed_planning_file_paths: Vec::new(),
        };

        let missing = validate_planning_worker_runtime_envelope(
            &response(None),
            PlanningWorkerOperation::RefreshQueue,
        )
        .expect_err("missing runtime truth must fail closed");
        assert!(missing.to_string().contains("runtime envelope"));

        let incomplete = validate_planning_worker_runtime_envelope(
            &response(Some(
                crate::domain::conversation_runtime_envelope::ConversationRuntimeEnvelope::unobserved(),
            )),
            PlanningWorkerOperation::RefreshQueue,
        )
        .expect_err("missing turn request must fail closed");
        assert!(incomplete.to_string().contains("turn request"));

        let mut gapped = test_planning_worker_runtime_envelope();
        gapped.apply_observation_gap(
            crate::domain::conversation_runtime_envelope::ConversationRuntimeObservationGap::settings(),
        );
        let gap = validate_planning_worker_runtime_envelope(
            &response(Some(gapped)),
            PlanningWorkerOperation::RefreshQueue,
        )
        .expect_err("unresolved projection gap must fail closed");
        assert!(gap.to_string().contains("observation gap"));
    }

    #[test]
    fn invalid_worker_runtime_envelope_reconciles_files_without_mutating_authority() {
        let workspace = workspace("invalid-runtime-envelope");
        let repo = Arc::new(NoopPlanningTaskRepositoryPort);
        seed_authority(repo.as_ref(), &workspace);
        let original_result = "# Result Output\n- Preserve accepted content.";
        let workspace_port = Arc::new(RecordingPlanningWorkspacePort::new_with_worker_candidate(
            original_result,
            "# Result Output\n- Worker attempted overwrite.",
        ));
        let worker_message = r#"Worker returned an untrusted task command.

```json
{"planning_task_commands":{"version":1,"commands":[{"op":"create_task","title":"Must not commit","description":"An invalid runtime envelope cannot authorize task mutation.","direction_relation_note":"invalid runtime proof"}]}}
```"#;
        let worker = Arc::new(RecordingPlanningWorkerPort::new(PlanningWorkerResponse {
            operation: PlanningWorkerOperation::RefreshQueue,
            thread_id: Some("worker-thread-invalid".to_string()),
            turn_id: Some("worker-turn-invalid".to_string()),
            runtime_envelope: None,
            final_agent_message: Some(worker_message.to_string()),
            changed_planning_file_paths: vec![RESULT_OUTPUT_FILE_PATH.to_string()],
        }));
        let service = orchestration_service(worker, workspace_port.clone(), repo.clone());

        let error = service
            .refresh_queue_from_reply(PlanningQueueRefreshRequest {
                workspace_directory: &workspace,
                parent_thread_id: Some("parent-thread-invalid"),
                completed_turn_id: "parent-turn-invalid",
                latest_user_message: Some("continue"),
                latest_main_reply: "done",
                previous_handoff_task: None,
                mode: PlanningQueueRefreshMode::FromLatestMainReply,
            })
            .expect_err("invalid runtime truth must fail before task mutation");

        assert!(error.to_string().contains("runtime envelope"));
        assert_eq!(
            workspace_port
                .current_record()
                .result_output_markdown
                .as_deref(),
            Some(original_result)
        );
        assert_eq!(workspace_port.commits().len(), 1);
        let task_snapshot = repo
            .load_task_authority_snapshot(&workspace)
            .expect("task snapshot should load")
            .expect("task snapshot should remain present");
        assert!(task_snapshot.task_authority.tasks.is_empty());
    }

    #[test]
    fn refresh_worker_commits_task_commands_and_restores_protected_files() {
        let workspace = workspace("command-commit");
        let repo = Arc::new(NoopPlanningTaskRepositoryPort);
        seed_authority(repo.as_ref(), &workspace);
        let workspace_port = Arc::new(RecordingPlanningWorkspacePort::new_with_worker_candidate(
            "# Result Output\n- Summarize completed work.",
            "# Result Output\n- Worker attempted overwrite.",
        ));
        let worker_message = r#"Worker planned follow-up.

```json
{"planning_task_commands":{"version":1,"commands":[{"op":"create_task","title":"Cover worker orchestration","description":"Exercise orchestration command commit and reconciliation.","direction_relation_note":"keeps worker orchestration covered"}]}}
```"#;
        let worker = Arc::new(RecordingPlanningWorkerPort::new(PlanningWorkerResponse {
            operation: PlanningWorkerOperation::RefreshQueue,
            thread_id: Some("worker-thread-1".to_string()),
            turn_id: Some("worker-turn-1".to_string()),
            runtime_envelope: Some(test_planning_worker_runtime_envelope()),
            final_agent_message: Some(worker_message.to_string()),
            changed_planning_file_paths: vec![RESULT_OUTPUT_FILE_PATH.to_string()],
        }));
        let service = orchestration_service(worker.clone(), workspace_port.clone(), repo.clone());

        let outcome = service
            .refresh_queue_from_reply(PlanningQueueRefreshRequest {
                workspace_directory: &workspace,
                parent_thread_id: Some("parent-thread-1"),
                completed_turn_id: "parent-turn-1",
                latest_user_message: Some("please continue"),
                latest_main_reply: "done",
                previous_handoff_task: None,
                mode: PlanningQueueRefreshMode::FromLatestMainReply,
            })
            .expect("worker refresh should succeed");

        assert!(outcome.task_authority_changed);
        assert_eq!(
            outcome.worker_summary.as_deref(),
            Some("Worker planned follow-up.")
        );
        assert_eq!(outcome.worker_response.as_deref(), Some(worker_message));
        assert!(outcome.repair_request.is_none());
        assert!(outcome.rejected_summary.is_none());
        assert!(
            outcome
                .notices
                .iter()
                .any(|notice| notice == "planning worker committed 1 task command(s)")
        );
        assert!(
            outcome
                .notices
                .iter()
                .any(|notice| notice
                    == "planning reconciliation restored protected planning files")
        );
        assert!(
            outcome.notices.iter().any(
                |notice| notice == "planning worker refresh summary: Worker planned follow-up."
            )
        );
        assert_eq!(workspace_port.commits().len(), 1);
        assert_eq!(
            workspace_port.commits()[0]
                .result_output_markdown
                .as_deref(),
            Some("# Result Output\n- Summarize completed work.")
        );

        let committed = repo
            .load_task_authority_snapshot(&workspace)
            .expect("task snapshot should load")
            .expect("task snapshot should exist");
        assert_eq!(committed.task_authority.tasks.len(), 1);
        let task = &committed.task_authority.tasks[0];
        assert_eq!(task.title, "Cover worker orchestration");
        assert_eq!(task.created_by, TaskActor::Worker);
        assert_eq!(task.last_updated_by, TaskActor::Worker);
        assert_eq!(task.source_turn_id.as_deref(), Some("worker-turn-1"));
        assert_eq!(
            task.provenance.origin_session_kind,
            Some(OriginSessionKind::Planner)
        );
        assert_eq!(
            task.provenance.thread_id.as_deref(),
            Some("worker-thread-1")
        );
        assert_eq!(task.provenance.turn_id.as_deref(), Some("worker-turn-1"));
        assert_eq!(
            task.provenance.parent_thread_id.as_deref(),
            Some("parent-thread-1")
        );
        assert_eq!(
            task.provenance.parent_turn_id.as_deref(),
            Some("parent-turn-1")
        );

        let requests = worker.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].operation, PlanningWorkerOperation::RefreshQueue);
        assert_eq!(requests[0].workspace_directory, workspace);
        assert!(requests[0].prompt.contains("please continue"));
        assert!(requests[0].prompt.contains("source_of_truth=accepted DB"));
    }

    #[test]
    fn worker_commit_does_not_adopt_operator_revision_from_before_its_mutation() {
        let workspace = workspace("operator-before-worker-commit");
        let repo = Arc::new(NoopPlanningTaskRepositoryPort);
        seed_authority(repo.as_ref(), &workspace);
        let files = Arc::new(RecordingPlanningWorkspacePort::new("Accepted A"));
        let worker_message = r#"Worker planned follow-up.

```json
{"planning_task_commands":{"version":1,"commands":[{"op":"create_task","title":"Preserve operator approval","description":"Apply task command without rolling back newer accepted support files.","direction_relation_note":"covers concurrent approval"}]}}
```"#;
        let worker = Arc::new(RecordingPlanningWorkerPort::new(PlanningWorkerResponse {
            operation: PlanningWorkerOperation::RefreshQueue,
            thread_id: Some("worker-thread-race".to_owned()),
            turn_id: Some("worker-turn-race".to_owned()),
            runtime_envelope: Some(test_planning_worker_runtime_envelope()),
            final_agent_message: Some(worker_message.to_owned()),
            changed_planning_file_paths: vec![RESULT_OUTPUT_FILE_PATH.to_owned()],
        }));
        let mut service = orchestration_service(worker, files.clone(), repo.clone());
        let operator_repo = repo.clone();
        let operator_files = files.clone();
        let operator_workspace = workspace.clone();
        service.before_result_application = Some(Arc::new(move || {
            let snapshot = operator_repo
                .load_direction_authority_snapshot(&operator_workspace)
                .unwrap()
                .unwrap();
            let mut approved = snapshot.directions;
            approved.directions[0].summary = "New operator-approved direction".to_owned();
            operator_repo
                .commit_direction_authority_snapshot(
                    &operator_workspace,
                    PlanningDirectionAuthorityCommit {
                        observed_planning_revision: Some(snapshot.planning_revision),
                        directions: &approved,
                        authority_mutation_owner_token: None,
                    },
                )
                .unwrap();
            operator_files
                .commit_planning_workspace_files(
                    &operator_workspace,
                    &PlanningWorkspaceLoadRecord {
                        result_output_markdown: Some("Accepted B".to_owned()),
                    },
                )
                .unwrap();
        }));
        let outcome = service
            .refresh_queue_from_reply(PlanningQueueRefreshRequest {
                workspace_directory: &workspace,
                parent_thread_id: Some("parent-thread-race"),
                completed_turn_id: "parent-turn-race",
                latest_user_message: Some("continue"),
                latest_main_reply: "done",
                previous_handoff_task: None,
                mode: PlanningQueueRefreshMode::FromLatestMainReply,
            })
            .unwrap();
        assert!(
            outcome.task_authority_changed,
            "the worker command remains valid on the new authority"
        );
        assert!(
            outcome
                .notices
                .iter()
                .any(|notice| notice.contains("accepted planning revision change"))
        );
        assert_eq!(
            files.current_record().result_output_markdown.as_deref(),
            Some("Accepted B")
        );
        assert_eq!(
            files.commits().len(),
            1,
            "only the operator write is allowed"
        );
    }

    #[test]
    fn superseded_permit_between_worker_return_and_host_apply_preserves_authority() {
        let workspace = workspace("superseded-before-host-apply");
        let repo = Arc::new(NoopPlanningTaskRepositoryPort);
        seed_authority(repo.as_ref(), &workspace);
        let workspace_port = Arc::new(RecordingPlanningWorkspacePort::new(
            "# Result Output\n- Preserve this state.",
        ));
        let worker_message = r#"Worker planned stale follow-up.

```json
{"planning_task_commands":{"version":1,"commands":[{"op":"create_task","title":"Must not commit","description":"A superseded worker result cannot mutate accepted authority.","direction_relation_note":"stale continuation"}]}}
```"#;
        let worker = Arc::new(RecordingPlanningWorkerPort::new(PlanningWorkerResponse {
            operation: PlanningWorkerOperation::RefreshQueue,
            thread_id: Some("stale-worker-thread".to_string()),
            turn_id: Some("stale-worker-turn".to_string()),
            runtime_envelope: Some(test_planning_worker_runtime_envelope()),
            final_agent_message: Some(worker_message.to_string()),
            changed_planning_file_paths: Vec::new(),
        }));
        let mut service = orchestration_service(worker, workspace_port.clone(), repo.clone());
        let entered = Arc::new(std::sync::Barrier::new(2));
        let release = Arc::new(std::sync::Barrier::new(2));
        let hook_entered = entered.clone();
        let hook_release = release.clone();
        service.before_result_application = Some(Arc::new(move || {
            hook_entered.wait();
            hook_release.wait();
        }));
        let gate = PostTurnContinuationGate::default();
        let permit = gate.capture();
        let request_workspace = workspace.clone();
        let handle = std::thread::spawn(move || {
            service.refresh_queue_from_reply_with_permit(
                PlanningQueueRefreshRequest {
                    workspace_directory: &request_workspace,
                    parent_thread_id: Some("parent-thread"),
                    completed_turn_id: "parent-turn",
                    latest_user_message: Some("continue"),
                    latest_main_reply: "done",
                    previous_handoff_task: None,
                    mode: PlanningQueueRefreshMode::FromLatestMainReply,
                },
                &permit,
            )
        });

        entered.wait();
        gate.advance();
        release.wait();
        let error = handle
            .join()
            .expect("worker refresh thread should finish")
            .expect_err("superseded result must not be applied");

        assert!(
            error
                .to_string()
                .contains("before worker result application")
        );
        let task_snapshot = repo
            .load_task_authority_snapshot(&workspace)
            .expect("task authority should load")
            .expect("seeded task authority should remain");
        assert!(task_snapshot.task_authority.tasks.is_empty());
        assert!(workspace_port.commits().is_empty());
    }

    #[test]
    fn superseded_worker_reconciliation_preserves_concurrent_operator_file_edit() {
        let workspace = workspace("superseded-file-reconciliation");
        let repo = Arc::new(NoopPlanningTaskRepositoryPort);
        seed_authority(repo.as_ref(), &workspace);
        let workspace_port = Arc::new(RecordingPlanningWorkspacePort::new_with_worker_candidate(
            "# Result Output\n- Pre-turn snapshot.",
            "# Result Output\n- Late worker candidate.",
        ));
        workspace_port.mutate_before_next_cas(PlanningWorkspaceLoadRecord {
            result_output_markdown: Some("# Result Output\n- Operator edit.".to_string()),
        });
        let gate = PostTurnContinuationGate::default();
        let callback_gate = gate.clone();
        let worker = Arc::new(RecordingPlanningWorkerPort::new_with_after_run(
            PlanningWorkerResponse {
                operation: PlanningWorkerOperation::RefreshQueue,
                thread_id: Some("late-worker-thread".to_string()),
                turn_id: Some("late-worker-turn".to_string()),
                runtime_envelope: Some(test_planning_worker_runtime_envelope()),
                final_agent_message: Some("late worker result".to_string()),
                changed_planning_file_paths: vec![RESULT_OUTPUT_FILE_PATH.to_string()],
            },
            Arc::new(move || {
                callback_gate.advance();
            }),
        ));
        let service = orchestration_service(worker, workspace_port.clone(), repo);
        let permit = gate.capture();

        let error = service
            .refresh_queue_from_reply_with_permit(
                PlanningQueueRefreshRequest {
                    workspace_directory: &workspace,
                    parent_thread_id: Some("parent-thread"),
                    completed_turn_id: "parent-turn",
                    latest_user_message: Some("continue"),
                    latest_main_reply: "done",
                    previous_handoff_task: None,
                    mode: PlanningQueueRefreshMode::FromLatestMainReply,
                },
                &permit,
            )
            .expect_err("superseded worker must not apply its late result");

        assert!(
            error
                .to_string()
                .contains("superseded during planning worker execution")
        );
        assert!(workspace_port.commits().is_empty());
        assert_eq!(
            workspace_port
                .current_record()
                .result_output_markdown
                .as_deref(),
            Some("# Result Output\n- Operator edit.")
        );
    }

    #[test]
    fn invalid_worker_task_commands_build_repair_request_without_mutating_authority() {
        let workspace = workspace("invalid-command");
        let repo = Arc::new(NoopPlanningTaskRepositoryPort);
        seed_authority(repo.as_ref(), &workspace);
        let workspace_port = Arc::new(RecordingPlanningWorkspacePort::new(
            "# Result Output\n- Summarize completed work.",
        ));
        let worker_message = r#"The worker tried to update planning.

```json
{"planning_task_commands":{"version":1,"commands":[{"create_task":{"title":"Missing op"}}]}}
```"#;
        let worker = Arc::new(RecordingPlanningWorkerPort::new(PlanningWorkerResponse {
            operation: PlanningWorkerOperation::RefreshQueue,
            thread_id: Some("worker-thread-2".to_string()),
            turn_id: Some("worker-turn-2".to_string()),
            runtime_envelope: Some(test_planning_worker_runtime_envelope()),
            final_agent_message: Some(worker_message.to_string()),
            changed_planning_file_paths: Vec::new(),
        }));
        let service = orchestration_service(worker, workspace_port.clone(), repo.clone());

        let outcome = service
            .refresh_queue_from_reply(PlanningQueueRefreshRequest {
                workspace_directory: &workspace,
                parent_thread_id: Some("parent-thread-2"),
                completed_turn_id: "parent-turn-2",
                latest_user_message: None,
                latest_main_reply: "done",
                previous_handoff_task: None,
                mode: PlanningQueueRefreshMode::FromLatestMainReply,
            })
            .expect("invalid command payload should be converted into repair request");

        assert!(!outcome.task_authority_changed);
        assert_eq!(
            outcome.worker_summary.as_deref(),
            Some("The worker tried to update planning.")
        );
        assert!(outcome.rejected_summary.is_some_and(|summary| {
            summary.contains("planning worker returned invalid planning_task_commands")
                && summary.contains("missing field `op`")
        }));
        let repair_request = outcome
            .repair_request
            .expect("invalid commands should produce a repair request");
        assert!(
            repair_request
                .failure_summary
                .contains("missing field `op`")
        );
        assert!(
            repair_request
                .accepted_task_authority_json
                .contains("\"tasks\": []")
        );
        assert!(
            repair_request
                .accepted_queue_projection_json
                .contains("\"next_task\": null")
        );
        assert!(
            repair_request
                .rejected_task_authority_json
                .as_deref()
                .is_some_and(|payload| payload.contains("\"planning_task_commands\""))
        );
        assert!(
            outcome
                .notices
                .iter()
                .any(|notice| notice.contains("missing field `op`"))
        );
        assert!(workspace_port.commits().is_empty());
        assert!(
            repo.load_task_authority_snapshot(&workspace)
                .expect("task snapshot should load")
                .expect("task snapshot should exist")
                .task_authority
                .tasks
                .is_empty()
        );
    }

    #[test]
    fn valid_worker_task_commands_that_fail_domain_validation_build_repair_request() {
        let workspace = workspace("command-validation");
        let repo = Arc::new(NoopPlanningTaskRepositoryPort);
        seed_authority(repo.as_ref(), &workspace);
        let workspace_port = Arc::new(RecordingPlanningWorkspacePort::new(
            "# Result Output\n- Summarize completed work.",
        ));
        let worker_message = r#"Worker proposed a task for a missing direction.

```json
{"planning_task_commands":{"version":1,"commands":[{"op":"create_task","direction_id":"missing-direction","title":"Unroutable task","description":"This command is structurally valid but invalid for the accepted direction authority."}]}}
```"#;
        let worker = Arc::new(RecordingPlanningWorkerPort::new(PlanningWorkerResponse {
            operation: PlanningWorkerOperation::RefreshQueue,
            thread_id: Some("worker-thread-validation".to_string()),
            turn_id: Some("worker-turn-validation".to_string()),
            runtime_envelope: Some(test_planning_worker_runtime_envelope()),
            final_agent_message: Some(worker_message.to_string()),
            changed_planning_file_paths: Vec::new(),
        }));
        let service = orchestration_service(worker, workspace_port.clone(), repo.clone());

        let outcome = service
            .refresh_queue_from_reply(PlanningQueueRefreshRequest {
                workspace_directory: &workspace,
                parent_thread_id: Some("parent-thread-validation"),
                completed_turn_id: "parent-turn-validation",
                latest_user_message: None,
                latest_main_reply: "done",
                previous_handoff_task: None,
                mode: PlanningQueueRefreshMode::FromLatestMainReply,
            })
            .expect("validation failure should be converted into repair request");

        assert!(!outcome.task_authority_changed);
        assert!(outcome.repair_request.is_some());
        assert!(outcome.rejected_summary.is_some_and(|summary| {
            summary.contains("planning worker task commands failed validation")
                && summary.contains("missing-direction")
        }));
        assert!(
            outcome
                .notices
                .iter()
                .any(|notice| notice.contains("failed validation"))
        );
        assert!(workspace_port.commits().is_empty());
        assert!(
            repo.load_task_authority_snapshot(&workspace)
                .expect("task snapshot should load")
                .expect("task snapshot should exist")
                .task_authority
                .tasks
                .is_empty()
        );
    }

    #[test]
    fn official_completion_ignores_delivery_only_follow_up_task_commands() {
        let workspace = workspace("official-completion-delivery-follow-up");
        let repo = Arc::new(NoopPlanningTaskRepositoryPort);
        seed_authority(repo.as_ref(), &workspace);
        let workspace_port = Arc::new(RecordingPlanningWorkspacePort::new(
            "# Result Output\n- Summarize completed work.",
        ));
        let worker_message = r#"Recorded official completion.

```json
{"planning_task_commands":{"version":1,"commands":[{"op":"create_task","title":"Push branch, open PR, and merge prerelease","description":"Delivery-only follow-up for push, PR creation, and merge into prerelease.","direction_relation_note":"delivery handoff after the completed slot","status":"ready"}]}}
```"#;
        let worker = Arc::new(RecordingPlanningWorkerPort::new(PlanningWorkerResponse {
            operation: PlanningWorkerOperation::RefreshQueue,
            thread_id: Some("worker-thread-delivery".to_string()),
            turn_id: Some("worker-turn-delivery".to_string()),
            runtime_envelope: Some(test_planning_worker_runtime_envelope()),
            final_agent_message: Some(worker_message.to_string()),
            changed_planning_file_paths: Vec::new(),
        }));
        let service = orchestration_service(worker.clone(), workspace_port, repo.clone());
        let contract = official_completion_contract();

        let outcome = with_akra_event_trace(|| {
            service.refresh_queue_from_official_completion(
                PlanningOfficialCompletionRefreshRequest {
                    workspace_directory: &workspace,
                    parent_thread_id: Some("parent-thread-delivery"),
                    latest_user_message: Some("finish the queued task"),
                    latest_main_reply: "Implementation complete; distributor will handle delivery.",
                    previous_handoff_task: None,
                    contract: &contract,
                },
            )
        })
        .expect("official completion refresh should ignore delivery-only follow-up");

        assert!(!outcome.task_authority_changed);
        assert!(outcome.repair_request.is_none());
        assert!(
            outcome
                .notices
                .iter()
                .any(|notice| notice.contains("ignored 1 delivery-only follow-up"))
        );
        assert!(
            repo.load_task_authority_snapshot(&workspace)
                .expect("task snapshot should load")
                .expect("task snapshot should exist")
                .task_authority
                .tasks
                .is_empty()
        );
        let requests = worker.requests();
        assert_eq!(requests.len(), 1);
        assert!(
            requests[0]
                .prompt
                .contains("Akra distributor owns that after official completion")
        );
    }

    fn criterion(essential: bool) -> TaskAcceptanceCriterion {
        TaskAcceptanceCriterion {
            id: "checked".into(),
            scenario: "The change passes the check.".into(),
            channel: TaskAcceptanceChannel::Command,
            essential,
            verification_recipe: None,
        }
    }

    /// 맡긴 일 하나와 보통 작업 하나가 있는 장부이다. 계획 작업자는 부를 때마다 새 작업을 만든다.
    struct HandedLedger {
        workspace: String,
        repo: Arc<NoopPlanningTaskRepositoryPort>,
        worker: Arc<RecordingPlanningWorkerPort>,
        service: PlanningWorkerOrchestrationService,
        handed: String,
        ordinary: String,
    }

    impl HandedLedger {
        fn new(label: &str) -> Self {
            let workspace = workspace(label);
            let repo = Arc::new(NoopPlanningTaskRepositoryPort);
            seed_authority(repo.as_ref(), &workspace);
            let message = r#"Recorded.

```json
{"planning_task_commands":{"version":1,"commands":[{"op":"create_task","title":"Follow up","description":"Use the borrowed text.","direction_relation_note":"follow-up","status":"ready"}]}}
```"#;
            let worker = Arc::new(RecordingPlanningWorkerPort::new(PlanningWorkerResponse {
                operation: PlanningWorkerOperation::RefreshQueue,
                thread_id: Some("worker-thread".to_string()),
                turn_id: Some("worker-turn".to_string()),
                runtime_envelope: Some(test_planning_worker_runtime_envelope()),
                final_agent_message: Some(message.to_string()),
                changed_planning_file_paths: Vec::new(),
            }));
            let files = Arc::new(RecordingPlanningWorkspacePort::new("# Result Output"));
            let service = orchestration_service(worker.clone(), files, repo.clone());
            let create = |title, text| {
                PlanningTaskMutationCommand::CreateTask(create_task_input(title, text))
            };
            let mut ledger = Self {
                workspace,
                repo,
                worker,
                service,
                handed: String::new(),
                ordinary: String::new(),
            };
            let ids = ledger.mutate(vec![
                create("Handed title", "borrowed text"),
                create("Ordinary title", "ordinary text"),
            ]);
            [ledger.handed, ledger.ordinary] = ids.try_into().unwrap();
            ledger
                .repo
                .set_handed_task_ids(&ledger.workspace, Some(&[&ledger.handed]));
            ledger
        }

        fn mutate(&self, commands: Vec<PlanningTaskMutationCommand>) -> Vec<String> {
            self.service
                .task_mutation_service
                .apply_commands(PlanningTaskMutationRequest {
                    workspace_directory: self.workspace.clone(),
                    source: PlanningTaskMutationSource::User,
                    legacy_source_turn_id: None,
                    provenance: TaskMutationProvenance::new(OriginSessionKind::Main),
                    commands,
                })
                .unwrap()
                .committed_task_ids
        }

        fn complete(&self, task_id: &str) -> Result<PlanningWorkerRunOutcome> {
            let mut contract = official_completion_contract();
            contract.completion.task_id = task_id.to_string();
            self.service.refresh_queue_from_official_completion(
                PlanningOfficialCompletionRefreshRequest {
                    workspace_directory: &self.workspace,
                    parent_thread_id: None,
                    latest_user_message: None,
                    latest_main_reply: "The answer repeats the borrowed text.",
                    previous_handoff_task: None,
                    contract: &contract,
                },
            )
        }

        fn statuses(&self) -> Vec<TaskStatus> {
            let stored = self.repo.load_task_authority_snapshot(&self.workspace);
            let tasks = stored.unwrap().unwrap().task_authority.tasks;
            tasks.into_iter().map(|task| task.status).collect()
        }

        fn refresh_prompt(&self) -> String {
            self.service
                .render_refresh_queue_prompt(&PlanningQueueRefreshRequest {
                    workspace_directory: &self.workspace,
                    parent_thread_id: None,
                    completed_turn_id: "turn",
                    latest_user_message: None,
                    latest_main_reply: "done",
                    previous_handoff_task: None,
                    mode: PlanningQueueRefreshMode::FromLatestMainReply,
                })
        }

        fn repair(&self) -> Result<PlanningRepairRequest> {
            let rejected =
                self.service
                    .build_rejected_command_result(&self.workspace, "rejected", None)?;
            Ok(rejected.repair_request.unwrap())
        }
    }

    /// 맡긴 일의 답은 계획 작업자에게 가지 않고, 새 작업도 생기지 않는다 (#4713). 보통 작업은 전과 같다.
    #[test]
    fn handed_work_ends_without_the_planning_worker() {
        let ledger = HandedLedger::new("handed-completion");

        let outcome = ledger.complete(&ledger.handed).unwrap();
        assert!(outcome.task_authority_changed);
        assert!(outcome.repair_request.is_none());
        assert!(ledger.worker.requests().is_empty());
        assert_eq!(ledger.statuses(), [TaskStatus::Done, TaskStatus::Ready]);

        ledger.complete(&ledger.ordinary).unwrap();
        let requests = ledger.worker.requests();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].prompt.contains("The answer repeats"));
        assert_eq!(ledger.statuses().len(), 3);
    }

    #[test]
    fn handed_work_that_a_person_closed_stays_closed() {
        let ledger = HandedLedger::new("handed-closed");
        ledger.mutate(vec![PlanningTaskMutationCommand::UpdateTask(
            PlanningTaskUpdateInput {
                task_id: ledger.handed.clone(),
                status: Some(TaskStatus::Cancelled),
                ..Default::default()
            },
        )]);

        for task_id in [ledger.handed.as_str(), "removed-task"] {
            ledger
                .repo
                .set_handed_task_ids(&ledger.workspace, Some(&[task_id]));
            assert!(!ledger.complete(task_id).unwrap().task_authority_changed);
        }
        assert_eq!(
            ledger.statuses(),
            [TaskStatus::Cancelled, TaskStatus::Ready]
        );
        assert!(ledger.worker.requests().is_empty());
    }

    /// 맡긴 일에는 완료 기준이 없다. 사람이 필수 기준을 더했으면 검사가 실패한 실행도 여기까지 온다. 그러면 끝났다고 적지 않는다.
    #[test]
    fn handed_work_with_an_essential_criterion_is_left_to_a_person() {
        for (essential, status) in [(true, TaskStatus::Ready), (false, TaskStatus::Done)] {
            let ledger = HandedLedger::new("handed-criterion");
            let stored = ledger.repo.load_task_authority_snapshot(&ledger.workspace);
            ledger.mutate(vec![PlanningTaskMutationCommand::UpdateTask(
                PlanningTaskUpdateInput {
                    task_id: ledger.handed.clone(),
                    acceptance: Some(vec![criterion(essential)]),
                    expected_planning_revision: Some(stored.unwrap().unwrap().planning_revision),
                    ..Default::default()
                },
            )]);

            ledger.complete(&ledger.handed).unwrap();
            assert_eq!(ledger.statuses(), [status, TaskStatus::Ready]);
            assert!(ledger.worker.requests().is_empty());
        }
    }

    /// 완료를 반영하는 사이의 언제 기준이 더해져도 같다. 판단한 뒤 적기 전에 더해지면 다시 판단한다.
    #[test]
    fn a_criterion_that_arrives_while_handed_work_ends_is_not_missed() {
        let mut ends = Vec::new();
        for reads in 1..=8 {
            let ledger = HandedLedger::new("handed-criterion-race");
            let (workspace, handed) = (ledger.workspace.clone(), ledger.handed.clone());
            let add_criterion = move || {
                let repo = NoopPlanningTaskRepositoryPort;
                let stored = repo.load_task_authority_snapshot(&workspace).unwrap();
                let mut stored = stored.unwrap();
                let mut tasks = stored.task_authority.tasks.iter_mut();
                let task = tasks.find(|task| task.id == handed).unwrap();
                if task.status.is_terminal() {
                    return;
                }
                task.acceptance = vec![criterion(true)];
                task.acceptance_revision = 1;
                let commit = PlanningTaskAuthorityCommit {
                    observed_planning_revision: Some(stored.planning_revision),
                    task_authority: &stored.task_authority,
                    queue_projection: &stored.queue_projection,
                };
                repo.commit_task_authority_snapshot(&workspace, commit)
                    .unwrap();
            };
            ledger
                .repo
                .after_task_read(&ledger.workspace, reads, add_criterion);

            ledger.complete(&ledger.handed).unwrap();
            let stored = ledger.repo.load_task_authority_snapshot(&ledger.workspace);
            let task = stored.unwrap().unwrap().task_authority.tasks.remove(0);
            let done = task.status == TaskStatus::Done;
            assert_eq!(done, task.acceptance.is_empty(), "after read {reads}");
            ends.push(done);
        }
        assert!(ends.contains(&true) && ends.contains(&false), "{ends:?}");
    }

    /// 다른 작업의 갱신과 고침에서도 같다. 제목도 다른 프로젝트를 본 봇이 쓴 글이다.
    #[test]
    fn the_planning_worker_reads_no_text_of_handed_work() {
        let ledger = HandedLedger::new("handed-ledger");
        let repair = ledger.repair().unwrap();
        let repair = repair.accepted_task_authority_json + &repair.accepted_queue_projection_json;
        for text in [ledger.refresh_prompt(), repair] {
            assert!(text.contains("ordinary text"), "{text}");
            assert!(text.contains(r#""task_title": "Ordinary title""#), "{text}");
            for withheld in ["borrowed text", "Handed title", ledger.handed.as_str()] {
                assert!(!text.contains(withheld), "{withheld}: {text}");
            }
        }
    }

    /// 맡긴 일인지 모르면 맡긴 일로 본다. 빌린 글도, 답도 나가지 않는다.
    #[test]
    fn nothing_goes_to_the_planning_worker_when_handed_work_is_unknown() {
        let ledger = HandedLedger::new("handed-unknown");
        ledger.repo.set_handed_task_ids(&ledger.workspace, None);

        assert!(ledger.complete(&ledger.ordinary).is_err());
        assert!(ledger.worker.requests().is_empty());
        assert_eq!(ledger.statuses(), [TaskStatus::Ready, TaskStatus::Ready]);
        assert!(ledger.repair().is_err());
        let prompt = ledger.refresh_prompt();
        assert!(!prompt.contains("borrowed text"), "{prompt}");
    }

    #[test]
    fn official_refresh_cleanup_error_preserves_heartbeat_and_claim_failures() {
        let error = combine_official_refresh_cleanup_results(
            Err(anyhow!("heartbeat join failed")),
            Err(anyhow!("claim transaction failed")),
            OfficialRefreshClaimDisposition::Cancel,
        )
        .expect_err("both cleanup failures should surface");

        let detail = error.to_string();
        assert!(detail.contains("heartbeat join failed"));
        assert!(detail.contains("official refresh claim cancel also failed"));
        assert!(detail.contains("claim transaction failed"));
    }

    #[test]
    fn delivery_only_filter_does_not_treat_product_push_work_as_delivery() {
        let delivery_only = create_task_input(
            "Push branch and open PR",
            "Delivery-only follow-up for branch push and pull request creation.",
        );
        let product_work = create_task_input(
            "Add push notification support",
            "Implement product behavior for notification delivery.",
        );
        let delivery_only_with_product_word = create_task_input(
            "Push product branch and open PR",
            "Delivery-only follow-up for product branch push and pull request creation.",
        );
        let implementation_work = create_task_input(
            "Fix delivery-only follow-up classification",
            "Review and adjust the official completion command filter.",
        );

        assert!(is_delivery_only_follow_up_task(&delivery_only));
        assert!(is_delivery_only_follow_up_task(
            &delivery_only_with_product_word
        ));
        assert!(!is_delivery_only_follow_up_task(&product_work));
        assert!(!is_delivery_only_follow_up_task(&implementation_work));
    }

    #[test]
    fn delivery_only_filter_covers_boundary_synonyms_and_mixed_command_sets() {
        let pull_request_work = create_task_input(
            "Ensure PR",
            "Ensure pull request exists for the completed work.",
        );
        let pushed_remote_work = create_task_input(
            "Pushed result branch",
            "Pushed origin branch and update remote delivery state.",
        );
        let rebase_work = create_task_input(
            "Rebase shared branch",
            "Rebase prerelease after the distributor delivery step.",
        );
        let merge_work = create_task_input(
            "Merge integration branch",
            "Merge the completed branch into the integration branch.",
        );
        let code_work = create_task_input(
            "Implement queue parser",
            "Write parser code even though the change also mentions a pull request.",
        );

        assert!(is_delivery_only_follow_up_task(&pull_request_work));
        assert!(is_delivery_only_follow_up_task(&pushed_remote_work));
        assert!(is_delivery_only_follow_up_task(&rebase_work));
        assert!(is_delivery_only_follow_up_task(&merge_work));
        assert!(!is_delivery_only_follow_up_task(&code_work));

        let (accepted_commands, ignored_count) = filter_worker_task_commands(
            vec![
                PlanningTaskMutationCommand::CreateTask(pull_request_work),
                PlanningTaskMutationCommand::CreateTask(code_work),
            ],
            WorkerTaskCommandPolicy::IgnoreDeliveryOnlyFollowUps,
        );

        assert_eq!(ignored_count, 1);
        assert_eq!(accepted_commands.len(), 1);
        assert!(matches!(
            accepted_commands.as_slice(),
            [PlanningTaskMutationCommand::CreateTask(input)] if input.title == "Implement queue parser"
        ));
    }

    #[test]
    fn authority_status_and_reconciliation_merge_keep_operational_details() {
        assert_eq!(authority_load_status::<()>(Ok(Some(()))), "loaded");
        assert_eq!(authority_load_status::<()>(Ok(None)), "missing");
        assert_eq!(
            authority_load_status::<()>(Err(anyhow!("db unavailable"))),
            "error: db unavailable"
        );

        let primary = PlanningReconciliationResult {
            notices: vec!["authority notice".to_string()],
            rejected_task_authority: true,
            queue_projection_action: Some(
                crate::application::service::planning::repair::reconciliation::PlanningQueueProjectionAction::RebuiltFromAcceptedPlanning,
            ),
            auto_follow_block_reason: Some("authority blocked".to_string()),
            ..PlanningReconciliationResult::default()
        };
        let secondary = PlanningReconciliationResult {
            notices: vec!["file notice".to_string()],
            rejected_task_authority: false,
            auto_follow_block_reason: Some("file blocked".to_string()),
            ..PlanningReconciliationResult::default()
        };

        let merged = merge_reconciliation_results(primary, secondary);

        assert_eq!(
            merged.notices,
            vec!["authority notice".to_string(), "file notice".to_string()]
        );
        assert!(merged.rejected_task_authority);
        assert_eq!(
            merged.auto_follow_block_reason.as_deref(),
            Some("authority blocked")
        );
        assert!(merged.queue_projection_action.is_some());
    }

    fn orchestration_service(
        worker: Arc<dyn PlanningWorkerPort>,
        workspace_port: Arc<dyn PlanningWorkspacePort>,
        repo: Arc<NoopPlanningTaskRepositoryPort>,
    ) -> PlanningWorkerOrchestrationService {
        orchestration_service_with_authority(
            worker,
            workspace_port,
            repo,
            Arc::new(NoopPlanningAuthorityPort::default()),
        )
    }

    fn official_completion_contract() -> PlanningOfficialCompletionRefreshContract {
        official_completion_contract_with_order(7)
    }

    fn create_task_input(title: &str, description: &str) -> PlanningTaskCreateInput {
        PlanningTaskCreateInput {
            acceptance: None,
            direction_id: None,
            direction_relation_note: Some("supports direction".to_string()),
            title: title.to_string(),
            description: Some(description.to_string()),
            status: Some(crate::domain::planning::TaskStatus::Ready),
            base_priority: None,
            dynamic_priority_delta: None,
            priority_reason: None,
            depends_on: Vec::new(),
            blocked_by: Vec::new(),
        }
    }
}
