//! Read model only. A new journal field must never opt itself into a Gateway response.
use super::{GoalService, commands, plan};
use crate::domain::goal::*;
use serde::Serialize;
use serde_json::{Value, json};

mod nested;

impl GoalService {
    pub(super) fn snapshot(book: &Book) -> Value {
        let goals: Vec<_> = book.goals.iter().rev().map(GoalWire::from).collect();
        let mut view = json!({"goals": goals});
        for (stored, goal) in book
            .goals
            .iter()
            .rev()
            .zip(view["goals"].as_array_mut().into_iter().flatten())
        {
            let gate = project_gate(&book.goals, stored);
            if stored.approved
                && !matches!(stored.phase, Phase::Done | Phase::Cancelled)
                && gate != ProjectGate::Open
            {
                goal["projectGate"] = json!(gate);
            }
            translate(goal, "reason");
            // 사람이 쓴 이유와 host 의 이름은 그대로 보낸다. 값이 없을 때의 글만 커널의 글이다.
            // DB 는 누가 썼는지 저장하지 않으므로, 사람이 그 글을 똑같이 쓰면 함께 옮긴다. 뜻은 같다.
            for (name, default) in [
                ("planChangeReason", GoalText::PlanEdited),
                ("host", GoalText::NoToolHost),
            ] {
                let own = GoalText::sent(goal[name].as_str().unwrap_or_default()).1;
                if own.is_some_and(|own| own.code == default) {
                    translate(goal, name);
                }
            }
            for event in goal["events"].as_array_mut().into_iter().flatten() {
                translate(event, "message");
            }
        }
        let projects = project_summaries(&book.goals);
        if !projects.is_empty() {
            view["projects"] = json!(projects.iter().map(nested::WireRef).collect::<Vec<_>>());
        }
        view
    }
}

/// 저장한 글을 영어로 바꾸고, 클라이언트가 자기 말로 옮길 code 와 값을 `<name>Text` 에 더한다 (plan 60 §4.3).
fn translate(record: &mut Value, name: &str) {
    let Some(stored) = record[name].as_str() else {
        return;
    };
    if let (sent, Some(own)) = GoalText::sent(stored) {
        record[name] = json!(sent);
        record[format!("{name}Text")] = json!(own);
    }
}

// Host capacity is an untyped port response. Keep revision 0 and explicit null meter readings.
pub(super) fn capacity(mut value: Value) -> Value {
    if let Some(fields) = value.as_object_mut() {
        fields.retain(|key, v| {
            !v.is_object()
                && !v.is_array()
                && matches!(
                    key.as_str(),
                    "token"
                        | "revision"
                        | "stopped"
                        | "override"
                        | "room"
                        | "managed"
                        | "total"
                        | "local"
                        | "ade"
                        | "used"
                        | "external"
                        | "meterStale"
                        | "waiting"
                        | "own"
                        | "reason"
                        | "meter"
                )
        });
    } else {
        return Value::Null;
    }
    value
}

// Serde's remote derive is an allowlist, not a second storage format: it borrows the named
// fields and cannot serialize the rest of Goal. Preserve absent vs. null on the old wire.
#[derive(Serialize)]
#[serde(remote = "Goal", rename_all = "camelCase")]
struct GoalFields {
    id: String,
    goal: String,
    revision: u64,
    thread_id: String,
    host: String,
    backend: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    backend_id: Option<String>,
    host_evidence: HostEvidence,
    auto_handoff: bool,
    handoff_used: bool,
    opening_room: bool,
    probes: u16,
    reconnects: u8,
    probe_after: Option<i64>,
    plan_version: u64,
    #[serde(
        serialize_with = "nested::optional",
        skip_serializing_if = "Option::is_none"
    )]
    plan_before_edit: Option<Vec<Task>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plan_change_reason: Option<String>,
    stop_requested: bool,
    process_unconfirmed: bool,
    pending_evidence: bool,
    #[serde(
        serialize_with = "nested::optional",
        skip_serializing_if = "Option::is_none"
    )]
    verification: Option<GoalVerificationRecord>,
    phase: Phase,
    reason: String,
    #[serde(serialize_with = "nested::many")]
    tasks: Vec<Task>,
    index: usize,
    sequence: u64,
    #[serde(
        serialize_with = "nested::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pull: Option<GoalPull>,
    #[serde(serialize_with = "nested::many", skip_serializing_if = "Vec::is_empty")]
    pull_history: Vec<GoalPull>,
    resumes: u8,
    repairs: u8,
    started_at: i64,
    progress_at: i64,
    #[serde(serialize_with = "nested::optional")]
    recovery: Option<RecoveryStatus>,
    available: bool,
    #[serde(serialize_with = "nested::one")]
    tool_receipt: ToolReceipt,
    tool_pending: bool,
    tool_running: bool,
    answer_progress_at: Option<i64>,
    verified_checkpoint_at: Option<i64>,
    artifact_change: Option<ArtifactChange>,
    tool_at: Option<i64>,
    response_at: Option<i64>,
    calls: u64,
    #[serde(serialize_with = "nested::many")]
    events: Vec<Event>,
    report: Option<String>,
    checkpoints: Vec<String>,
    #[serde(serialize_with = "nested::many", skip_serializing_if = "Vec::is_empty")]
    decisions: Vec<Decision>,
    coordinate: bool,
    #[serde(
        serialize_with = "nested::optional",
        skip_serializing_if = "Option::is_none"
    )]
    coordination: Option<Coordination>,
    coordinations: u8,
    #[serde(
        serialize_with = "nested::optional",
        skip_serializing_if = "Option::is_none"
    )]
    project: Option<ProjectLink>,
    awaiting_decision: bool,
    approved: bool,
    auto: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    verified: bool,
    previous_rooms: Vec<String>,
    #[serde(
        serialize_with = "nested::optional",
        skip_serializing_if = "Option::is_none"
    )]
    handoff: Option<RoomHandoff>,
}

#[derive(Serialize)]
#[serde(remote = "Continuation", rename_all = "camelCase")]
struct ContinuationFields {
    task_id: String,
    intent_at: i64,
    send_started_at: Option<i64>,
    received_at: Option<i64>,
    response_started_at: Option<i64>,
    verified_progress_at: Option<i64>,
    #[serde(serialize_with = "nested::optional")]
    verification: Option<ContinuationCheck>,
}

#[derive(Serialize)]
struct ContinuationWire<'a>(#[serde(with = "ContinuationFields")] &'a Continuation);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GoalWire<'a> {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    user_confirmed_files: Vec<UserConfirmedFilesWire<'a>>,
    #[serde(flatten, with = "GoalFields")]
    goal: &'a Goal,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    continuations: Vec<ContinuationWire<'a>>,
    has_active: bool,
    can_edit_plan: bool,
    can_retry_not_sent: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    turn_block: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    decision_question: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    manual_conversation_url: Option<&'a str>,
}

impl<'a> From<&'a Goal> for GoalWire<'a> {
    fn from(goal: &'a Goal) -> Self {
        let can_retry_not_sent = commands::can_retry_not_sent(goal);
        Self {
            goal,
            user_confirmed_files: goal
                .verified_steps
                .iter()
                .filter_map(|step| {
                    step.user_confirmation
                        .as_ref()
                        .map(|confirmation| UserConfirmedFilesWire {
                            task_id: &step.task_id,
                            confirmed_at: confirmation.confirmed_at,
                            criteria: &confirmation.criteria,
                        })
                })
                .collect(),
            continuations: goal.continuations.iter().map(ContinuationWire).collect(),
            has_active: goal.active.is_some(),
            can_edit_plan: plan::can_edit(goal),
            can_retry_not_sent,
            turn_block: GoalService::turn_block(goal),
            decision_question: commands::decision_question(goal),
            manual_conversation_url: if can_retry_not_sent
                && goal.backend.starts_with("chatgpt-poc · ")
            {
                goal.target
                    .as_ref()
                    .and_then(|target| target.conversation_id.as_deref())
                    .filter(|url| {
                        url.strip_prefix("https://chatgpt.com/c/")
                            .is_some_and(|id| {
                                !id.is_empty()
                                    && id.len() <= 64
                                    && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
                            })
                    })
            } else {
                None
            },
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UserConfirmedFilesWire<'a> {
    task_id: &'a str,
    confirmed_at: i64,
    criteria: &'a [String],
}
