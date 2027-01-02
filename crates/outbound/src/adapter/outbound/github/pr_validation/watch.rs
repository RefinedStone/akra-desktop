//! Read-only, exact-dev GitHub Actions evidence. Do not dispatch or rerun workflows.
use super::{GithubPrValidationAdapter, GithubValidationProviderMetadata};
use crate::adapter::outbound::git::context_path_evidence::github_origin;
use crate::application::port::outbound::akra_work_code_port::{CiAttemptCursor, CiRun, CiSnapshot};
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

fn is_complete(value: &Value) -> bool {
    value["status"] == "completed"
        && matches!(value["conclusion"].as_str(), Some("success" | "failure"))
}

fn is_pending(value: &Value) -> bool {
    matches!(
        value["status"].as_str(),
        Some("queued" | "in_progress" | "pending" | "requested" | "waiting")
    ) && value.get("conclusion").is_some_and(Value::is_null)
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
        && (is_complete(run) || is_pending(run)))
    .then_some(run)
}

fn verified_cursor(run: &Value, suite: &Value, head: &str) -> Option<CiAttemptCursor> {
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
        && suite["app"]["slug"] == "github-actions")
        .then_some(CiAttemptCursor {
            id,
            attempt,
            suite_id,
            app_id,
        })
}

fn verified_run(run: &Value, suite: &Value, head: &str) -> Option<CiRun> {
    let cursor = verified_cursor(run, suite, head)?;
    (is_complete(run) && is_complete(suite) && suite["conclusion"] == run["conclusion"]).then(
        || CiRun {
            id: cursor.id,
            attempt: cursor.attempt,
            suite_id: cursor.suite_id,
            app_id: cursor.app_id,
            passed: run["conclusion"] == "success",
        },
    )
}

fn verified_pending(run: &Value, suite: &Value, head: &str) -> Option<CiAttemptCursor> {
    (is_pending(run) && is_pending(suite))
        .then(|| verified_cursor(run, suite, head))
        .flatten()
}

/// A nonterminal attempt is a lower bound, not a verdict. Once a unique
/// run and its suite agree, a subsequent unknown read cannot unsee it.
/// A completed receipt still requires both surfaces to agree on requery.
fn read_attempt(
    read: &mut impl FnMut(&str) -> Option<Value>,
    prefix: &str,
    endpoint: &str,
    check: &CiSnapshot,
) -> (Option<CiRun>, Option<CiAttemptCursor>) {
    let get_run = |runs: &Value| {
        matching_run(runs, &check.repository_id, check.workflow_id, &check.head)
            .filter(|r| r["path"] == check.path)
            .cloned()
    };
    let Some(first) = read(endpoint).as_ref().and_then(get_run) else {
        return (None, None);
    };
    let Some(suite_id) = first["check_suite_id"].as_u64().filter(|id| *id > 0) else {
        return (None, None);
    };
    let suite_endpoint = format!("{prefix}/check-suites/{suite_id}");
    let suite = read(&suite_endpoint);
    let latest_suite = read(&suite_endpoint);
    // Always requery the run after reading its suite, including when the
    // old conclusion has stopped matching: this is how a rerun can be seen.
    let latest = read(endpoint).as_ref().and_then(get_run);
    if let Some(receipt) = suite
        .as_ref()
        .and_then(|s| verified_run(&first, s, &check.head))
        && latest_suite
            .as_ref()
            .and_then(|s| verified_run(&first, s, &check.head))
            .as_ref()
            == Some(&receipt)
        && latest.as_ref() == Some(&first)
    {
        return (Some(receipt), None);
    }

    let mut pending = suite
        .as_ref()
        .and_then(|s| verified_pending(&first, s, &check.head))
        .or_else(|| {
            latest_suite
                .as_ref()
                .and_then(|s| verified_pending(&first, s, &check.head))
        });
    // A rerun may be discovered in the final listing, after the first
    // suite was sampled. Verify the new attempt against its own suite.
    if let Some(last) = latest.as_ref()
        && is_pending(last)
        && last["id"] == first["id"]
        && let Some(number) = last["run_attempt"].as_u64()
        && first["run_attempt"].as_u64().is_some_and(|n| number >= n)
        && pending.as_ref().is_none_or(|p| number > p.attempt)
        && last != &first
        && let Some(id) = last["check_suite_id"].as_u64().filter(|id| *id > 0)
        && let Some(s) = read(&format!("{prefix}/check-suites/{id}"))
        && let Some(cursor) = verified_pending(last, &s, &check.head)
    {
        pending = Some(cursor);
    }
    (None, pending)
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
    read_ci_check_from(&api, &full_name, repository, workflow_id, revision)
}

fn read_ci_check_from(
    api: &GithubPrValidationAdapter,
    full_name: &str,
    repository: &WorkRepository,
    workflow_id: u64,
    revision: Option<&str>,
) -> Result<CiSnapshot> {
    ensure!(
        repository.base_branch.0 == "dev" && workflow_id > 0,
        "invalid CI target"
    );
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
    let workflow_endpoint = format!("{prefix}/actions/workflows/{workflow_id}");
    let workflow = read(&workflow_endpoint).context("workflow unavailable")?;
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
        pending: None,
    };
    let endpoint = format!(
        "{prefix}/actions/workflows/{workflow_id}/runs?branch=dev&event=push&head_sha={head}&per_page=100"
    );
    let (run, pending) = read_attempt(&mut read, &prefix, &endpoint, &snapshot);
    // Workflow activation and path can change without advancing the branch tip.
    if (run.is_some() || pending.is_some())
        && read(&workflow_endpoint)
            .is_some_and(|w| w["id"] == workflow_id && w["state"] == "active" && w["path"] == path)
    {
        snapshot.run = run;
        snapshot.pending = pending;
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

    use super::super::{GithubPrValidationError, GithubValidationApi, GithubValidationApiResponse};
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    type Replies = VecDeque<(String, Option<Value>)>;

    struct Fixture(Arc<Mutex<Replies>>);
    impl GithubValidationApi for Fixture {
        fn get(
            &self,
            endpoint: &str,
        ) -> std::result::Result<GithubValidationApiResponse, GithubPrValidationError> {
            let (expected, reply) = self
                .0
                .lock()
                .unwrap()
                .pop_front()
                .expect("extra provider request");
            assert_eq!(endpoint, expected);
            let reply =
                reply.ok_or_else(|| GithubPrValidationError::integrity_failed("fixture outage"))?;
            Ok(GithubValidationApiResponse {
                body: reply.to_string(),
                metadata: GithubValidationProviderMetadata::default(),
            })
        }

        fn post(
            &self,
            _: &str,
            _: &str,
        ) -> std::result::Result<GithubValidationApiResponse, GithubPrValidationError> {
            panic!("CI watching must not write to GitHub")
        }
    }

    const REPO: &str = "/repos/test/project";
    const WORKFLOW: &str = "/repos/test/project/actions/workflows/7";
    const BRANCH: &str = "/repos/test/project/branches/dev";
    const SUITE: &str = "/repos/test/project/check-suites/20";
    const PATH: &str = ".github/workflows/dev.yml";

    fn fixture(passed: bool, pinned: bool) -> Replies {
        let head = "a".repeat(40);
        let repo = json!({"node_id":"R_1"});
        let branch = json!({"name":"dev","commit":{"sha":head}});
        let workflow = json!({"id":7,"state":"active","path":PATH});
        let file = json!({"path":PATH,"type":"file","sha":"f".repeat(40)});
        let conclusion = if passed { "success" } else { "failure" };
        let runs = json!({"total_count":1,"workflow_runs":[{
            "id":11,"run_attempt":2,"check_suite_id":20,"workflow_id":7,"path":PATH,
            "head_sha":head,"head_branch":"dev","event":"push","repository":{"node_id":"R_1"},
            "head_repository":{"node_id":"R_1"},"status":"completed","conclusion":conclusion
        }]});
        let suite = json!({"id":20,"repository":{"node_id":"R_1"},"head_sha":head,"head_branch":"dev",
            "app":{"slug":"github-actions","id":15368},"status":"completed","conclusion":conclusion});
        let run_endpoint =
            format!("{WORKFLOW}/runs?branch=dev&event=push&head_sha={head}&per_page=100");
        let mut replies = Replies::from([(REPO.into(), Some(repo.clone()))]);
        if !pinned {
            replies.push_back((BRANCH.into(), Some(branch.clone())));
        }
        replies.extend([
            (WORKFLOW.into(), Some(workflow.clone())),
            (format!("{REPO}/contents/{PATH}?ref={head}"), Some(file)),
            (run_endpoint.clone(), Some(runs.clone())),
            (SUITE.into(), Some(suite.clone())),
            (SUITE.into(), Some(suite)),
            (run_endpoint, Some(runs)),
            (WORKFLOW.into(), Some(workflow)),
        ]);
        if !pinned {
            replies.push_back((BRANCH.into(), Some(branch)));
        }
        replies.push_back((REPO.into(), Some(repo)));
        replies
    }

    fn read_fixture(replies: Replies, pinned: bool) -> Result<CiSnapshot> {
        let shared = Arc::new(Mutex::new(replies));
        let adapter = GithubPrValidationAdapter::with_api(Fixture(shared.clone()));
        let repository = WorkRepository {
            id: "R_1".into(),
            workspace: "fixture".into(),
            base_branch: "dev".into(),
        };
        let head = "a".repeat(40);
        let result = read_ci_check_from(
            &adapter,
            "test/project",
            &repository,
            7,
            pinned.then_some(head.as_str()),
        );
        assert!(shared.lock().unwrap().is_empty(), "unused provider replies");
        result
    }

    #[test]
    fn provider_flow_reads_the_exact_dev_commit_and_pinned_baseline() {
        for pinned in [false, true] {
            for passed in [false, true] {
                let result = read_fixture(fixture(passed, pinned), pinned).unwrap();
                assert_eq!(result.head, "a".repeat(40));
                assert_eq!(result.definition, "f".repeat(40));
                assert_eq!(result.run.unwrap().passed, passed);
            }
        }
    }

    #[test]
    fn provider_flow_rejects_moving_evidence() {
        // Each mutation happens between the initial and final provider reads.
        let mutations = [
            (6, "/status", json!("in_progress"), 8, 1),
            (6, "/app/id", json!(999), 8, 1),
            (7, "/workflow_runs/0/run_attempt", json!(3), 8, 1),
            (7, "/workflow_runs/0/status", json!("queued"), 8, 1),
            (8, "/state", json!("disabled_manually"), 9, 0),
            (8, "/path", json!(".github/workflows/new.yml"), 9, 0),
        ];
        for (index, pointer, value, remove, count) in mutations {
            let mut replies = fixture(true, false);
            *replies[index]
                .1
                .as_mut()
                .unwrap()
                .pointer_mut(pointer)
                .unwrap() = value;
            replies.drain(remove..remove + count);
            let result = read_fixture(replies, false).unwrap();
            assert!(result.run.is_none(), "{pointer}");
        }

        let mut moved = fixture(true, false);
        moved[9].1.as_mut().unwrap()["commit"]["sha"] = json!("b".repeat(40));
        moved.pop_back(); // After branch mismatch the repository is not consulted.
        assert!(read_fixture(moved, false).is_err());
        let mut replaced = fixture(true, false);
        replaced[10].1.as_mut().unwrap()["node_id"] = json!("R_2");
        assert!(read_fixture(replaced, false).is_err());
    }

    #[test]
    fn provider_flow_is_unknown_on_partial_page_pending_or_outage() {
        for reply in [
            None,
            Some(json!({"total_count":2,"workflow_runs":[]})),
            Some(json!({"total_count":1,"workflow_runs":[{"status":"in_progress"}]})),
        ] {
            let mut replies = fixture(true, false);
            replies[4].1 = reply;
            replies.drain(5..9);
            assert!(read_fixture(replies, false).unwrap().run.is_none());
        }
        let mut replies = fixture(true, false);
        replies[6].1 = None;
        replies.drain(8..9);
        assert!(read_fixture(replies, false).unwrap().run.is_none());
    }

    fn mark_pending(s: &mut Value) {
        s["status"] = json!("in_progress");
        s["conclusion"] = Value::Null;
    }

    fn pending_fixture() -> Replies {
        let mut replies = fixture(true, false);
        for index in [4, 7] {
            let run = &mut replies[index].1.as_mut().unwrap()["workflow_runs"][0];
            mark_pending(run);
            run["run_attempt"] = json!(3);
        }
        for index in [5, 6] {
            mark_pending(replies[index].1.as_mut().unwrap());
        }
        replies
    }

    #[test]
    fn provider_flow_preserves_verified_pending_without_a_verdict() {
        let cursor = CiAttemptCursor {
            id: 11,
            attempt: 3,
            suite_id: 20,
            app_id: 15368,
        };
        for unavailable in [false, true] {
            let mut replies = pending_fixture();
            if unavailable {
                replies[6].1 = None;
                replies[7].1 = None;
            }
            let snapshot = read_fixture(replies, false).unwrap();
            assert!(snapshot.run.is_none());
            assert_eq!(snapshot.pending, Some(cursor.clone()));
        }
    }

    #[test]
    fn final_run_requery_verifies_the_higher_pending_attempt_even_when_the_old_suite_changes() {
        for suite_moved in [false, true] {
            let mut replies = fixture(true, false);
            let run = &mut replies[7].1.as_mut().unwrap()["workflow_runs"][0];
            mark_pending(run);
            run["run_attempt"] = json!(3);
            run["check_suite_id"] = json!(21);
            if suite_moved {
                mark_pending(replies[6].1.as_mut().unwrap());
            }
            let mut newer = replies[5].1.clone().unwrap();
            mark_pending(&mut newer);
            newer["id"] = json!(21);
            replies.insert(8, (format!("{REPO}/check-suites/21"), Some(newer)));
            let snapshot = read_fixture(replies, false).unwrap();
            assert!(snapshot.run.is_none());
            assert_eq!(
                snapshot.pending,
                Some(CiAttemptCursor {
                    id: 11,
                    attempt: 3,
                    suite_id: 21,
                    app_id: 15368
                })
            );
        }
    }

    #[test]
    fn pending_cursor_requires_the_exact_provider_and_workflow_identity() {
        for (field, value) in [
            ("/id", json!(99)),
            ("/repository/node_id", json!("wrong")),
            ("/head_sha", json!("b".repeat(40))),
            ("/head_branch", json!("main")),
            ("/app/slug", json!("other")),
            ("/app/id", json!(0)),
            ("/status", json!("completed")),
            ("/conclusion", json!("success")),
        ] {
            let mut replies = pending_fixture();
            for index in [5, 6] {
                *replies[index]
                    .1
                    .as_mut()
                    .unwrap()
                    .pointer_mut(field)
                    .unwrap() = value.clone();
            }
            replies.remove(8); // invalid cursor needs no workflow requery
            let snapshot = read_fixture(replies, false).unwrap();
            assert!(
                snapshot.run.is_none() && snapshot.pending.is_none(),
                "{field}"
            );
        }
        let mut changed = pending_fixture();
        changed[8].1.as_mut().unwrap()["path"] = json!(".github/workflows/other.yml");
        let snapshot = read_fixture(changed, false).unwrap();
        assert!(snapshot.run.is_none() && snapshot.pending.is_none());
        let mut moved = pending_fixture();
        moved[9].1.as_mut().unwrap()["commit"]["sha"] = json!("b".repeat(40));
        moved.pop_back();
        assert!(read_fixture(moved, false).is_err());
        let mut replaced = pending_fixture();
        replaced[10].1.as_mut().unwrap()["node_id"] = json!("R_2");
        assert!(read_fixture(replaced, false).is_err());
    }

    #[test]
    fn duplicate_partial_or_malformed_pending_listing_never_creates_a_cursor() {
        let first = pending_fixture()[4].1.as_ref().unwrap()["workflow_runs"][0].clone();
        let mut missing = first.clone();
        missing.as_object_mut().unwrap().remove("conclusion");
        for runs in [
            json!({"total_count":2,"workflow_runs":[first]}),
            json!({"total_count":2,"workflow_runs":[first,first]}),
            json!({"total_count":1,"workflow_runs":[missing]}),
        ] {
            let mut replies = pending_fixture();
            replies[4].1 = Some(runs);
            replies.drain(5..9);
            let snapshot = read_fixture(replies, false).unwrap();
            assert!(snapshot.run.is_none() && snapshot.pending.is_none());
        }
    }
}
