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
    let mut value = strict_json::parse(text)?;
    let field = value.pointer_mut(pointer)?;
    if field == expected
        || !strict_json::supported_scalar(field)
        || !strict_json::supported_scalar(expected)
    {
        return None;
    }
    let previous = serde_json::to_string(field).ok()?;
    let replacement = serde_json::to_string(expected).ok()?;
    *field = expected.clone();
    // Keep CR bytes: normalizing CRLF here could hide an unrelated line-ending edit.
    let mut lines: Vec<_> = text.split_terminator('\n').collect();
    let mut hunk = patch.split_terminator('\n');
    let header = hunk.next()?.strip_prefix("@@ -")?;
    let start: usize = header.split([',', ' ']).next()?.parse().ok()?;
    let mut at = start.checked_sub(1)?;
    let (mut added, mut deleted) = (0, 0);
    let (mut removed_line, mut inserted_line) = (None, None);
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
                removed_line = Some((at, body));
            }
            b'+' if at <= lines.len() => {
                lines.insert(at, body);
                inserted_line = Some((at, body));
                at += 1;
                added += 1;
            }
            _ => return None,
        }
    }
    let (removed_at, removed_line) = removed_line?;
    let (inserted_at, inserted_line) = inserted_line?;
    Some(
        added == 1
            && deleted == 1
            && removed_at == inserted_at
            && one_scalar_replacement(removed_line, inserted_line, &previous, &replacement)
            && strict_json::parse(&lines.join("\n"))? == value,
    )
}

/// Semantic equality alone permits unrelated escape/number/format rewrites.
/// Require one exact, canonical scalar token replacement as well. The parsed
/// document comparison above proves it was the selected pointer, not a string
/// containing the same token. Noncanonical target spellings conservatively wait.
fn one_scalar_replacement(before: &str, after: &str, from: &str, to: &str) -> bool {
    before.match_indices(from).any(|(at, _)| {
        after
            .strip_prefix(&before[..at])
            .and_then(|tail| tail.strip_prefix(to))
            == Some(&before[at + from.len()..])
    })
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

#[cfg(test)]
mod scope_tests {
    use super::matches_update;
    use serde_json::{Value, json};

    fn accepts(before: &str, after: &str, pointer: &str, expected: Value) -> bool {
        let patch = format!("@@ -1 +1 @@\n-{before}\n+{after}");
        matches_update(before, &patch, pointer, &expected) == Some(true)
    }

    #[test]
    fn duplicate_keys_anywhere_cannot_hide_an_unrelated_change() {
        let before = r#"{"flag":false,"theme":"dark","items":[{"x":1}]}"#;
        for after in [
            r#"{"flag":true,"theme":"light","theme":"dark","items":[{"x":1}]}"#,
            r#"{"flag":true,"theme":"dark","items":[{"x":2,"x":1}]}"#,
            r#"{"flag":true,"theme":"dark","items":[{"x":2,"\u0078":1}]}"#,
            r#"{"flag":false,"\u0066lag":true,"theme":"dark","items":[{"x":1}]}"#,
        ] {
            assert!(!accepts(before, after, "/flag", json!(true)), "{after}");
        }
    }

    #[test]
    fn duplicate_keys_in_baseline_cannot_become_repair_authority() {
        for before in [
            r#"{"flag":false,"theme":"light","theme":"dark"}"#,
            r#"{"flag":false,"nested":{"x":2,"x":1}}"#,
            r#"{"flag":false,"items":[{"x":2,"\u0078":1}]}"#,
        ] {
            assert!(
                !accepts(
                    before,
                    &before.replace("false", "true"),
                    "/flag",
                    json!(true)
                ),
                "{before}"
            );
            assert_eq!(super::super::scalar(before, "/flag"), None);
        }
    }

    #[test]
    fn equal_json_is_not_permission_to_rewrite_other_syntax() {
        let before = r#"{"flag":false,"theme":"dark","ratio":1.25}"#;
        for after in [
            r#"{"flag":true, "theme":"dark","ratio":1.25}"#,
            r#"{"flag":true,"theme":"d\u0061rk","ratio":1.25}"#,
            r#"{"flag":true,"\u0074heme":"dark","ratio":1.25}"#,
            r#"{"flag":true,"theme":"dark","ratio":1.250}"#,
            r#"{"theme":"dark","flag":true,"ratio":1.25}"#,
        ] {
            assert!(!accepts(before, after, "/flag", json!(true)), "{after}");
        }
    }

    #[test]
    fn exact_scalar_replacement_keeps_other_values_and_syntax() {
        for (before, after, pointer, expected) in [
            (
                r#"{"flag":false,"ratio":1.25}"#,
                r#"{"flag":true,"ratio":1.25}"#,
                "/flag",
                json!(true),
            ),
            (
                r#"{"items":[{"x":-12}],"x":-12}"#,
                r#"{"items":[{"x":20}],"x":-12}"#,
                "/items/0/x",
                json!(20),
            ),
            (
                r#"{"name":"dark","other":"dark"}"#,
                r#"{"name":"light","other":"dark"}"#,
                "/name",
                json!("light"),
            ),
            (
                r#"{"name":"true","flag":true}"#,
                r#"{"name":"true","flag":false}"#,
                "/flag",
                json!(false),
            ),
        ] {
            assert!(
                accepts(before, after, pointer, expected),
                "{before} -> {after}"
            );
        }
    }

    #[test]
    fn ambiguous_target_numbers_and_unsupported_scalars_fail_closed() {
        for before in [
            r#"{"flag":1e0}"#,
            r#"{"flag":1.5}"#,
            r#"{"flag":9007199254740992}"#,
            r#"{"flag":18446744073709551616}"#,
            r#"{"flag":1e400}"#,
            r#"{"flag":null}"#,
            r#"{"flag":[]}"#,
            r#"{"flag":{}}"#,
            r#"{"flag":"not a permitted token"}"#,
        ] {
            assert_eq!(super::super::scalar(before, "/flag"), None, "{before}");
            assert!(
                !accepts(before, r#"{"flag":true}"#, "/flag", json!(true)),
                "{before}"
            );
        }
        assert_eq!(
            super::super::scalar(r#"{"flag":9007199254740991}"#, "/flag"),
            Some(json!(9007199254740991_u64))
        );
        assert!(!accepts(
            r#"{"flag":1}"#,
            r#"{"flag":1.5}"#,
            "/flag",
            json!(1.5)
        ));
    }

    #[test]
    fn crlf_content_is_preserved_instead_of_normalized() {
        let before = "{\r\n  \"flag\": false,\r\n  \"ratio\": 1.25\r\n}\r\n";
        let patch = "@@ -1,4 +1,4 @@\n {\r\n-  \"flag\": false,\r\n+  \"flag\": true,\r\n   \"ratio\": 1.25\r\n }\r\n";
        assert_eq!(
            matches_update(before, patch, "/flag", &json!(true)),
            Some(true)
        );
        assert_ne!(
            matches_update(
                before,
                &patch.replace("+  \"flag\": true,\r", "+  \"flag\": true,"),
                "/flag",
                &json!(true)
            ),
            Some(true)
        );
    }

    #[test]
    fn changed_line_must_not_move_across_unchanged_context() {
        let before = "{\n  \"flag\": false,\n  \"theme\": \"dark\",\n  \"other\": 1\n}\n";
        let inline = "@@ -1,5 +1,5 @@\n {\n-  \"flag\": false,\n+  \"flag\": true,\n   \"theme\": \"dark\",\n   \"other\": 1\n }";
        let moved = "@@ -1,5 +1,5 @@\n {\n-  \"flag\": false,\n   \"theme\": \"dark\",\n+  \"flag\": true,\n   \"other\": 1\n }";
        assert_eq!(
            matches_update(before, inline, "/flag", &json!(true)),
            Some(true)
        );
        assert_ne!(
            matches_update(before, moved, "/flag", &json!(true)),
            Some(true)
        );
    }

    #[test]
    fn malformed_proposals_and_noncanonical_target_edits_are_not_automatic_repairs() {
        for after in [
            r#"{"flag":true,}"#,
            r#"{"flag":true} {}"#,
            r#"{"flag":true,"other":NaN}"#,
            r#"{"flag":true,"other":1e400}"#,
        ] {
            assert!(!accepts(r#"{"flag":false}"#, after, "/flag", json!(true)));
        }
        // Ordinary observation is still possible, but rewriting an escaped target
        // would need a larger lexical proof than the one-token repair contract.
        assert_eq!(
            super::super::scalar(r#"{"name":"d\u0061rk"}"#, "/name"),
            Some(json!("dark"))
        );
        assert!(!accepts(
            r#"{"name":"d\u0061rk"}"#,
            r#"{"name":"light"}"#,
            "/name",
            json!("light")
        ));
        assert!(!accepts(
            r#"{"name":"light"}"#,
            r#"{"name":"d\u0061rk"}"#,
            "/name",
            json!("dark")
        ));
    }
}
