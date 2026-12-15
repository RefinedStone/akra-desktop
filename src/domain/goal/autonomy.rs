//! Adapt execution order only within the approved dependency graph.
use super::{Decision, DeferredStep, EventKind, Goal, Phase};
use serde_json::Value;

impl Goal {
    pub(crate) fn checkpoint_field(&self, key: &str) -> Option<String> {
        let data: Value = serde_json::from_str(self.report.as_deref()?).ok()?;
        let text = data[key].as_str()?.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }

    /// Only carry choices backed by the final checkpoint, never a failed repair
    /// or a deferred question. Keep the most recent ones in chronological order.
    pub(crate) fn verified_decisions(&self) -> Vec<&Decision> {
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

    pub(crate) fn record_decision(&mut self) {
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

    pub(crate) fn prioritize_ready(&mut self, id: &str, now: i64) -> bool {
        let Some(position) = self.tasks.iter().position(|task| task.id == id) else {
            return false;
        };
        if position <= self.index
            || self.index != self.checkpoints.len()
            || !self.tasks[position]
                .depends_on
                .iter()
                .all(|dep| self.tasks[..self.index].iter().any(|done| &done.id == dep))
        {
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

    pub(crate) fn hold_for_decision(&mut self, now: i64) {
        if self.auto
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
            && let Some(next) = self.checkpoint_field("nextTaskId")
            && self.prioritize_ready(&next, now)
        {
            self.deferred = Some(DeferredStep {
                checkpoint: self.report.take().unwrap_or_default(),
                resumes: std::mem::take(&mut self.resumes),
                repairs: std::mem::take(&mut self.repairs),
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
