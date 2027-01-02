//! Read-only, exact-dev GitHub Actions evidence. Do not dispatch or rerun workflows.
use super::{GithubPrValidationAdapter, GithubValidationProviderMetadata};
use crate::adapter::outbound::git::context_path_evidence::github_origin;
use crate::application::port::outbound::akra_work_code_port::{CiRun, CiSnapshot};
use crate::domain::akra_work::WorkRepository;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::path::Path;

fn oid(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn workflow_path(path: &str) -> bool {
    path.strip_prefix(".github/workflows/").is_some_and(|name| {
        !name.starts_with('.')
            && (name.ends_with(".yml") || name.ends_with(".yaml"))
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    })
}

fn branch(v: &Value) -> Option<String> {
    let sha = v["commit"]["sha"].as_str()?;
    (v["name"] == "dev" && oid(sha)).then(|| sha.into())
}

fn matching_run<'a>(runs: &'a Value, repo: &str, workflow: u64, head: &str) -> Option<&'a Value> {
    let rows = runs["workflow_runs"].as_array()?;
    // Never pick a convenient success among duplicate runs or partial pages.
    let [run] = rows.as_slice() else { return None };
    (runs["total_count"] == 1
        && run["workflow_id"] == workflow
        && run["head_sha"] == head
        && run["head_branch"] == "dev"
        && run["event"] == "push"
        && run["repository"]["node_id"] == repo
        && run["head_repository"]["node_id"] == repo
        && run["status"] == "completed"
        && matches!(run["conclusion"].as_str(), Some("success" | "failure")))
    .then_some(run)
}

fn verified_run(run: &Value, suite: &Value, head: &str) -> Option<CiRun> {
    let id = run["id"].as_u64()?;
    let attempt = run["run_attempt"].as_u64()?;
    let suite_id = run["check_suite_id"].as_u64()?;
    let app_id = suite["app"]["id"].as_u64()?;
    (id > 0
        && attempt > 0
        && suite_id > 0
        && app_id > 0
        && suite["id"] == suite_id
        && suite["repository"]["node_id"].as_str().is_some()
        && suite["repository"]["node_id"] == run["repository"]["node_id"]
        && suite["head_sha"] == head
        && suite["head_branch"] == "dev"
        && suite["app"]["slug"] == "github-actions"
        && suite["status"] == "completed"
        && suite["conclusion"] == run["conclusion"])
        .then(|| CiRun {
            id,
            attempt,
            suite_id,
            app_id,
            passed: run["conclusion"] == "success",
        })
}

pub(crate) fn read_ci_check(
    root: &Path,
    repository: &WorkRepository,
    workflow_id: u64,
    revision: Option<&str>,
) -> Result<CiSnapshot> {
    ensure!(
        repository.base_branch.0 == "dev" && workflow_id > 0,
        "invalid CI target"
    );
    let full_name = github_origin(root)?.context("GitHub origin missing")?;
    let api = GithubPrValidationAdapter {
        api: std::sync::Arc::new(super::GithubReviewPollerAdapter::for_akra_work(root)?),
    };
    let mut meta = GithubValidationProviderMetadata::default();
    let mut read = |url: &str| api.get_json::<Value>(url, &mut meta).ok();
    let prefix = format!("/repos/{full_name}");
    let repo = read(&prefix).context("repository unavailable")?;
    ensure!(repo["node_id"] == repository.id.0, "repository changed");
    let head = match revision {
        Some(sha) if oid(sha) => sha.to_owned(),
        Some(_) => anyhow::bail!("invalid integrated SHA"),
        None => branch(&read(&format!("{prefix}/branches/dev")).context("dev unavailable")?)
            .context("dev identity unavailable")?,
    };
    let workflow = read(&format!("{prefix}/actions/workflows/{workflow_id}"))
        .context("workflow unavailable")?;
    let path = workflow["path"]
        .as_str()
        .filter(|p| workflow_path(p))
        .context("workflow path unavailable")?;
    ensure!(
        workflow["id"] == workflow_id && workflow["state"] == "active",
        "workflow unavailable"
    );
    let file = read(&format!("{prefix}/contents/{path}?ref={head}"))
        .context("workflow definition unavailable")?;
    let definition = file["sha"]
        .as_str()
        .filter(|sha| oid(sha))
        .context("workflow blob unavailable")?;
    ensure!(
        file["path"] == path && file["type"] == "file",
        "workflow definition changed"
    );
    let mut snapshot = CiSnapshot {
        repository_id: repository.id.0.clone(),
        head: head.clone(),
        workflow_id,
        path: path.into(),
        definition: definition.into(),
        run: None,
    };
    let endpoint = format!(
        "{prefix}/actions/workflows/{workflow_id}/runs?branch=dev&event=push&head_sha={head}&per_page=100"
    );
    if let Some(runs) = read(&endpoint)
        && let Some(run) = matching_run(&runs, &repository.id.0, workflow_id, &head)
        && run["path"] == path
        && let Some(id) = run["check_suite_id"].as_u64().filter(|id| *id > 0)
        && let Some(suite) = read(&format!("{prefix}/check-suites/{id}"))
        && let Some(receipt) = verified_run(run, &suite, &head)
        // A rerun starting while checking must not inherit the earlier verdict.
        && let Some(latest) = read(&endpoint)
        && matching_run(&latest, &repository.id.0, workflow_id, &head) == Some(run)
    {
        snapshot.run = Some(receipt);
    }
    if revision.is_none() {
        ensure!(
            read(&format!("{prefix}/branches/dev")).and_then(|v| branch(&v)) == Some(head),
            "dev changed during check"
        );
    }
    ensure!(
        read(&prefix).is_some_and(|r| r["node_id"] == repository.id.0),
        "repository changed during check"
    );
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_complete_push_run_of_the_exact_repository_commit_and_provider_counts() {
        let head = "a".repeat(40);
        let run = json!({"id":11,"run_attempt":2,"check_suite_id":20,"workflow_id":7,
            "head_sha":head,"head_branch":"dev","event":"push","repository":{"node_id":"R_1"},
            "head_repository":{"node_id":"R_1"},"status":"completed","conclusion":"success"});
        let suite = json!({"id":20,"repository":{"node_id":"R_1"},"head_sha":head,"head_branch":"dev","app":{"slug":"github-actions","id":15368},"status":"completed","conclusion":"success"});
        let runs = |r: Value| json!({"total_count":1,"workflow_runs":[r]});
        assert_eq!(
            matching_run(&runs(run.clone()), "R_1", 7, &head),
            Some(&run)
        );
        assert_eq!(verified_run(&run, &suite, &head).unwrap().attempt, 2);
        for (field, value) in [
            ("/workflow_id", json!(8)),
            ("/head_sha", json!("bad")),
            ("/head_branch", json!("main")),
            ("/event", json!("pull_request")),
            ("/repository/node_id", json!("R_2")),
            ("/head_repository/node_id", json!("R_2")),
            ("/status", json!("in_progress")),
            ("/conclusion", json!("cancelled")),
            ("/conclusion", json!("skipped")),
        ] {
            let mut wrong = run.clone();
            *wrong.pointer_mut(field).unwrap() = value;
            assert!(
                matching_run(&runs(wrong), "R_1", 7, &head).is_none(),
                "{field}"
            );
        }
        assert!(
            matching_run(
                &json!({"total_count":2,"workflow_runs":[run,run]}),
                "R_1",
                7,
                &head
            )
            .is_none()
        );
        for (field, value) in [
            ("/id", json!(21)),
            ("/repository/node_id", json!("R_2")),
            ("/head_sha", json!("bad")),
            ("/head_branch", json!("main")),
            ("/app/slug", json!("other")),
            ("/app/id", json!(0)),
            ("/status", json!("queued")),
            ("/conclusion", json!("failure")),
        ] {
            let mut wrong = suite.clone();
            *wrong.pointer_mut(field).unwrap() = value;
            assert!(verified_run(&run, &wrong, &head).is_none(), "{field}");
        }
        let mut failed = run.clone();
        failed["conclusion"] = json!("failure");
        let mut failed_suite = suite;
        failed_suite["conclusion"] = json!("failure");
        assert!(!verified_run(&failed, &failed_suite, &head).unwrap().passed);
        assert!(workflow_path(".github/workflows/dev.yml"));
        assert!(!workflow_path(".github/workflows/../dev.yml"));
        assert!(!workflow_path(".github/workflows/dev.yml?ref=other"));
    }
}
