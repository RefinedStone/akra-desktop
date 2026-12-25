//! Adapt execution order only within the approved dependency graph.
use super::{Decision, DeferredStep, EventKind, Goal, Phase};
use serde_json::Value;

/// A checkpoint may narrow delegation, never grant it. Unknown values fail closed.
/// Missing is the original, coordinator-eligible checkpoint format.
pub(super) fn human_checkpoint(text: &str) -> bool {
    serde_json::from_str::<Value>(text)
        .is_ok_and(|data| data.get("needsUser").is_some_and(|value| value != false))
}

fn explicitly_unfinished(checkpoint: &str) -> bool {
    let Ok(data) = serde_json::from_str::<Value>(checkpoint) else {
        return false;
    };
    // Older epic summaries use epicComplete. Missing fields preserve legacy behavior.
    ["goalComplete", "epicComplete"]
        .iter()
        .any(|key| data[*key] == false)
}

impl Goal {
    pub(crate) fn hold_unfinished_goal(&mut self, now: i64) -> bool {
        if !self.auto
            || self.index + 1 != self.tasks.len()
            || !self.report.as_deref().is_some_and(explicitly_unfinished)
        {
            return false;
        }
        self.awaiting_decision = true;
        self.verification = None;
        self.pending_evidence = false;
        self.change(
            Phase::Blocked,
            "최종 보고에 미충족 조건이 남아 있습니다",
            now,
        );
        true
    }

    // An explicit check of a previously closed goal can restore the final
    // checkpoint for review. Never dispatch or reopen a cancelled goal.
    pub fn recheck_completion(&mut self, now: i64) {
        if self.phase != Phase::Done
            || !self.auto
            || !self.approved
            || self.holds_slot()
            || self.stop_requested
            || self.pending_evidence
            || self.pull.is_some()
            || self.index != self.tasks.len()
            || self.index != self.checkpoints.len()
            || !self
                .checkpoints
                .last()
                .is_some_and(|c| explicitly_unfinished(c))
        {
            return;
        }
        self.index -= 1;
        self.report = self.checkpoints.pop();
        let task = &self.tasks[self.index];
        if let Some(step) = self.verified_steps.iter().find(|v| v.task_id == task.id) {
            self.changes = step.changes.clone();
        }
        self.verified_steps.retain(|v| v.task_id != task.id);
        self.verified_checkpoint_at = None;
        self.hold_unfinished_goal(now);
    }

    pub fn checkpoint_field(&self, key: &str) -> Option<String> {
        let data: Value = serde_json::from_str(self.report.as_deref()?).ok()?;
        let text = data[key].as_str()?.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }

    /// Only carry choices backed by the final checkpoint, never a failed repair
    /// or a deferred question. Keep the most recent ones in chronological order.
    pub fn verified_decisions(&self) -> Vec<&Decision> {
        let mut recent = self
            .tasks
            .iter()
            .zip(&self.checkpoints)
            .rev()
            .filter_map(|(task, text)| {
                let checkpoint: Value = serde_json::from_str(text).ok()?;
                let choice = checkpoint["decision"].as_str()?.trim();
                let reason = checkpoint["decisionReason"].as_str()?.trim();
                self.decisions
                    .iter()
                    .find(|d| d.task_id == task.id && d.choice == choice && d.reason == reason)
            })
            .take(6)
            .collect::<Vec<_>>();
        recent.reverse();
        recent
    }

    pub fn needs_user(&self) -> bool {
        self.report.as_deref().is_some_and(human_checkpoint)
    }

    pub fn human_boundary_pending(&self) -> bool {
        self.needs_user() && (self.awaiting_decision || self.process_unconfirmed)
    }

    pub fn record_decision(&mut self) {
        if self.needs_user() {
            // A proposed choice awaiting a person is not a decision.
            return;
        }
        let (Some(task), Some(choice), Some(reason)) = (
            self.tasks.get(self.index),
            self.checkpoint_field("decision"),
            self.checkpoint_field("decisionReason"),
        ) else {
            return;
        };
        if choice.len() > 512 || reason.len() > 1024 || self.decisions.len() >= 64 {
            return;
        }
        let decision = Decision {
            task_id: task.id.clone(),
            choice,
            reason,
        };
        if !self.decisions.contains(&decision) {
            self.decisions.push(decision);
        }
    }

    fn ready(&self, position: usize) -> bool {
        self.tasks[position]
            .depends_on
            .iter()
            .all(|dep| self.tasks[..self.index].iter().any(|done| &done.id == dep))
    }

    /// The step to run while the current one waits. A verified goal follows the approved order only.
    fn independent_step(&self) -> Option<String> {
        if !self.verified {
            return self.checkpoint_field("nextTaskId");
        }
        (self.index + 1..self.tasks.len())
            .find(|position| self.ready(*position))
            .map(|position| self.tasks[position].id.clone())
    }

    pub(crate) fn prioritize_ready(&mut self, id: &str, now: i64) -> bool {
        let Some(position) = self.tasks.iter().position(|task| task.id == id) else {
            return false;
        };
        if position <= self.index || self.index != self.checkpoints.len() || !self.ready(position) {
            return false;
        }
        // Moving one ready task earlier preserves every other relative order.
        self.tasks[self.index..=position].rotate_right(1);
        self.record_event(
            EventKind::Status,
            &format!("선행 조건 확인 · {id} 먼저 진행"),
            now,
        );
        true
    }

    pub fn hold_for_decision(&mut self, now: i64) {
        if self.auto
            && !self.needs_user()
            && self.deferred.is_none()
            && !self.holds_slot()
            && matches!(
                self.host_evidence,
                super::HostEvidence::Legacy | super::HostEvidence::Settled
            )
            && !self.tasks[self.index]
                .acceptance_criteria
                .iter()
                .any(|s| s.starts_with("pr-merge:") || s.starts_with("pr-review:"))
            && !self.stop_requested
            && !self.pending_evidence
            && self.pull.is_none()
            && self.checkpoint_field("blockScope").as_deref() == Some("task")
            && let Some(next) = self.independent_step()
            && self.prioritize_ready(&next, now)
        {
            self.deferred = Some(DeferredStep {
                checkpoint: self.report.take().unwrap_or_default(),
                resumes: std::mem::take(&mut self.resumes),
                repairs: std::mem::take(&mut self.repairs),
                changes: self.changes.take(),
            });
            self.verification = None;
            self.change(Phase::Queued, "현재 단계 보류 · 독립 단계 먼저 진행", now);
        } else {
            self.awaiting_decision = true;
            self.change(
                Phase::Blocked,
                "사용자 결정 필요 · 답변 후 현재 단계 계속",
                now,
            );
        }
    }
}
