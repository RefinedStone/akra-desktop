//! Only one ordinary JSON scalar may change in an automatic repair.
//! Reject missing or truncated hunks, renames and a moving base.
use super::*;
use crate::application::port::outbound::github_pull_request_port::GithubPullRequestObservation;
use crate::application::service::akra_work::dot_throw::DotThrowService;

pub(in crate::application::service::akra_work) fn within_scope(
    w: &Work,
    dots: Option<&DotThrowService>,
    read: &GithubPullRequestObservation,
) -> bool {
    if !w.chunks.iter().any(|c| c.id.contains(PREFIX)) {
        return true;
    }
    let Some(dots) = dots else { return false };
    if !authorized(
        dots.store.as_ref(),
        w,
        (dots.now)(),
        dots.chosen_dot().ok().as_deref(),
        dots.watch_code.get().map(|code| code.as_ref()),
    ) {
        return false;
    }
    let Some(row) = dots
        .store
        .many()
        .and_then(|s| s.watches().ok())
        .and_then(|rows| rows.into_iter().find(|r| r.work_id == w.id))
    else {
        return false;
    };
    let Ok([file]) = read.changed_files.as_deref() else {
        return false;
    };
    let Some(base) = read.base_sha.as_ref() else {
        return false;
    };
    if base.as_str() != row.last_commit || file.path != row.path || file.previous_path.is_some() {
        return false;
    }
    let Some(repo) = &w.repository else {
        return false;
    };
    let Some(original) = dots.watch_code.get().and_then(|c| {
        c.read_at(&repo.workspace.0, "origin/dev", &row.path)
            .ok()
            .flatten()
    }) else {
        return false;
    };
    original.commit == row.last_commit
        && file.patch.as_deref().is_some_and(|patch| {
            matches_update(&original.text, patch, &row.pointer, &row.expected) == Some(true)
        })
}

fn matches_update(text: &str, patch: &str, pointer: &str, expected: &Value) -> Option<bool> {
    let mut value: Value = serde_json::from_str(text).ok()?;
    let field = value.pointer_mut(pointer)?;
    if field == expected {
        return None;
    }
    *field = expected.clone();
    let mut lines: Vec<_> = text.lines().collect();
    let mut hunk = patch.lines();
    let header = hunk.next()?.strip_prefix("@@ -")?;
    let start: usize = header.split([',', ' ']).next()?.parse().ok()?;
    let mut at = start.checked_sub(1)?;
    let (mut added, mut deleted) = (0, 0);
    let mut marker_allowed = false;
    for line in hunk {
        if line == r"\ No newline at end of file" {
            if !marker_allowed {
                return None;
            }
            marker_allowed = false;
            continue;
        }
        marker_allowed = match line.as_bytes().first()? {
            b'-' => at + 1 == lines.len() && !text.ends_with('\n'),
            b'+' => at == lines.len(),
            _ => false,
        };
        let body = line.get(1..)?;
        match line.as_bytes().first()? {
            b' ' if lines.get(at) == Some(&body) => at += 1,
            b'-' if lines.get(at) == Some(&body) => {
                lines.remove(at);
                deleted += 1;
            }
            b'+' if at <= lines.len() => {
                lines.insert(at, body);
                at += 1;
                added += 1;
            }
            _ => return None,
        }
    }
    Some(
        added == 1
            && deleted == 1
            && serde_json::from_str::<Value>(&lines.join("\n")).ok()? == value,
    )
}

#[test]
fn git_eof_markers_only_follow_the_last_changed_line() {
    let text = r#"{"flag":false}"#;
    let patch = "@@ -1 +1 @@\n-{\"flag\":false}\n\\ No newline at end of file\n+{\"flag\":true}\n\\ No newline at end of file";
    assert_eq!(
        matches_update(text, patch, "/flag", &Value::Bool(true)),
        Some(true)
    );
    assert_eq!(
        matches_update(&format!("{text}\n"), patch, "/flag", &Value::Bool(true)),
        None
    );
    assert_eq!(
        matches_update(
            text,
            &format!("{patch}\n\\ No newline at end of file"),
            "/flag",
            &Value::Bool(true)
        ),
        None
    );
}

#[test]
fn only_one_reviewed_setting_may_change() {
    let doc = r#"{"rememberModel":false,"theme":"dark"}"#;
    let patch = format!("@@ -1 +1 @@\n-{doc}\n+{}", doc.replace("false", "true"));
    assert_eq!(
        matches_update(doc, &patch, "/rememberModel", &Value::Bool(true)),
        Some(true)
    );
    assert_ne!(
        matches_update(
            doc,
            &patch.replace("true,\"theme\":\"dark", "true,\"theme\":\"light"),
            "/rememberModel",
            &Value::Bool(true)
        ),
        Some(true)
    );
    assert_ne!(
        matches_update(doc, &patch, "/other", &Value::Bool(true)),
        Some(true)
    );
}
