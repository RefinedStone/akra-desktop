use super::{
    Continuation, GoalVerificationRecord, Phase, RecoveryAction, RecoveryStatus, Room, Task,
    ToolReceipt,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    pub task_id: String,
    pub choice: String,
    pub reason: String,
}

/// One coordinator request. Saved before the send; a restart reads the same request again.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Coordination {
    pub key: String,
    /// The goal revision of the question. An answer applies only to this revision.
    pub revision: u64,
    pub state: CoordinationState,
    pub at: i64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CoordinationState {
    Sent,
    Answered,
    /// The coordinator found the question outside the delegation. A person answers.
    Escalated,
    /// No answer can be used. A person answers. The request is never sent again.
    Failed,
}

pub const COORDINATION_LIMIT: u8 = 2;

/// One coordinator AI answer to the question of one step and plan version.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Advice {
    pub task_id: String,
    pub plan_version: u64,
    pub question: String,
    pub answer: String,
    pub at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct DeferredStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_failures: Option<super::VerificationFailures>,
    pub checkpoint: String,
    pub resumes: u8,
    pub repairs: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<super::StepChanges>,
}

/// The user attested these criteria; the preserved machine observation remains unavailable.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UnavailableFileConfirmation {
    pub confirmed_at: i64,
    pub criteria: Vec<String>,
    pub verification: GoalVerificationRecord,
}

#[derive(Default, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Book {
    pub generation: u64,
    pub goals: Vec<Goal>,
    /// Journal format (#3745). A binary never writes a journal newer than `GOAL_BOOK_SCHEMA`:
    /// it would drop the fields it does not know. Books before #3745 have no value (0).
    #[serde(default)]
    pub schema: u32,
    /// Applied `goal/control` request keys (#3737). Each is saved in the same write as its change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<ControlReceipt>,
}

/// The key and input digest of one applied control. The oldest go first after `CONTROL_RECEIPTS`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ControlReceipt {
    pub key: String,
    pub fingerprint: String,
}

pub const CONTROL_RECEIPTS: usize = 256;

impl Book {
    /// One goal at a time may use the execution slot of an Akra home.
    pub fn has_one_owner(&self) -> bool {
        self.goals.iter().filter(|goal| goal.holds_slot()).count() <= 1
    }

    /// Only a goal that uses a newer rule needs its format. Other journals stay readable after a rollback.
    pub fn required_schema(&self) -> u32 {
        let limits_changes = |goal: &Goal| goal.tasks.iter().any(Task::limits_changes);
        if self.goals.iter().any(|goal| {
            goal.verification_failures.is_some()
                || goal
                    .deferred
                    .as_ref()
                    .is_some_and(|saved| saved.verification_failures.is_some())
                || goal
                    .verification
                    .as_ref()
                    .is_some_and(|record| !record.unresolved_failures.is_empty())
                || goal
                    .verified_steps
                    .iter()
                    .any(|step| step.user_confirmation.is_some())
        }) {
            GOAL_BOOK_SCHEMA
        } else if self.goals.iter().any(|goal| goal.budget.is_some()) {
            4
        } else if self.goals.iter().any(limits_changes) {
            3
        } else if self.goals.iter().any(|goal| goal.verified) {
            2
        } else {
            1
        }
    }

    pub fn remember_control(&mut self, receipt: ControlReceipt) {
        self.controls.push(receipt);
        let excess = self.controls.len().saturating_sub(CONTROL_RECEIPTS);
        self.controls.drain(..excess);
    }
}

/// 2 adds `Goal::verified` (#3706). A binary without it would pass the person-checked criteria.
/// 3 adds the `changes-only:` criterion. A binary without it would ask a person, or pass it in full automation.
/// 4 adds `Goal::budget`. A binary without it would drop the limit and go on sending. `Goal::failure` needs no
/// version: without it a goal sends at most the repairs that its step already allows.
/// 5 preserves explicit file attestations and unresolved machine failures across rollback.
pub const GOAL_BOOK_SCHEMA: u32 = 5;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub at: i64,
    pub message: String,
    #[serde(default)]
    pub kind: EventKind,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum EventKind {
    #[default]
    Status,
    Send,
    Receipt,
    Reconnected,
    Followup,
    Progress,
    Verification,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RoomHandoff {
    pub from: String,
    pub to: String,
    pub stage: RoomHandoffStage,
    pub requested_at: i64,
    pub first_attempt: Option<u64>,
    pub received_at: Option<i64>,
    pub verified_at: Option<i64>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RoomHandoffStage {
    Prepared,
    Attaching,
    Unconfirmed,
    Ready,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifiedStepEvidence {
    pub task_id: String,
    pub plan_version: u64,
    pub source: Option<super::GoalVerificationSource>,
    pub artifact_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<super::StepChanges>,
    #[serde(
        default,
        rename = "userConfirmation",
        skip_serializing_if = "Option::is_none"
    )]
    pub user_confirmation: Option<UnavailableFileConfirmation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ArtifactChange {
    Changed,
    Unchanged,
    Unavailable,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Goal {
    #[serde(default)]
    pub host_evidence: HostEvidence,
    #[serde(default)]
    pub auto_handoff: bool,
    #[serde(default)]
    pub handoff_used: bool,
    #[serde(default)]
    pub opening_room: bool,
    #[serde(default)]
    pub probes: u16,
    #[serde(default)]
    pub reconnects: u8,
    #[serde(default)]
    pub probe_after: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<ExecutionIntent>,
    pub id: String,
    pub goal: String,
    pub revision: u64,
    pub thread_id: String,
    pub host: String,
    pub backend: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_id: Option<String>,
    pub scope: String,
    #[serde(default)]
    pub target: Option<crate::domain::goal_orchestration::model::ExecutionTarget>,
    #[serde(default)]
    pub plan_version: u64,
    /// Why the first plan of an automatic goal was refused. It is asked for once more, then a person decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_refusal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_before_edit: Option<Vec<Task>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_change_reason: Option<String>,
    #[serde(default)]
    pub stop_requested: bool,
    #[serde(default)]
    pub process_unconfirmed: bool,
    #[serde(default)]
    pub pending_evidence: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification: Option<GoalVerificationRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_failures: Option<super::VerificationFailures>,
    pub phase: Phase,
    pub reason: String,
    pub tasks: Vec<Task>,
    pub index: usize,
    pub active: Option<String>,
    pub last: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_evidence_key: Option<String>,
    pub sequence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull: Option<super::GoalPull>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pull_history: Vec<super::GoalPull>,
    pub resumes: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub continuations: Vec<Continuation>,
    pub repairs: u8,
    pub started_at: i64,
    pub progress_at: i64,
    #[serde(default)]
    pub send_recorded: bool,
    #[serde(default)]
    pub receipt_recorded: bool,
    #[serde(default)]
    pub response_recorded: bool,
    #[serde(default)]
    pub recovery: Option<RecoveryStatus>,
    pub available: bool,
    #[serde(default)]
    pub tool_receipt: ToolReceipt,
    #[serde(default)]
    pub tool_pending: bool,
    #[serde(default)]
    pub tool_running: bool,
    #[serde(default)]
    pub answer_progress_at: Option<i64>,
    #[serde(default)]
    pub verified_checkpoint_at: Option<i64>,
    #[serde(default)]
    pub artifact_baseline: Option<String>,
    #[serde(default)]
    pub artifact_change: Option<ArtifactChange>,
    /// What the current step changed, kept while one of its criteria limits the changed files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<super::StepChanges>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<super::StepFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<Budget>,
    pub tool_at: Option<i64>,
    pub response_at: Option<i64>,
    pub calls: u64,
    pub events: Vec<Event>,
    pub report: Option<String>,
    pub checkpoints: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<Decision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guidance: Option<String>,
    /// Coordinator AI answers (#3743). Kept apart from `guidance`: they never widen the delegation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advice: Vec<Advice>,
    /// A blocked question goes to the coordinator role before a person (#3744). Opt-in per goal.
    #[serde(default)]
    pub coordinate: bool,
    /// (auto, coordinate) at creation. Old records do not preserve these facts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_options: Option<(bool, bool)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordination: Option<Coordination>,
    #[serde(default)]
    pub coordinations: u8,
    /// The project that owns this goal across repositories (#3739).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<super::ProjectLink>,
    #[serde(default)]
    pub awaiting_decision: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferred: Option<DeferredStep>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verified_steps: Vec<VerifiedStepEvidence>,
    pub approved: bool,
    /// Full automation: plan approval, user-review criteria, follow-ups and tool cards need no person.
    #[serde(default)]
    pub auto: bool,
    /// Verified completion (#3706), chosen only at creation: automation never stands in for a person's
    /// check, and the kernel, not the answer, picks the next step.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub verified: bool,
    pub previous_rooms: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<RoomHandoff>,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HostEvidence {
    #[default]
    Legacy,
    Active,
    Unknown,
    Settled,
}

/// Immutable snapshot committed with the send intent. Never derive an old
/// attempt's owner from the room currently selected in the client.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionIntent {
    pub goal: String,
    pub plan_version: u64,
    pub task: String,
    pub generation: u64,
    pub request: String,
    pub thread: String,
    pub scope: String,
    pub target: Option<crate::domain::goal_orchestration::model::ExecutionTarget>,
}

/// Automatic follow-ups per step in full automation. A manual goal keeps one of each.
pub const AUTO_FOLLOWUPS: u8 = 3;

/// The first request of a step and two more.
pub const BUDGET_REQUESTS: u64 = 3;
pub const BUDGET_MS: i64 = 24 * 60 * 60 * 1000;

/// What one approval of a verified goal allows in total (#3707). An answer, another room, a handoff and
/// a restart keep it. Only a person who approves or resumes the goal sets it again.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Budget {
    /// The last `Goal::sequence` that can still be sent.
    pub last_request: u64,
    pub until: i64,
}

/// Regular checks of an unknown execution per step.
pub const PROBE_LIMIT: u16 = 256;
pub const RECONNECT_LIMIT: u8 = 12;

impl Goal {
    /// Automatic resumes, and automatic repairs, allowed for the current step.
    pub fn followup_limit(&self) -> u8 {
        if self.auto { AUTO_FOLLOWUPS } else { 1 }
    }

    /// The active request was never sent. No tool ran for it, and it uses no budget.
    pub fn settle_unsent(&mut self) {
        self.last = self.active.take();
        self.execution = None;
        self.process_unconfirmed = false;
        if let Some(changes) = &mut self.changes {
            changes.drop_unsent(self.sequence);
        }
        if let Some(budget) = &mut self.budget {
            budget.last_request += 1;
        }
    }

    pub fn renew_budget(&mut self, now: i64) {
        let steps = self.tasks.len().saturating_sub(self.index) as u64;
        self.budget = self.verified.then(|| Budget {
            last_request: self.sequence + steps * BUDGET_REQUESTS,
            until: now.saturating_add(BUDGET_MS),
        });
    }

    pub fn budget_spent(&self, now: i64) -> bool {
        self.budget
            .is_some_and(|budget| self.sequence >= budget.last_request || now >= budget.until)
    }

    /// Full automation passes the criteria that only a person can check.
    pub fn accepts_user_review(&self) -> bool {
        self.auto && !self.verified
    }

    /// Journals before #3735 stored `i64::MAX` for a used-up budget. That goal is due now.
    pub fn next_probe_at(&self) -> Option<i64> {
        self.probe_after.filter(|at| *at != i64::MAX)
    }

    /// The regular checks of this step are used up. Reads go on, only less often (#3735).
    pub fn probes_spent(&self) -> bool {
        self.probes >= PROBE_LIMIT
            || (self.host_evidence != HostEvidence::Active && self.reconnects >= RECONNECT_LIMIT)
    }

    pub fn holds_slot(&self) -> bool {
        self.active.is_some()
            || self
                .coordination
                .as_ref()
                .is_some_and(|c| c.state == CoordinationState::Sent)
            // An older Akra left the flag on a goal that a person cancelled.
            || (self.process_unconfirmed && self.phase != Phase::Cancelled)
            || self.handoff_pending()
            || self.opening_room
    }

    pub fn handoff_pending(&self) -> bool {
        self.phase != Phase::Cancelled
            && self
                .handoff
                .as_ref()
                .is_some_and(|handoff| handoff.stage != RoomHandoffStage::Ready)
    }
    pub fn create(id: String, goal: String, r: Room, now: i64) -> Self {
        Self {
            id,
            goal,
            revision: 1,
            auto_handoff: false,
            handoff_used: false,
            opening_room: false,
            host_evidence: HostEvidence::Legacy,
            probes: 0,
            reconnects: 0,
            probe_after: None,
            execution: None,
            thread_id: r.thread_id,
            host: r.host,
            backend: r.backend,
            backend_id: None,
            scope: r.cwd,
            target: r.target,
            plan_version: 0,
            plan_refusal: None,
            plan_before_edit: None,
            plan_change_reason: None,
            stop_requested: false,
            process_unconfirmed: false,
            pending_evidence: false,
            verification: None,
            verification_failures: None,
            phase: Phase::Queued,
            reason: "계획 생성 대기".into(),
            tasks: vec![],
            index: 0,
            active: None,
            last: r.last,
            terminal_evidence_key: None,
            sequence: 0,
            pull: None,
            pull_history: Vec::new(),
            resumes: 0,
            continuations: vec![],
            repairs: 0,
            started_at: now,
            progress_at: now,
            send_recorded: false,
            receipt_recorded: false,
            response_recorded: false,
            recovery: None,
            available: false,
            tool_receipt: ToolReceipt::default(),
            tool_pending: false,
            tool_running: false,
            answer_progress_at: None,
            verified_checkpoint_at: None,
            artifact_baseline: None,
            artifact_change: None,
            changes: None,
            failure: None,
            budget: None,
            tool_at: None,
            response_at: None,
            calls: 0,
            events: vec![Event {
                at: now,
                message: "목표 등록".into(),
                kind: EventKind::Status,
            }],
            report: None,
            checkpoints: vec![],
            decisions: vec![],
            guidance: None,
            advice: Vec::new(),
            coordinate: false,
            initial_options: None,
            coordination: None,
            coordinations: 0,
            project: None,
            awaiting_decision: false,
            deferred: None,
            verified_steps: vec![],
            approved: false,
            auto: false,
            verified: false,
            previous_rooms: vec![],
            handoff: None,
        }
    }
    pub fn change(&mut self, phase: Phase, message: &str, now: i64) {
        self.change_with_event(phase, message, now, EventKind::Status);
    }

    pub fn change_with_event(&mut self, phase: Phase, message: &str, now: i64, kind: EventKind) {
        if self.phase == phase && self.reason == message {
            return;
        }
        self.revision += 1;
        self.phase = phase;
        self.reason = message.to_owned();
        self.record_event(kind, message, now);
    }

    pub fn record_event(&mut self, kind: EventKind, message: &str, now: i64) {
        self.events.push(Event {
            at: now,
            message: message.to_owned(),
            kind,
        });
        if self.events.len() > 160 {
            self.events.remove(0);
        }
    }
    /// Undoes a reservation that the backend refused before it stored anything. The next reservation may use
    /// the same key. The revision never goes back: a client can already hold the reserved one.
    pub fn release_unsent(&mut self, before: Goal, now: i64) {
        let revision = self.revision;
        *self = before;
        self.revision = revision + 1;
        self.record_event(
            EventKind::Status,
            "다른 턴이 먼저 시작되어 보내지 않음 · 다시 확인",
            now,
        );
    }

    pub fn reserve(&mut self, now: i64) -> String {
        self.preserve_failed_verification();
        // A new worker turn can ask a new question. Settings/revision changes
        // alone must not resubmit a failed or escalated coordinator request.
        self.coordination = None;
        self.sequence += 1;
        if let Some(handoff) = &mut self.handoff
            && handoff.stage == RoomHandoffStage::Ready
            && handoff.first_attempt.is_none()
        {
            handoff.first_attempt = Some(self.sequence);
        }
        let key = format!("goal-{}-{}", self.id, self.sequence);
        self.execution = if self.approved {
            self.tasks.get(self.index).map(|task| ExecutionIntent {
                goal: self.id.clone(),
                plan_version: self.plan_version,
                task: task.id.clone(),
                generation: self.sequence,
                request: key.clone(),
                thread: self.thread_id.clone(),
                scope: self.scope.clone(),
                target: self.target.clone(),
            })
        } else {
            None
        };
        self.probe_after = None;
        self.active = Some(key.clone());
        self.terminal_evidence_key = None;
        self.recovery = None;
        self.pending_evidence = false;
        self.verification = None;
        self.progress_at = now;
        self.send_recorded = false;
        self.receipt_recorded = false;
        self.response_recorded = false;
        self.available = false;
        self.tool_receipt = ToolReceipt::default();
        self.tool_pending = false;
        self.tool_running = false;
        self.answer_progress_at = None;
        self.tool_at = None;
        self.response_at = None;
        self.calls = 0;
        self.change_with_event(
            if self.approved {
                Phase::Running
            } else {
                Phase::Planning
            },
            &format!("시도 {} · {} · 전송 의도 저장", self.sequence, self.backend),
            now,
            EventKind::Send,
        );
        key
    }
    pub fn current_continuation(&mut self) -> Option<&mut Continuation> {
        self.continuations
            .last_mut()
            .filter(|attempt| attempt.sequence == Some(self.sequence))
    }
    pub fn pending_continuation(&self) -> Option<&Continuation> {
        let task = self.tasks.get(self.index)?;
        self.last.as_ref()?;
        self.continuations.last().filter(|attempt| {
            attempt.sequence.is_none() && attempt.remaining.is_some() && attempt.task_id == task.id
        })
    }
    pub fn push_pull_history(&mut self, binding: super::GoalPull) {
        if self.pull_history.len() >= 32 {
            self.pull_history.remove(0);
        }
        self.pull_history.push(binding);
    }
    pub fn finish_step(&mut self, completion: super::StepCompletion, now: i64) {
        if !self.can_finish_step(completion) || self.hold_unfinished_goal(now) {
            return;
        }
        let next = self.checkpoint_field("nextTaskId");
        if let Some(binding) = self.pull.take() {
            self.push_pull_history(binding);
        }
        self.awaiting_decision = false;
        self.verified_checkpoint_at = Some(now);
        let changes = self.changes.take();
        if let Some(record) = self.verification.as_ref()
            && self
                .tasks
                .get(self.index)
                .is_some_and(|task| task.id == record.task_id)
        {
            self.verified_steps.push(VerifiedStepEvidence {
                task_id: record.task_id.clone(),
                plan_version: record.plan_version,
                source: record.source.clone(),
                artifact_digest: record.artifact_digest.clone(),
                changes,
                user_confirmation: (completion
                    == super::StepCompletion::UserConfirmedUnavailableFiles)
                    .then(|| UnavailableFileConfirmation {
                        confirmed_at: now,
                        criteria: record
                            .criteria
                            .iter()
                            .filter(|row| {
                                row.source == super::CriterionSource::WorkspaceFile
                                    && row.status == super::CriterionStatus::Unavailable
                            })
                            .map(|row| {
                                self.tasks[self.index].acceptance_criteria[row.index].clone()
                            })
                            .collect(),
                        verification: record.clone(),
                    }),
            });
        }
        if let Some(handoff) = &mut self.handoff
            && handoff.stage == RoomHandoffStage::Ready
            && handoff.verified_at.is_none()
            && handoff.received_at.is_some()
        {
            handoff.verified_at = Some(now);
        }
        if let Some(recovery) = &mut self.recovery {
            recovery.next_action = RecoveryAction::None;
            recovery.next_check_at = None;
            recovery.can_stop = false;
        }
        self.checkpoints
            .push(self.report.take().unwrap_or_default());
        self.index += 1;
        self.pending_evidence = false;
        self.probes = 0;
        self.reconnects = 0;
        self.probe_after = None;
        self.host_evidence = HostEvidence::Legacy;
        self.resumes = 0;
        self.repairs = 0;
        self.progress_at = now;
        if let Some(saved) = self.deferred.take() {
            self.verification = None;
            self.verification_failures = saved.verification_failures;
            self.awaiting_decision = true;
            self.report = Some(saved.checkpoint);
            self.repairs = saved.repairs;
            self.resumes = saved.resumes;
            self.changes = saved.changes;
            self.change(
                Phase::Blocked,
                "독립 단계 완료 · 보류한 단계의 결정 필요",
                now,
            );
            return;
        }
        if self.auto
            && !self.verified
            && let Some(id) = next
        {
            self.prioritize_ready(&id, now);
        }
        if self.index == self.tasks.len() {
            self.report = Some(
                self.tasks
                    .iter()
                    .zip(&self.checkpoints)
                    .map(|(t, c)| format!("{} · {} — {}", t.id, t.title, c))
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
            self.change_with_event(
                Phase::Done,
                if self
                    .verified_steps
                    .iter()
                    .any(|step| step.user_confirmation.is_some())
                {
                    "Akra 미검증 파일 조건의 사용자 직접 확인 포함 · 전체 완료"
                } else {
                    "전체 완료 조건 검증 완료"
                },
                now,
                EventKind::Verification,
            );
        } else {
            self.change_with_event(
                Phase::Queued,
                if completion == super::StepCompletion::UserConfirmedUnavailableFiles {
                    "Akra 미검증 파일 조건을 사용자 직접 확인 · 다음 단계 대기"
                } else {
                    "검증 통과 · 다음 단계 대기"
                },
                now,
                EventKind::Verification,
            );
        }
    }
}
