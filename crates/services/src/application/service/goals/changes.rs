//! Compares what a step changed with the paths that its `changes-only:` criterion allows (#3706).
use super::*;
use std::collections::HashSet;

const LISTED_PATHS: usize = 10;

/// Saves the files as they are before the step is sent. Work already in the folder is not the step's work.
pub(super) fn begin(
    verifier: &dyn GoalVerifierPort,
    g: &mut Goal,
    room: &Room,
) -> Result<(), Evidence> {
    let task = &g.tasks[g.index];
    let limited = task.limits_changes();
    let started = |changes: &StepChanges| changes.task_id == task.id && changes.is_open();
    let paused = g
        .deferred
        .as_mut()
        .and_then(|step| step.changes.as_mut())
        .filter(|changes| changes.is_open());
    if (!limited || g.changes.as_ref().is_some_and(started)) && paused.is_none() {
        return Ok(());
    }
    let tree = verifier.workspace_tree(room)?;
    if let Some(changes) = paused {
        changes.close(&tree);
    }
    if !limited {
        return Ok(());
    }
    let mut changes = g
        .changes
        .take()
        .filter(|changes| changes.task_id == task.id)
        .unwrap_or_else(|| StepChanges {
            task_id: task.id.clone(),
            spans: Vec::new(),
        });
    if !changes.is_open() {
        changes.spans.push(ChangeSpan {
            from: tree,
            to: None,
        });
    }
    g.changes = Some(changes);
    Ok(())
}

/// `NeedsReview` without a limit: the caller has no such criterion to fill in.
pub(super) fn check(
    verifier: &dyn GoalVerifierPort,
    task: &Task,
    changes: Option<&StepChanges>,
    room: &Room,
) -> Evidence {
    let Some(allowed) = task
        .acceptance_criteria
        .iter()
        .find_map(|criterion| allowed_paths(criterion))
    else {
        return Evidence::NeedsReview;
    };
    let Some(changes) =
        changes.filter(|changes| changes.task_id == task.id && !changes.spans.is_empty())
    else {
        return Evidence::NeedsReview;
    };
    match changed_paths(verifier, room, changes) {
        Ok(paths) => judge(&allowed, &paths, &changes.spans[0].from),
        Err(unreadable) => unreadable,
    }
}

/// A path counts when the step changed it and it still differs from the start of the step.
fn changed_paths(
    verifier: &dyn GoalVerifierPort,
    room: &Room,
    changes: &StepChanges,
) -> Result<Vec<String>, Evidence> {
    let now = verifier.workspace_tree(room)?;
    let mut paths = verifier.changed_paths(room, &changes.spans[0].from, &now)?;
    if changes.spans.len() > 1 {
        let mut own = HashSet::new();
        for span in &changes.spans {
            let to = span.to.as_deref().unwrap_or(&now);
            own.extend(verifier.changed_paths(room, &span.from, to)?);
        }
        paths.retain(|path| own.contains(path));
    }
    Ok(paths)
}

fn judge(allowed: &[&str], paths: &[String], start: &str) -> Evidence {
    if paths.is_empty() {
        return Evidence::Fail("허용 경로에서 바뀐 파일이 없습니다.".into());
    }
    let outside: Vec<_> = paths
        .iter()
        .filter(|path| !covers(allowed, path))
        .map(String::as_str)
        .collect();
    if outside.is_empty() {
        return Evidence::Pass;
    }
    let listed = outside[..outside.len().min(LISTED_PATHS)].join(", ");
    Evidence::Fail(format!(
        "허용 경로 밖에서 바뀐 파일 {}개 · {listed} · 단계 시작 트리 {start}",
        outside.len()
    ))
}
