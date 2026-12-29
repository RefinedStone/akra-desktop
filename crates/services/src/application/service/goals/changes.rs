//! Compares what a step changed with the paths that its `changes-only:` criterion allows (#3706).
use super::*;
use std::collections::{BTreeMap, BTreeSet};

const LISTED_PATHS: usize = 10;
const START_WAIT: &str = "단계 시작 상태 저장 대기";
const START_WAIT_MS: i64 = 60_000;

/// Keeps a step that has no saved start out of the queue's way. A short failure is read again; a
/// person can resume a paused step or edit its plan.
pub(super) fn hold(g: &mut Goal, reason: &Evidence, now: i64) {
    let waited = g.reason == START_WAIT
        && g.events
            .iter()
            .rfind(|event| event.message == START_WAIT)
            .is_none_or(|event| now.saturating_sub(event.at) >= START_WAIT_MS);
    if *reason == Evidence::Pending && !waited {
        g.change(Phase::Queued, START_WAIT, now);
    } else {
        g.change(
            Phase::Paused,
            "허용 경로를 비교할 수 없는 작업 폴더 · 보내지 않음 · Git 커밋, 브랜치와 병합 상태를 확인하세요",
            now,
        );
    }
}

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
            attempt: g.sequence + 1,
            to: None,
        });
    }
    g.changes = Some(changes);
    Ok(())
}

/// True when a repair ended with the same failure and the same files. One more would not differ.
/// A workspace that cannot be read has no such proof; the repair limit still holds there.
pub(super) fn repeats_failure(
    verifier: &dyn GoalVerifierPort,
    g: &mut Goal,
    room: &Room,
    reason: &str,
) -> bool {
    let failure = verifier.workspace_tree(room).ok().map(|tree| StepFailure {
        task_id: g.tasks[g.index].id.clone(),
        reason: reason.chars().take(2048).collect(),
        tree,
    });
    let repeated = g.repairs > 0 && failure.is_some() && g.failure == failure;
    g.failure = failure;
    repeated
}

/// A stored pass can outlive the workspace it checked. A failed automatic confirmation
/// must also retire that pass, otherwise every tick would select the same step.
pub(super) fn recheck_limit(verifier: &dyn GoalVerifierPort, g: &mut Goal, room: &Room) -> bool {
    let task = &g.tasks[g.index];
    let Some(index) = task
        .acceptance_criteria
        .iter()
        .position(|s| s.starts_with(CHANGES_ONLY))
    else {
        return true;
    };
    let result = check(verifier, task, g.changes.as_ref(), room);
    if result == Evidence::Pass {
        return true;
    }
    if let Some(record) = &mut g.verification {
        record.status = CriterionStatus::from(&result);
        if let Some(row) = record.criteria.iter_mut().find(|row| row.index == index) {
            row.status = record.status;
        }
    }
    false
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
        Ok(changed) => judge(&allowed, &changed),
        Err(unreadable) => unreadable,
    }
}

struct Changed {
    /// Every path that the step left different, with the tree that holds its earlier content.
    paths: BTreeMap<String, String>,
    /// Paths of this step that another step changed later. Their content now belongs to that step.
    taken_over: BTreeSet<String>,
}

/// The earlier content of a path is the start of the first span that touched it since another
/// step changed it.
fn changed_paths(
    verifier: &dyn GoalVerifierPort,
    room: &Room,
    changes: &StepChanges,
) -> Result<Changed, Evidence> {
    let now = verifier.workspace_tree(room)?;
    let (mut before, mut taken_over) = (BTreeMap::new(), BTreeSet::new());
    let mut previous_end = None;
    for span in &changes.spans {
        if let Some(end) = previous_end {
            for path in verifier.changed_paths(room, end, &span.from)? {
                if before.remove(&path).is_some() {
                    taken_over.insert(path);
                }
            }
        }
        let end = span.to.as_deref().unwrap_or(&now);
        for path in verifier.changed_paths(room, &span.from, end)? {
            before.entry(path).or_insert_with(|| span.from.clone());
        }
        previous_end = Some(end);
    }
    // A step may undo its own change.
    for tree in before.values().cloned().collect::<BTreeSet<_>>() {
        let still = verifier.changed_paths(room, &tree, &now)?;
        before.retain(|path, start| *start != tree || still.contains(path));
    }
    Ok(Changed {
        paths: before,
        taken_over,
    })
}

fn judge(allowed: &[&str], changed: &Changed) -> Evidence {
    let paths = &changed.paths;
    if paths.is_empty() && !changed.taken_over.iter().any(|path| covers(allowed, path)) {
        return Evidence::Fail("허용 경로에서 바뀐 파일이 없습니다.".into());
    }
    let outside: Vec<_> = paths
        .iter()
        .filter(|(path, _)| !covers(allowed, path))
        .collect();
    if outside.is_empty() {
        return Evidence::Pass;
    }
    let listed = outside
        .iter()
        .take(LISTED_PATHS)
        .map(|(path, tree)| format!("{path} (이전 트리 {tree})"))
        .collect::<Vec<_>>()
        .join(", ");
    Evidence::Fail(format!(
        "허용 경로 밖에서 바뀐 파일 {}개 · {listed}",
        outside.len()
    ))
}
