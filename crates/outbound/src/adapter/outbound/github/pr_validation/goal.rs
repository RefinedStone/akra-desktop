//! Read-only observations. A correction or restart cannot consume a previous binding's result.
use super::{GithubPrValidationAdapter, GithubValidationProviderMetadata};
use crate::adapter::outbound::git::context_path_evidence::github_origin;
use crate::application::port::outbound::goal_port::GoalPullReaderPort;
use crate::domain::goal::{GoalPull, PullLink, PullObservation, PullReceipt, Room};
use serde_json::Value;
use std::{
    path::Path,
    sync::{Mutex, mpsc},
    time::Instant,
};

struct Pending {
    goal: String,
    workspace: String,
    binding: GoalPull,
    start: Instant,
    rx: mpsc::Receiver<PullObservation>,
}
#[derive(Default)]
pub(crate) struct GoalPullReader(Mutex<Vec<Pending>>);
impl GoalPullReaderPort for GoalPullReader {
    fn observe(&self, room: &Room, binding: &GoalPull, goal: &str) -> PullObservation {
        let Ok(mut jobs) = self.0.lock() else {
            return PullObservation::Unavailable;
        };
        jobs.retain(|p| p.start.elapsed().as_secs() < 90);
        let mut key = binding.clone();
        key.next_check_at = 0;
        if let Some(i) = jobs
            .iter()
            .position(|p| p.goal == goal && p.workspace == room.cwd && p.binding == key)
        {
            let result = match jobs[i].rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => return PullObservation::Loading,
                Err(_) => PullObservation::Unavailable,
            };
            jobs.swap_remove(i);
            return result;
        }
        if jobs.len() >= 8 || !binding.link.valid() {
            return PullObservation::Unavailable;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return PullObservation::Unavailable;
        };
        let (tx, rx) = mpsc::channel();
        let workspace = room.cwd.clone();
        let link = binding.link.clone();
        jobs.push(Pending {
            goal: goal.into(),
            workspace: workspace.clone(),
            binding: key,
            start: Instant::now(),
            rx,
        });
        runtime.spawn_blocking(move || {
            let _ = tx
                .send(fetch(Path::new(&workspace), &link).unwrap_or(PullObservation::Unavailable));
        });
        PullObservation::Loading
    }
}

fn fetch(root: &Path, link: &PullLink) -> Option<PullObservation> {
    let repo = &link.repository;
    if !github_origin(root).ok()??.eq_ignore_ascii_case(repo) {
        return None;
    }
    let api = GithubPrValidationAdapter::for_local_github_credentials(root);
    let mut meta = GithubValidationProviderMetadata::default();
    let mut read = |url: &str| api.get_json::<Value>(url, &mut meta).ok();
    let path = format!("/repos/{repo}/pulls/{}", link.number);
    let pull = read(&path)?;
    let observation = parse(&pull, link)?;
    let PullObservation::Merged(mut receipt) = observation else {
        return Some(observation);
    };
    if link.review_index.is_some()
        && let Some(reviews) = read(&format!("{path}/reviews?per_page=100"))
        && let Some((actor, time)) = approval(&reviews, &pull, receipt.merged_at)
    {
        receipt.reviewer = Some(actor);
        receipt.reviewed_at = Some(time);
    }
    if let Some(data) = read(&format!(
        "/repos/{repo}/commits/{}/check-runs?filter=latest&per_page=100",
        link.head
    )) {
        receipt.checks = checks(&data, &link.head, "success");
        receipt.failed_checks = checks(&data, &link.head, "failure");
    }
    if parse(&read(&path)?, link).and_then(|o| match o {
        PullObservation::Merged(r) => Some((r.merge_commit, r.merged_at, r.merged_by)),
        _ => None,
    }) != Some((
        receipt.merge_commit.clone(),
        receipt.merged_at,
        receipt.merged_by.clone(),
    )) {
        return None;
    }
    receipt.observed_at = chrono::Utc::now().timestamp_millis();
    Some(PullObservation::Merged(receipt))
}

fn timestamp(v: &Value) -> Option<i64> {
    Some(
        chrono::DateTime::parse_from_rfc3339(v.as_str()?)
            .ok()?
            .timestamp_millis(),
    )
}
fn parse(p: &Value, link: &PullLink) -> Option<PullObservation> {
    if p["number"] != link.number
        || !p["base"]["repo"]["full_name"]
            .as_str()?
            .eq_ignore_ascii_case(&link.repository)
        || p["base"]["ref"] != link.base
        || p["head"]["sha"] != link.head
    {
        return None;
    }
    match (p["state"].as_str()?, p["merged"].as_bool()?) {
        ("open", false) => Some(PullObservation::Open),
        ("closed", false) => Some(PullObservation::Closed),
        ("closed", true) => {
            let sha = p["merge_commit_sha"].as_str()?;
            let actor = p["merged_by"]["login"].as_str()?;
            if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) || actor.is_empty() {
                return None;
            }
            Some(PullObservation::Merged(PullReceipt {
                merge_commit: sha.into(),
                merged_by: actor.into(),
                merged_at: timestamp(&p["merged_at"])?,
                reviewer: None,
                reviewed_at: None,
                checks: vec![],
                failed_checks: vec![],
                observed_at: 0,
            }))
        }
        _ => None,
    }
}
fn approval(reviews: &Value, p: &Value, merged: i64) -> Option<(String, i64)> {
    let rows = reviews.as_array()?;
    if rows.len() >= 100 {
        return None;
    }
    let author = p["user"]["login"].as_str()?;
    let mut seen = std::collections::HashSet::new();
    for row in rows.iter().rev() {
        let actor = row["user"]["login"].as_str()?;
        if row["user"]["type"] != "User"
            || actor.is_empty()
            || actor.eq_ignore_ascii_case(author)
            || matches!(row["state"].as_str()?, "COMMENTED" | "PENDING")
            || !seen.insert(actor.to_ascii_lowercase())
        {
            continue;
        }
        if row["state"] == "APPROVED" && row["commit_id"] == p["head"]["sha"] {
            let at = timestamp(&row["submitted_at"])?;
            if at <= merged {
                return Some((actor.into(), at));
            }
        }
    }
    None
}
fn checks(v: &Value, head: &str, conclusion: &str) -> Vec<String> {
    let Some(rows) = v["check_runs"].as_array() else {
        return vec![];
    };
    if v["total_count"] != rows.len() || rows.len() > 100 {
        return vec![];
    }
    rows.iter()
        .filter(|r| {
            r["head_sha"] == head
                && r["app"]["slug"] == "github-actions"
                && r["status"] == "completed"
                && r["conclusion"] == conclusion
                && rows
                    .iter()
                    .filter(|other| other["name"] == r["name"])
                    .count()
                    == 1
        })
        .filter_map(|r| r["name"].as_str().map(str::to_owned))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn goal_pull_identity_and_review_matrix() {
        let link = PullLink {
            repository: "o/r".into(),
            number: 6,
            head: "a".repeat(40),
            base: "dev".into(),
            merge_index: 0,
            review_index: Some(1),
        };
        let mut p = json!({"number":6,"state":"closed","merged":true,"base":{"repo":{"full_name":"o/r"},"ref":"dev"},"head":{"sha":link.head},
        "merge_commit_sha":"b".repeat(40),"merged_by":{"login":"operator"},"merged_at":"2026-01-01T00:00:00Z","user":{"login":"author"}});
        let Some(PullObservation::Merged(r)) = parse(&p, &link) else {
            panic!()
        };
        let mut reviews = json!([{"user":{"login":"other","type":"User"},"commit_id":link.head,"state":"APPROVED","submitted_at":"2025-12-31T23:59:59Z"}]);
        assert!(approval(&reviews, &p, r.merged_at).is_some());
        assert!(approval(&reviews, &p, r.merged_at - 2000).is_none());
        reviews[0]["user"]["login"] = json!("author");
        assert!(approval(&reviews, &p, r.merged_at).is_none());
        for field in [
            "/base/repo/full_name",
            "/base/ref",
            "/head/sha",
            "/number",
            "/merge_commit_sha",
        ] {
            let mut wrong = p.clone();
            *wrong.pointer_mut(field).unwrap() = json!("wrong");
            assert!(parse(&wrong, &link).is_none());
        }
        p["merged"] = json!(false);
        assert!(matches!(parse(&p, &link), Some(PullObservation::Closed)));
        let row = json!({"name":"Tests","app":{"slug":"github-actions"},"status":"completed","conclusion":"success","head_sha":link.head});
        assert_eq!(
            checks(
                &json!({"total_count":1,"check_runs":[row]}),
                &link.head,
                "success"
            ),
            ["Tests"]
        );
        assert!(
            checks(
                &json!({"total_count":2,"check_runs":[row,row]}),
                &link.head,
                "success"
            )
            .is_empty()
        );
    }
}
