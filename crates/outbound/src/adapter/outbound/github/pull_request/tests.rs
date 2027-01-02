use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

use serde_json::{Value, json};

use super::*;
use crate::adapter::outbound::github::pr_validation::{
    GithubValidationApi, GithubValidationApiResponse,
};
use crate::application::port::outbound::github_pr_validation_port::GithubPrValidationErrorClass;

const HEAD: &str = "1111111111111111111111111111111111111111";
const NEW_HEAD: &str = "3333333333333333333333333333333333333333";
const MERGE: &str = "2222222222222222222222222222222222222222";

const PULL: &str = "/repos/acme/widgets/pulls/42";
const FILES: &str = "/repos/acme/widgets/pulls/42/files?per_page=100&page=";
const BRANCH: &str = "/repos/acme/widgets/branches/release%2F1";
const RULES: &str = "/repos/acme/widgets/rules/branches/release%2F1?per_page=100&page=";
const RUNS: &str = "/repos/acme/widgets/commits/1111111111111111111111111111111111111111/check-runs?filter=all&per_page=100&page=1";
const WORKFLOWS: &str = "/repos/acme/widgets/actions/runs?head_sha=1111111111111111111111111111111111111111&per_page=100&page=1";
const STATUS: &str = "/repos/acme/widgets/commits/1111111111111111111111111111111111111111/status?per_page=100&page=";

/// `open()` 의 시험 merge commit 은 `NEW_HEAD` 이다.
const TEST_MERGE_RUNS: &str = "/repos/acme/widgets/commits/3333333333333333333333333333333333333333/check-runs?per_page=100&page=1";
const TEST_MERGE_STATUS: &str = "/repos/acme/widgets/commits/3333333333333333333333333333333333333333/status?per_page=100&page=";

type MergeAnswer = Reading<ValidationHttpExchange>;

/// 경로마다 답을 순서대로 준다. 마지막 답은 계속 쓴다. 답이 없는 경로는 읽기 오류이다.
#[derive(Default)]
struct FakeGithub {
    answers: Mutex<BTreeMap<String, VecDeque<Value>>>,
    merges: Mutex<VecDeque<MergeAnswer>>,
    sent: Mutex<Vec<(String, Value)>>,
    gets: Mutex<Vec<String>>,
    wrong_identity: bool,
    pause_get: Option<Arc<std::sync::Barrier>>,
}

impl FakeGithub {
    fn on(self, endpoint: impl Into<String>, answers: impl IntoIterator<Item = Value>) -> Self {
        let answers = answers.into_iter().collect();
        self.answers
            .lock()
            .unwrap()
            .insert(endpoint.into(), answers);
        self
    }

    fn on_merge(self, answer: MergeAnswer) -> Self {
        self.merges.lock().unwrap().push_back(answer);
        self
    }

    fn port(self) -> (GithubPullRequestAdapter, Arc<Self>) {
        let api = Arc::new(self);
        let adapter = GithubPullRequestAdapter {
            reads: GithubPrValidationAdapter { api: api.clone() },
            writer: api.clone(),
        };
        (adapter, api)
    }

    fn sent(&self) -> usize {
        self.sent.lock().unwrap().len()
    }
}

fn answer(body: Value) -> GithubValidationApiResponse {
    GithubValidationApiResponse {
        body: body.to_string(),
        metadata: Default::default(),
    }
}

impl GithubValidationApi for FakeGithub {
    fn get(&self, endpoint: &str) -> Reading<GithubValidationApiResponse> {
        if let Some(pause) = &self.pause_get {
            pause.wait();
            pause.wait();
        }
        self.gets.lock().unwrap().push(endpoint.to_string());
        let mut answers = self.answers.lock().unwrap();
        let queue = answers
            .get_mut(endpoint)
            .ok_or_else(|| GithubPrValidationError::retryable(format!("no answer: {endpoint}")))?;
        let body = if queue.len() > 1 {
            queue.pop_front().unwrap()
        } else {
            queue[0].clone()
        };
        Ok(answer(body))
    }

    fn post(&self, _endpoint: &str, _body: &str) -> Reading<GithubValidationApiResponse> {
        Ok(answer(
            json!({"data": {"repository": {"pullRequest": {"reviewThreads": {
            "pageInfo": {"hasNextPage": false, "endCursor": null}, "nodes": []}}}}}),
        ))
    }
}

impl GithubMergeApi for FakeGithub {
    fn ensure_write_identity(&self) -> Result<()> {
        anyhow::ensure!(!self.wrong_identity, "wrong identity");
        Ok(())
    }

    fn send_merge(&self, endpoint: &str, body: &str) -> MergeAnswer {
        let body = serde_json::from_str(body).unwrap();
        self.sent.lock().unwrap().push((endpoint.into(), body));
        self.merges
            .lock()
            .unwrap()
            .pop_front()
            .expect("the merge was sent more often than expected")
    }
}

fn pull(number: u64, opened_at: &str) -> Value {
    json!({
        "number": number,
        "html_url": format!("https://github.com/acme/widgets/pull/{number}"),
        "created_at": opened_at,
        "head": {"ref": "work/a", "sha": HEAD, "repo": {"node_id": "R_base", "full_name": "acme/widgets"}},
        "base": {"ref": "release/1", "repo": {"node_id": "R_base", "full_name": "acme/widgets"}},
        "state": "open", "merged": false, "merge_commit_sha": NEW_HEAD,
        "mergeable_state": "clean", "changed_files": 1,
    })
}

fn open() -> Value {
    pull(42, "2026-01-02T00:00:00Z")
}

fn with(mut pull: Value, pointer: &str, value: Value) -> Value {
    *pull.pointer_mut(pointer).unwrap() = value;
    pull
}

fn merged() -> Value {
    let mut pull = open();
    pull["state"] = json!("closed");
    pull["merged"] = json!(true);
    pull["merge_commit_sha"] = json!(MERGE);
    pull["mergeable_state"] = json!("unknown");
    pull
}

fn target() -> GithubPullRequestTarget {
    GithubPullRequestTarget::new("acme/widgets", 42)
}

fn sha(value: &str) -> GithubCommitSha {
    GithubCommitSha::new(value)
}

fn list_page(page: usize) -> String {
    format!(
        "/repos/acme/widgets/pulls?state=all&sort=created&direction=desc&per_page=100&page={page}"
    )
}

fn since() -> DateTime<Utc> {
    "2026-01-01T00:00:00.700Z".parse().unwrap()
}

fn numbers(pulls: &[GithubListedPullRequest]) -> Vec<u64> {
    pulls.iter().map(|pull| pull.pull_request.number).collect()
}

#[test]
fn finding_reads_every_page_and_stops_at_an_older_pull_request() {
    let new = "2026-01-02T00:00:00Z";
    let first = (103..=202).rev().map(|number| pull(number, new)).collect();
    // 읽는 동안 새 PR 이 열려 103 이 다음 쪽에 다시 나온다. 1 은 `since` 와 같은 초에 열렸다.
    let second = json!([
        pull(103, new),
        pull(102, new),
        pull(1, "2026-01-01T00:00:00Z"),
        pull(0, "2025-12-31T23:59:59Z"),
    ]);
    let (port, _) = FakeGithub::default()
        .on(list_page(1), [Value::Array(first)])
        .on(list_page(2), [second])
        .port();

    let GithubPullRequestListing::Complete(found) =
        port.find_opened_since("acme/widgets", since()).unwrap()
    else {
        panic!("the listing reached an older pull request")
    };
    assert_eq!(found.len(), 102);
    assert_eq!(numbers(&found)[..2], [202, 201]);
    assert_eq!(numbers(&found)[99..], [103, 102, 1]);
}

#[test]
fn finding_never_reports_an_unread_page_as_the_end() {
    let page = || json!([pull(7, "2026-01-02T00:00:00Z")]);
    // 짧은 쪽 뒤의 쪽을 읽지 못했다.
    let (port, _) = FakeGithub::default().on(list_page(1), [page()]).port();
    assert!(port.find_opened_since("acme/widgets", since()).is_err());

    let mut fake = FakeGithub::default();
    for number in 1..=MAX_PAGINATED_PAGES {
        fake = fake.on(list_page(number), [page()]);
    }
    let (port, _) = fake.port();
    assert!(matches!(
        port.find_opened_since("acme/widgets", since()).unwrap(),
        GithubPullRequestListing::Incomplete(found) if numbers(&found) == [7]
    ));

    let (port, _) = FakeGithub::default().on(list_page(1), [json!([])]).port();
    assert_eq!(
        port.find_opened_since("acme/widgets", since()).unwrap(),
        GithubPullRequestListing::Complete(Vec::new())
    );
}

#[test]
fn finding_shows_the_repository_of_the_head_and_rejects_other_repositories() {
    let new = "2026-01-02T00:00:00Z";
    let fork = json!({"node_id": "R_fork", "full_name": "someone/widgets"});
    let (port, _) = FakeGithub::default()
        .on(
            list_page(1),
            [json!([
                with(pull(3, new), "/head/repo", fork.clone()),
                with(pull(2, new), "/head/repo", Value::Null),
                pull(1, new),
            ])],
        )
        .on(list_page(2), [json!([])])
        .port();
    let GithubPullRequestListing::Complete(found) =
        port.find_opened_since("acme/widgets", since()).unwrap()
    else {
        panic!("the listing is complete")
    };
    assert_eq!(
        found
            .iter()
            .map(|pull| pull.pull_request.head_repository_id.as_deref())
            .collect::<Vec<_>>(),
        [Some("R_fork"), None, Some("R_base")]
    );
    let mut pulls = found.iter().map(|pull| &pull.pull_request);
    assert!(pulls.all(|pull| pull.repository_id == "R_base" && pull.head_branch == "work/a"));

    let (port, api) = FakeGithub::default()
        .on(
            list_page(1),
            [json!([with(pull(3, new), "/base/repo", fork)])],
        )
        .port();
    assert!(port.find_opened_since("acme/widgets", since()).is_err());
    assert!(
        port.find_opened_since("acme/widgets/../x", since())
            .is_err()
    );
    assert_eq!(api.gets.lock().unwrap().len(), 1);
}

#[test]
fn finding_tells_open_closed_and_merged_pull_requests_apart() {
    let row = |number, state: &str, merged_at: Value| {
        let mut row = pull(number, "2026-01-02T00:00:00Z");
        // 목록의 줄에는 상세의 칸이 없다.
        for detail in ["merged", "mergeable_state", "changed_files"] {
            row.as_object_mut().unwrap().remove(detail);
        }
        row["state"] = json!(state);
        row["merged_at"] = merged_at;
        row
    };
    let (port, api) = FakeGithub::default()
        .on(
            list_page(1),
            [json!([
                row(4, "locked", Value::Null),
                row(3, "closed", json!("2026-01-03T00:00:00Z")),
                row(2, "closed", Value::Null),
                row(1, "open", Value::Null),
            ])],
        )
        .on(list_page(2), [json!([])])
        .port();
    let GithubPullRequestListing::Complete(found) =
        port.find_opened_since("acme/widgets", since()).unwrap()
    else {
        panic!("the listing is complete")
    };
    let states: Vec<_> = found.into_iter().map(|pull| pull.state).collect();
    assert_eq!(
        states,
        [
            GithubPrMergeState::Unknown("locked".into()),
            GithubPrMergeState::Merged,
            GithubPrMergeState::Closed,
            GithubPrMergeState::Open,
        ]
    );
    assert_eq!(api.gets.lock().unwrap().len(), 2);
}

fn protection(checks: Value) -> Value {
    json!({"protection": {"enabled": true, "required_status_checks": {"checks": checks}}})
}

fn rule(contexts: Value) -> Value {
    json!({"type": "required_status_checks", "parameters": {"required_status_checks": contexts}})
}

fn run(name: &str, app_id: u64, status: &str, conclusion: Value) -> Value {
    json!({
        "id": 1, "name": name, "head_sha": HEAD, "status": status, "conclusion": conclusion,
        "app": {"id": app_id, "slug": format!("app-{app_id}")}, "check_suite": null,
        "started_at": "2026-01-02T00:00:00Z", "completed_at": null,
    })
}

/// 규칙 하나 (`Gate`, 앱 7) 와 파일 하나가 있는 PR 이다.
fn readable(runs: Vec<Value>, statuses: Value) -> FakeGithub {
    let none = json!([]);
    FakeGithub::default()
        .on(PULL, [open()])
        .on(
            format!("{FILES}1"),
            [json!([{"filename": "b", "previous_filename": "a"}])],
        )
        .on(BRANCH, [protection(none.clone())])
        .on(
            format!("{RULES}1"),
            [json!([
                {"type": "deletion"},
                rule(json!([{"context": "Gate", "integration_id": 7}])),
            ])],
        )
        .on(format!("{RULES}2"), [none.clone()])
        .on(
            format!("{PULL}/reviews?per_page=100&page=1"),
            [none.clone()],
        )
        .on(
            "/repos/acme/widgets/issues/42/comments?per_page=100&page=1",
            [none],
        )
        .on(
            RUNS,
            [json!({"total_count": runs.len(), "check_runs": runs})],
        )
        .on(WORKFLOWS, [json!({"total_count": 0, "workflow_runs": []})])
        .on(TEST_MERGE_RUNS, [json!({"total_count": 0})])
        .on(format!("{TEST_MERGE_STATUS}1"), [json!({"statuses": []})])
        .on(format!("{STATUS}1"), [json!({"statuses": statuses})])
        .on(format!("{STATUS}2"), [json!({"statuses": []})])
}

fn required_checks(fake: FakeGithub) -> Reading<Vec<(String, GithubRequiredCheckStatus)>> {
    let observation = fake.port().0.read(&target()).unwrap();
    observation.required_checks.map(|required| {
        assert_eq!(required.sha, sha(HEAD));
        required
            .checks
            .into_iter()
            .map(|check| (check.name, check.status))
            .collect()
    })
}

#[test]
fn reading_returns_the_state_the_files_and_the_required_checks_of_one_head() {
    let fake = readable(
        vec![run("Gate", 7, "completed", json!("success"))],
        json!([]),
    );
    let observation = fake.port().0.read(&target()).unwrap();
    assert_eq!(observation.pull_request.head_sha, sha(HEAD));
    assert_eq!(observation.state, GithubPrMergeState::Open);
    // GitHub 은 열린 PR 에 시험 merge commit 을 준다. 합친 SHA 가 아니다.
    assert_eq!(observation.merge_sha, None);
    assert_eq!(
        observation.changed_files.unwrap(),
        [GithubChangedFile {
            path: "b".into(),
            previous_path: Some("a".into()),
            patch: None
        }]
    );
    assert_eq!(
        observation.required_checks.unwrap().checks,
        [GithubRequiredCheck {
            name: "Gate".into(),
            status: GithubRequiredCheckStatus::Passed
        }]
    );
}

#[test]
fn each_required_check_result_stays_different() {
    use GithubRequiredCheckStatus::*;
    let done = |conclusion: &str| vec![run("Gate", 7, "completed", json!(conclusion))];
    let status = |state: &str| json!([{"context": "Gate", "state": state}]);
    for (runs, statuses, expected) in [
        (done("success"), json!([]), Passed),
        (done("skipped"), json!([]), Skipped),
        (
            vec![run("Gate", 7, "in_progress", Value::Null)],
            json!([]),
            Pending,
        ),
        (done("failure"), json!([]), Failed),
        (done("something_new"), json!([]), Unknown),
        (Vec::new(), json!([]), NotReported),
        // 같은 이름이지만 다른 앱이 통과시켰다.
        (
            vec![run("Gate", 8, "completed", json!("success"))],
            json!([]),
            NotReported,
        ),
        // `pr_validation` 이 다듬으면 같은 이름이 되는 다른 검사이다.
        (
            vec![run(" Gate", 7, "completed", json!("success"))],
            json!([]),
            NotReported,
        ),
        // 이름이 같은 commit status 도 통과해야 한다.
        (done("success"), status("failure"), Failed),
        (done("success"), status("success"), Passed),
        // commit status 의 이름은 대소문자를 구분하지 않는다.
        (
            done("success"),
            json!([{"context": "gATE", "state": "failure"}]),
            Failed,
        ),
        // 어느 앱이 적었는지 모르는 commit status 만 있다.
        (Vec::new(), status("success"), Unknown),
        (Vec::new(), status("pending"), Pending),
    ] {
        let case = format!("{runs:?} {statuses}");
        assert_eq!(
            required_checks(readable(runs, statuses)).unwrap(),
            [("Gate".to_string(), expected)],
            "{case}"
        );
    }
}

#[test]
fn required_checks_come_from_both_branch_protection_and_rulesets() {
    let runs = vec![
        run("Gate", 7, "completed", json!("success")),
        run("Lint", 8, "completed", json!("success")),
        run("Lint", 9, "completed", json!("failure")),
    ];
    let fake = readable(runs, json!([{"context": "Legacy", "state": "success"}])).on(
        BRANCH,
        [protection(json!([
            {"context": "Legacy", "app_id": null},
            {"context": "Lint", "app_id": -1},
        ]))],
    );
    assert_eq!(
        required_checks(fake).unwrap(),
        [
            ("Gate".to_string(), GithubRequiredCheckStatus::Passed),
            ("Legacy".to_string(), GithubRequiredCheckStatus::Passed),
            // 앱을 정하지 않았으면 이름이 같은 모든 앱의 결과를 본다.
            ("Lint".to_string(), GithubRequiredCheckStatus::Failed),
        ]
    );

    // 규칙과 commit status 의 둘째 쪽도 읽는다.
    let fake = readable(
        Vec::new(),
        json!([{"context": "Other", "state": "success"}]),
    )
    .on(
        format!("{RULES}2"),
        [json!([rule(json!([{"context": "Second"}]))])],
    )
    .on(format!("{RULES}3"), [json!([])])
    .on(
        format!("{STATUS}2"),
        [json!({"statuses": [{"context": "Second", "state": "success"}]})],
    )
    .on(format!("{STATUS}3"), [json!({"statuses": []})]);
    assert_eq!(
        required_checks(fake).unwrap(),
        [
            ("Gate".to_string(), GithubRequiredCheckStatus::NotReported),
            ("Second".to_string(), GithubRequiredCheckStatus::Passed),
        ]
    );

    let fake = readable(Vec::new(), json!([])).on(format!("{RULES}1"), [json!([])]);
    assert_eq!(required_checks(fake).unwrap(), []);
}

/// GitHub Actions (앱 7) 의 workflow 하나가 만든 `Gate` 이다.
fn actions(workflow: Value) -> FakeGithub {
    let mut gate = run("Gate", 7, "completed", json!("success"));
    gate["app"]["slug"] = json!("github-actions");
    gate["check_suite"] = json!({"id": 5});
    readable(vec![gate], json!([])).on(
        WORKFLOWS,
        [json!({"total_count": 1, "workflow_runs": [workflow]})],
    )
}

fn workflow(event: &str) -> Value {
    json!({
        "id": 9, "name": "CI", "head_sha": HEAD, "status": "completed", "conclusion": "success",
        "event": event, "check_suite_id": 5, "run_attempt": 1,
        "run_started_at": "2026-01-02T00:00:00Z",
    })
}

#[test]
fn a_workflow_job_counts_only_for_the_events_that_github_counts() {
    let mut other_suite = workflow("pull_request");
    other_suite["check_suite_id"] = json!(6);
    let mut no_event = workflow("pull_request");
    no_event["event"] = Value::Null;
    let mut rerun = workflow("pull_request");
    rerun["run_attempt"] = json!(2);
    rerun["run_started_at"] = json!("2026-01-03T00:00:00Z");
    rerun["status"] = json!("in_progress");
    for (workflow, expected) in [
        (workflow("pull_request"), GithubRequiredCheckStatus::Passed),
        (
            workflow("workflow_dispatch"),
            GithubRequiredCheckStatus::NotReported,
        ),
        // 어느 workflow 나 사건이 만들었는지 모른다.
        (other_suite, GithubRequiredCheckStatus::Unknown),
        (no_event, GithubRequiredCheckStatus::Unknown),
        // 다시 돌리는 중이다. 앞의 성공은 지금의 결과가 아니다.
        (rerun, GithubRequiredCheckStatus::Pending),
    ] {
        assert_eq!(
            required_checks(actions(workflow.clone())).unwrap(),
            [("Gate".to_string(), expected)],
            "{workflow}"
        );
    }
}

#[test]
fn a_manual_success_does_not_hide_the_failure_of_the_pull_request() {
    let gate = |suite: u64, conclusion: &str, started_at: &str| {
        let mut gate = run("Gate", 7, "completed", json!(conclusion));
        gate["app"]["slug"] = json!("github-actions");
        gate["check_suite"] = json!({"id": suite});
        gate["started_at"] = json!(started_at);
        gate
    };
    let mut manual = workflow("workflow_dispatch");
    manual["check_suite_id"] = json!(6);
    let runs = vec![
        gate(5, "failure", "2026-01-02T00:00:00Z"),
        gate(6, "success", "2026-01-03T00:00:00Z"),
    ];
    let fake = readable(runs, json!([])).on(
        WORKFLOWS,
        [json!({"total_count": 2, "workflow_runs": [workflow("pull_request"), manual]})],
    );
    assert_eq!(
        required_checks(fake).unwrap(),
        [("Gate".to_string(), GithubRequiredCheckStatus::Failed)]
    );

    // 어느 앱이 만들었는지 모르는 성공은 통과가 아니다.
    let mut no_app = run("Gate", 7, "completed", json!("success"));
    no_app["app"] = Value::Null;
    let fake = readable(vec![no_app], json!([])).on(
        format!("{RULES}1"),
        [json!([rule(json!([{"context": "Gate"}]))])],
    );
    assert_eq!(
        required_checks(fake).unwrap(),
        [("Gate".to_string(), GithubRequiredCheckStatus::Unknown)]
    );
}

#[test]
fn the_test_merge_commit_decides_when_it_has_results() {
    let head_passed = || {
        readable(
            vec![run("Gate", 7, "completed", json!("success"))],
            json!([]),
        )
    };
    let mut failed = run("Gate", 7, "completed", json!("failure"));
    failed["head_sha"] = json!(NEW_HEAD);
    let test_merge_failed = head_passed()
        .on(TEST_MERGE_RUNS, [json!({"total_count": 1})])
        .on(
            RUNS.replace(HEAD, NEW_HEAD),
            [json!({"total_count": 1, "check_runs": [failed]})],
        )
        .on(
            WORKFLOWS.replace(HEAD, NEW_HEAD),
            [json!({"total_count": 0, "workflow_runs": []})],
        );
    let observation = test_merge_failed.port().0.read(&target()).unwrap();
    assert_eq!(
        observation.required_checks.unwrap(),
        GithubRequiredChecks {
            sha: sha(NEW_HEAD),
            checks: vec![GithubRequiredCheck {
                name: "Gate".into(),
                status: GithubRequiredCheckStatus::Failed
            }]
        }
    );

    // GitHub 이 다시 합쳐 보는 중이면 결과가 있는 시험 merge commit 은 예전 것일 수 있다.
    let recomputing =
        || head_passed().on(PULL, [with(open(), "/mergeable_state", json!("unknown"))]);
    assert!(required_checks(recomputing()).is_ok());
    assert!(
        required_checks(recomputing().on(TEST_MERGE_RUNS, [json!({"total_count": 1})])).is_err()
    );

    // 읽는 사이에 대상 브랜치가 나아가 시험 merge commit 이 바뀌었다. 앞의 셋은 처음과 snapshot 의 읽기이다.
    for (results, known) in [(0, true), (1, false)] {
        let moved = with(open(), "/merge_commit_sha", json!(MERGE));
        let fake = head_passed()
            .on(PULL, [open(), open(), open(), moved])
            .on(
                TEST_MERGE_RUNS.replace(NEW_HEAD, MERGE),
                [json!({"total_count": results})],
            )
            .on(
                format!("{}1", TEST_MERGE_STATUS.replace(NEW_HEAD, MERGE)),
                [json!({"statuses": []})],
            );
        assert_eq!(required_checks(fake).is_ok(), known);
    }
}

#[test]
fn what_could_not_be_read_is_unknown_and_not_absent() {
    let unreadable = |endpoint: &str| {
        let fake = readable(
            vec![run("Gate", 7, "completed", json!("success"))],
            json!([]),
        );
        fake.answers.lock().unwrap().remove(endpoint).unwrap();
        fake.port().0.read(&target()).unwrap()
    };
    for endpoint in [
        BRANCH.to_string(),
        format!("{RULES}1"),
        format!("{RULES}2"),
        RUNS.to_string(),
        format!("{STATUS}1"),
        TEST_MERGE_RUNS.to_string(),
        format!("{TEST_MERGE_STATUS}1"),
    ] {
        let observation = unreadable(&endpoint);
        assert!(observation.required_checks.is_err(), "{endpoint}");
        assert!(observation.changed_files.is_ok());
    }
    let observation = unreadable(&format!("{FILES}1"));
    assert!(observation.changed_files.is_err());
    assert!(observation.required_checks.is_ok());

    // PR 은 파일이 둘이라고 하지만 GitHub 이 하나만 주었다.
    let fake = readable(Vec::new(), json!([]))
        .on(PULL, [with(open(), "/changed_files", json!(2))])
        .on(format!("{FILES}2"), [json!([])]);
    assert!(
        fake.port()
            .0
            .read(&target())
            .unwrap()
            .changed_files
            .is_err()
    );

    let fake = readable(Vec::new(), json!([])).on(
        format!("{RULES}1"),
        [json!([{"type": "workflows", "parameters": {}}])],
    );
    assert!(required_checks(fake).is_err());
}

#[test]
fn a_pull_request_that_changes_while_it_is_read_is_an_error() {
    for changed in [
        with(open(), "/head/sha", json!(NEW_HEAD)),
        with(open(), "/base/ref", json!("main")),
        merged(),
    ] {
        let mut fake = readable(Vec::new(), json!([]));
        // 필수 검사가 없으면 PR 을 처음과 끝에 한 번씩 읽는다.
        fake = fake
            .on(format!("{RULES}1"), [json!([])])
            .on(PULL, [open(), changed]);
        assert_eq!(
            fake.port().0.read(&target()).unwrap_err().class,
            GithubPrValidationErrorClass::IdentityFailed
        );
    }
}

fn request() -> GithubPullRequestMergeRequest {
    GithubPullRequestMergeRequest {
        target: target(),
        expected_base_branch: "release/1".into(),
        expected_base: None,
        expected_head_sha: sha(HEAD),
        method: GithubMergeMethod::Rebase,
    }
}

fn merge_ok() -> MergeAnswer {
    Ok((200, Ok(answer(json!({"sha": MERGE, "merged": true})))))
}

fn refused(status: u16) -> MergeAnswer {
    let refusal = GithubPrValidationError::identity_failed(format!("HTTP {status}"));
    Ok((status, Err(refusal)))
}

fn lost() -> MergeAnswer {
    Err(GithubPrValidationError::retryable("timed out"))
}

fn already_merged() -> GithubPullRequestMergeOutcome {
    GithubPullRequestMergeOutcome::AlreadyMerged {
        head_sha: sha(HEAD),
        merge_sha: sha(MERGE),
    }
}

#[test]
fn merging_sends_the_expected_head_once_and_nothing_that_skips_a_rule() {
    let (port, api) = FakeGithub::default()
        .on(PULL, [open()])
        .on_merge(merge_ok())
        .port();
    assert_eq!(
        port.merge(&request()).unwrap(),
        GithubPullRequestMergeOutcome::Merged {
            merge_sha: sha(MERGE)
        }
    );
    // 본문 전부이다. 관리자나 우회의 선택이 없다.
    assert_eq!(
        *api.sent.lock().unwrap(),
        [(
            format!("{PULL}/merge"),
            json!({"sha": HEAD, "merge_method": "rebase"})
        )]
    );
}

#[test]
fn exact_repair_is_unsupported_by_the_head_only_rest_endpoint() {
    use crate::application::port::outbound::github_pull_request_port::GithubExactRepairMergeRequest;
    let (port, api) = FakeGithub::default().port();
    let request = GithubExactRepairMergeRequest {
        target: target(),
        repository_id: "repo-node".into(),
        base_branch: "dev".into(),
        base_sha: sha(NEW_HEAD),
        head_sha: sha(HEAD),
        method: GithubMergeMethod::Rebase,
    };
    assert_eq!(
        port.merge_exact_repair_if(&request, &|| true).unwrap(),
        GithubPullRequestMergeOutcome::AtomicBaseUnsupported
    );
    assert!(api.gets.lock().unwrap().is_empty());
    assert_eq!(api.sent(), 0);
}

#[test]
fn a_pull_request_that_cannot_merge_is_never_sent() {
    use GithubPullRequestMergeOutcome::*;
    let state = |state: &str| with(open(), "/mergeable_state", json!(state));
    for (pull, expected) in [
        (
            with(open(), "/head/sha", json!(NEW_HEAD)),
            Some(HeadChanged {
                head_sha: sha(NEW_HEAD),
            }),
        ),
        (
            with(open(), "/base/ref", json!("main")),
            Some(BaseChanged {
                base_branch: "main".into(),
            }),
        ),
        (merged(), Some(already_merged())),
        (with(open(), "/state", json!("closed")), Some(Closed)),
        // 관리자의 요청은 GitHub 이 그대로 받을 수 있다. 보내지 않아야 규칙이 지켜진다.
        (state("blocked"), Some(BlockedByRules)),
        (state("behind"), Some(BlockedByRules)),
        (state("dirty"), Some(Conflict)),
        (state("draft"), Some(Draft)),
        (state("unknown"), None),
        (state("something_new"), None),
    ] {
        let (port, api) = FakeGithub::default().on(PULL, [pull]).port();
        assert_eq!(port.merge(&request()).ok(), expected);
        assert_eq!(api.sent(), 0);
    }

    let (port, api) = FakeGithub::default().port();
    assert!(port.merge(&request()).is_err());
    let wrong_identity = FakeGithub {
        wrong_identity: true,
        ..FakeGithub::default().on(PULL, [open()])
    };
    let (other, other_api) = wrong_identity.port();
    assert!(other.merge(&request()).is_err());
    let mut no_sha = request();
    no_sha.expected_head_sha = sha("");
    assert!(other.merge(&no_sha).is_err());
    assert_eq!(api.sent() + other_api.sent(), 0);
}

#[test]
fn a_refused_merge_reads_the_pull_request_for_the_reason() {
    use GithubPullRequestMergeOutcome::*;
    let moved = with(open(), "/head/sha", json!(NEW_HEAD));
    let head_changed = HeadChanged {
        head_sha: sha(NEW_HEAD),
    };
    for (status, after, expected) in [
        (409, moved.clone(), Some(head_changed.clone())),
        (405, moved, Some(head_changed)),
        (405, merged(), Some(already_merged())),
        (405, open(), Some(BlockedByRules)),
        // head 가 다르다고 거절했지만 PR 에는 아직 보이지 않는다. 합치지 않은 것은 분명하다.
        (409, open(), None),
        (403, open(), None),
        (429, open(), None),
    ] {
        let (port, api) = FakeGithub::default()
            .on(PULL, [open(), after])
            .on_merge(refused(status))
            .port();
        assert_eq!(port.merge(&request()).ok(), expected, "HTTP {status}");
        assert_eq!(api.sent(), 1);
    }
}

#[test]
fn a_lost_answer_is_settled_by_reading_and_never_by_sending_again() {
    use GithubPullRequestMergeOutcome::*;
    let done = Reconciled {
        merge_sha: sha(MERGE),
    };
    for answer in [
        lost(),
        refused(502),
        refused(408),
        Ok((202, Ok(answer(json!({}))))),
        Ok((200, Ok(answer(json!({"unexpected": 1}))))),
    ] {
        let (port, api) = FakeGithub::default()
            .on(PULL, [open(), merged()])
            .on_merge(answer)
            .port();
        assert_eq!(port.merge(&request()).unwrap(), done);
        // 다시 불러도 이미 합친 PR 에는 보내지 않는다.
        assert_eq!(port.merge(&request()).unwrap(), already_merged());
        assert_eq!(api.sent(), 1);
    }

    // 답을 잃었고 PR 은 아직 열려 있다. 요청이 처리되는 중일 수 있다.
    let (port, api) = FakeGithub::default()
        .on(PULL, [open(), open(), merged()])
        .on_merge(lost())
        .port();
    assert_eq!(port.merge(&request()).unwrap(), Unknown);
    assert_eq!(port.merge(&request()).unwrap(), already_merged());
    assert_eq!(api.sent(), 1);

    // 다시 읽지도 못했다.
    let broken = json!({"not": "a pull request"});
    let (port, _) = FakeGithub::default()
        .on(PULL, [open(), broken])
        .on_merge(lost())
        .port();
    assert_eq!(port.merge(&request()).unwrap(), Unknown);
}

#[test]
fn automated_merge_checks_independent_parents_tip_permissions_and_rename_content() {
    let mut pr = open();
    pr["base"]["sha"] = json!(MERGE);
    pr["draft"] = json!(false);
    pr["body"] = json!("test");
    let mut tip = protection(json!([]));
    tip["name"] = json!("release/1");
    tip["commit"] = json!({"sha":MERGE});
    let patch = "@@ -1 +1 @@\n-old\n+new";
    let (port,fake)=readable(vec![],json!([]))
        .on(PULL,[pr])
        .on(BRANCH,[tip])
        .on("/repos/acme/widgets",[json!({"node_id":"R_base","permissions":{"push":true}})])
        .on(format!("/repos/acme/widgets/git/commits/{NEW_HEAD}"),[json!({"sha":NEW_HEAD,"parents":[{"sha":MERGE},{"sha":HEAD}]})])
        .on(format!("{FILES}1"),[json!([{"filename":"b","status":"renamed","previous_filename":"a","patch":patch,"additions":1,"deletions":1}])])
        .port();
    let read = port.read(&target()).unwrap();
    assert_eq!(read.base_sha, Some(sha(MERGE)));
    assert_eq!(read.can_push, Some(true));
    assert_eq!(read.test_merge.unwrap().parents, [sha(MERGE), sha(HEAD)]);
    assert_eq!(read.changed_files.unwrap()[0].patch.as_deref(), Some(patch));
    let mut req = request();
    req.expected_base = Some(("R_base".into(), sha(HEAD)));
    assert_eq!(
        port.merge(&req).unwrap(),
        GithubPullRequestMergeOutcome::BlockedByRules
    );
    assert_eq!(fake.sent(), 0);
}

#[test]
fn truncated_or_unattributed_patches_are_never_complete() {
    for file in [
        json!({"filename":"f","status":"renamed","patch":"@@ -1 +1 @@\n-a\n+b","additions":1,"deletions":1}),
        json!({"filename":"f","status":"modified","patch":"@@ -1 +1 @@\n-a\n+b","additions":2,"deletions":1}),
        json!({"filename":"f","status":"modified","additions":1,"deletions":1}),
    ] {
        let row: FileRow = serde_json::from_value(file).unwrap();
        assert!(row.complete_patch().is_none());
    }
}

#[test]
fn automated_merge_uses_live_branch_tip_not_the_old_or_absent_pr_base_sha() {
    for old_base in [json!(HEAD), Value::Null] {
        let mut pr = open();
        pr["base"]["sha"] = old_base;
        pr["draft"] = json!(false);
        let mut tip = protection(json!([]));
        tip["name"] = json!("release/1");
        tip["commit"] = json!({"sha":MERGE});
        let (port, fake) = readable(vec![], json!([]))
            .on(PULL, [pr])
            .on(BRANCH, [tip])
            .on(
                "/repos/acme/widgets",
                [json!({"node_id":"R_base","permissions":{"push":true}})],
            )
            .on_merge(Ok((200, Ok(answer(json!({"merged":true,"sha":NEW_HEAD}))))))
            .port();
        assert_eq!(port.read(&target()).unwrap().base_sha, Some(sha(MERGE)));
        let mut req = request();
        req.expected_base = Some(("R_base".into(), sha(MERGE)));
        assert_eq!(
            port.merge(&req).unwrap(),
            GithubPullRequestMergeOutcome::Merged {
                merge_sha: sha(NEW_HEAD)
            }
        );
        assert_eq!(fake.sent(), 1);
    }
}

#[test]
fn live_branch_lookup_rejects_wrong_names_invalid_shas_and_missing_reads() {
    for tip in [
        json!({"name":"other","commit":{"sha":MERGE}}),
        json!({"name":"release/1","commit":{"sha":"bad"}}),
        json!({}),
    ] {
        let mut pr = open();
        pr["draft"] = json!(false);
        let (port, fake) = FakeGithub::default()
            .on(PULL, [pr])
            .on(BRANCH, [tip])
            .port();
        assert!(port.read(&target()).unwrap().base_sha.is_none());
        let mut req = request();
        req.expected_base = Some(("R_base".into(), sha(MERGE)));
        assert_eq!(
            port.merge(&req).unwrap(),
            GithubPullRequestMergeOutcome::BlockedByRules
        );
        assert_eq!(fake.sent(), 0);
    }
}

#[test]
fn complete_patches_include_every_hunk_and_unchanged_context_line() {
    for (patch, added, removed) in [
        ("@@ -1 +1 @@\n-a\n+b", 1, 1),
        ("@@ -0,0 +1,2 @@\n+a\n+b", 2, 0),
        ("@@ -1,2 +0,0 @@\n-a\n-b", 0, 2),
        (
            "@@ -1,2 +1,2 @@ function\n same\n-a\n+b\n@@ -9 +9 @@\n-c\n+d",
            2,
            2,
        ),
        (
            "@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file",
            1,
            1,
        ),
    ] {
        let row: FileRow = serde_json::from_value(json!({"filename":"src/f.rs",
            "status":"modified", "patch":patch, "additions":added, "deletions":removed}))
        .unwrap();
        assert_eq!(row.complete_patch().as_deref(), Some(patch), "{patch}");
    }
    for (status, patch) in [
        ("modified", "@@ -1,2 +1,2 @@\n-a\n+b"),
        ("modified", "@@ -1 +1 @@\n-a\n+b\n extra"),
        ("modified", "@@ -x +1 @@\n-a\n+b"),
        ("modified", "@@ -1,2 +1,2 @@\n-a\n+b\n@@ -9,0 +9,0 @@"),
        ("unknown", "@@ -1 +1 @@\n-a\n+b"),
        ("modified", "Binary files a and b differ"),
    ] {
        let row: FileRow = serde_json::from_value(json!({"filename":"src/f.rs",
            "status":status, "patch":patch, "additions":1, "deletions":1}))
        .unwrap();
        assert!(row.complete_patch().is_none(), "{status}: {patch}");
    }
}

#[test]
fn same_test_merge_sha_with_new_results_invalidates_head_checks() {
    let fake = readable(
        vec![run("Gate", 7, "completed", json!("success"))],
        json!([]),
    )
    .on(
        TEST_MERGE_RUNS,
        [json!({"total_count": 0}), json!({"total_count": 1})],
    );
    assert!(
        fake.port()
            .0
            .read(&target())
            .unwrap()
            .required_checks
            .is_err()
    );
}

#[test]
fn actual_base_tip_must_bracket_files_and_required_checks() {
    let mut pr = open();
    pr["base"]["sha"] = json!(MERGE);
    let tip = |sha| {
        let mut row = protection(json!([]));
        row["name"] = json!("release/1");
        row["commit"] = json!({"sha":sha});
        row
    };
    for moved in [false, true] {
        let (port, fake) = readable(vec![], json!([]))
            .on(PULL, [pr.clone()])
            .on(
                BRANCH,
                [
                    tip(MERGE),
                    tip(MERGE),
                    tip(if moved { HEAD } else { MERGE }),
                ],
            )
            .port();
        let read = port.read(&target()).unwrap();
        assert_eq!(read.base_sha, (!moved).then(|| sha(MERGE)));
        let gets = fake.gets.lock().unwrap();
        let first = gets.iter().position(|path| path == BRANCH).unwrap();
        let files = gets
            .iter()
            .position(|path| path == &format!("{FILES}1"))
            .unwrap();
        let last = gets.iter().rposition(|path| path == BRANCH).unwrap();
        assert!(first < files && files < last);
        assert_eq!(fake.sent(), 0);
    }
}

#[test]
fn a_stop_while_reading_the_pull_prevents_the_merge_write() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let waiting = Arc::new(std::sync::Barrier::new(2));
    let (port, api) = FakeGithub {
        pause_get: Some(waiting.clone()),
        ..Default::default()
    }
    .on(PULL, [open()])
    .port();
    let stopped = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let pending =
            scope.spawn(|| port.merge_if(&request(), &|| !stopped.load(Ordering::Acquire)));
        waiting.wait();
        stopped.store(true, Ordering::Release);
        waiting.wait();
        assert_eq!(
            pending.join().unwrap().unwrap(),
            GithubPullRequestMergeOutcome::BlockedByRules
        );
    });
    assert_eq!(api.sent(), 0);
}

#[test]
fn lost_same_head_merge_reconciliation_is_not_a_direct_acknowledgement() {
    let (port, api) = FakeGithub::default()
        .on(PULL, [open(), merged()])
        .on_merge(lost())
        .port();
    let outcome = port.merge(&request()).unwrap();
    assert_eq!(
        outcome,
        GithubPullRequestMergeOutcome::Reconciled {
            merge_sha: sha(MERGE)
        }
    );
    assert_eq!(api.sent(), 1);
    assert_eq!(port.merge(&request()).unwrap(), already_merged());
    assert_eq!(api.sent(), 1);

    let (port, api) = FakeGithub::default()
        .on(PULL, [open(), with(merged(), "/head/sha", json!(NEW_HEAD))])
        .on_merge(lost())
        .port();
    assert_eq!(
        port.merge(&request()).unwrap(),
        GithubPullRequestMergeOutcome::AlreadyMerged {
            head_sha: sha(NEW_HEAD),
            merge_sha: sha(MERGE),
        }
    );
    assert_eq!(api.sent(), 1);
}
