use crate::application::service::planning::runtime::facade::PlanningRuntimeFacadeService;
use crate::application::service::planning::runtime::intake::{
    PlanningTaskIntakeProposal, PlanningTaskIntakeRequest, PlanningTaskIntakeService,
};
use crate::diagnostics::event_log;
use crate::domain::planning::{
    ManualPromptIntakeOutcome as DomainManualPromptIntakeOutcome,
    ManualPromptIntakeRequest as DomainManualPromptIntakeRequest,
    ManualPromptMainSessionHandoff as DomainManualPromptMainSessionHandoff, OriginSessionKind,
    TaskDefinition, TaskHandoff as DomainTaskHandoff, TaskMutationProvenance,
};
use serde_json::json;

pub type ManualPromptIntakeRequest = DomainManualPromptIntakeRequest;
pub type ManualPromptMainSessionHandoff = DomainManualPromptMainSessionHandoff;
pub type ManualPromptIntakeOutcome = DomainManualPromptIntakeOutcome;

#[derive(Clone)]
/*
 * ManualPromptIntakeService는 수동 prompt와 main-session 사이의 hidden preflight다.
 * 비어 있지 않은 operator prompt는 의미를 임의 분류하지 않고 task authority로 보낸 뒤
 * main-session에는 작은 handoff만 전달한다.
 */
pub struct ManualPromptIntakeService {
    task_intake: PlanningTaskIntakeService,
    runtime_facade: PlanningRuntimeFacadeService,
}

impl ManualPromptIntakeService {
    pub fn new(
        task_intake: PlanningTaskIntakeService,
        runtime_facade: PlanningRuntimeFacadeService,
    ) -> Self {
        Self {
            task_intake,
            runtime_facade,
        }
    }

    #[tracing::instrument(level = "trace", skip(self, request))]
    #[cfg(any(test, feature = "test-support"))]
    pub fn prepare_manual_turn(
        &self,
        request: ManualPromptIntakeRequest,
    ) -> ManualPromptIntakeOutcome {
        self.prepare_manual_turn_guarded(request, &|| true)
    }

    pub(crate) fn prepare_manual_turn_guarded(
        &self,
        request: ManualPromptIntakeRequest,
        is_current: &dyn Fn() -> bool,
    ) -> ManualPromptIntakeOutcome {
        let transcript_text = request.raw_prompt.trim().to_string();
        if transcript_text.is_empty() {
            return ManualPromptIntakeOutcome::Rejected {
                reason: "manual prompt is empty".to_string(),
            };
        }

        event_log::emit_lazy("manual_intake_started", || {
            json!({
                "workspace_directory": &request.workspace_directory,
                "prompt_chars": transcript_text.chars().count(),
            })
        });

        let outcome = self.commit_prompt_as_task(&request, &transcript_text, is_current);
        match &outcome {
            ManualPromptIntakeOutcome::TaskCommitted {
                committed_task_id,
                committed_planning_revision,
                handoff,
            } => event_log::emit_lazy("manual_intake_committed", || {
                json!({
                    "workspace_directory": &request.workspace_directory,
                    "task_id": committed_task_id,
                    "planning_revision": committed_planning_revision,
                    "handoff_task_id": handoff.task.as_ref().map(|task| task.task_id.as_str()),
                })
            }),
            ManualPromptIntakeOutcome::Failed { reason } => {
                event_log::emit_lazy("manual_intake_failed", || {
                    json!({
                        "workspace_directory": &request.workspace_directory,
                        "reason": reason,
                    })
                });
            }
            _ => {}
        }
        outcome
    }

    fn commit_prompt_as_task(
        &self,
        request: &ManualPromptIntakeRequest,
        transcript_text: &str,
        is_current: &dyn Fn() -> bool,
    ) -> ManualPromptIntakeOutcome {
        if !is_current() {
            return cancelled_manual_intake();
        }
        let intake_request = PlanningTaskIntakeRequest {
            workspace_directory: request.workspace_directory.clone(),
            raw_prompt: transcript_text.to_string(),
            legacy_source_turn_id: request.legacy_source_turn_id.clone(),
            provenance: TaskMutationProvenance::new(OriginSessionKind::ManualIntake).with_parent(
                request.parent_thread_id.clone(),
                request.parent_turn_id.clone(),
            ),
            requested_direction_id: None,
            observed_planning_revision: None,
        };
        let proposal = match self.prepare_task_intake_with_retry(intake_request) {
            Ok(proposal) => proposal,
            Err(error) => {
                return ManualPromptIntakeOutcome::Failed {
                    reason: format!("manual intake prepare failed: {error}"),
                };
            }
        };
        if !is_current() {
            return cancelled_manual_intake();
        }
        let commit = match self.task_intake.commit_task_intake_with_task(&proposal) {
            Ok(commit) => commit,
            Err(error) => {
                return ManualPromptIntakeOutcome::Failed {
                    reason: format!("manual intake commit failed: {error}"),
                };
            }
        };
        let handoff = self.runtime_facade.build_manual_intake_task_handoff(
            &commit.committed_task,
            &proposal.draft.direction_title,
            transcript_text,
        );
        ManualPromptIntakeOutcome::TaskCommitted {
            committed_task_id: commit.result.committed_task_id,
            committed_planning_revision: commit.result.committed_planning_revision,
            handoff: ManualPromptMainSessionHandoff {
                prompt: handoff.prompt,
                transcript_text: transcript_text.to_string(),
                task: Some(handoff.task),
            },
        }
    }

    fn prepare_task_intake_with_retry(
        &self,
        request: PlanningTaskIntakeRequest,
    ) -> anyhow::Result<PlanningTaskIntakeProposal> {
        // Preparation is read-only, so one retry can absorb a transient authority read without
        // risking a duplicate task. The revision-aware commit below remains single-shot.
        match self.task_intake.prepare_task_intake(request.clone()) {
            Ok(proposal) => Ok(proposal),
            Err(_) => self.task_intake.prepare_task_intake(request),
        }
    }
}

fn cancelled_manual_intake() -> ManualPromptIntakeOutcome {
    ManualPromptIntakeOutcome::Rejected {
        reason: "manual prompt preparation was cancelled".to_string(),
    }
}

pub(super) fn manual_intake_handoff_from_task(
    task: &TaskDefinition,
    _direction_title: &str,
) -> DomainTaskHandoff {
    DomainTaskHandoff {
        task_id: task.id.trim().to_string(),
        task_title: task.title.trim().to_string(),
        direction_id: task.direction_id.trim().to_string(),
        combined_priority: task.combined_priority(),
        updated_at: task.updated_at.trim().to_string(),
        status_label: task.status.label().to_string(),
    }
}

pub(super) fn manual_intake_task_prompt(
    task: &TaskDefinition,
    direction_title: &str,
    original_prompt: &str,
) -> String {
    crate::application::service::prompt_component::PromptDocument::builder(
        "manual-intake-task-handoff",
    )
    .lines(
        "task",
        vec![
            "intent=Execute the task prepared by hidden ManualPromptIntake.".to_string(),
            format!("task_id={}", task.id.trim()),
            format!("title={}", task.title.trim()),
            format!("direction={}", direction_title.trim()),
            format!("direction_id={}", task.direction_id.trim()),
            format!("status={}", task.status.label()),
            format!("combined_priority={}", task.combined_priority()),
        ],
    )
    .text("description", &task.description)
    .text("original-user-prompt", original_prompt)
    .bullets(
        "rules",
        vec![
            "Perform only this handoff and the user's concrete feedback.".to_string(),
            "Do not mutate task authority or planning queue state directly.".to_string(),
            "When finished, summarize what changed and any follow-up suggestion.".to_string(),
        ],
    )
    .build()
    .render()
}
