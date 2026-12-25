//! The files that one step changed (#3706). Trees come from the kernel, never from the answer.
use super::Task;
use serde::{Deserialize, Serialize};

/// `changes-only:src/goals,docs/goals.md` lists every path that a step may change.
pub const CHANGES_ONLY: &str = "changes-only:";

impl Task {
    pub fn limits_changes(&self) -> bool {
        self.acceptance_criteria
            .iter()
            .any(|criterion| criterion.starts_with(CHANGES_ONLY))
    }
}

/// `None` when a path is empty, absolute or can leave the repository.
pub fn allowed_paths(criterion: &str) -> Option<Vec<&str>> {
    criterion
        .strip_prefix(CHANGES_ONLY)?
        .split(',')
        .map(|path| {
            let path = path.trim();
            let path = path.strip_suffix('/').unwrap_or(path);
            (!path.contains(['\\', ':'])
                && !path.chars().any(char::is_control)
                && path.split('/').all(|part| {
                    !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git")
                }))
            .then_some(path)
        })
        .collect()
}

/// An allowed path covers the file with that name, or every file below that folder.
pub fn covers(allowed: &[&str], changed: &str) -> bool {
    allowed.iter().any(|path| {
        changed
            .strip_prefix(path)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

/// A step that waits for a decision has more than one span: another step, of this goal or of
/// another goal in the folder, ran in between.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepChanges {
    pub task_id: String,
    pub spans: Vec<ChangeSpan>,
}

/// Two Git trees. `to` stays empty while the step owns the workspace.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeSpan {
    pub from: String,
    /// The attempt that opened this span.
    pub attempt: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// A failed check of a step that reported itself complete, with the files as they were (#3707).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepFailure {
    pub task_id: String,
    pub reason: String,
    pub tree: String,
    #[serde(default)]
    pub attempt: u64,
    /// The repair before this attempt changed nothing.
    #[serde(default)]
    pub repeated: bool,
}

impl StepChanges {
    pub fn is_open(&self) -> bool {
        self.spans.last().is_some_and(|span| span.to.is_none())
    }

    /// Nothing ran since this span opened when the attempt that opened it was never sent.
    pub fn drop_unsent(&mut self, attempt: u64) {
        self.spans
            .retain(|span| span.to.is_some() || span.attempt != attempt);
    }

    pub fn close(&mut self, tree: &str) {
        if let Some(span) = self.spans.last_mut().filter(|span| span.to.is_none()) {
            span.to = Some(tree.to_owned());
        }
    }
}
