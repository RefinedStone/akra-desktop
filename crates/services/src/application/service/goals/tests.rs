//! End-to-end orchestration with an injected clock, no external account and no real turns.
mod acceptance;
mod autonomy;
mod changes;
mod clock;
mod completion;
mod dispatch;
mod projection;

#[test]
fn gateway_lifetime_covers_review_queue_and_recovery_without_dispatch() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    let host = service(&journal);
    assert!(!host.has_pending_work());
    proposed(&journal, &mut driver, &proposed_tasks().to_string());
    assert!(host.has_pending_work(), "waiting for approval");
    action(&host, &mut driver, &journal, "approve");
    assert!(host.has_pending_work(), "queued before the next tick");
    let mut book = journal.load().unwrap();
    book.goals[0].phase = Phase::Paused;
    book.goals[0].process_unconfirmed = true;
    journal.save(&mut book).unwrap();
    assert!(host.has_pending_work(), "termination unconfirmed");
    book.goals[0].process_unconfirmed = false;
    book.goals[0].phase = Phase::Stopped;
    journal.save(&mut book).unwrap();
    assert!(!host.has_pending_work());
    assert_eq!(driver.sends.len(), 1, "only the original planning turn");
}

#[test]
fn goal_pull_does_not_delay_a_stop_in_another_room() {
    let j = Journal::default();
    let mut driver = Driver::default();
    ready(&j, &mut driver);
    let host = service(&j);
    let mut waiting = item(&j);
    waiting.id = "pr".into();
    waiting.thread_id = "other".into();
    waiting.phase = Phase::Blocked;
    waiting.pull = Some(GoalPull {
        link: PullLink {
            repository: "o/r".into(),
            base: "dev".into(),
            number: 6,
            head: "a".repeat(40),
            merge_index: 0,
            review_index: None,
        },
        task_id: "T1".into(),
        plan_version: waiting.plan_version,
        attempt: waiting.sequence,
        linked_at: 11,
        next_check_at: 13,
        receipt: None,
    });
    host.tick(&mut driver, 12).unwrap();
    let mut book = j.load().unwrap();
    book.goals.push(waiting);
    j.save(&mut book).unwrap();
    action(&host, &mut driver, &j, "stop");
    host.tick(&mut driver, 13).unwrap();
    assert!(driver.stopped);
    assert_eq!(
        j.load().unwrap().goals[1]
            .pull
            .as_ref()
            .unwrap()
            .next_check_at,
        13
    );
}

#[test]
fn goal_pull_restart_only_reads_and_never_repeats_a_merge() {
    struct Source(i64);
    impl GoalPullReaderPort for Source {
        fn observe(&self, _: &Room, _: &GoalPull, _: &str) -> PullObservation {
            if self.0 == 0 {
                return PullObservation::Unavailable;
            }
            PullObservation::Merged(PullReceipt {
                merge_commit: "b".repeat(40),
                merged_at: 10,
                merged_by: "tester".into(),
                reviewer: None,
                reviewed_at: None,
                checks: vec!["Tests".into()],
                failed_checks: vec![],
                observed_at: self.0,
            })
        }
    }
    for auto in [false, true] {
        for review in [false, true] {
            let j = Journal::default();
            let mut d = Driver::default();
            ready(&j, &mut d);
            let mut book = j.load().unwrap();
            let g = &mut book.goals[0];
            g.auto = auto;
            g.tasks.truncate(1);
            g.tasks[0]
                .acceptance_criteria
                .push("ci-check:6:Tests".into());
            if review {
                g.tasks[0].acceptance_criteria.push("pr-review:6".into())
            }
            j.save(&mut book).unwrap();
            let link = json!({"action":"linkPr","id":"one","confirmed":true,"revision":item(&j).revision,
            "link":{"repository":"o/r","base":"dev","number":6,"head":"a".repeat(40),"mergeIndex":0,"reviewIndex":review.then_some(2)}});
            service(&j).control(&mut d, &link, 12).unwrap();
            for (source, now) in [(0, 13), (11, 31000), (32000, 63000)] {
                assert_eq!(item(&j).phase, Phase::Blocked);
                assert!(service(&j).has_pending_work(), "awaiting a PR observation");
                service(&j)
                    .with_pulls(Box::new(Source(source)))
                    .tick(&mut d, now)
                    .unwrap();
            }
            let g = item(&j);
            if review {
                assert_eq!(g.phase, Phase::Blocked);
                let rows = &g.verification.unwrap().criteria;
                assert_eq!(rows[0].status, CriterionStatus::Passed);
                assert_eq!(rows[1].status, CriterionStatus::Passed);
                assert_eq!(rows[2].status, CriterionStatus::Unavailable);
                assert!(
                    service(&j)
                        .control(
                            &mut d,
                            &json!({"id":"one","revision":g.revision,"action":"rework"}),
                            64000
                        )
                        .is_err()
                );
            } else {
                assert_eq!(g.phase, Phase::Done);
                assert_eq!(g.pull_history.len(), 1);
            }
            service(&j).tick(&mut d, 65000).unwrap();
            assert_eq!(d.sends.len(), 1);
        }
    }
}

use super::*;
use crate::application::port::outbound::goal_port::VerifyGoalAttempt;
use crate::domain::delegation::{AccountMatch, Delivery, Phase as PagePhase, TunnelConnection};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Journal(Arc<Mutex<Book>>);
impl GoalStorePort for Journal {
    fn load(&self) -> Result<Book> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn save(&self, b: &mut Book) -> Result<()> {
        let mut old = self.0.lock().unwrap();
        ensure!(b.generation == old.generation, StaleGoalBook);
        assert!(b.goals.iter().filter(|g| g.holds_slot()).count() <= 1);
        b.generation += 1;
        *old = b.clone();
        Ok(())
    }
}
struct Verifier;
impl GoalVerifierPort for Verifier {
    fn verify(
        &self,
        _: &Room,
        task: &Task,
        attempt: VerifyGoalAttempt<'_>,
        report: &str,
    ) -> VerificationEvidence {
        let mut facts = test_evidence(match report {
            "missing" | "partial" | "part" | "still" => Evidence::Fail("missing test".into()),
            "ready" => Evidence::Pass,
            "manual" if attempt.accept_user_review => Evidence::Pass,
            _ => Evidence::NeedsReview,
        });
        facts.criteria = task
            .acceptance_criteria
            .iter()
            .enumerate()
            .map(|(index, text)| CriterionVerification {
                index,
                source: CriterionSource::for_criterion(text),
                status: CriterionStatus::from(&facts.result),
            })
            .collect();
        facts
    }
}

fn test_evidence(result: Evidence) -> VerificationEvidence {
    VerificationEvidence {
        result,
        criteria: vec![],
        source: None,
        next_check_at: None,
    }
}
#[derive(Default)]
struct Driver {
    length_limit: bool,
    opened: Option<String>,
    host_evidence: HostEvidence,
    delayed: Option<String>,
    screen_answer: bool,
    remote: bool,
    stop_unconfirmed: bool,
    sends: Vec<(String, String)>,
    send_rooms: Vec<String>,
    handoff_calls: usize,
    fresh_account: Option<String>,
    lost: bool,
    /// A person's turn came first. The next send is refused before it is stored.
    room_changed: bool,
    unsent: bool,
    answer: Option<String>,
    stopped: bool,
    no_receipt: bool,
    observed: Option<Activity>,
    backend_id: Option<&'static str>,
    /// The backend the next turn falls back to after a refused model choice.
    fallback: Option<String>,
    room_backend: Option<String>,
    room_cwd: Option<&'static str>,
}
impl crate::application::port::outbound::goal_port::GoalBackendPort for Driver {
    fn goal_backend(&self) -> crate::application::port::outbound::goal_port::GoalBackend {
        crate::application::port::outbound::goal_port::GoalBackend {
            id: self.backend_id.unwrap_or("test"),
            missing: &[],
        }
    }
}

impl GoalExecutorPort for Driver {
    fn room_exhausted(&self, _: &str, _: &str) -> bool {
        self.length_limit && self.unsent
    }
    fn open_successor(&mut self, from: &str, key: &str) -> Result<String> {
        ensure!(from == "t", "foreign");
        assert_eq!(self.opened.get_or_insert(key.into()), key);
        Ok("fresh".into())
    }
    fn host_evidence(&self, _: &ExecutionIntent) -> HostEvidence {
        self.host_evidence
    }
    fn allocation_ready(&self, thread: &str, _: bool) -> bool {
        self.delayed.as_deref() != Some(thread)
    }
    fn transfer(&mut self, from: &str, to: &str) -> Result<()> {
        ensure!(from == "t" && to == "fresh", "target");
        self.handoff_calls += 1;
        self.fresh_account = Some("tester".into());
        Ok(())
    }
    fn room(&self, id: &str) -> Result<Room> {
        let last = self
            .send_rooms
            .iter()
            .rposition(|room| room == id)
            .map(|index| self.sends[index].0.clone());
        let account = if id == "fresh" && last.is_none() {
            self.fresh_account.clone()
        } else {
            Some("tester".into())
        };
        Ok(Room {
            target: account.map(|account_id| {
                crate::domain::goal_orchestration::model::ExecutionTarget {
                    account_id,
                    profile_id: "test".into(),
                    tool_host_id: "local".into(),
                    connector_id: None,
                    thread_id: id.into(),
                    conversation_id: (id != "fresh" || last.is_some())
                        .then(|| format!("room-{id}")),
                }
            }),
            thread_id: id.into(),
            host: "local".into(),
            backend: self.room_backend.clone().unwrap_or_else(|| "test".into()),
            cwd: self.room_cwd.unwrap_or("workspace").into(),
            remote: self.remote,
            last,
            busy: false,
        })
    }
    fn submit(&mut self, room: &Room, key: &str, text: &str, planning: bool) -> Result<()> {
        ensure!(!std::mem::take(&mut self.room_changed), RoomChanged);
        assert_eq!(
            planning,
            self.sends.is_empty()
                || (self.unsent && self.sends.len() == 1)
                || text.starts_with("프로젝트 조정 역할")
                || text.contains("직전 계획은 승인할 수 없었다")
        );
        assert!(!self.sends.iter().any(|s| s.0 == key));
        self.sends.push((key.into(), text.into()));
        self.send_rooms.push(room.thread_id.clone());
        if let Some(fallback) = self.fallback.take() {
            self.room_backend = Some(fallback);
        }
        self.answer = None;
        self.unsent = false;
        ensure!(!self.lost, "reply lost");
        Ok(())
    }
    fn sample(&self, room: &str, key: &str, now: i64) -> Sample {
        if self
            .send_rooms
            .iter()
            .rposition(|entry| entry == room)
            .is_none_or(|index| self.sends[index].0 != key)
        {
            return Sample {
                state: Outcome::DriverMissing,
                activity: Activity::default(),
            };
        }
        let state = if self.unsent {
            Outcome::NotSent
        } else if self.stopped {
            if self.stop_unconfirmed {
                Outcome::StopUnknown
            } else {
                Outcome::Stopped
            }
        } else if let Some(answer) = &self.answer {
            Outcome::Complete {
                answer: answer.clone(),
                exact: !self.screen_answer,
            }
        } else if self.lost {
            Outcome::Missing
        } else {
            Outcome::Live
        };
        Sample {
            state,
            activity: self.observed.clone().unwrap_or_else(|| Activity {
                available: !self.no_receipt,
                observed_at: now,
                marker_observed_at: Some(now),
                account_match: AccountMatch::Match,
                room_match: Some(true),
                draft: Some(false),
                delivery: Some(Delivery::Observed),
                ..Default::default()
            }),
        }
    }
    fn model_fallback(&self, _: &str) -> Option<String> {
        self.fallback.clone()
    }
    fn stop(&mut self, _: &str, _: &str) -> Result<()> {
        self.stopped = true;
        Ok(())
    }
}
fn service(j: &Journal) -> GoalService {
    GoalService::new(Box::new(j.clone()), Box::new(Verifier))
}
fn item(j: &Journal) -> Goal {
    j.load().unwrap().goals.remove(0)
}
fn action(s: &GoalService, d: &mut Driver, j: &Journal, a: &str) {
    let g = item(j);
    s.control(d, &json!({"action":a,"id":g.id,"revision":g.revision}), 11)
        .unwrap();
}
fn proposed_tasks() -> serde_json::Value {
    json!([
        {"id":"T1","title":"Diff 분석","dependsOn":[],"scope":"현재 Diff 화면","deliverables":["현행 동작 기록"],"acceptanceCriteria":["A"]},
        {"id":"T2","title":"Diff 표시 개선","dependsOn":["T1"],"scope":"Diff 렌더러","deliverables":["표시 변경"],"acceptanceCriteria":["B"]},
        {"id":"T3","title":"회귀 시험","dependsOn":["T2"],"scope":"Diff 회귀 시험","deliverables":["시험 결과"],"acceptanceCriteria":["C"]}
    ])
}

fn proposed(j: &Journal, d: &mut Driver, answer: &str) {
    let s = service(j);
    let p = json!({"action":"plan","threadId":"t","requestId":"one","goal":"test"});
    s.control(d, &p, 1).unwrap();
    s.control(d, &p, 2).unwrap();
    assert_eq!(j.load().unwrap().goals.len(), 1);
    s.tick(d, 3).unwrap();
    d.answer = Some(answer.to_owned());
    s.tick(d, 4).unwrap();
    assert_eq!(item(j).phase, Phase::Review);
    s.tick(d, 5).unwrap();
    assert_eq!(d.sends.len(), 1);
}

fn ready(j: &Journal, d: &mut Driver) {
    proposed(j, d, &proposed_tasks().to_string());
    let s = service(j);
    let old = item(j).revision;
    action(&s, d, j, "approve");
    let approved = item(j);
    assert!(
        s.control(d, &json!({"action":"approve","id":"one","revision":old}), 6)
            .is_ok()
    );
    assert_eq!(item(j), approved);
}

#[test]
fn a_refused_send_gives_the_reservation_back_and_uses_its_key_again() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let host = service(&journal);
    let before = item(&journal);
    driver.room_changed = true;
    host.tick(&mut driver, 12).unwrap();
    let released = item(&journal);
    assert_eq!(driver.sends.len(), 1, "only the planning turn");
    assert_eq!(released.phase, before.phase);
    assert_eq!(released.active, None);
    assert_eq!(released.sequence, before.sequence);
    assert!(
        released.revision > before.revision + 1,
        "a client saw the reservation"
    );
    let block = host.turn_blocker(Some("other")).unwrap();
    assert_eq!(block, None, "the slot is free for another room");

    host.tick(&mut driver, 13).unwrap();
    assert_eq!(driver.sends.len(), 2);
    assert_eq!(item(&journal).active.as_ref(), Some(&driver.sends[1].0));
}

#[test]
fn a_journal_with_two_slot_owners_is_never_used() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    service(&journal).tick(&mut driver, 12).unwrap();
    let mut second = item(&journal);
    assert!(second.holds_slot());
    second.id = "two".into();
    journal.0.lock().unwrap().goals.push(second);
    let host = service(&journal);
    assert!(host.tick(&mut driver, 13).is_err());
    assert!(
        host.control(&mut driver, &json!({"action":"list"}), 13)
            .is_err()
    );
    assert!(
        host.turn_blocker(None).is_err(),
        "a person's turn must wait"
    );
    assert!(host.has_pending_work());
    assert_eq!(driver.sends.len(), 2);
}

#[test]
fn plan40_pins_selected_backend_and_never_replays_on_another_driver() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    let host = service(&journal);
    let mut request =
        json!({"action":"plan","threadId":"t","requestId":"one","goal":"test","backendId":"other"});
    assert!(host.control(&mut driver, &request, 1).is_err());
    assert!(journal.load().unwrap().goals.is_empty());
    request["backendId"] = json!("test");
    host.control(&mut driver, &request, 2).unwrap();
    assert_eq!(item(&journal).backend_id.as_deref(), Some("test"));
    driver.backend_id = Some("other");
    assert!(host.control(&mut driver, &request, 3).is_err());
    host.tick(&mut driver, 3).unwrap();
    assert!(driver.sends.is_empty());
    assert_eq!(item(&journal).phase, Phase::Blocked);

    let journal = Journal::default();
    let mut original = Driver::default();
    ready(&journal, &mut original);
    service(&journal).tick(&mut original, 12).unwrap();
    let attempt = item(&journal).active;
    let mut other = Driver {
        backend_id: Some("other"),
        ..Driver::default()
    };
    service(&journal).tick(&mut other, 13).unwrap();
    assert_eq!(item(&journal).phase, Phase::Uncertain);
    assert_eq!(item(&journal).active, attempt);
    assert!(other.sends.is_empty());
    report(&mut original, "T1", "done", "ready");
    service(&journal).tick(&mut original, 14).unwrap();
    assert_eq!(item(&journal).index, 1);
    assert_eq!(original.sends.len(), 2);
}
fn report(d: &mut Driver, task: &str, status: &str, checkpoint: &str) {
    d.answer = Some(
        json!({"taskId":task,"status":status,"processesFinished":true,"checkpoint":checkpoint})
            .to_string(),
    );
}

#[test]
fn plan40_invalid_planner_output_stays_editable_without_execution() {
    let mut permissions = proposed_tasks();
    permissions[0]["permissions"] = json!(["push", "merge"]);
    let mut cycle = proposed_tasks();
    cycle[0]["dependsOn"] = json!(["T3"]);
    let mut empty = proposed_tasks();
    empty[1]["deliverables"] = json!([]);
    let mut duplicate = proposed_tasks();
    duplicate[1]["id"] = json!("T1");
    for answer in [
        "bad JSON".into(),
        permissions.to_string(),
        cycle.to_string(),
        empty.to_string(),
        duplicate.to_string(),
    ] {
        let journal = Journal::default();
        let mut driver = Driver::default();
        proposed(&journal, &mut driver, &answer);
        let goal = item(&journal);
        let service = service(&journal);
        assert!(!goal.approved);
        assert!(
            service
                .control(
                    &mut driver,
                    &json!({"action":"approve","id":goal.id,"revision":goal.revision}),
                    7,
                )
                .is_err()
        );
        service.tick(&mut driver, 8).unwrap();
        assert_eq!(driver.sends.len(), 1);
        service.control(
            &mut driver, &json!({"action":"edit","id":goal.id,"revision":goal.revision,"tasks":proposed_tasks()}), 9,
        ).unwrap();
        assert_eq!(item(&journal).phase, Phase::Review);
    }
}

#[test]
fn plan40_scope_revision_needs_a_new_approval_and_preserves_completed_steps() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let controller = service(&journal);
    controller.tick(&mut driver, 12).unwrap();
    assert!(driver.sends[1].1.contains("현재 Diff 화면"));
    report(&mut driver, "T1", "done", "ready");
    controller.tick(&mut driver, 13).unwrap();
    assert_eq!(item(&journal).index, 1);
    action(&controller, &mut driver, &journal, "pause");
    let old = item(&journal);
    let mut edited = old.tasks.clone();
    edited[0].scope = "changed completed scope".into();
    let edit = |tasks: &[Task]| {
        json!({
            "action":"edit", "id":old.id, "revision":old.revision, "tasks":tasks,
            "reason":"Diff 렌더링에 한정",
        })
    };
    assert!(controller.control(&mut driver, &edit(&edited), 14).is_err());
    edited[0] = old.tasks[0].clone();
    edited[1].scope = "Diff 렌더링에 한정".into();
    controller.control(&mut driver, &edit(&edited), 15).unwrap();
    let draft = item(&journal);
    assert_eq!(draft.phase, Phase::Review);
    assert_eq!(draft.plan_before_edit.as_ref(), Some(&old.tasks));
    assert_eq!(draft.checkpoints, old.checkpoints);
    assert!(!draft.approved);
    let stale = json!({"action":"approve","id":draft.id,"revision":old.plan_version});
    assert!(controller.control(&mut driver, &stale, 16).is_err());

    let restored = service(&journal);
    restored.tick(&mut driver, 17).unwrap();
    assert_eq!(driver.sends.len(), 2);
    let approval = json!({"action":"approve", "id":draft.id, "revision":draft.revision});
    restored.control(&mut driver, &approval, 18).unwrap();
    restored.control(&mut driver, &approval, 19).unwrap();
    restored.tick(&mut driver, 20).unwrap();
    assert_eq!(driver.sends.len(), 3);
    assert!(driver.sends[2].1.contains("Diff 렌더링에 한정"));
    assert_eq!(item(&journal).index, 1);
}

#[test]
fn plan40_registration_reuses_the_committed_request_after_a_competing_writer() {
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Clone)]
    struct CompetingJournal {
        journal: Journal,
        remaining_loads: Arc<AtomicUsize>,
        loaded: Arc<Barrier>,
    }
    impl GoalStorePort for CompetingJournal {
        fn load(&self) -> Result<Book> {
            let book = self.journal.load()?;
            if self
                .remaining_loads
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |loads| {
                    loads.checked_sub(1)
                })
                .is_ok()
            {
                self.loaded.wait();
            }
            Ok(book)
        }

        fn save(&self, book: &mut Book) -> Result<()> {
            self.journal.save(book)
        }
    }

    for second in ["test", "different"] {
        let journal = CompetingJournal {
            journal: Journal::default(),
            remaining_loads: Arc::new(AtomicUsize::new(2)),
            loaded: Arc::new(Barrier::new(2)),
        };
        let register = |goal| {
            let service = GoalService::new(Box::new(journal.clone()), Box::new(Verifier));
            let mut driver = Driver::default();
            let request = json!({"action":"plan","threadId":"t","requestId":"one","goal":goal});
            let result = service.control(&mut driver, &request, 1);
            assert!(driver.sends.is_empty());
            result
        };
        let (left, right) = std::thread::scope(|scope| {
            let first = scope.spawn(|| register("test"));
            let other = scope.spawn(|| register(second));
            (first.join().unwrap(), other.join().unwrap())
        });
        if second == "test" {
            assert_eq!(left.unwrap(), right.unwrap());
        } else {
            let error = match (left, right) {
                (Ok(_), Err(error)) | (Err(error), Ok(_)) => error,
                other => panic!("expected exactly one successful registration, got {other:?}"),
            };
            assert!(
                error
                    .to_string()
                    .contains("다른 목표가 이 요청 키를 이미 사용했습니다")
            );
        }
        let book = journal.journal.load().unwrap();
        assert_eq!(book.goals.len(), 1);
        assert_eq!(book.generation, 1);
    }
}

#[test]
fn managed_tool_approval_is_independent_from_automation() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let mut book = journal.load().unwrap();
    book.goals[0].auto = true;
    journal.save(&mut book).unwrap();
    driver.host_evidence = HostEvidence::Unknown;
    let service = service(&journal);
    service.tick(&mut driver, 12).unwrap();
    assert!(!service.auto_approves_tools(item(&journal).active.as_deref().unwrap()));
}
#[test]
fn managed_recovery_holds_live_or_unknown_host_across_restarts() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    driver.host_evidence = HostEvidence::Active;
    service(&journal).tick(&mut driver, 12).unwrap();
    driver.lost = true;
    service(&journal).tick(&mut driver, 13).unwrap();
    let first = item(&journal);
    assert_eq!(first.probes, 1);
    assert_eq!(first.probe_after, Some(2013));
    assert!(first.process_unconfirmed);
    service(&journal).tick(&mut driver, 14).unwrap();
    assert_eq!(item(&journal), first);
    driver.lost = false;
    report(&mut driver, "T1", "done", "ready");
    service(&journal).tick(&mut driver, 2013).unwrap();
    assert_eq!(item(&journal).index, 0);
    driver.host_evidence = HostEvidence::Unknown;
    service(&journal).tick(&mut driver, 6013).unwrap();
    assert!(item(&journal).active.is_some());
    driver.host_evidence = HostEvidence::Settled;
    service(&journal).tick(&mut driver, 14013).unwrap();
    assert_eq!(item(&journal).index, 1);
    assert_eq!(driver.sends.len(), 2);
}

#[test]
fn managed_recovery_rechecks_a_queued_continuation_after_transient_loss() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    service(&journal).tick(&mut driver, 12).unwrap();
    driver.host_evidence = HostEvidence::Settled;
    report(&mut driver, "T1", "incomplete", "partial");
    service(&journal).tick(&mut driver, 13).unwrap();
    driver.host_evidence = HostEvidence::Unknown;
    service(&journal).tick(&mut driver, 14).unwrap();
    assert!(item(&journal).process_unconfirmed);
    driver.host_evidence = HostEvidence::Settled;
    action(&service(&journal), &mut driver, &journal, "check");
    assert!(!item(&journal).process_unconfirmed);
    assert_eq!(driver.sends.len(), 2);
    service(&journal).tick(&mut driver, 15).unwrap();
    assert_eq!(driver.sends.len(), 3);
}
#[test]
fn managed_recovery_exhaustion_never_replays_a_lost_turn() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    driver.host_evidence = HostEvidence::Unknown;
    service(&journal).tick(&mut driver, 12).unwrap();
    driver.lost = true;
    for index in 1..=20 {
        service(&journal).tick(&mut driver, index * 61_000).unwrap();
    }
    let held = item(&journal);
    assert_eq!(held.reconnects, 12);
    let status = held.recovery.unwrap();
    assert_eq!(status.next_action, RecoveryAction::Confirm);
    let slow = held.probe_after.expect("the slow check");
    assert_eq!(status.next_check_at, Some(slow));
    assert_eq!(slow, 12 * 61_000 + 600_000);
    assert_eq!(held.phase, Phase::Uncertain);

    for index in 0..300 {
        let now = slow + index * 600_000;
        service(&journal).tick(&mut driver, now).unwrap();
        assert_eq!(item(&journal).probe_after, Some(now + 600_000));
    }
    assert_eq!(item(&journal).phase, Phase::Uncertain);
    assert_eq!(driver.sends.len(), 2);
}
#[test]
fn plan40_preflight_skips_delayed_allocation_without_consuming_a_send() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let mut book = journal.load().unwrap();
    let mut next = Goal::create(
        "two".into(),
        "another".into(),
        driver.room("fresh").unwrap(),
        11,
    );
    next.tasks.clone_from(&book.goals[0].tasks);
    next.plan_version = 1;
    next.approved = true;
    book.goals.push(next);
    journal.save(&mut book).unwrap();
    driver.delayed = Some("t".into());
    service(&journal).tick(&mut driver, 12).unwrap();
    let b = journal.load().unwrap();
    assert_eq!(b.goals[0].phase, Phase::Queued);
    assert_eq!(b.goals[1].phase, Phase::Running);
    assert_eq!(driver.send_rooms, ["t", "fresh"]);
}
#[test]
fn plan40_restart_holds_other_queued_work_until_the_owned_attempt_is_reconciled() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let mut book = journal.load().unwrap();
    book.goals[0].tasks.truncate(1);
    let mut next = Goal::create(
        "two".into(),
        "next goal".into(),
        driver.room("fresh").unwrap(),
        11,
    );
    next.tasks.clone_from(&book.goals[0].tasks);
    next.plan_version = 1;
    next.approved = true;
    book.goals.push(next);
    journal.save(&mut book).unwrap();

    driver.lost = true;
    service(&journal).tick(&mut driver, 12).unwrap();
    let owned = item(&journal).active;
    for now in [13, 500_000, 5_000_000] {
        service(&journal).tick(&mut driver, now).unwrap();
    }
    let held = journal.load().unwrap();
    assert_eq!(held.goals[0].active, owned);
    assert_eq!(held.goals[1].phase, Phase::Queued);
    assert_eq!(driver.sends.len(), 2);

    driver.lost = false;
    report(&mut driver, "T1", "done", "ready");
    service(&journal).tick(&mut driver, 5_000_001).unwrap();
    assert_eq!(item(&journal).phase, Phase::Done);
    assert_eq!(driver.sends.len(), 2);
    for now in [5_000_002, 5_000_003] {
        service(&journal).tick(&mut driver, now).unwrap();
    }
    assert_eq!(driver.sends.len(), 3);
    assert_eq!(journal.load().unwrap().goals[1].phase, Phase::Running);
}

#[test]
fn plan40_preflights_loaded_plan_and_verified_predecessors_before_submitting() {
    for missing_checkpoint in [true, false] {
        let journal = Journal::default();
        let mut driver = Driver::default();
        ready(&journal, &mut driver);
        let mut book = journal.load().unwrap();
        let goal = &mut book.goals[0];
        goal.index = 1;
        if !missing_checkpoint {
            goal.checkpoints.push("ready".into());
            goal.tasks[1].depends_on = vec!["unknown".into()];
        }
        journal.save(&mut book).unwrap();
        let service = service(&journal);
        let block = service.turn_blocker(Some("t")).unwrap().unwrap();
        assert_eq!(block["goalId"], book.goals[0].id);
        assert_eq!(block["reason"], "queued");
        assert_eq!(block["global"], false);
        assert!(service.turn_blocker(Some("unrelated")).unwrap().is_none());
        service.tick(&mut driver, 12).unwrap();
        assert_eq!(item(&journal).phase, Phase::Blocked);
        assert_eq!(driver.sends.len(), 1);
        assert!(service.turn_blocker(Some("t")).unwrap().is_none());
    }
}

#[test]
fn plan40_three_steps_lost_submit_resume_repair_and_verify() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    d.lost = true;
    service(&j).tick(&mut d, 12).unwrap();
    for now in [13, 400_000, 4_000_000] {
        service(&j).tick(&mut d, now).unwrap();
    }
    assert_eq!(item(&j).phase, Phase::Uncertain);
    assert_eq!(d.sends.len(), 2);
    d.lost = false;
    report(&mut d, "T1", "incomplete", "partial");
    service(&j).tick(&mut d, 4_000_001).unwrap();
    assert_eq!(item(&j).resumes, 1);
    service(&j).tick(&mut d, 4_000_002).unwrap();
    assert!(d.sends[2].1.contains("partial"));
    report(&mut d, "T1", "done", "ready");
    service(&j).tick(&mut d, 4_000_003).unwrap();
    assert_eq!(item(&j).index, 1);
    let s = service(&j);
    s.tick(&mut d, 4_000_004).unwrap();
    report(&mut d, "T2", "done", "missing");
    s.tick(&mut d, 4_000_005).unwrap();
    assert_eq!(item(&j).index, 1);
    s.tick(&mut d, 4_000_006).unwrap();
    assert!(d.sends[4].1.contains("missing test"));
    report(&mut d, "T2", "done", "ready");
    s.tick(&mut d, 4_000_007).unwrap();
    s.tick(&mut d, 4_000_008).unwrap();
    report(&mut d, "T3", "done", "manual");
    s.tick(&mut d, 4_000_009).unwrap();
    assert_eq!(item(&j).phase, Phase::Verify);
    action(&s, &mut d, &j, "confirm");
    assert_eq!(item(&j).phase, Phase::Done);
    assert_eq!(item(&j).index, 3);
    assert_eq!(d.sends.len(), 6);
}

#[test]
fn plan40_full_automation_approves_the_plan_and_bounds_followups() {
    let j = Journal::default();
    let mut d = Driver::default();
    let s = service(&j);
    let plan = json!({"action":"plan","threadId":"t","requestId":"one","goal":"test","auto":true});
    s.control(&mut d, &plan, 1).unwrap();
    s.tick(&mut d, 3).unwrap();
    assert!(!s.auto_approves_tools(item(&j).active.as_deref().unwrap()));
    d.answer = Some(proposed_tasks().to_string());
    s.tick(&mut d, 4).unwrap();
    let approved = item(&j);
    assert!(approved.auto && approved.approved);
    assert_eq!(approved.phase, Phase::Queued);
    s.tick(&mut d, 5).unwrap();
    let attempt = item(&j).active.unwrap();
    assert!(s.auto_approves_tools(&attempt));
    let running = item(&j);
    let stopped = Journal(Arc::new(Mutex::new(j.load().unwrap())));
    service(&stopped)
        .control(
            &mut d,
            &json!({"action":"stop","id":running.id,"revision":running.revision}),
            5,
        )
        .unwrap();
    assert!(
        !service(&stopped).auto_approves_tools(&attempt),
        "a recorded stop ends automatic approval"
    );
    report(&mut d, "T1", "done", "manual");
    s.tick(&mut d, 6).unwrap();
    assert_eq!(item(&j).index, 1);
    assert!(!s.auto_approves_tools(&attempt));
    // Three automatic repairs, then the step waits for a person.
    let mut now = 7;
    for _ in 0..=AUTO_FOLLOWUPS {
        s.tick(&mut d, now).unwrap();
        report(&mut d, "T2", "done", "missing");
        s.tick(&mut d, now + 1).unwrap();
        now += 2;
    }
    let held = item(&j);
    assert_eq!(
        (held.index, held.repairs, held.phase),
        (1, AUTO_FOLLOWUPS, Phase::Verify)
    );
    assert_eq!(d.sends.len(), 3 + usize::from(AUTO_FOLLOWUPS));
}

#[test]
fn plan40_full_automation_toggle_passes_a_step_waiting_for_user_review() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j);
    s.tick(&mut d, 12).unwrap();
    report(&mut d, "T1", "done", "manual");
    s.tick(&mut d, 13).unwrap();
    let g = item(&j);
    assert_eq!((g.phase, g.index), (Phase::Verify, 0));
    s.control(
        &mut d,
        &json!({"action":"auto","id":g.id,"revision":g.revision,"enabled":true}),
        14,
    )
    .unwrap();
    let g = item(&j);
    assert_eq!((g.phase, g.index), (Phase::Queued, 1));
}

#[test]
fn plan40_full_automation_toggle_approves_a_reviewed_plan() {
    let j = Journal::default();
    let mut d = Driver::default();
    proposed(&j, &mut d, &proposed_tasks().to_string());
    let s = service(&j);
    let g = item(&j);
    s.control(
        &mut d,
        &json!({"action":"auto","id":g.id,"revision":g.revision,"enabled":true}),
        6,
    )
    .unwrap();
    let g = item(&j);
    assert!(g.auto && g.approved);
    assert_eq!(g.phase, Phase::Queued);
    s.control(
        &mut d,
        &json!({"action":"auto","id":g.id,"revision":g.revision,"enabled":false}),
        7,
    )
    .unwrap();
    assert!(!item(&j).auto);
}

#[test]
fn plan40_continuation_tracks_receipt_response_and_verified_progress_after_restart() {
    for proof in [true, false] {
        let journal = Journal::default();
        let mut driver = Driver::default();
        ready(&journal, &mut driver);
        service(&journal).tick(&mut driver, 12).unwrap();

        let page = Activity {
            observed_at: 13,
            phase: Some(PagePhase::Disconnected),
            ..Activity::default()
        };
        driver.observed = Some(page);
        service(&journal).tick(&mut driver, 13).unwrap();
        assert_eq!(driver.sends.len(), 2);

        driver.observed = None;
        report(&mut driver, "T1", "incomplete", "partial");
        service(&journal).tick(&mut driver, 14).unwrap();
        let before_send = &item(&journal).continuations[0];
        assert_eq!(before_send.intent_at, 14);
        assert_eq!(before_send.send_started_at, None);
        assert_eq!(item(&journal).resumes, 1);

        driver.lost = true;
        service(&journal).tick(&mut driver, 15).unwrap();
        assert_eq!(driver.sends.len(), 3);
        assert!(driver.sends[2].1.contains("partial"));
        assert!(driver.sends[2].1.contains("missing test"));
        assert!(!driver.sends[2].1.contains("acceptanceCriteria"));
        service(&journal).tick(&mut driver, 16).unwrap();
        assert_eq!(item(&journal).continuations[0].received_at, None);

        driver.lost = false;
        let mut received = Activity {
            available: true,
            observed_at: 17,
            marker_observed_at: Some(17),
            send_started_at: Some(15),
            account_match: AccountMatch::Match,
            room_match: Some(true),
            draft: Some(false),
            delivery: Some(Delivery::Observed),
            ..Activity::default()
        };
        driver.observed = Some(received.clone());
        service(&journal).tick(&mut driver, 17).unwrap();
        let attempt = &item(&journal).continuations[0];
        assert_eq!(attempt.send_started_at, Some(15));
        assert_eq!(attempt.received_at, Some(17));
        assert_eq!(attempt.response_started_at, None);
        assert_eq!(attempt.verified_progress_at, None);

        received.observed_at = 18;
        received.marker_observed_at = Some(18);
        received.progress_at = Some(18);
        driver.observed = Some(received.clone());
        service(&journal).tick(&mut driver, 18).unwrap();
        assert_eq!(
            item(&journal).continuations[0].response_started_at,
            Some(18)
        );
        assert_eq!(item(&journal).continuations[0].verified_progress_at, None);

        received.observed_at = 19;
        received.marker_observed_at = Some(19);
        driver.observed = Some(received);
        if proof {
            report(&mut driver, "T1", "done", "ready");
        } else {
            driver.answer = Some("이어서 진행하겠습니다.".into());
        }
        service(&journal).tick(&mut driver, 19).unwrap();
        let result = item(&journal);
        assert_eq!(driver.sends.len(), 3);
        assert_eq!(result.continuations.len(), 1);
        assert_eq!(result.continuations[0].received_at, Some(17));
        assert_eq!(result.continuations[0].response_started_at, Some(18));
        assert_eq!(
            result.continuations[0].verified_progress_at,
            proof.then_some(19)
        );
        assert_eq!(
            result.continuations[0]
                .verification
                .map(|check| check.result),
            Some(if proof {
                ContinuationVerification::Passed
            } else {
                ContinuationVerification::NoProgress
            })
        );
        assert_eq!(result.continuations[0].verification.unwrap().at, 19);
        if !proof {
            service(&journal).tick(&mut driver, 20).unwrap();
            assert_eq!(item(&journal).phase, Phase::Blocked);
            assert_eq!(item(&journal).resumes, 1);
            assert_eq!(driver.sends.len(), 3);
        }
    }
}

#[test]
fn plan40_continuation_does_not_send_after_the_prior_result_changes() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    service(&journal).tick(&mut driver, 12).unwrap();
    report(&mut driver, "T1", "incomplete", "partial");
    service(&journal).tick(&mut driver, 13).unwrap();
    report(&mut driver, "T1", "incomplete", "another checkpoint");
    service(&journal).tick(&mut driver, 14).unwrap();
    assert_eq!(driver.sends.len(), 2);
    let goal = item(&journal);
    assert_eq!(goal.phase, Phase::Blocked);
    assert_eq!(goal.resumes, 1);
    assert_eq!(goal.continuations[0].send_started_at, None);
}
#[test]
fn plan40_pause_stop_and_no_progress_block_further_sends() {
    for stop in [true, false] {
        let j = Journal::default();
        let mut d = Driver::default();
        ready(&j, &mut d);
        let s = service(&j);
        s.tick(&mut d, 12).unwrap();
        action(&s, &mut d, &j, "pause");
        report(&mut d, "T1", "incomplete", "still");
        s.tick(&mut d, 13).unwrap();
        assert_eq!(item(&j).phase, Phase::Paused);
        action(&s, &mut d, &j, "resume");
        if stop {
            action(&s, &mut d, &j, "stop");
            d.answer = None;
        }
        s.tick(&mut d, 14).unwrap();
        s.tick(&mut d, 15).unwrap();
        if !stop {
            report(&mut d, "T1", "incomplete", "still");
        }
        for now in 16..25 {
            service(&j).tick(&mut d, now).unwrap();
        }
        assert_eq!(
            item(&j).phase,
            if stop { Phase::Stopped } else { Phase::Blocked }
        );
        assert_eq!(d.sends.len(), if stop { 2 } else { 3 });
    }
}

#[test]
fn plan40_auto_handoff_requires_opt_in_and_deduplicates_room_creation() {
    for approved in [false, true] {
        let journal = Journal::default();
        let mut d = Driver::default();
        ready(&journal, &mut d);
        let mut book = journal.load().unwrap();
        book.goals[0].auto = true;
        book.goals[0].auto_handoff = approved;
        let budget = |last_request| {
            Some(Budget {
                last_request,
                until: 99,
            })
        };
        book.goals[0].budget = budget(9);
        journal.save(&mut book).unwrap();
        service(&journal).tick(&mut d, 12).unwrap();
        d.unsent = true;
        d.length_limit = true;
        service(&journal).tick(&mut d, 13).unwrap();
        let before = journal.load().unwrap();
        // The refused request uses no budget. The new room keeps the rest and the end time.
        assert_eq!(before.goals[0].budget, budget(10));
        assert_eq!(before.goals[0].opening_room, approved);
        service(&journal).tick(&mut d, 14).unwrap();
        if !approved {
            assert!(d.opened.is_none());
            continue;
        }
        assert!(d.opened.is_some());
        // Lost commit after room creation. The same source key retrieves the room.
        *journal.0.lock().unwrap() = before;
        service(&journal).tick(&mut d, 15).unwrap();
        service(&journal).tick(&mut d, 16).unwrap();
        assert_eq!(item(&journal).previous_rooms, ["t"]);
        assert_eq!(d.handoff_calls, 1);
        d.unsent = false;
        service(&journal).tick(&mut d, 17).unwrap();
        service(&journal).tick(&mut d, 18).unwrap();
        assert_eq!(d.send_rooms, ["t", "t", "fresh"]);
        assert!(item(&journal).handoff.unwrap().verified_at.is_none());
        assert_eq!(item(&journal).budget, budget(10));
    }
}

#[test]
fn plan40_handoff_is_explicit_single_and_retains_recovery_budget() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j);
    s.tick(&mut d, 12).unwrap();
    report(&mut d, "T1", "done", "ready");
    s.tick(&mut d, 13).unwrap();
    s.tick(&mut d, 14).unwrap();
    report(&mut d, "T2", "incomplete", "part");
    s.tick(&mut d, 15).unwrap();
    s.tick(&mut d, 16).unwrap();
    report(&mut d, "T2", "incomplete", "part");
    s.tick(&mut d, 17).unwrap();
    let mut book = j.load().unwrap();
    book.goals[0].checkpoints[0] = format!("ready {} OLD_CHECKPOINT_TAIL", "x".repeat(600));
    j.save(&mut book).unwrap();
    let goal = item(&j);
    let mut p =
        json!({"id":goal.id,"revision":goal.revision,"action":"handoff","threadId":"fresh"});
    assert!(s.control(&mut d, &p, 18).is_err());
    p["confirmed"] = json!(true);
    d.answer = None;
    assert!(s.control(&mut d, &p, 19).is_err());
    report(&mut d, "T2", "incomplete", "part");
    s.control(&mut d, &p, 20).unwrap();
    assert!(service(&j).control(&mut d, &p, 21).is_err());
    assert_eq!(item(&j).handoff.unwrap().stage, RoomHandoffStage::Prepared);
    assert!(item(&j).previous_rooms.is_empty());
    assert_eq!(d.handoff_calls, 0);
    service(&j).tick(&mut d, 22).unwrap();
    assert_eq!(item(&j).previous_rooms, ["t"]);
    assert_eq!(item(&j).resumes, 1);
    assert_eq!(d.handoff_calls, 1);
    d.lost = true;
    service(&j).tick(&mut d, 23).unwrap();
    service(&j).tick(&mut d, 24).unwrap();
    assert_eq!(item(&j).phase, Phase::Uncertain);
    assert_eq!(item(&j).index, 1);
    assert_eq!(d.sends.len(), 5);
    assert_eq!(d.send_rooms.last().unwrap(), "fresh");
    assert!(d.sends.last().unwrap().1.contains("ready"));
    assert!(!d.sends.last().unwrap().1.contains("OLD_CHECKPOINT_TAIL"));
    assert!(item(&j).handoff.unwrap().verified_at.is_none());
    d.lost = false;
    report(&mut d, "T2", "done", "ready");
    service(&j).tick(&mut d, 25).unwrap();
    let result = item(&j);
    assert_eq!(result.index, 2);
    let handoff = result.handoff.unwrap();
    assert_eq!(handoff.received_at, Some(25));
    assert_eq!(handoff.verified_at, Some(25));
    assert_eq!(d.sends.len(), 5);
}

#[test]
fn plan40_handoff_rechecks_an_interrupted_attachment_without_calling_it_again() {
    for destination_bound in [true, false] {
        let journal = Journal::default();
        let mut driver = Driver::default();
        ready(&journal, &mut driver);
        let host = service(&journal);
        host.tick(&mut driver, 12).unwrap();
        action(&host, &mut driver, &journal, "stop");
        host.tick(&mut driver, 13).unwrap();
        host.tick(&mut driver, 14).unwrap();
        let stopped = item(&journal);
        assert_eq!(stopped.phase, Phase::Stopped);
        assert_eq!(stopped.terminal_evidence_key, stopped.last);
        let request = json!({"id":stopped.id,"revision":stopped.revision,"action":"handoff","threadId":"fresh","confirmed":true});
        driver.no_receipt = true;
        let mut missing = journal.load().unwrap();
        missing.goals[0].terminal_evidence_key = None;
        journal.save(&mut missing).unwrap();
        assert!(
            service(&journal)
                .control(&mut driver, &request, 15)
                .is_err()
        );
        missing.goals[0].terminal_evidence_key = stopped.last;
        journal.save(&mut missing).unwrap();
        driver.fresh_account = Some("another".into());
        assert!(host.control(&mut driver, &request, 15).is_err());
        driver.fresh_account = None;
        host.control(&mut driver, &request, 16).unwrap();
        let mut persisted = journal.load().unwrap();
        persisted.goals[0].handoff.as_mut().unwrap().stage = RoomHandoffStage::Attaching;
        journal.save(&mut persisted).unwrap();
        let attaching = item(&journal);
        assert!(host.control(&mut driver,
            &json!({"id":attaching.id,"revision":attaching.revision,"action":"cancel","confirmed":true}),
            16,
        ).is_err());
        if destination_bound {
            driver.transfer("t", "fresh").unwrap();
        }
        service(&journal).tick(&mut driver, 17).unwrap();
        let restored = item(&journal);
        assert_eq!(
            restored.thread_id,
            if destination_bound { "fresh" } else { "t" }
        );
        assert_eq!(
            restored.handoff.unwrap().stage,
            if destination_bound {
                RoomHandoffStage::Ready
            } else {
                RoomHandoffStage::Unconfirmed
            }
        );
        assert_eq!(driver.handoff_calls, if destination_bound { 1 } else { 0 });
        assert_eq!(driver.sends.len(), 2);
        if !destination_bound {
            service(&journal).tick(&mut driver, 90_000).unwrap();
            assert_eq!(driver.handoff_calls, 0);
            assert_eq!(driver.sends.len(), 2);
            assert!(item(&journal).holds_slot());
        }
    }
}

#[test]
fn plan40_handoff_persists_first_conversation_identity_when_its_attempt_is_stopped() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let host = service(&journal);
    host.tick(&mut driver, 12).unwrap();
    action(&host, &mut driver, &journal, "stop");
    host.tick(&mut driver, 13).unwrap();
    host.tick(&mut driver, 14).unwrap();
    let old = item(&journal);
    host.control(&mut driver, &json!({"id":old.id,"revision":old.revision,"action":"handoff","threadId":"fresh","confirmed":true}), 15).unwrap();
    service(&journal).tick(&mut driver, 16).unwrap();
    let attached = item(&journal);
    assert_eq!(attached.thread_id, "fresh");
    assert!(attached.target.unwrap().conversation_id.is_none());
    driver.stopped = false;
    host.tick(&mut driver, 17).unwrap();
    action(&host, &mut driver, &journal, "stop");
    host.tick(&mut driver, 18).unwrap();
    host.tick(&mut driver, 19).unwrap();
    let stopped = item(&journal);
    assert_eq!(stopped.phase, Phase::Stopped);
    assert_eq!(stopped.terminal_evidence_key, stopped.last);
    assert_eq!(
        stopped.target.unwrap().conversation_id.as_deref(),
        Some("room-fresh")
    );
    assert_eq!(driver.handoff_calls, 1);
}

#[test]
fn plan40_handoff_is_refused_if_a_verified_artifact_cannot_be_reconfirmed() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let host = service(&journal);
    host.tick(&mut driver, 12).unwrap();
    report(&mut driver, "T1", "done", "ready");
    host.tick(&mut driver, 13).unwrap();
    host.tick(&mut driver, 14).unwrap();
    action(&host, &mut driver, &journal, "stop");
    host.tick(&mut driver, 15).unwrap();
    host.tick(&mut driver, 16).unwrap();
    let mut book = journal.load().unwrap();
    let goal = &mut book.goals[0];
    assert_eq!(goal.phase, Phase::Stopped);
    assert_eq!(goal.index, 1);
    goal.verified_steps[0].artifact_digest = Some("earlier-artifact".into());
    let request = json!({"id":goal.id,"revision":goal.revision,"action":"handoff","threadId":"fresh","confirmed":true});
    journal.save(&mut book).unwrap();
    assert!(host.control(&mut driver, &request, 17).is_err());
    service(&journal).tick(&mut driver, 18).unwrap();
    let retained = item(&journal);
    assert!(retained.handoff.is_none());
    assert_eq!(retained.phase, Phase::Stopped);
    assert_eq!(retained.thread_id, "t");
    assert_eq!(retained.index, 1);
    assert_eq!(driver.handoff_calls, 0);
    assert_eq!(driver.sends.len(), 3);
}

#[test]
fn plan40_handoff_accepts_an_earlier_artifact_that_a_later_step_changed_only_if_it_still_passes() {
    struct SharedFile(Arc<std::sync::atomic::AtomicUsize>, bool);
    impl GoalVerifierPort for SharedFile {
        fn verify(
            &self,
            room: &Room,
            task: &Task,
            attempt: VerifyGoalAttempt<'_>,
            report: &str,
        ) -> VerificationEvidence {
            Verifier.verify(room, task, attempt, report)
        }
        fn artifact_digest(&self, _: &Room, _: &Task) -> Option<String> {
            Some(
                self.0
                    .load(std::sync::atomic::Ordering::Relaxed)
                    .to_string(),
            )
        }
        fn artifact_criteria_pass(&self, _: &Room, _: &Task) -> bool {
            self.1
        }
    }
    for still_passes in [true, false] {
        let journal = Journal::default();
        let mut driver = Driver::default();
        ready(&journal, &mut driver);
        let file = Arc::new(std::sync::atomic::AtomicUsize::new(1));
        let host = GoalService::new(
            Box::new(journal.clone()),
            Box::new(SharedFile(file.clone(), still_passes)),
        );
        host.tick(&mut driver, 12).unwrap();
        report(&mut driver, "T1", "done", "ready");
        host.tick(&mut driver, 13).unwrap();
        host.tick(&mut driver, 14).unwrap();
        file.store(2, std::sync::atomic::Ordering::Relaxed);
        report(&mut driver, "T2", "done", "ready");
        host.tick(&mut driver, 15).unwrap();
        host.tick(&mut driver, 16).unwrap();
        action(&host, &mut driver, &journal, "stop");
        host.tick(&mut driver, 17).unwrap();
        host.tick(&mut driver, 18).unwrap();
        let goal = item(&journal);
        assert_eq!((goal.phase, goal.index), (Phase::Stopped, 2));
        assert_eq!(
            goal.verified_steps[0].artifact_digest.as_deref(),
            Some(if still_passes { "2" } else { "1" })
        );
        let request = json!({"id":goal.id,"revision":goal.revision,"action":"handoff","threadId":"fresh","confirmed":true});
        assert_eq!(
            host.control(&mut driver, &request, 19).is_ok(),
            still_passes
        );
        host.tick(&mut driver, 20).unwrap();
        assert_eq!(driver.handoff_calls, usize::from(still_passes));
    }
}

#[test]
fn plan40_late_completion_cannot_clear_stop_or_reauthorize_uncertain_work() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j);
    s.tick(&mut d, 12).unwrap();
    action(&s, &mut d, &j, "stop");
    d.lost = true;
    s.tick(&mut d, 13).unwrap();
    let g = item(&j);
    assert_eq!(g.phase, Phase::Uncertain);
    assert!(
        s.control(
            &mut d,
            &json!({"id":g.id,"revision":g.revision,"action":"cancel"}),
            14
        )
        .is_err()
    );
    d.lost = false;
    report(&mut d, "T1", "done", "ready");
    for now in 15..20 {
        service(&j).tick(&mut d, now).unwrap();
    }
    assert_eq!(item(&j).phase, Phase::Stopped);
    assert_eq!(item(&j).index, 0);
    assert_eq!(d.sends.len(), 2);
}

#[test]
fn a_cancel_after_an_unconfirmed_process_frees_the_slot() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j);
    s.tick(&mut d, 12).unwrap();
    d.observed = Some(Activity {
        available: true,
        running: true,
        observed_at: 13,
        marker_observed_at: Some(13),
        account_match: AccountMatch::Match,
        room_match: Some(true),
        ..Default::default()
    });
    report(&mut d, "T1", "done", "ready");
    s.tick(&mut d, 13).unwrap();
    let held = item(&j);
    assert_eq!(held.phase, Phase::Uncertain);
    assert!(held.process_unconfirmed && held.active.is_some());
    s.control(
        &mut d,
        &json!({"id":held.id,"revision":held.revision,"action":"cancel","confirmed":true}),
        14,
    )
    .unwrap();
    let mut cancelled = item(&j);
    assert_eq!(cancelled.phase, Phase::Cancelled);
    assert!(!cancelled.process_unconfirmed);
    assert_eq!(s.turn_blocker(Some("other")).unwrap(), None);
    // The journal of an older Akra can still have the flag.
    cancelled.process_unconfirmed = true;
    assert!(!cancelled.holds_slot());
}

#[test]
fn a_stop_before_the_send_ends_the_goal_as_stopped() {
    for evidence in [HostEvidence::Legacy, HostEvidence::Unknown] {
        let j = Journal::default();
        let mut d = Driver {
            host_evidence: evidence,
            ..Driver::default()
        };
        ready(&j, &mut d);
        let s = service(&j);
        s.tick(&mut d, 12).unwrap();
        assert!(item(&j).execution.is_some());
        action(&s, &mut d, &j, "stop");
        d.unsent = true;
        s.tick(&mut d, 13).unwrap();
        let g = item(&j);
        assert_eq!(g.phase, Phase::Stopped, "{evidence:?}");
        assert!(!g.holds_slot() && g.execution.is_none(), "{evidence:?}");
        action(&s, &mut d, &j, "cancel");
        assert_eq!(item(&j).phase, Phase::Cancelled);
    }
}

#[test]
fn a_goal_that_was_stopped_before_the_send_moves_to_a_new_room() {
    for write_failed in [false, true] {
        let j = Journal::default();
        let mut d = Driver::default();
        ready(&j, &mut d);
        let s = service(&j);
        s.tick(&mut d, 12).unwrap();
        action(&s, &mut d, &j, "stop");
        d.unsent = true;
        s.tick(&mut d, 13).unwrap();
        let stopped = item(&j);
        assert_eq!(stopped.phase, Phase::Stopped);
        d.observed = write_failed.then(|| Activity {
            terminal_write_failed: true,
            ..Activity::default()
        });
        let request = json!({"action":"handoff","id":"one","revision":stopped.revision,
            "threadId":"fresh","confirmed":true});
        assert_eq!(s.control(&mut d, &request, 14).is_err(), write_failed);
        if write_failed {
            assert_eq!(item(&j), stopped);
            continue;
        }
        s.tick(&mut d, 15).unwrap();
        s.tick(&mut d, 16).unwrap();
        assert_eq!(d.handoff_calls, 1);
        assert_eq!(d.sends.len(), 3);
        assert_eq!(d.send_rooms.last().unwrap(), "fresh");
        assert_eq!(item(&j).phase, Phase::Running);
    }
}

#[test]
fn a_pull_request_link_returns_the_budget_of_an_unsent_request_only() {
    for unsent in [true, false] {
        let j = Journal::default();
        let mut d = Driver::default();
        ready(&j, &mut d);
        let mut book = j.load().unwrap();
        let g = &mut book.goals[0];
        g.tasks[0].acceptance_criteria.push("pr-merge:6".into());
        let last_request = g.sequence + 9;
        g.budget = Some(Budget {
            last_request,
            until: 100,
        });
        j.save(&mut book).unwrap();
        let s = service(&j);
        s.tick(&mut d, 12).unwrap();
        d.unsent = unsent;
        d.lost = !unsent;
        s.tick(&mut d, 13).unwrap();
        assert!(item(&j).active.is_some());
        let link = json!({"action":"linkPr","id":"one","confirmed":true,"revision":item(&j).revision,
            "link":{"repository":"o/r","base":"dev","number":6,"head":"a".repeat(40),"mergeIndex":1}});
        s.control(&mut d, &link, 14).unwrap();
        let g = item(&j);
        assert!(g.active.is_none() && g.pull.is_some());
        assert_eq!(
            g.budget.unwrap().last_request,
            last_request + u64::from(unsent)
        );
    }
}

#[test]
fn a_stop_before_the_send_waits_for_a_host_that_still_runs() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j);
    s.tick(&mut d, 12).unwrap();
    action(&s, &mut d, &j, "stop");
    d.unsent = true;
    d.host_evidence = HostEvidence::Active;
    for now in [13, 100_000] {
        service(&j).tick(&mut d, now).unwrap();
        let g = item(&j);
        assert_ne!(g.phase, Phase::Stopped);
        assert!(g.holds_slot() && g.active.is_some() && g.execution.is_some());
    }
    d.host_evidence = HostEvidence::Settled;
    service(&j).tick(&mut d, 200_000).unwrap();
    let stopped = item(&j);
    assert_eq!(stopped.phase, Phase::Stopped);
    assert!(!stopped.holds_slot() && stopped.active.is_none());
    service(&j).tick(&mut d, 300_000).unwrap();
    assert_eq!(item(&j), stopped);
    assert_eq!(d.sends.len(), 2);
}

#[test]
fn plan40_unverified_incomplete_cannot_trigger_a_followup() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    service(&j).tick(&mut d, 12).unwrap();
    report(&mut d, "T1", "incomplete", "manual");
    for now in 13..18 {
        service(&j).tick(&mut d, now).unwrap();
    }
    assert_eq!(item(&j).phase, Phase::Blocked);
    assert_eq!(item(&j).resumes, 0);
    assert_eq!(d.sends.len(), 2);
}

#[test]
fn plan40_pending_file_verification_reloads_the_ended_attempt_after_page_expiry() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct PendingVerifier {
        readable: Arc<AtomicBool>,
        checks: Arc<AtomicUsize>,
    }
    impl GoalVerifierPort for PendingVerifier {
        fn verify(
            &self,
            _: &Room,
            _: &Task,
            _: VerifyGoalAttempt<'_>,
            _: &str,
        ) -> VerificationEvidence {
            self.checks.fetch_add(1, Ordering::Relaxed);
            let mut facts = test_evidence(if self.readable.load(Ordering::Relaxed) {
                Evidence::Pass
            } else {
                Evidence::Pending
            });
            facts.criteria.push(CriterionVerification {
                index: 0,
                source: CriterionSource::UserReview,
                status: CriterionStatus::from(&facts.result),
            });
            facts
        }
    }

    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let readable = Arc::new(AtomicBool::new(false));
    let checks = Arc::new(AtomicUsize::new(0));
    let service = GoalService::new(
        Box::new(journal.clone()),
        Box::new(PendingVerifier {
            readable: readable.clone(),
            checks: checks.clone(),
        }),
    );
    service.tick(&mut driver, 12).unwrap();
    report(&mut driver, "T1", "done", "ready");
    service.tick(&mut driver, 13).unwrap();
    let pending = item(&journal);
    assert!(pending.pending_evidence);
    assert_eq!(pending.recovery.unwrap().marker_observed_at, Some(13));

    let mut receipt = Activity {
        observed_at: 13,
        marker_observed_at: Some(13),
        account_match: AccountMatch::Match,
        room_match: Some(true),
        ..Activity::default()
    };
    readable.store(true, Ordering::Relaxed);
    let check = |driver: &mut Driver, now| {
        let goal = item(&journal);
        service.control(
            driver,
            &json!({"id":goal.id,"revision":goal.revision,"action":"check"}),
            now,
        )
    };
    let before = journal.load().unwrap();
    let attempts = checks.load(Ordering::Relaxed);
    // The conversation and request still match, but the observation must refer
    // to the saved workspace and backend before it can reach the verifier.
    for (cwd, backend) in [(Some("foreign"), None), (None, Some("foreign".into()))] {
        driver.room_cwd = cwd;
        driver.room_backend = backend;
        let error = check(&mut driver, 14).unwrap_err();
        assert_eq!(error.to_string(), "실행 대상 변경");
        assert_eq!(journal.load().unwrap(), before);
        assert_eq!(checks.load(Ordering::Relaxed), attempts);
        assert_eq!(driver.sends.len(), 2);
    }
    driver.room_cwd = None;
    driver.room_backend = None;
    driver.observed = Some(receipt.clone());
    check(&mut driver, 31_000).unwrap();
    assert!(item(&journal).pending_evidence);
    assert_eq!(item(&journal).index, 0);

    receipt.available = true;
    driver.observed = Some(receipt);
    check(&mut driver, 31_001).unwrap();
    let verified = item(&journal);
    assert_eq!(verified.index, 1);
    assert_eq!(verified.verified_checkpoint_at, Some(31_001));
    assert_eq!(verified.recovery.unwrap().marker_observed_at, Some(13));
    assert_eq!(driver.sends.len(), 2);
}

#[test]
fn plan40_pending_checks_record_one_scoped_repair_and_reverify_the_original_criteria() {
    use std::sync::atomic::{AtomicU8, Ordering};

    struct Checks(Arc<AtomicU8>);
    impl GoalVerifierPort for Checks {
        fn verify(
            &self,
            _: &Room,
            task: &Task,
            attempt: VerifyGoalAttempt<'_>,
            _: &str,
        ) -> VerificationEvidence {
            assert_eq!(
                task.acceptance_criteria,
                ["file:artifact", "ci-check:42:Tests"]
            );
            assert!(matches!(attempt.request_id, "goal-one-2" | "goal-one-3"));
            assert_ne!(attempt.plan_version, 0);
            let outcome = match self.0.load(Ordering::Relaxed) {
                0 => Evidence::Pending,
                1 => Evidence::Fail(task.acceptance_criteria[1].clone()),
                _ => Evidence::Pass,
            };
            VerificationEvidence {
                next_check_at: (outcome == Evidence::Pending).then_some(attempt.now + 10),
                criteria: vec![
                    CriterionVerification {
                        index: 0,
                        source: CriterionSource::WorkspaceFile,
                        status: CriterionStatus::Passed,
                    },
                    CriterionVerification {
                        index: 1,
                        source: CriterionSource::GithubCheck,
                        status: CriterionStatus::from(&outcome),
                    },
                ],
                source: None,
                result: outcome,
            }
        }
    }

    for succeeds_on_repair in [true, false] {
        let journal = Journal::default();
        let mut driver = Driver::default();
        ready(&journal, &mut driver);
        let mut book = journal.load().unwrap();
        book.goals[0].tasks.truncate(1);
        book.goals[0].tasks[0].acceptance_criteria =
            vec!["file:artifact".into(), "ci-check:42:Tests".into()];
        journal.save(&mut book).unwrap();
        let status = Arc::new(AtomicU8::new(0));
        let service = GoalService::new(Box::new(journal.clone()), Box::new(Checks(status.clone())));
        service.tick(&mut driver, 12).unwrap();
        report(&mut driver, "T1", "done", "all checks passed");
        service.tick(&mut driver, 13).unwrap();
        assert!(item(&journal).pending_evidence);
        let pending = item(&journal);
        assert!(
            service
                .control(
                    &mut driver,
                    &json!({
                        "id": pending.id, "revision": pending.revision, "action": "confirm"
                    }),
                    14
                )
                .is_err()
        );
        service.tick(&mut driver, 22).unwrap();
        assert_eq!(driver.sends.len(), 2);

        driver.no_receipt = true;
        status.store(1, Ordering::Relaxed);
        service.tick(&mut driver, 23).unwrap();
        assert_eq!(item(&journal).phase, Phase::Queued);
        assert_eq!(driver.sends.len(), 2);
        service.tick(&mut driver, 24).unwrap();
        assert_eq!(driver.sends.len(), 3);
        assert!(driver.sends[2].1.contains("ci-check:42:Tests"));
        assert!(!driver.sends[2].1.contains("file:artifact"));

        driver.no_receipt = false;
        if succeeds_on_repair {
            status.store(2, Ordering::Relaxed);
        }
        report(&mut driver, "T1", "done", "again, all checks passed");
        service.tick(&mut driver, 25).unwrap();
        let result = item(&journal);
        assert_eq!(
            result.phase,
            if succeeds_on_repair {
                Phase::Done
            } else {
                Phase::Verify
            }
        );
        if !succeeds_on_repair {
            let check = json!({"id": result.id, "revision": result.revision, "action": "check"});
            service.control(&mut driver, &check, 26).unwrap();
            assert_eq!(item(&journal).repairs, 1);
        }
        service.tick(&mut driver, 27).unwrap();
        assert_eq!(driver.sends.len(), 3);
    }
}

#[test]
fn plan40_missing_receipts_hold_the_slot_even_when_file_checks_would_succeed_or_trigger_repair() {
    for answer in ["ready", "missing"] {
        let j = Journal::default();
        let mut d = Driver::default();
        ready(&j, &mut d);
        let s = service(&j);
        s.tick(&mut d, 12).unwrap();
        d.no_receipt = true;
        report(&mut d, "T1", "done", answer);
        s.tick(&mut d, 13).unwrap();
        let g = item(&j);
        assert_eq!(g.phase, Phase::Verify);
        assert!(g.process_unconfirmed);
        let block = s.turn_blocker(Some("other")).unwrap().unwrap();
        assert_eq!(block["goalId"], g.id);
        assert_eq!(block["reason"], "processUnconfirmed");
        assert_eq!(block["global"], true);
        assert_eq!(block["canRetryNotSent"], false);
        s.control(
            &mut d,
            &json!({"action":"plan","threadId":"fresh","requestId":"two","goal":"other workspace"}),
            14,
        )
        .unwrap();
        service(&j).tick(&mut d, 15).unwrap();
        assert_eq!(d.sends.len(), 2);
        let mut p = json!({"action":"confirm","id":g.id,"revision":g.revision});
        assert!(s.control(&mut d, &p, 16).is_err());
        p["confirmed"] = json!(true);
        s.control(&mut d, &p, 17).unwrap();
        assert!(s.turn_blocker(None).unwrap().is_none());
        assert_eq!(item(&j).index, 1);
    }
}
#[test]
fn invalid_termination_report_explains_the_hold_without_releasing_or_resending() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j);
    let g = item(&j);
    s.control(
        &mut d,
        &json!({"action":"auto","id":g.id,"revision":g.revision,"enabled":true}),
        11,
    )
    .unwrap();
    s.tick(&mut d, 12).unwrap();
    d.no_receipt = true;
    d.answer = Some(
        r#"{"taskId":"T1","status":"blocked","checkpoint":{"url":"
https://example.org"},"processesFinished":true}"#
            .into(),
    );
    s.tick(&mut d, 13).unwrap();
    s.tick(&mut d, 14).unwrap();
    let waiting = item(&j);
    assert!(waiting.reason.contains("종료 보고가 유효하지 않습니다"));
    assert!(waiting.process_unconfirmed);
    service(&j).tick(&mut d, 15).unwrap();
    assert_eq!(item(&j), waiting);
    d.screen_answer = true;
    s.tick(&mut d, 16).unwrap();
    assert!(item(&j).reason.contains("화면 응답만"));
    assert!(item(&j).process_unconfirmed);
    assert_eq!(d.sends.len(), 2);
}

#[test]
fn auto_after_blocked_answer_waits_for_matching_termination_then_holds() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j);
    s.tick(&mut d, 12).unwrap();
    d.no_receipt = true;
    // The last field is outside the saved 2048-character preview.
    d.answer = Some(format!(
        r#"{{"taskId":"T1","status":"blocked","checkpoint":"manual",{}"processesFinished":false}}"#,
        " ".repeat(2100)
    ));
    s.tick(&mut d, 13).unwrap();
    let g = item(&j);
    s.control(
        &mut d,
        &json!({"action":"auto","id":g.id,"revision":g.revision,"enabled":true}),
        14,
    )
    .unwrap();
    s.tick(&mut d, 15).unwrap();
    let waiting = item(&j);
    assert!(waiting.process_unconfirmed && waiting.reason.contains("자동 실행 대기"));
    s.tick(&mut d, 16).unwrap();
    assert_eq!(item(&j), waiting);
    let receipt = Activity {
        available: true,
        calls: 1,
        terminal: true,
        draft: Some(false),
        delivery: Some(Delivery::Observed),
        account_match: AccountMatch::Match,
        room_match: Some(true),
        marker_observed_at: Some(18),
        observed_at: 18,
        ..Default::default()
    };
    d.observed = Some(Activity {
        running: true,
        ..receipt.clone()
    });
    s.tick(&mut d, 18).unwrap();
    assert_eq!(item(&j), waiting);
    d.observed = Some(receipt);
    service(&j).tick(&mut d, 19).unwrap();
    let resumed = item(&j);
    assert_eq!(
        (resumed.phase, resumed.index, resumed.resumes),
        (Phase::Blocked, 0, 0)
    );
    assert!(!resumed.process_unconfirmed);
    s.tick(&mut d, 20).unwrap();
    assert_eq!(item(&j).phase, Phase::Blocked);
    assert_eq!(d.sends.len(), 2);
}

#[test]
fn plan40_full_automation_takes_the_answer_as_termination_proof_without_a_tool_record() {
    for (answer, index, repairs) in [("manual", 1, 0), ("missing", 0, 1)] {
        let j = Journal::default();
        let mut d = Driver::default();
        ready(&j, &mut d);
        let s = service(&j);
        let g = item(&j);
        s.control(
            &mut d,
            &json!({"action":"auto","id":g.id,"revision":g.revision,"enabled":true}),
            11,
        )
        .unwrap();
        s.tick(&mut d, 12).unwrap();
        d.no_receipt = true;
        report(&mut d, "T1", "done", answer);
        s.tick(&mut d, 13).unwrap();
        assert!(item(&j).process_unconfirmed);
        // An observed running process still holds the step.
        d.observed = Some(Activity {
            running: true,
            ..Default::default()
        });
        s.tick(&mut d, 14).unwrap();
        assert!(item(&j).process_unconfirmed);
        d.observed = None;
        // The confirmation can come long after the last page observation.
        s.tick(&mut d, 15 + 3_600_000).unwrap();
        let g = item(&j);
        assert!(!g.process_unconfirmed);
        assert_eq!(
            (g.index, g.repairs, g.phase),
            (index, repairs, Phase::Queued)
        );
    }
}

#[test]
fn plan40_full_automation_resumes_an_incomplete_step_without_a_tool_record() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j);
    let g = item(&j);
    s.control(
        &mut d,
        &json!({"action":"auto","id":g.id,"revision":g.revision,"enabled":true}),
        11,
    )
    .unwrap();
    s.tick(&mut d, 12).unwrap();
    d.no_receipt = true;
    report(&mut d, "T1", "incomplete", "partial");
    s.tick(&mut d, 13).unwrap();
    assert!(item(&j).process_unconfirmed);
    s.tick(&mut d, 14).unwrap();
    let g = item(&j);
    assert_eq!((g.phase, g.resumes), (Phase::Queued, 1), "{}", g.reason);
    s.tick(&mut d, 15).unwrap();
    assert_eq!(item(&j).phase, Phase::Running, "{}", item(&j).reason);
    assert!(d.sends.last().unwrap().1.contains("partial"));
    // The follow-up repeats its checkpoint: no further automatic request.
    let sends = d.sends.len();
    report(&mut d, "T1", "incomplete", "partial");
    for now in [16, 17, 18] {
        s.tick(&mut d, now).unwrap();
    }
    let g = item(&j);
    assert_eq!((g.phase, g.resumes), (Phase::Blocked, 1), "{}", g.reason);
    assert_eq!(d.sends.len(), sends);
}

#[test]
fn plan40_only_unfinished_work_resumes_without_a_decision() {
    for (auto, status) in [(true, "blocked"), (true, "incomplete"), (false, "blocked")] {
        let j = Journal::default();
        let mut d = Driver::default();
        ready(&j, &mut d);
        let s = service(&j);
        let g = item(&j);
        s.control(
            &mut d,
            &json!({"action":"auto","id":g.id,"revision":g.revision,"enabled":auto}),
            11,
        )
        .unwrap();
        s.tick(&mut d, 12).unwrap();
        d.no_receipt = true;
        report(&mut d, "T1", status, "manual");
        s.tick(&mut d, 13).unwrap();
        s.tick(&mut d, 14).unwrap();
        let g = item(&j);
        if auto && status == "blocked" {
            assert_eq!((g.phase, g.resumes, g.index), (Phase::Blocked, 0, 0));
            assert_eq!(d.sends.len(), 2);
        } else if auto {
            assert_eq!(
                (g.phase, g.resumes, g.index),
                (Phase::Queued, 1, 0),
                "{}",
                g.reason
            );
            s.tick(&mut d, 15).unwrap();
            assert!(d.sends.last().unwrap().1.contains("manual"));
        } else {
            assert_eq!((g.phase, g.resumes), (Phase::Verify, 0), "{}", g.reason);
            assert!(g.process_unconfirmed, "a manual goal waits for a person");
        }
    }
}

fn queued_followup() -> (Journal, Driver) {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j);
    let g = item(&j);
    s.control(
        &mut d,
        &json!({"action":"auto","id":g.id,"revision":g.revision,"enabled":true}),
        11,
    )
    .unwrap();
    s.tick(&mut d, 12).unwrap();
    d.no_receipt = true;
    report(&mut d, "T1", "incomplete", "partial");
    s.tick(&mut d, 13).unwrap();
    s.tick(&mut d, 14).unwrap();
    assert_eq!(item(&j).phase, Phase::Queued);
    assert!(item(&j).pending_continuation().is_some());
    d.observed = Some(Activity {
        observed_at: 14,
        marker_observed_at: Some(14),
        account_match: AccountMatch::Match,
        room_match: Some(true),
        draft: Some(false),
        delivery: Some(Delivery::Observed),
        ..Default::default()
    });
    (j, d)
}

#[test]
fn plan40_full_automation_waits_for_a_fresh_page_before_the_followup() {
    let (j, mut d) = queued_followup();
    let s = service(&j);
    let sends = d.sends.len();
    for now in [15 + 3_600_000, 16 + 3_600_000] {
        s.tick(&mut d, now).unwrap();
    }
    let g = item(&j);
    assert_eq!(g.phase, Phase::Queued, "{}", g.reason);
    assert_eq!(d.sends.len(), sends);
    // A mismatched account still holds the goal for a person.
    d.observed.as_mut().unwrap().account_match = AccountMatch::Mismatch;
    s.tick(&mut d, 17 + 3_600_000).unwrap();
    let g = item(&j);
    assert_eq!(g.phase, Phase::Blocked, "{}", g.reason);
    assert!(g.pending_continuation().is_some());
    assert!(
        s.has_pending_work(),
        "a blocked continuation must keep its owner alive"
    );
    assert_eq!(d.sends.len(), sends, "idle probes must not dispatch");
    // Resume puts the follow-up back on the queue. It is checked again before it is sent.
    d.observed = None;
    s.control(
        &mut d,
        &json!({"action":"resume","id":g.id,"revision":g.revision}),
        18 + 3_600_000,
    )
    .unwrap();
    assert_eq!(item(&j).phase, Phase::Queued);
    s.tick(&mut d, 19 + 3_600_000).unwrap();
    assert_eq!(item(&j).phase, Phase::Running, "{}", item(&j).reason);
    assert_eq!(d.sends.len(), sends + 1);
}

#[test]
fn plan40_full_automation_does_not_pass_an_unfinished_step_after_auto_is_switched() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j);
    let auto = |s: &GoalService, d: &mut Driver, enabled: bool, now: i64| {
        let g = item(&j);
        s.control(
            d,
            &json!({"action":"auto","id":g.id,"revision":g.revision,"enabled":enabled}),
            now,
        )
        .unwrap();
    };
    auto(&s, &mut d, true, 11);
    s.tick(&mut d, 12).unwrap();
    d.no_receipt = true;
    report(&mut d, "T1", "incomplete", "manual");
    s.tick(&mut d, 13).unwrap();
    s.tick(&mut d, 14).unwrap();
    let g = item(&j);
    assert_eq!((g.phase, g.resumes), (Phase::Queued, 1), "{}", g.reason);
    assert_ne!(g.verification.unwrap().status, CriterionStatus::Passed);
    // The follow-up is held, then a person switches automation off, resumes and switches it on.
    d.observed = Some(Activity {
        account_match: AccountMatch::Mismatch,
        ..Default::default()
    });
    s.tick(&mut d, 15).unwrap();
    assert_eq!(item(&j).phase, Phase::Blocked);
    d.observed = None;
    auto(&s, &mut d, false, 16);
    let g = item(&j);
    s.control(
        &mut d,
        &json!({"action":"resume","id":g.id,"revision":g.revision}),
        17,
    )
    .unwrap();
    auto(&s, &mut d, true, 18);
    for now in [19, 20] {
        s.tick(&mut d, now).unwrap();
    }
    assert_eq!(item(&j).index, 0, "{}", item(&j).reason);
}

#[test]
fn plan40_full_automation_confirms_a_passed_step_left_in_verify() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j);
    s.tick(&mut d, 12).unwrap();
    report(&mut d, "T1", "done", "manual");
    s.tick(&mut d, 13).unwrap();
    let mut book = j.load().unwrap();
    let g = &mut book.goals[0];
    assert_eq!((g.phase, g.index), (Phase::Verify, 0));
    let record = g.verification.as_mut().unwrap();
    record.status = CriterionStatus::Passed;
    record.criteria[0].status = CriterionStatus::Passed;
    s.tick(&mut d, 14).unwrap();
    assert_eq!(item(&j).index, 0, "a manual goal waits for a person");
    book.goals[0].auto = true;
    j.save(&mut book).unwrap();
    s.tick(&mut d, 15).unwrap();
    let g = item(&j);
    assert_eq!((g.phase, g.index), (Phase::Queued, 1));
}

#[test]
fn plan40_paused_active_request_can_stop_without_resuming() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j);
    s.tick(&mut d, 12).unwrap();
    action(&s, &mut d, &j, "pause");
    let view = s.control(&mut d, &json!({"action":"list"}), 13).unwrap();
    assert_eq!(view["goals"][0]["hasActive"], true);
    action(&s, &mut d, &j, "stop");
    s.tick(&mut d, 14).unwrap();
    s.tick(&mut d, 15).unwrap();
    assert_eq!(item(&j).phase, Phase::Stopped);
    assert_eq!(d.sends.len(), 2);
}

#[test]
fn plan40_expired_local_receipt_keeps_the_current_turn_running() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j);
    s.tick(&mut d, 12).unwrap();
    let before = item(&j);
    d.no_receipt = true;
    s.tick(&mut d, 12 + 40 * 60_000).unwrap();
    let after = item(&j);
    assert_eq!(after.phase, Phase::Running);
    assert_eq!(after.active, before.active);
    assert_eq!(after.progress_at, before.progress_at);
    assert!(after.answer_progress_at.is_none());
    assert!(!after.available);
    assert_eq!(d.sends.len(), 2);
}

#[test]
fn plan40_disconnect_and_sleep_do_not_advance_or_reuse_an_old_page() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let s = service(&j).with_stall_threshold(5_000);
    s.tick(&mut d, 12).unwrap();
    let prior_receipts = item(&j)
        .events
        .iter()
        .filter(|event| event.kind == EventKind::Receipt)
        .count();
    let live = Activity {
        observed_at: 100,
        marker_observed_at: Some(100),
        progress_at: Some(90),
        send_started_at: Some(15),
        account_match: AccountMatch::Match,
        room_match: Some(true),
        delivery: Some(Delivery::Observed),
        available: true,
        ..Activity::default()
    };
    d.observed = Some(live.clone());
    s.tick(&mut d, 100).unwrap();
    s.tick(&mut d, 101).unwrap();
    assert_eq!(item(&j).progress_at, 90);
    let events = item(&j).events;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == EventKind::Receipt)
            .count(),
        prior_receipts + 1
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == EventKind::Progress)
            .count(),
        1
    );
    let before = item(&j).active;
    let next = 10_000;
    d.observed = Some(Activity {
        observed_at: next,
        tunnel: Some(TunnelSignal {
            observed_at: next,
            connection: TunnelConnection::Offline,
        }),
        phase: Some(PagePhase::Disconnected),
        running: true,
        ..live.clone()
    });
    s.tick(&mut d, next).unwrap();
    assert_eq!(
        item(&j).recovery.unwrap().state,
        RecoveryState::TunnelOffline
    );
    assert_eq!(item(&j).progress_at, 90);
    assert_eq!(item(&j).active, before);
    assert_eq!(d.sends.len(), 2);
    d.observed = Some(Activity {
        observed_at: next + 1,
        marker_observed_at: Some(next + 1),
        progress_at: Some(next + 1),
        ..live.clone()
    });
    service(&j).tick(&mut d, next + 1).unwrap();
    let saved = item(&j);
    assert!(
        saved
            .events
            .iter()
            .any(|event| event.kind == EventKind::Reconnected)
    );
    let after_read = s
        .control(&mut d, &json!({"action": "list"}), next + 2)
        .unwrap();
    let mut expected = json!(saved.events);
    for event in expected.as_array_mut().unwrap() {
        let (message, own) = GoalText::sent(event["message"].as_str().unwrap());
        event["message"] = json!(message);
        event["messageText"] = json!(own.expect("a kernel record has a code"));
    }
    assert_eq!(after_read["goals"][0]["events"], expected);
    assert_eq!(after_read["goals"][0]["index"], 0);
    report(&mut d, "T1", "incomplete", "partial");
    d.observed = Some(live.clone());
    s.tick(&mut d, next + 1).unwrap();
    assert_eq!(item(&j).active, before);
    assert_eq!(
        item(&j).recovery.unwrap().state,
        RecoveryState::AwaitingFreshObservation
    );

    let wake = next + PAGE_MAX_AGE_MS;
    d.observed = Some(Activity {
        observed_at: wake,
        ..live
    });
    s.tick(&mut d, wake).unwrap();
    assert_eq!(item(&j).phase, Phase::Verify);
    assert!(item(&j).process_unconfirmed && s.turn_blocker(None).unwrap().is_some());
    assert_eq!(item(&j).resumes, 0);
    assert_eq!(d.sends.len(), 2);
}

#[test]
fn plan40_a_refused_model_choice_falls_back_once_and_a_person_confirms_it_for_a_manual_goal() {
    for auto in [true, false] {
        let j = Journal::default();
        let mut d = Driver::default();
        ready(&j, &mut d);
        let s = service(&j);
        let g = item(&j);
        s.control(
            &mut d,
            &json!({"action":"auto","id":g.id,"revision":g.revision,"enabled":auto}),
            11,
        )
        .unwrap();
        s.tick(&mut d, 12).unwrap();
        let sends = d.sends.len();
        // The page refused the model choice before sending.
        d.unsent = true;
        d.observed = Some(Activity::default());
        s.tick(&mut d, 13).unwrap();
        assert_eq!(item(&j).recovery.unwrap().state, RecoveryState::NotSent);
        d.observed = None;
        d.fallback = Some("test · page".into());
        if auto {
            s.tick(&mut d, 14).unwrap();
            assert_eq!(item(&j).phase, Phase::Queued, "{}", item(&j).reason);
        } else {
            s.tick(&mut d, 14).unwrap();
            assert_eq!(
                item(&j).phase,
                Phase::Uncertain,
                "a manual goal is not retried"
            );
            let g = item(&j);
            s.control(
                &mut d,
                &json!({"action":"retryNotSent","id":g.id,"revision":g.revision,"confirmed":true}),
                14,
            )
            .unwrap();
            s.tick(&mut d, 15).unwrap();
            let g = item(&j);
            assert_eq!(g.phase, Phase::Blocked, "{}", g.reason);
            assert_eq!(
                d.sends.len(),
                sends,
                "a person confirms the model change first"
            );
            s.control(
                &mut d,
                &json!({"action":"resume","id":g.id,"revision":g.revision}),
                16,
            )
            .unwrap();
            assert_eq!(item(&j).phase, Phase::Queued);
        }
        s.tick(&mut d, 17).unwrap();
        let g = item(&j);
        assert_eq!(d.sends.len(), sends + 1);
        assert_eq!(
            (g.phase, g.backend.as_str()),
            (Phase::Running, "test · page"),
            "{}",
            g.reason
        );
        assert!(
            g.events
                .iter()
                .any(|e| e.message.contains("모델 대체 · test · page"))
        );
        // The fallback turn ran on the page model: no further fallback is offered.
        assert!(d.fallback.is_none());
    }
}

#[test]
fn plan40_retry_confirmed_unsent_keeps_approval_and_never_replays_unknown_delivery() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let host = service(&journal);
    host.tick(&mut driver, 12).unwrap();
    let original = item(&journal);
    driver.unsent = true;
    driver.observed = Some(Activity::default());
    host.tick(&mut driver, 13).unwrap();
    let failed = item(&journal);
    assert_eq!(failed.phase, Phase::Uncertain);
    assert_eq!(failed.recovery.unwrap().state, RecoveryState::NotSent);
    let cmd =
        json!({"action":"retryNotSent","id":failed.id,"revision":failed.revision,"confirmed":true});
    host.tick(&mut driver, 60_000).unwrap();
    assert_eq!(driver.sends.len(), 2);
    driver.unsent = false;
    assert!(host.control(&mut driver, &cmd, 60_001).is_err());
    assert_eq!(item(&journal).active, failed.active);
    driver.unsent = true;
    driver.observed = Some(Activity {
        pending: true,
        ..Default::default()
    });
    assert!(host.control(&mut driver, &cmd, 60_002).is_err());
    driver.observed = Some(Activity::default());
    host.control(&mut driver, &cmd, 60_003).unwrap();
    assert!(host.control(&mut driver, &cmd, 60_004).is_err());
    let queued = item(&journal);
    assert_eq!(queued.phase, Phase::Queued);
    assert_eq!(queued.last, failed.active);
    assert_eq!(queued.plan_version, original.plan_version);
    assert_eq!(queued.tasks, original.tasks);
    assert_eq!(queued.index, original.index);
    assert!(queued.approved);
    assert_eq!(queued.resumes, 0);
    assert_eq!(queued.repairs, 0);
    service(&journal).tick(&mut driver, 60_005).unwrap();
    assert_eq!(driver.sends.len(), 3);
    assert_ne!(item(&journal).active, failed.active);
    assert_eq!(driver.sends[1].1, driver.sends[2].1);
}

#[test]
fn plan40_retry_unsent_after_previous_step_continuation() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let host = service(&journal);
    host.tick(&mut driver, 12).unwrap();
    report(&mut driver, "T1", "incomplete", "partial");
    host.tick(&mut driver, 13).unwrap();
    host.tick(&mut driver, 14).unwrap();
    report(&mut driver, "T1", "done", "ready");
    host.tick(&mut driver, 15).unwrap();
    let completed = item(&journal);
    assert_eq!(completed.index, 1);
    assert_eq!(completed.continuations.len(), 1);
    assert_eq!(completed.resumes, 0);
    assert_eq!(completed.repairs, 0);
    host.tick(&mut driver, 16).unwrap();
    driver.unsent = true;
    driver.observed = Some(Activity::default());
    host.tick(&mut driver, 17).unwrap();
    let failed = item(&journal);
    assert!(commands::can_retry_not_sent(&failed));
    let block = host.turn_blocker(None).unwrap().unwrap();
    assert_eq!(block["reason"], "notSent");
    assert_eq!(block["canRetryNotSent"], true);
    let mut same_stage = failed.clone();
    same_stage.continuations[0].task_id = same_stage.tasks[1].id.clone();
    assert!(!commands::can_retry_not_sent(&same_stage));
    let cmd =
        json!({"action":"retryNotSent","id":failed.id,"revision":failed.revision,"confirmed":true});
    host.control(&mut driver, &cmd, 18).unwrap();
    assert_eq!(item(&journal).continuations, completed.continuations);
    host.tick(&mut driver, 19).unwrap();
    assert_eq!(driver.sends.len(), 5);
    assert_eq!(driver.sends[3].1, driver.sends[4].1);
    assert_eq!(item(&journal).index, 1);
}

#[test]
fn plan40_login_refusal_can_retry_plan_or_approved_task_without_losing_identity() {
    for approved in [false, true] {
        let journal = Journal::default();
        let mut driver = Driver::default();
        let host = service(&journal);
        if approved {
            ready(&journal, &mut driver);
        } else {
            host.control(
                &mut driver,
                &json!({"action":"plan","threadId":"t","requestId":"one","goal":"test"}),
                1,
            )
            .unwrap();
        }
        host.tick(&mut driver, 12).unwrap();
        driver.unsent = true;
        driver.observed = Some(Activity {
            readiness_refusal: Some(GoalReadiness::LoginRequired),
            ..Default::default()
        });
        host.tick(&mut driver, 13).unwrap();
        let failed = item(&journal);
        assert_eq!(failed.phase, Phase::Uncertain);
        assert_eq!(failed.recovery.unwrap().state, RecoveryState::LoginRequired);
        assert!(commands::can_retry_not_sent(&failed));
        let cmd = json!({"action":"retryNotSent","id":failed.id,"revision":failed.revision,"confirmed":true});
        host.control(&mut driver, &cmd, 14).unwrap();
        let queued = item(&journal);
        assert_eq!(queued.approved, approved);
        assert_eq!(queued.tasks, failed.tasks);
        assert_eq!(queued.target, failed.target);
        host.tick(&mut driver, 15).unwrap();
        assert_eq!(driver.sends.len(), if approved { 3 } else { 2 });
        assert_ne!(item(&journal).active, failed.active);
    }
}

#[test]
fn plan40_recheck_releases_only_the_process_slot_for_the_same_completed_request() {
    for manual in [false, true] {
        let j = Journal::default();
        let mut d = Driver::default();
        ready(&j, &mut d);
        let s = service(&j);
        s.tick(&mut d, 12).unwrap();
        d.no_receipt = true;
        d.answer = Some(
            json!({"taskId":"T1","status":"done","processesFinished":true,
            "checkpoint":{"branch":"test"}})
            .to_string(),
        );
        s.tick(&mut d, 13).unwrap();
        let g = item(&j);
        let check = json!({"action":"check","id":g.id,"revision":g.revision});
        s.control(&mut d, &check, 14).unwrap();
        assert!(s.turn_blocker(None).unwrap().is_some());
        let g = item(&j);
        let mut request = json!({"action":"confirmProcesses","id":g.id,"revision":g.revision});
        assert!(s.control(&mut d, &request, 15).is_err());
        request["confirmed"] = json!(true);
        d.observed = Some(Activity {
            running: true,
            ..Default::default()
        });
        assert!(s.control(&mut d, &request, 16).is_err());
        d.observed = None;
        let answer = d.answer.take();
        report(&mut d, "T1", "done", "changed");
        assert!(s.control(&mut d, &request, 17).is_err());
        d.answer = answer;
        if !manual {
            request["action"] = json!("check");
            d.observed = Some(Activity {
                available: true,
                calls: 1,
                terminal: true,
                account_match: AccountMatch::Match,
                room_match: Some(true),
                marker_observed_at: Some(18),
                observed_at: 18,
                ..Default::default()
            });
        }
        service(&j).control(&mut d, &request, 18).unwrap();
        let g = item(&j);
        assert!(s.turn_blocker(None).unwrap().is_none() && !g.process_unconfirmed);
        assert_eq!(g.phase, Phase::Verify);
        assert_eq!(g.index, 0);
        assert_eq!(g.report.as_deref(), Some(r#"{"branch":"test"}"#));
        assert_eq!(d.sends.len(), 2);
    }
}

#[test]
fn a_slow_publish_does_not_delay_a_pause_or_cancel() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let s = service(&journal);
    let g = item(&journal);
    *s.publishing.lock().unwrap() = Some(g.id.clone());

    let edit = json!({"action":"auto","id":g.id,"revision":g.revision,"enabled":true});
    let held = s.control(&mut driver, &edit, 20).unwrap_err();
    assert!(held.to_string().contains("GitHub 게시"));

    action(&s, &mut driver, &journal, "pause");
    assert_eq!(item(&journal).phase, Phase::Paused);
    action(&s, &mut driver, &journal, "cancel");
    assert_eq!(item(&journal).phase, Phase::Cancelled);
}

#[test]
fn a_project_goal_waits_for_its_prerequisite_in_another_repository() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let s = service(&journal);
    let mut book = journal.load().unwrap();
    let mut core = book.goals[0].clone();
    core.id = "core".into();
    core.thread_id = "core-room".into();
    core.phase = Phase::Blocked;
    core.project = Some(ProjectLink {
        id: "akra".into(),
        after: vec![],
    });
    book.goals[0].project = Some(ProjectLink {
        id: "akra".into(),
        after: vec!["core".into()],
    });
    book.goals.insert(0, core);
    journal.save(&mut book).unwrap();
    let sends = driver.sends.len();

    // The core goal is not done, so the desktop goal does not start.
    s.tick(&mut driver, 30).unwrap();
    assert_eq!(driver.sends.len(), sends);
    let view = s
        .control(&mut driver, &json!({"action":"list"}), 31)
        .unwrap();
    assert_eq!(view["projects"][0]["complete"], false);
    assert_eq!(view["projects"][0]["goals"].as_array().unwrap().len(), 2);

    // A cancelled prerequisite blocks the dependent goal instead of running it alone.
    let mut book = journal.load().unwrap();
    book.goals[0].phase = Phase::Cancelled;
    journal.save(&mut book).unwrap();
    s.tick(&mut driver, 32).unwrap();
    let desktop = journal.load().unwrap().goals[1].clone();
    assert_eq!(desktop.phase, Phase::Blocked);
    assert!(desktop.reason.contains("선행 목표"));
    assert_eq!(driver.sends.len(), sends);
}

#[test]
fn a_done_prerequisite_opens_the_gate_and_a_missing_one_breaks_it() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let mut goals = journal.load().unwrap().goals;
    let mut core = goals[0].clone();
    core.id = "core".into();
    core.project = Some(ProjectLink {
        id: "akra".into(),
        after: vec![],
    });
    goals[0].project = Some(ProjectLink {
        id: "akra".into(),
        after: vec!["core".into()],
    });
    goals.push(core);
    assert_eq!(project_gate(&goals, &goals[0]), ProjectGate::Wait);
    goals[1].phase = Phase::Done;
    assert_eq!(project_gate(&goals, &goals[0]), ProjectGate::Open);
    goals[1].project.as_mut().unwrap().id = "other".into();
    assert_eq!(project_gate(&goals, &goals[0]), ProjectGate::Broken);
    assert_eq!(project_gate(&goals, &goals[1]), ProjectGate::Open);
}

#[test]
fn a_project_plan_needs_an_existing_prerequisite_of_the_same_project() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    let s = service(&journal);
    let plan = json!({"action":"plan","threadId":"t","requestId":"desk","goal":"g",
        "project":{"id":"akra","after":["core"]}});
    assert!(s.control(&mut driver, &plan, 1).is_err());
    assert!(journal.load().unwrap().goals.is_empty());
}

#[test]
fn a_keyed_goal_control_replays_its_first_result_and_rejects_reuse() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let s = service(&journal);
    let g = item(&journal);
    let pause =
        json!({"action":"pause","id":g.id,"revision":g.revision,"requestKey":"goal-control-key-1"});

    let first = s.control(&mut driver, &pause, 20).unwrap();
    assert_eq!(first["replayed"], false);
    let paused = journal.load().unwrap();
    assert_eq!(paused.goals[0].phase, Phase::Paused);
    assert_eq!(paused.controls.len(), 1);

    // The response was lost. The same key and input return the state, not a revision conflict.
    let again = s.control(&mut driver, &pause, 21).unwrap();
    assert_eq!(again["replayed"], true);
    assert_eq!(journal.load().unwrap(), paused);

    let other = json!({"action":"resume","id":g.id,"revision":paused.goals[0].revision,"requestKey":"goal-control-key-1"});
    let reused = s.control(&mut driver, &other, 22).unwrap_err();
    assert!(reused.to_string().contains("요청 키"));
    assert_eq!(journal.load().unwrap(), paused);
}

#[test]
fn a_keyed_control_that_changes_nothing_is_still_replayed() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let s = service(&journal);
    let g = item(&journal);
    let check =
        json!({"action":"check","id":g.id,"revision":g.revision,"requestKey":"goal-check-key-01"});
    assert_eq!(
        s.control(&mut driver, &check, 20).unwrap()["replayed"],
        false
    );
    assert_eq!(journal.load().unwrap().controls.len(), 1);
    assert_eq!(
        s.control(&mut driver, &check, 21).unwrap()["replayed"],
        true
    );

    let capacity = json!({"action":"capacity","id":g.id,"revision":g.revision,"requestKey":"goal-capacity-key-1"});
    let refused = s.control(&mut driver, &capacity, 22).unwrap_err();
    assert!(refused.to_string().contains("hostRevision"));
}

#[test]
fn control_receipts_keep_only_the_newest_keys() {
    let mut book = Book::default();
    for n in 0..CONTROL_RECEIPTS + 3 {
        book.remember_control(ControlReceipt {
            key: n.to_string(),
            fingerprint: String::new(),
        });
    }
    assert_eq!(book.controls.len(), CONTROL_RECEIPTS);
    assert_eq!(book.controls[0].key, "3");
}

// Exercise the same wire conversion as the Gateway for legacy client fixtures.
impl GoalService {
    fn control(&self, executor: &mut dyn GoalExecutorPort, p: &Value, now: i64) -> Result<Value> {
        use crate::application::port::inbound::goal_host_port::{GoalRequest, GoalRequestError};
        match GoalRequest::parse("goal/control", p.clone()) {
            Ok(GoalRequest::Control(command)) => self.execute(executor, command, now),
            Err(GoalRequestError::Refused(reason)) => Err(anyhow!(reason)),
            _ => unreachable!(),
        }
    }

    fn advise(&self, executor: &mut dyn GoalExecutorPort, p: &Value, now: i64) -> Result<Value> {
        let mut book = self.load()?;
        commands::advise(
            &mut book,
            executor,
            &serde_json::from_value(p.clone())?,
            now,
        )?;
        self.save(&mut book)?;
        Ok(Self::snapshot(&book))
    }
}

#[test]
fn invalid_controls_leave_the_ledger_and_execution_untouched_and_stop_stays_urgent() {
    let (journal, mut driver) = (Journal::default(), Driver::default());
    ready(&journal, &mut driver);
    let host = service(&journal);
    host.tick(&mut driver, 12).unwrap();
    let before = journal.load().unwrap();
    let g = &before.goals[0];
    assert_eq!(g.phase, Phase::Running);
    let stop =
        json!({"action":"stop","id":g.id,"revision":g.revision,"requestKey":"stop-this-goal-1"});
    for (key, value) in [
        ("id", Value::Null),
        ("id", json!("")),
        ("revision", json!("1")),
        ("revision", json!(-1)),
        ("revision", json!(1.5)),
        ("revision", json!(g.revision + 1)),
        ("action", json!("unknown")),
        ("action", json!("advise")),
        ("enabled", json!(true)),
    ] {
        let mut bad = stop.clone();
        if value.is_null() {
            bad.as_object_mut().unwrap().remove(key);
        } else {
            bad[key] = value;
        }
        assert!(host.control(&mut driver, &bad, 13).is_err(), "{bad}");
        assert_eq!(journal.load().unwrap(), before);
        assert_eq!(driver.sends.len(), 2);
    }
    *host.publishing.lock().unwrap() = Some(g.id.clone());
    host.control(&mut driver, &stop, 14).unwrap();
    assert_eq!(item(&journal).phase, Phase::Stopping);
    assert!(item(&journal).stop_requested);
    assert_eq!(
        host.control(&mut driver, &stop, 15).unwrap()["replayed"],
        true
    );
}
