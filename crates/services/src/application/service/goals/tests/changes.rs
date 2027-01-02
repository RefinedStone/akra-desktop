//! `changes-only:` (#3706): the kernel compares the files itself and never trusts the report.
use super::*;
use std::collections::BTreeMap;

/// A workspace whose tree ID is its whole content.
#[derive(Clone, Default)]
struct Files(
    Arc<Mutex<BTreeMap<String, String>>>,
    Arc<Mutex<Option<Evidence>>>,
);

impl Files {
    fn write(&self, path: &str, text: &str) {
        self.0.lock().unwrap().insert(path.into(), text.into());
    }
    fn remove(&self, path: &str) {
        self.0.lock().unwrap().remove(path);
    }
    fn refuse(&self, reason: Option<Evidence>) {
        *self.1.lock().unwrap() = reason;
    }
    fn host(&self, j: &Journal) -> GoalService {
        GoalService::new(Box::new(j.clone()), Box::new(self.clone()))
    }
}

impl GoalVerifierPort for Files {
    fn verify(
        &self,
        room: &Room,
        task: &Task,
        attempt: VerifyGoalAttempt<'_>,
        report: &str,
    ) -> VerificationEvidence {
        if !task.limits_changes() {
            return Verifier.verify(room, task, attempt, report);
        }
        let row = |index, source, evidence: &Evidence| CriterionVerification {
            index,
            source,
            status: evidence.into(),
        };
        let person = Evidence::NeedsReview;
        let mut facts = test_evidence(attempt.changes.clone());
        facts
            .criteria
            .push(row(0, CriterionSource::WorkspaceFile, &attempt.changes));
        if task.acceptance_criteria.len() > 1 {
            facts
                .criteria
                .push(row(1, CriterionSource::UserReview, &person));
            if facts.result == Evidence::Pass {
                facts.result = person;
            }
        }
        facts
    }
    fn workspace_tree(&self, _: &Room) -> Result<String, Evidence> {
        match self.1.lock().unwrap().clone() {
            Some(reason) => Err(reason),
            None => Ok(json!(*self.0.lock().unwrap()).to_string()),
        }
    }
    fn changed_paths(&self, _: &Room, from: &str, to: &str) -> Result<Vec<String>, Evidence> {
        let read = |tree: &str| -> BTreeMap<String, String> { serde_json::from_str(tree).unwrap() };
        let (from, to) = (read(from), read(to));
        let paths: std::collections::BTreeSet<_> = from.keys().chain(to.keys()).collect();
        Ok(paths
            .into_iter()
            .filter(|path| from.get(*path) != to.get(*path))
            .cloned()
            .collect())
    }
}

/// An automatic, verified goal whose step `T1` may change only `src`. Its first request was sent.
fn start(files: &Files, tasks: &serde_json::Value) -> (Journal, Driver) {
    let (j, mut d) = (Journal::default(), Driver::default());
    let host = files.host(&j);
    let plan = json!({"action":"plan","threadId":"t","requestId":"one","goal":"test","auto":true,"verified":true});
    host.control(&mut d, &plan, 1).unwrap();
    host.tick(&mut d, 2).unwrap();
    d.answer = Some(tasks.to_string());
    host.tick(&mut d, 3).unwrap();
    host.tick(&mut d, 4).unwrap();
    (j, d)
}

fn limited_tasks() -> serde_json::Value {
    let mut tasks = proposed_tasks();
    tasks[0]["acceptanceCriteria"] = json!(["changes-only:src/, docs/goals.md"]);
    tasks
}

#[test]
fn a_change_outside_the_allowed_paths_is_repaired_and_earlier_work_is_not_counted() {
    let files = Files::default();
    files.write("notes.txt", "the user's own draft");
    let (j, mut d) = start(&files, &limited_tasks());
    let host = files.host(&j);
    assert!(d.sends[0].1.contains("changes-only:경로"));
    assert!(d.sends[1].1.contains(r#""startTree""#));
    assert_eq!(j.load().unwrap().required_schema(), 4);

    files.write("src/a.rs", "new");
    files.write("srcs/b.rs", "outside");
    report(&mut d, "T1", "done", "ready");
    host.tick(&mut d, 5).unwrap();
    let g = item(&j);
    assert_eq!((g.phase, g.index, g.repairs), (Phase::Queued, 0, 1));
    let event = g.events.iter().find(|e| e.message.contains("srcs/b.rs"));
    let event = &event.expect("the outside path is recorded").message;
    assert!(event.contains("1개 · srcs/b.rs ("));

    host.tick(&mut d, 6).unwrap();
    assert!(d.sends[2].1.contains("srcs/b.rs"), "{}", d.sends[2].1);
    files.remove("srcs/b.rs");
    report(&mut d, "T1", "done", "ready");
    host.tick(&mut d, 7).unwrap();
    let g = item(&j);
    assert_eq!(g.index, 1, "{}", g.reason);
    let spans = &g.verified_steps[0].changes.as_ref().unwrap().spans;
    assert_eq!(spans.len(), 1);
    assert!(spans[0].from.contains("notes.txt") && !spans[0].from.contains("src/a.rs"));
}

#[test]
fn a_done_report_without_a_changed_file_does_not_complete_the_step() {
    let files = Files::default();
    let (j, mut d) = start(&files, &limited_tasks());
    report(&mut d, "T1", "done", "ready");
    files.host(&j).tick(&mut d, 5).unwrap();
    let g = item(&j);
    assert_eq!((g.phase, g.index, g.repairs), (Phase::Queued, 0, 1));
}

#[test]
fn a_step_that_waited_is_not_blamed_for_the_step_that_ran_in_between() {
    let files = Files::default();
    let mut tasks = limited_tasks();
    tasks[1]["dependsOn"] = json!([]);
    tasks[1]["acceptanceCriteria"] = json!(["changes-only:docs"]);
    let (j, mut d) = start(&files, &tasks);
    let host = files.host(&j);
    files.write("src/a.rs", "half");
    files.write("stray.txt", "from T1");
    let question = r#"{"question":"Which target?","blockScope":"task"}"#;
    report(&mut d, "T1", "blocked", question);
    host.tick(&mut d, 5).unwrap();
    host.tick(&mut d, 6).unwrap();
    assert_eq!(item(&j).tasks[0].id, "T2", "{}", item(&j).reason);
    files.write("docs/b.md", "from T2");
    report(&mut d, "T2", "done", "ready");
    host.tick(&mut d, 7).unwrap();
    let g = item(&j);
    assert_eq!((g.index, g.phase), (1, Phase::Blocked), "{}", g.reason);

    let revision = g.revision;
    let reply = json!({"action":"answer","id":"one","revision":revision,"confirmed":true,"answer":"this one"});
    host.control(&mut d, &reply, 8).unwrap();
    host.tick(&mut d, 9).unwrap();
    report(&mut d, "T1", "done", "ready");
    host.tick(&mut d, 10).unwrap();
    let g = item(&j);
    let event = &g
        .events
        .iter()
        .rfind(|e| e.message.contains("허용 경로 밖"));
    let event = &event.expect("T1 left a stray file").message;
    assert!(event.contains("stray.txt") && !event.contains("docs/b.md"));
    // T1 removes its own stray file, and then also the result of T2.
    host.tick(&mut d, 11).unwrap();
    files.remove("stray.txt");
    files.remove("docs/b.md");
    report(&mut d, "T1", "done", "ready");
    host.tick(&mut d, 12).unwrap();
    let g = item(&j);
    let event = &g
        .events
        .iter()
        .rfind(|e| e.message.contains("허용 경로 밖"));
    let event = &event.unwrap().message;
    assert!(event.contains("1개 · docs/b.md (") && event.contains("from T2"));
    host.tick(&mut d, 13).unwrap();
    files.write("docs/b.md", "from T2");
    report(&mut d, "T1", "done", "ready");
    host.tick(&mut d, 14).unwrap();
    assert_eq!(item(&j).index, 2, "{}", item(&j).reason);
}

#[test]
fn a_step_is_not_sent_before_its_start_is_saved() {
    let files = Files::default();
    let (j, mut d) = (Journal::default(), Driver::default());
    let host = files.host(&j);
    proposed(&j, &mut d, &limited_tasks().to_string());
    action(&host, &mut d, &j, "approve");
    files.refuse(Some(Evidence::Pending));
    host.tick(&mut d, 12).unwrap();
    assert_eq!((item(&j).phase, d.sends.len()), (Phase::Queued, 1));
    files.refuse(Some(Evidence::NeedsReview));
    host.tick(&mut d, 13).unwrap();
    assert_eq!((item(&j).phase, d.sends.len()), (Phase::Paused, 1));
    files.refuse(None);
    action(&host, &mut d, &j, "resume");
    // A failure that does not pass leaves the queue to other goals after a minute.
    files.refuse(Some(Evidence::Pending));
    host.tick(&mut d, 1_000).unwrap();
    host.tick(&mut d, 60_999).unwrap();
    assert_eq!(item(&j).phase, Phase::Queued);
    host.tick(&mut d, 61_000).unwrap();
    assert_eq!((item(&j).phase, d.sends.len()), (Phase::Paused, 1));
    files.refuse(None);
    action(&host, &mut d, &j, "resume");
    host.tick(&mut d, 61_001).unwrap();
    assert_eq!((item(&j).phase, d.sends.len()), (Phase::Running, 2));
}

#[test]
fn work_done_before_an_unsent_step_is_retried_is_not_the_work_of_the_step() {
    let files = Files::default();
    let (j, mut d) = (Journal::default(), Driver::default());
    let host = files.host(&j);
    proposed(&j, &mut d, &limited_tasks().to_string());
    action(&host, &mut d, &j, "approve");
    host.tick(&mut d, 12).unwrap();
    d.unsent = true;
    d.observed = Some(Activity::default());
    host.tick(&mut d, 13).unwrap();
    files.write("notes.txt", "the user's own work while nothing ran");
    let g = item(&j);
    let retry = json!({"action":"retryNotSent","id":g.id,"revision":g.revision,"confirmed":true});
    host.control(&mut d, &retry, 14).unwrap();
    host.tick(&mut d, 15).unwrap();
    let spans = item(&j).changes.unwrap().spans;
    assert_eq!(spans.len(), 1);
    assert!(spans[0].from.contains("notes.txt"));
}

#[test]
fn a_path_that_two_steps_changed_belongs_to_the_later_one() {
    let files = Files::default();
    files.write("src/a.rs", "start");
    let start = files.workspace_tree(&room()).unwrap();
    files.write("src/a.rs", "first step");
    let paused = files.workspace_tree(&room()).unwrap();
    files.write("src/a.rs", "other step");
    let resumed = files.workspace_tree(&room()).unwrap();
    let changes = StepChanges {
        task_id: "T1".into(),
        spans: vec![
            ChangeSpan {
                from: start,
                attempt: 1,
                to: Some(paused),
            },
            ChangeSpan {
                from: resumed.clone(),
                attempt: 3,
                to: None,
            },
        ],
    };
    let check = |allowed: &str| {
        let task = Task {
            id: "T1".into(),
            acceptance_criteria: vec![format!("changes-only:{allowed}")],
            ..Task::default()
        };
        super::super::changes::check(&files, &task, Some(&changes), &room())
    };
    // The step did change its own path, and the later content is not its fault.
    assert_eq!(check("src"), Evidence::Pass);
    assert!(matches!(check("docs"), Evidence::Fail(reason) if reason.contains("없습니다")));
    // It takes the path back: the content of the other step is the one to restore.
    files.write("src/a.rs", "start");
    assert_eq!(check("src"), Evidence::Pass);
    assert!(matches!(check("docs"), Evidence::Fail(reason) if reason.contains(&resumed)));
}

#[test]
fn a_closed_last_span_keeps_its_own_evidence_when_a_later_step_takes_over() {
    let files = Files::default();
    files.write("src/a.rs", "start");
    let start = files.workspace_tree(&room()).unwrap();
    files.write("src/a.rs", "first step");
    let paused = files.workspace_tree(&room()).unwrap();
    let changes = StepChanges {
        task_id: "T1".into(),
        spans: vec![ChangeSpan {
            from: start,
            attempt: 1,
            to: Some(paused),
        }],
    };
    let task = Task {
        id: "T1".into(),
        acceptance_criteria: vec!["changes-only:src".into()],
        ..Task::default()
    };
    // Another goal starts, reverts this file and adds its own unrelated file.
    files.write("src/a.rs", "start");
    files.write("docs/later.md", "another step");
    assert_eq!(
        super::super::changes::check(&files, &task, Some(&changes), &room()),
        Evidence::Pass
    );
    // A closed span with no allowed change cannot be made valid by later work.
    let other_task = Task {
        acceptance_criteria: vec!["changes-only:docs".into()],
        ..task
    };
    assert!(matches!(
        super::super::changes::check(&files, &other_task, Some(&changes), &room()),
        Evidence::Fail(reason) if reason.contains("없습니다")
    ));
}

#[test]
fn a_repair_that_changes_nothing_is_not_repeated() {
    let files = Files::default();
    let (j, mut d) = start(&files, &limited_tasks());
    let host = files.host(&j);
    let mut now = 5;
    let mut attempt = |d: &mut Driver| {
        report(d, "T1", "done", "ready");
        host.tick(d, now).unwrap();
        host.tick(d, now + 1).unwrap();
        now += 2;
    };
    attempt(&mut d);
    assert_eq!((item(&j).phase, item(&j).repairs), (Phase::Running, 1));
    // The worker tried something else: other files and another failure.
    files.write("srcs/b.rs", "outside");
    attempt(&mut d);
    assert_eq!((item(&j).phase, item(&j).repairs), (Phase::Running, 2));
    attempt(&mut d);
    let held = item(&j);
    assert_eq!((held.phase, held.repairs), (Phase::Verify, 2));
    assert!(held.reason.contains("같은 실패"));
    assert_eq!(d.sends.len(), 4);
}

#[test]
fn a_second_check_of_one_attempt_keeps_the_answer_of_the_first() {
    for repair_changed_a_file in [true, false] {
        let files = Files::default();
        let (j, mut d) = start(&files, &limited_tasks());
        let host = files.host(&j);
        let auto = |d: &mut Driver, enabled: bool, now: i64| {
            let set =
                json!({"action":"auto","id":"one","revision":item(&j).revision,"enabled":enabled});
            host.control(d, &set, now).unwrap();
        };
        auto(&mut d, false, 5);
        report(&mut d, "T1", "done", "ready");
        host.tick(&mut d, 6).unwrap();
        host.tick(&mut d, 7).unwrap();
        assert_eq!((item(&j).phase, item(&j).repairs), (Phase::Running, 1));
        if repair_changed_a_file {
            files.write("srcs/b.rs", "outside");
        }
        report(&mut d, "T1", "done", "ready");
        host.tick(&mut d, 8).unwrap();
        let held = item(&j);
        assert_eq!((held.phase, held.repairs), (Phase::Verify, 1));
        let repeated = !repair_changed_a_file;
        assert_eq!(
            held.reason.contains("같은 실패"),
            repeated,
            "{}",
            held.reason
        );

        // Full automation checks the same attempt again and allows more repairs.
        auto(&mut d, true, 9);
        let checked = item(&j);
        let expected = if repeated {
            (Phase::Verify, 1)
        } else {
            (Phase::Queued, 2)
        };
        assert_eq!((checked.phase, checked.repairs), expected);
        assert_eq!(checked.reason.contains("같은 실패"), repeated);
    }
}

#[test]
fn a_waiting_goal_is_not_blamed_for_another_goal_in_the_same_folder() {
    let files = Files::default();
    let (j, mut d) = start(&files, &limited_tasks());
    let host = files.host(&j);
    files.write("src/a.rs", "half");
    report(
        &mut d,
        "T1",
        "blocked",
        r#"{"question":"Which target?","needsUser":true}"#,
    );
    host.tick(&mut d, 5).unwrap();
    assert_eq!(item(&j).phase, Phase::Blocked);

    // Another goal in the folder runs one step without a path limit.
    let mut book = j.load().unwrap();
    let mut other = item(&j);
    (other.id, other.thread_id) = ("two".into(), "u".into());
    other.target.as_mut().unwrap().thread_id = "u".into();
    other.target.as_mut().unwrap().conversation_id = Some("room-u".into());
    (other.last, other.changes, other.awaiting_decision) = (None, None, false);
    (other.phase, other.reason) = (Phase::Queued, "ready".into());
    other.tasks = serde_json::from_value(json!([proposed_tasks()[0]])).unwrap();
    other.checkpoints.clear();
    book.goals.push(other);
    j.save(&mut book).unwrap();
    host.tick(&mut d, 6).unwrap();
    assert_eq!(d.send_rooms.last().unwrap(), "u");
    files.write("docs/b.md", "from the other goal");
    report(&mut d, "T1", "done", "ready");
    host.tick(&mut d, 7).unwrap();
    assert_eq!(j.load().unwrap().goals[1].phase, Phase::Done);

    let answer = json!({"action":"answer","id":"one","revision":item(&j).revision,"confirmed":true,"answer":"this one"});
    host.control(&mut d, &answer, 8).unwrap();
    host.tick(&mut d, 9).unwrap();
    assert_eq!(d.send_rooms.last().unwrap(), "t");
    files.write("docs/a.md", "from this goal");
    report(&mut d, "T1", "done", "ready");
    host.tick(&mut d, 10).unwrap();
    let blamed = |event: &Event| event.message.contains("1개 · docs/a.md (");
    assert!(item(&j).events.iter().any(blamed), "{:?}", item(&j).events);
    host.tick(&mut d, 11).unwrap();
    files.remove("docs/a.md");
    report(&mut d, "T1", "done", "ready");
    host.tick(&mut d, 12).unwrap();
    assert_eq!(item(&j).index, 1, "{}", item(&j).reason);
}

#[test]
fn a_pull_request_does_not_replace_the_check_of_changed_files() {
    let files = Files::default();
    let mut tasks = limited_tasks();
    tasks[0]["acceptanceCriteria"] = json!(["changes-only:src", "merged"]);
    let (j, mut d) = start(&files, &tasks);
    let host = files.host(&j);
    files.write("Cargo.toml", "outside");
    report(&mut d, "T1", "done", "ready");
    host.tick(&mut d, 5).unwrap();
    let link = |merge: usize, review: Option<usize>| {
        json!({"action":"linkPr","id":"one","confirmed":true,"revision":item(&j).revision,
            "link":{"repository":"o/r","base":"dev","number":6,"head":"a".repeat(40),"mergeIndex":merge,"reviewIndex":review}})
    };
    assert!(host.control(&mut d, &link(0, None), 6).is_err());
    assert!(host.control(&mut d, &link(1, Some(0)), 7).is_err());
    assert!(item(&j).pull.is_none());
    host.control(&mut d, &link(1, None), 8).unwrap();
}

#[test]
fn a_failure_without_a_readable_workspace_keeps_the_repair_limit() {
    let files = Files::default();
    let (j, mut d) = start(&files, &limited_tasks());
    let host = files.host(&j);
    let failed_with = |g: &mut Goal, reason: &str| {
        g.sequence += 1;
        super::super::changes::repeats_failure(&files, g, &room(), reason)
    };
    let failed = |g: &mut Goal| failed_with(g, "same failure");
    report(&mut d, "T1", "done", "ready");
    host.tick(&mut d, 5).unwrap();
    let mut g = item(&j);
    files.refuse(Some(Evidence::Pending));
    assert!(!failed(&mut g) && !failed(&mut g));
    files.refuse(None);
    assert!(!failed(&mut g) && failed(&mut g));
    files.write("src/a.rs", "another try");
    assert!(!failed(&mut g) && failed(&mut g));
    assert!(!failed_with(&mut g, "another failure"));
    assert!(failed_with(&mut g, "another failure"));
    g.repairs = 0;
    assert!(
        !failed_with(&mut g, "another failure"),
        "a new answer allows a new repair"
    );
}

#[test]
fn a_spent_budget_holds_new_requests_until_a_person_resumes() {
    let files = Files::default();
    let (j, mut d) = start(&files, &proposed_tasks());
    let host = files.host(&j);
    // One planning request, then three for each of the three steps.
    let budget = item(&j).budget.unwrap();
    assert_eq!((budget.last_request, budget.until), (10, 3 + BUDGET_MS));
    let mut book = j.load().unwrap();
    let g = &mut book.goals[0];
    (g.sequence, g.phase, g.active) = (10, Phase::Queued, None);
    j.save(&mut book).unwrap();
    let sent = d.sends.len();
    host.tick(&mut d, 5).unwrap();
    assert_eq!((item(&j).phase, d.sends.len()), (Phase::Paused, sent));
    assert!(item(&j).reason.contains("소진"));

    action(&host, &mut d, &j, "resume");
    assert_eq!(item(&j).budget.unwrap().last_request, 19);
    let view = host.control(&mut d, &json!({"action":"list"}), 14).unwrap();
    assert_eq!(view["goals"][0]["remaining"]["requests"], 9);

    let mut book = j.load().unwrap();
    book.goals[0].budget.as_mut().unwrap().until = 20;
    j.save(&mut book).unwrap();
    host.tick(&mut d, 20).unwrap();
    assert_eq!((item(&j).phase, d.sends.len()), (Phase::Paused, sent));
}

#[test]
fn a_request_on_its_way_is_still_collected_after_the_budget_ends() {
    let files = Files::default();
    let (j, mut d) = start(&files, &proposed_tasks());
    let host = files.host(&j);
    let mut book = j.load().unwrap();
    book.goals[0].budget.as_mut().unwrap().until = 5;
    j.save(&mut book).unwrap();
    let sent = d.sends.len();
    report(&mut d, "T1", "done", "ready");
    host.tick(&mut d, 5).unwrap();
    assert_eq!((item(&j).phase, item(&j).index), (Phase::Queued, 1));
    host.tick(&mut d, 6).unwrap();
    assert_eq!((item(&j).phase, d.sends.len()), (Phase::Paused, sent));
}

#[test]
fn a_goal_without_evidence_mode_has_no_total_budget() {
    let (j, mut d) = (Journal::default(), Driver::default());
    let host = service(&j);
    proposed(&j, &mut d, &proposed_tasks().to_string());
    action(&host, &mut d, &j, "approve");
    assert_eq!(item(&j).budget, None);
}

fn room() -> Room {
    Driver::default().room("t").unwrap()
}

#[test]
fn a_person_cannot_confirm_a_step_after_its_files_changed_again() {
    let files = Files::default();
    let mut tasks = limited_tasks();
    tasks[0]["acceptanceCriteria"] = json!(["changes-only:src", "looks right"]);
    let (j, mut d) = start(&files, &tasks);
    let host = files.host(&j);
    files.write("src/a.rs", "new");
    report(&mut d, "T1", "done", "ready");
    host.tick(&mut d, 5).unwrap();
    assert_eq!((item(&j).phase, item(&j).index), (Phase::Verify, 0));
    let confirm = |d: &mut Driver| {
        let revision = item(&j).revision;
        let p = json!({"action":"confirm","id":"one","revision":revision,"confirmed":true});
        host.control(d, &p, 6)
    };
    files.write("other.rs", "later");
    assert!(confirm(&mut d).is_err());
    files.remove("other.rs");
    confirm(&mut d).unwrap();
    assert_eq!(item(&j).index, 1);
}

#[test]
fn a_plan_with_a_path_that_leaves_the_repository_is_refused() {
    for (criteria, valid) in [
        (json!(["changes-only:src/goals/,docs/a b.md"]), true),
        (json!(["changes-only:.github/workflows"]), true),
        (json!(["changes-only:"]), false),
        (json!(["changes-only:src,,docs"]), false),
        (json!(["changes-only:../other"]), false),
        (json!(["changes-only:/etc"]), false),
        (json!(["changes-only:C:/work"]), false),
        (json!(["changes-only:src/.GIT/hooks"]), false),
        (json!(["changes-only:src", "changes-only:docs"]), false),
    ] {
        let mut tasks = proposed_tasks();
        tasks[0]["acceptanceCriteria"] = criteria.clone();
        let (j, mut d) = (Journal::default(), Driver::default());
        proposed(&j, &mut d, &tasks.to_string());
        let host = service(&j);
        let revision = item(&j).revision;
        let approve = json!({"action":"approve","id":"one","revision":revision});
        assert_eq!(
            host.control(&mut d, &approve, 6).is_ok(),
            valid,
            "{criteria}"
        );
    }
}

pub(super) struct Merged;

impl GoalPullReaderPort for Merged {
    fn observe(&self, _: &Room, _: &GoalPull, _: &str) -> PullObservation {
        PullObservation::Merged(PullReceipt {
            merge_commit: "b".repeat(40),
            merged_at: 10,
            merged_by: "owner".into(),
            reviewer: Some("reviewer".into()),
            reviewed_at: Some(9),
            checks: vec![],
            failed_checks: vec![],
            observed_at: 12,
        })
    }
}

pub(super) fn pull_request(g: &Goal, merge: usize, review: Option<usize>) -> Value {
    json!({"action":"linkPr","id":g.id,"revision":g.revision,"confirmed":true,
        "link":{"repository":"o/r","base":"dev","number":6,"head":"a".repeat(40),
            "mergeIndex":merge,"reviewIndex":review}})
}

#[test]
fn machine_criteria_cannot_be_linked_as_merge_or_review() {
    let (j, mut d) = (Journal::default(), Driver::default());
    ready(&j, &mut d);
    for criterion in [
        "file:a",
        "contains:a:b",
        "changes-only:src/",
        "host-check:t:c",
        "ci-check:6:Tests",
    ] {
        let mut book = j.load().unwrap();
        book.goals[0].tasks[0].acceptance_criteria = vec!["merge".into(), criterion.into()];
        j.save(&mut book).unwrap();
        let before = item(&j);
        for p in [
            pull_request(&before, 1, None),
            pull_request(&before, 0, Some(1)),
        ] {
            assert!(service(&j).control(&mut d, &p, 10).is_err(), "{criterion}");
            assert_eq!(item(&j), before);
        }
    }
}

#[test]
fn audit_merged_pr_must_not_pass_out_of_scope_changes() {
    for outside in [true, false] {
        let files = Files::default();
        let mut tasks = limited_tasks();
        tasks.as_array_mut().unwrap().truncate(1);
        let (j, mut d) = start(&files, &tasks);
        if outside {
            files.write("outside.txt", "unexpected");
        }
        report(&mut d, "T1", "done", "ready");
        files.host(&j).tick(&mut d, 5).unwrap();
        let failed = item(&j);
        assert_eq!((failed.phase, failed.repairs), (Phase::Queued, 1));
        let p = pull_request(&failed, 0, None);
        assert!(files.host(&j).control(&mut d, &p, 6).is_err());

        // A previous version already accepted the same binding.
        let mut book = j.load().unwrap();
        let g = &mut book.goals[0];
        g.phase = Phase::Blocked;
        g.pull = Some(GoalPull {
            link: serde_json::from_value(p["link"].clone()).unwrap(),
            task_id: "T1".into(),
            plan_version: g.plan_version,
            attempt: g.sequence,
            linked_at: 6,
            next_check_at: 12,
            receipt: Some(PullReceipt {
                merge_commit: "b".repeat(40),
                merged_at: 10,
                merged_by: "owner".into(),
                reviewer: Some("reviewer".into()),
                reviewed_at: Some(9),
                checks: vec![],
                failed_checks: vec![],
                observed_at: 12,
            }),
        });
        // Exercise the old persisted shape, rather than relying on a fresh link action.
        let saved = serde_json::to_string(&book).unwrap();
        let mut restored: Book = serde_json::from_str(&saved).unwrap();
        j.save(&mut restored).unwrap();
        files
            .host(&j)
            .with_pulls(Box::new(Merged))
            .tick(&mut d, 12)
            .unwrap();
        let held = item(&j);
        assert_eq!((held.phase, held.index), (Phase::Blocked, 0));
        assert_eq!(held.verification, failed.verification);
        assert_eq!(d.sends.len(), 2);
    }
}

#[test]
fn pull_rechecks_the_change_limit_and_finishes_once_with_independent_review() {
    let files = Files::default();
    let mut tasks = limited_tasks();
    tasks.as_array_mut().unwrap().truncate(1);
    tasks[0]["acceptanceCriteria"] = json!(["changes-only:src/", "pr-merge:6", "pr-review:6"]);
    let (j, mut d) = start(&files, &tasks);
    files.write("outside.txt", "unexpected");
    report(&mut d, "T1", "done", "ready");
    files.host(&j).tick(&mut d, 5).unwrap();
    let g = item(&j);
    assert_eq!(g.phase, Phase::Blocked);
    let host = files.host(&j).with_pulls(Box::new(Merged));
    host.control(&mut d, &pull_request(&g, 1, Some(2)), 6)
        .unwrap();
    host.tick(&mut d, 12).unwrap();
    let held = item(&j);
    assert_eq!(held.phase, Phase::Blocked);
    let record = held.verification.unwrap();
    assert_eq!(record.status, CriterionStatus::Failed);
    assert_eq!(record.criteria[0], g.verification.unwrap().criteria[0]);
    assert!(
        record.criteria[1..]
            .iter()
            .all(|row| row.source == CriterionSource::GithubCheck
                && row.status == CriterionStatus::Passed)
    );
    assert!(
        held.events
            .iter()
            .any(|e| e.message.contains("outside.txt"))
    );
    files.remove("outside.txt");
    let check = |d: &mut Driver| {
        let p = json!({"action":"check","id":"one","revision":item(&j).revision});
        host.control(d, &p, 13).unwrap();
    };
    check(&mut d);
    assert_eq!(item(&j).phase, Phase::Blocked, "no changes");
    files.write("src/a.rs", "ok");
    check(&mut d);
    host.tick(&mut d, 400_000).unwrap();
    let done = item(&j);
    assert_eq!(done.phase, Phase::Done);
    assert_eq!(
        (
            done.verified_steps.len(),
            done.pull_history.len(),
            d.sends.len()
        ),
        (1, 1, 2)
    );
}

#[test]
fn a_restored_automatic_confirmation_rechecks_the_same_files_as_a_person() {
    let files = Files::default();
    let (j, mut d) = start(&files, &limited_tasks());
    files.write("src/a.rs", "ok");
    let mut book = j.load().unwrap();
    let g = &mut book.goals[0];
    g.last = g.active.take();
    g.phase = Phase::Verify;
    g.verification = Some(super::completion::verified(g));
    j.save(&mut book).unwrap();
    files.write("outside.txt", "later");
    let host = files.host(&j);
    let p = json!({"action":"confirm","id":"one","revision":item(&j).revision});
    assert!(host.control(&mut d, &p, 5).is_err());
    host.tick(&mut d, 6).unwrap();
    let held = item(&j);
    assert_eq!((held.phase, held.index), (Phase::Verify, 0));
    assert_eq!(
        held.verification.unwrap().criteria[0].status,
        CriterionStatus::Failed
    );
    assert_eq!(d.sends.len(), 2);
}

#[test]
fn a_merged_pull_uses_only_the_current_host_attempt_start() {
    struct HostCheck;
    impl GoalVerifierPort for HostCheck {
        fn verify(
            &self,
            room: &Room,
            task: &Task,
            attempt: VerifyGoalAttempt<'_>,
            _: &str,
        ) -> VerificationEvidence {
            let matched = attempt.send_started_at == Some(4)
                && room.last.as_deref() == Some(attempt.request_id);
            Verifier.verify(
                room,
                task,
                attempt,
                if matched { "ready" } else { "unavailable" },
            )
        }
    }
    for current in [false, true] {
        let mut tasks = proposed_tasks();
        tasks.as_array_mut().unwrap().truncate(1);
        tasks[0]["acceptanceCriteria"] = json!(["host-check:t:c", "pr-merge:6"]);
        let (j, mut d) = start(&Files::default(), &tasks);
        d.observed = Some(Activity {
            available: true,
            send_started_at: Some(4),
            account_match: AccountMatch::Match,
            room_match: Some(true),
            marker_observed_at: Some(5),
            observed_at: 5,
            ..Activity::default()
        });
        report(&mut d, "T1", "done", "ready");
        let host =
            GoalService::new(Box::new(j.clone()), Box::new(HostCheck)).with_pulls(Box::new(Merged));
        host.tick(&mut d, 5).unwrap();
        host.control(&mut d, &pull_request(&item(&j), 1, None), 6)
            .unwrap();
        if !current {
            let mut book = j.load().unwrap();
            book.goals[0].execution.as_mut().unwrap().generation += 1;
            j.save(&mut book).unwrap();
        }
        host.tick(&mut d, 12).unwrap();
        let checked = item(&j);
        assert_eq!(checked.phase == Phase::Done, current);
        let row = &checked.verification.as_ref().unwrap().criteria[0];
        assert_eq!(row.source, CriterionSource::HostVerification);
        assert_eq!(row.status == CriterionStatus::Passed, current);
        assert_eq!(d.sends.len(), 2);
    }
}
