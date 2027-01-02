use super::*;
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, EngineSettingsPort,
};
use crate::application::port::outbound::dots_port::{
    DotActivityItem, DotActivityTopicPage, DotLiveListener, DotMessage, DotMessagePage,
    DotRoomMessages, DotSendReceipt, DotSummary,
};
use crate::application::port::outbound::github_pr_validation_port::{
    GithubPrMergeState, GithubPrValidationError,
};
use crate::application::port::outbound::github_pull_request_port::{
    GithubChangedFile, GithubListedPullRequest, GithubPullRequest, GithubPullRequestMergeOutcome,
    GithubPullRequestMergeRequest, GithubRequiredCheck, GithubRequiredCheckStatus,
    GithubRequiredChecks, GithubTestMerge,
};
use crate::domain::akra_work::Said;
use crate::domain::akra_work::engine::EngineSettings;
use crate::domain::akra_work::pull_link::work_branch;
use crate::domain::github_review::GithubCommitSha;
use anyhow::{Result, bail};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};

const START: i64 = 1_798_506_000_000;
const REPO: &str = "owner/repo";

struct Data {
    work: Work,
    attempts: Vec<Attempt>,
    receipts: Vec<Receipt>,
}
struct Store {
    data: Mutex<Data>,
    stale: AtomicBool,
    all_reads: AtomicUsize,
    edit_after_receipt: AtomicBool,
    edit_after_reservation: AtomicBool,
    crash_after_receipt: AtomicBool,
    crash_after_reservation: AtomicBool,
    fail_works: AtomicBool,
    fail_work_reads: AtomicUsize,
    fail_nudge_reservations: AtomicUsize,
    fail_receipt_saves: AtomicUsize,
    works_reads: AtomicUsize,
}
impl AkraWorkStorePort for Store {
    fn say(&self, _: &Said) -> Result<u64, AkraWorkStoreError> {
        unreachable!()
    }
    fn said(&self, _: u64) -> Result<Vec<Said>, AkraWorkStoreError> {
        Ok(vec![])
    }
    fn works(&self) -> Result<Vec<Work>, AkraWorkStoreError> {
        self.works_reads.fetch_add(1, Ordering::SeqCst);
        if self.fail_works.swap(false, Ordering::SeqCst) {
            return Err(AkraWorkStoreError::Storage(anyhow::anyhow!(
                "transient ledger read"
            )));
        }
        Ok(vec![self.data.lock().unwrap().work.clone()])
    }
    fn work(&self, id: &str) -> Result<Option<Work>, AkraWorkStoreError> {
        if self
            .fail_work_reads
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                count.checked_sub(1)
            })
            .is_ok()
        {
            return Err(AkraWorkStoreError::Storage(anyhow::anyhow!(
                "transient work read"
            )));
        }
        Ok(Some(self.data.lock().unwrap().work.clone()).filter(|work| work.id == id))
    }
    fn attempts(&self, work: Option<&str>) -> Result<Vec<Attempt>, AkraWorkStoreError> {
        if work.is_none() {
            self.all_reads.fetch_add(1, Ordering::SeqCst);
        }
        Ok(self
            .data
            .lock()
            .unwrap()
            .attempts
            .iter()
            .filter(|a| work.is_none_or(|id| a.work_id == id))
            .cloned()
            .collect())
    }
    fn receipts(&self, _: &str) -> Result<Vec<Receipt>, AkraWorkStoreError> {
        Ok(self.data.lock().unwrap().receipts.clone())
    }
    fn save_and_say(
        &self,
        _: &mut Work,
        _: &[Attempt],
        _: &Said,
    ) -> Result<u64, AkraWorkStoreError> {
        unreachable!()
    }

    fn save(&self, work: &mut Work, change: WorkChange<'_>) -> Result<(), AkraWorkStoreError> {
        let mut data = self.data.lock().unwrap();
        if change.receipt.is_some()
            && self
                .fail_receipt_saves
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                    count.checked_sub(1)
                })
                .is_ok()
        {
            return Err(AkraWorkStoreError::Stale);
        }
        if self.stale.swap(false, Ordering::SeqCst) || data.work.version != work.version {
            return Err(AkraWorkStoreError::Stale);
        }
        let new_nudge = change.attempts.iter().any(|attempt| {
            attempt
                .throw
                .as_ref()
                .and_then(|thrown| thrown.messages.last())
                .is_some_and(|message| {
                    message.kind == MessageKind::Nudge
                        && data
                            .attempts
                            .iter()
                            .find(|old| old.id == attempt.id)
                            .and_then(|old| old.throw.as_ref())
                            .is_some_and(|old| {
                                !old.messages
                                    .iter()
                                    .any(|known| known.request_id == message.request_id)
                            })
                })
        });
        if new_nudge
            && self
                .fail_nudge_reservations
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                    count.checked_sub(1)
                })
                .is_ok()
        {
            return Err(AkraWorkStoreError::Stale);
        }
        for attempt in change.attempts {
            if let Some(old) = data.attempts.iter_mut().find(|old| old.id == attempt.id) {
                if old.state.is_closed() {
                    return Err(AkraWorkStoreError::AttemptClosed);
                }
                *old = attempt.clone();
            } else {
                data.attempts.push(attempt.clone());
            }
        }
        if let Some(receipt) = change.receipt {
            data.receipts.push(receipt.clone());
        }
        work.version += 1;
        data.work = work.clone();
        let nudge_reservation = change.attempts.iter().any(|attempt| {
            attempt
                .throw
                .as_ref()
                .and_then(|throw| throw.messages.last())
                .is_some_and(|message| message.kind == MessageKind::Nudge && message.sent.is_none())
        });
        if (change.receipt.is_some() && self.edit_after_receipt.swap(false, Ordering::SeqCst))
            || (nudge_reservation && self.edit_after_reservation.swap(false, Ordering::SeqCst))
        {
            data.work.version += 1;
            data.work.chunks[0].revision += 1;
        }
        let crash = (change.receipt.is_some()
            && self.crash_after_receipt.swap(false, Ordering::SeqCst))
            || (nudge_reservation && self.crash_after_reservation.swap(false, Ordering::SeqCst));
        drop(data);
        if crash {
            panic!("fixture crash after durable write");
        }
        Ok(())
    }
}
struct Settings;
impl EngineSettingsPort for Settings {
    fn load(&self) -> EngineSettings {
        EngineSettings {
            on: vec![Engine::Dot],
            dot_id: Some("dot".into()),
            plan: None,
            stages: Default::default(),
        }
    }
    fn save(&self, _: &EngineSettings) -> Result<()> {
        unreachable!()
    }
}

#[derive(Default)]
struct Dots {
    messages: Mutex<Vec<DotMessage>>,
    sends: AtomicUsize,
    watches: AtomicUsize,
    live_listener: Mutex<Option<std::sync::Weak<DotLiveListener>>>,
    reads: AtomicUsize,
    down: AtomicBool,
    lose_response: AtomicBool,
    refuse_next: AtomicBool,
    multi_member: AtomicBool,
    looping: AtomicBool,
    recovery_cycle: AtomicBool,
    recovery_pages: AtomicBool,
    page_size: AtomicUsize,
    fail_after: Mutex<Option<String>>,
    omit_send_time: AtomicBool,
    invalid_room_time: AtomicBool,
    clock: AtomicI64,
}
impl Dots {
    fn reply(&self, text: &str, reply_to: Option<&str>) {
        let mut messages = self.messages.lock().unwrap();
        let id = format!("m-{}", messages.len());
        messages.push(DotMessage {
            id,
            created_at: timestamp(self.clock.load(Ordering::SeqCst)),
            author: "dot".into(),
            from_dot: true,
            text: text.into(),
            reply_to: reply_to.map(str::to_owned),
            thread_attachments: vec![],
            sender_id: "member".into(),
            request_id: None,
        });
    }
}
impl DotsPort for Dots {
    fn list_dots(&self) -> Result<Vec<DotSummary>> {
        Ok(vec![DotSummary {
            id: "dot".into(),
            display_name: "dot".into(),
            status: "active".into(),
            kind: "orbit".into(),
            paused: false,
            root_thread_id: None,
            messaging_room_id: Some("room".into()),
        }])
    }
    fn room_messages(&self, _: &str) -> Result<DotRoomMessages> {
        if self.down.load(Ordering::SeqCst) {
            bail!("room down");
        }
        Ok(DotRoomMessages {
            messages: self.messages.lock().unwrap().clone(),
            dot_read_at: None,
            dot_member_ids: vec!["member".into()],
        })
    }
    fn room_messages_after(&self, room: &str, after: &str) -> Result<DotMessagePage> {
        assert_eq!(room, "room");
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.recovery_cycle.load(Ordering::SeqCst) || self.recovery_pages.load(Ordering::SeqCst)
        {
            let next = if self.recovery_cycle.load(Ordering::SeqCst) {
                if after == "cycle-a" {
                    "cycle-b".to_owned()
                } else {
                    "cycle-a".to_owned()
                }
            } else {
                format!("page-{}", self.reads.load(Ordering::SeqCst))
            };
            return Ok(DotMessagePage {
                messages: vec![],
                next_after: Some(next),
                dot_member_ids: vec!["member".into()],
            });
        }
        let messages = self.room_messages(room)?.messages;
        let index = messages
            .iter()
            .position(|m| m.id == after)
            .context("missing anchor")?;
        if self.fail_after.lock().unwrap().as_deref() == Some(after) {
            bail!("page failed");
        }
        let size = match self.page_size.load(Ordering::SeqCst) {
            0 => usize::MAX,
            size => size,
        };
        let remaining = &messages[index + 1..];
        let rows: Vec<_> = remaining.iter().take(size).cloned().collect();
        let more = rows.len() < remaining.len();
        Ok(DotMessagePage {
            next_after: if self.looping.load(Ordering::SeqCst) {
                Some(after.into())
            } else if more {
                rows.last().map(|row| row.id.clone())
            } else {
                None
            },
            messages: rows,
            dot_member_ids: if self.multi_member.load(Ordering::SeqCst) {
                vec!["member".into(), "other".into()]
            } else {
                vec!["member".into()]
            },
        })
    }
    fn send_room_request(
        &self,
        _: &str,
        text: &str,
        request: &str,
        account: &str,
    ) -> Result<DotSendReceipt> {
        assert_eq!(account, "account");
        if self.refuse_next.swap(false, Ordering::SeqCst) {
            return Err(crate::application::port::outbound::dots_port::DotAccountMismatch.into());
        }
        self.sends.fetch_add(1, Ordering::SeqCst);
        let mut messages = self.messages.lock().unwrap();
        let id = format!("m-{}", messages.len());
        let at = if self.invalid_room_time.load(Ordering::SeqCst) {
            "invalid".into()
        } else {
            timestamp(self.clock.load(Ordering::SeqCst))
        };
        messages.push(DotMessage {
            id: id.clone(),
            created_at: at.clone(),
            author: "me".into(),
            from_dot: false,
            text: text.into(),
            reply_to: None,
            thread_attachments: vec![],
            sender_id: "me".into(),
            request_id: Some(request.into()),
        });
        if self.lose_response.swap(false, Ordering::SeqCst) {
            bail!("lost answer");
        }
        Ok(DotSendReceipt {
            message_id: id,
            request_id_echoed: true,
            created_at: (!self.omit_send_time.load(Ordering::SeqCst)).then_some(at),
        })
    }
    fn send_room_message(&self, _: &str, _: &str) -> Result<()> {
        panic!("must use durable sender")
    }
    fn watch_room(&self, _: &str, listener: DotLiveListener) -> Result<Box<dyn Send>> {
        let listener = Arc::new(listener);
        *self.live_listener.lock().unwrap() = Some(Arc::downgrade(&listener));
        self.watches.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(listener))
    }
    fn activity_topics(&self, _: &str, _: Option<&str>) -> Result<DotActivityTopicPage> {
        unreachable!()
    }
    fn activity_items(&self, _: &str, _: &str) -> Result<Vec<DotActivityItem>> {
        unreachable!()
    }
}
#[derive(Default)]
struct Github {
    pulls: Mutex<Vec<GithubPullRequestObservation>>,
    down: AtomicBool,
    incomplete: AtomicBool,
    reads: AtomicUsize,
    missing: Mutex<BTreeSet<u64>>,
    unlisted: Mutex<BTreeSet<u64>>,
}
impl GithubPullRequestPort for Github {
    fn find_opened_since(
        &self,
        repository: &str,
        _: DateTime<Utc>,
    ) -> Result<GithubPullRequestListing, GithubPrValidationError> {
        assert_eq!(repository, REPO);
        if self.down.load(Ordering::SeqCst) {
            return Err(GithubPrValidationError::retryable("down"));
        }
        let pulls = self
            .pulls
            .lock()
            .unwrap()
            .iter()
            .filter(|p| {
                !self
                    .unlisted
                    .lock()
                    .unwrap()
                    .contains(&p.pull_request.number)
            })
            .map(|p| GithubListedPullRequest {
                pull_request: p.pull_request.clone(),
                state: p.state.clone(),
            })
            .collect();
        Ok(if self.incomplete.load(Ordering::SeqCst) {
            GithubPullRequestListing::Incomplete(pulls)
        } else {
            GithubPullRequestListing::Complete(pulls)
        })
    }
    fn read(
        &self,
        target: &GithubPullRequestTarget,
    ) -> Result<GithubPullRequestObservation, GithubPrValidationError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.missing.lock().unwrap().contains(&target.number) {
            return Err(GithubPrValidationError::retryable("down"));
        }
        self.pulls
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.pull_request.number == target.number)
            .cloned()
            .ok_or_else(|| GithubPrValidationError::retryable("not found"))
    }
    fn merge(
        &self,
        _: &GithubPullRequestMergeRequest,
    ) -> Result<GithubPullRequestMergeOutcome, GithubPrValidationError> {
        panic!("C2 must never merge")
    }
}
struct Fixture {
    store: Arc<Store>,
    dots: Arc<Dots>,
    github: Arc<Github>,
    now: Arc<AtomicI64>,
    account: Arc<Mutex<String>>,
}
impl Fixture {
    fn new() -> Self {
        Self::configured(false, false)
    }

    fn configured(omit: bool, invalid: bool) -> Self {
        let sample: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../../../tests/fixtures/akra_work_contract_v1.json"
        ))
        .unwrap();
        let mut work: Work = serde_json::from_value(
            sample["methods"]["read"]["results"]["feature"]["works"][0]["work"].clone(),
        )
        .unwrap();
        work.id = "work".into();
        work.project = REPO.into();
        work.version = 0;
        work.decisions.clear();
        work.chunks.truncate(1);
        work.chunks[0].id = "chunk".into();
        work.chunks[0].state = ChunkState::Waiting;
        work.chunks[0].attempt_id = None;
        work.chunks[0].pull = None;
        work.chunks[0].keeps.clear();
        let f = Self {
            store: Arc::new(Store {
                data: Mutex::new(Data {
                    work,
                    attempts: vec![],
                    receipts: vec![],
                }),
                stale: AtomicBool::new(false),
                all_reads: AtomicUsize::new(0),
                edit_after_receipt: AtomicBool::new(false),
                edit_after_reservation: AtomicBool::new(false),
                crash_after_receipt: AtomicBool::new(false),
                crash_after_reservation: AtomicBool::new(false),
                fail_works: AtomicBool::new(false),
                fail_work_reads: AtomicUsize::new(0),
                fail_nudge_reservations: AtomicUsize::new(0),
                fail_receipt_saves: AtomicUsize::new(0),
                works_reads: AtomicUsize::new(0),
            }),
            dots: Arc::new(Dots::default()),
            github: Arc::new(Github::default()),
            now: Arc::new(AtomicI64::new(START)),
            account: Arc::new(Mutex::new("account".into())),
        };
        f.dots.clock.store(START, Ordering::SeqCst);
        f.dots.omit_send_time.store(omit, Ordering::SeqCst);
        f.dots.invalid_room_time.store(invalid, Ordering::SeqCst);
        f.thrower().throw("work", "chunk", "attempt").unwrap();
        f.advance(5 * 60_000);
        f
    }
    fn thrower(&self) -> Arc<DotThrowService> {
        let now = self.now.clone();
        let account = self.account.clone();
        Arc::new(DotThrowService::new(
            self.store.clone(),
            Arc::new(Settings),
            self.dots.clone(),
            Box::new(move || Some(account.lock().unwrap().clone())),
            Box::new(move || now.load(Ordering::SeqCst)),
        ))
    }
    fn service(&self) -> LookService {
        let now = self.now.clone();
        let account = self.account.clone();
        LookService::new(
            self.store.clone(),
            self.dots.clone(),
            {
                let github = self.github.clone();
                Box::new(move |_| Ok(github.clone()))
            },
            self.thrower(),
            Box::new(move || Some(account.lock().unwrap().clone())),
            Box::new(move || now.load(Ordering::SeqCst)),
        )
    }
    fn advance(&self, millis: i64) {
        self.now.store(START + millis, Ordering::SeqCst);
        self.dots.clock.store(START + millis, Ordering::SeqCst);
    }
    /// Like the host: a due deadline comes first, then a person's look.
    fn look(&self) -> Receipt {
        let now = self.now.load(Ordering::SeqCst);
        let due = next_deadline(&self.attempt(), now) == Some(now);
        if !due {
            return self.wake(LookWake::Person);
        }
        let look = || {
            self.service()
                .look("work", "attempt", REPO, LookWake::Deadline)
        };
        // The host looks again while the result is unknown.
        (0..MAX_UNREAD_LOOKS)
            .find_map(|_| look().ok())
            .unwrap_or_else(|| look().unwrap())
            .unwrap()
    }
    fn wake(&self, wake: LookWake) -> Receipt {
        self.service()
            .look("work", "attempt", REPO, wake)
            .unwrap()
            .unwrap()
    }
    fn attempt(&self) -> Attempt {
        self.store.data.lock().unwrap().attempts[0].clone()
    }
    /// A pull request of this repository on the branch that this throw asked for.
    fn own_pull(&self, number: u64) {
        self.pull(number, GithubRequiredCheckStatus::Passed);
        self.edit(number, |pull| pull.head_branch = work_branch("attempt"));
    }
    fn edit(&self, number: u64, edit: impl Fn(&mut GithubPullRequest)) {
        let mut pulls = self.github.pulls.lock().unwrap();
        let mut found = pulls.iter_mut().map(|pull| &mut pull.pull_request);
        edit(found.find(|pull| pull.number == number).unwrap());
    }
    fn pull(&self, number: u64, status: GithubRequiredCheckStatus) {
        self.github
            .pulls
            .lock()
            .unwrap()
            .push(GithubPullRequestObservation {
                pull_request: GithubPullRequest {
                    repository_id: "repo-sample-1".into(),
                    number,
                    url: format!("https://github.com/{REPO}/pull/{number}"),
                    base_branch: "dev".into(),
                    head_repository_id: Some("repo-sample-1".into()),
                    head_branch: format!("work/{number}"),
                    head_sha: GithubCommitSha::new("a".repeat(40)),
                    opened_at: DateTime::from_timestamp_millis(START + 60_000).unwrap(),
                },
                base_sha: Some(GithubCommitSha::new("c".repeat(40))),
                test_merge: None,
                draft: Some(false),
                body: None,
                mergeable_state: "clean".into(),
                can_push: Some(true),
                state: GithubPrMergeState::Open,
                merge_sha: None,
                changed_files: Ok(vec![GithubChangedFile {
                    path: "src/a.rs".into(),
                    previous_path: None,
                    patch: Some("@@ -1 +1 @@\n-old\n+new".into()),
                }]),
                required_checks: Ok(GithubRequiredChecks {
                    sha: GithubCommitSha::new("a".repeat(40)),
                    checks: vec![GithubRequiredCheck {
                        name: "CI".into(),
                        status,
                    }],
                }),
            });
    }
}
fn timestamp(at: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(at)
        .unwrap()
        .to_rfc3339()
}

#[test]
fn five_observations_have_distinct_receipts_and_only_reply_provenance_links() {
    use GithubRequiredCheckStatus as Check;
    for expected in [
        ReceiptResult::Done,
        ReceiptResult::Fix,
        ReceiptResult::NoPull,
        ReceiptResult::Unlinked,
        ReceiptResult::Quiet,
    ] {
        let f = Fixture::new();
        if matches!(
            expected,
            ReceiptResult::Done | ReceiptResult::Fix | ReceiptResult::Unlinked
        ) {
            f.pull(
                42,
                if expected == ReceiptResult::Fix {
                    Check::Failed
                } else {
                    Check::Passed
                },
            );
        }
        if matches!(expected, ReceiptResult::Done | ReceiptResult::Fix) {
            f.dots.reply("#42 입니다", Some("m-0"));
        } else if expected == ReceiptResult::NoPull {
            f.dots.reply("끝났습니다", Some("m-0"));
        }
        let result = f.look();
        assert_eq!(result.result, expected);
        assert_eq!(
            f.attempt().linked.is_some(),
            matches!(expected, ReceiptResult::Done | ReceiptResult::Fix)
        );
        assert_eq!(
            f.dots.sends.load(Ordering::SeqCst),
            // At 5 minutes a dot that spoke is still at work.
            match expected {
                ReceiptResult::Unlinked | ReceiptResult::Quiet => 2,
                _ => 1,
            }
        );
        if expected == ReceiptResult::Done {
            assert_eq!(result.line, "PR #42, CI 통과");
        }
        assert!(f.store.all_reads.load(Ordering::SeqCst) > 0);
    }
}

#[test]
fn restart_consumes_all_elapsed_deadlines_once_and_reconstructs_next_wake() {
    let f = Fixture::new();
    assert_eq!(next_deadline(&f.attempt(), START), Some(START + 5 * 60_000));
    f.advance(46 * 60_000);
    assert!(
        f.service()
            .look("work", "attempt", REPO, LookWake::Deadline)
            .unwrap()
            .is_some()
    );
    let reads = f.dots.reads.load(Ordering::SeqCst);
    assert!(
        f.service()
            .look("work", "attempt", REPO, LookWake::Deadline)
            .unwrap()
            .is_none()
    );
    assert_eq!(f.dots.reads.load(Ordering::SeqCst), reads);
    assert_eq!(f.store.data.lock().unwrap().receipts.len(), 1);
    assert_eq!(next_deadline(&f.attempt(), START + 50 * 60_000), None);
}

#[test]
fn quiet_nudge_is_once_across_events_restart_and_response_loss() {
    let f = Fixture::new();
    f.dots.lose_response.store(true, Ordering::SeqCst);
    f.look();
    f.advance(16 * 60_000);
    f.look();
    f.advance(46 * 60_000);
    f.look();
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
    assert_eq!(f.attempt().throw.unwrap().messages.len(), 2);
}

#[test]
fn a_dot_that_works_after_its_turn_is_asked_once_and_only_at_the_second_deadline() {
    for missed in [false, true] {
        let f = Fixture::new();
        f.advance(10_000);
        f.dots
            .reply("별도 서브에이전트에 맡기겠습니다", Some("m-0"));
        // The room is shared: turns end many times, also for other work. A person looks too.
        for turn in 0..10 {
            f.advance(10_000 + turn * 20_000);
            f.wake(LookWake::Completed(START + turn));
            f.wake(LookWake::Idle);
            f.wake(LookWake::Person);
        }
        let sends = || f.dots.sends.load(Ordering::SeqCst);
        let receipts = || f.store.data.lock().unwrap().receipts.clone();
        assert_eq!(sends(), 1);
        assert!(f.attempt().observation.unwrap().pending_nudge.is_none());
        assert_eq!(receipts().len(), 1);
        assert_eq!(receipts()[0].result, ReceiptResult::NoPull);

        if !missed {
            f.advance(5 * 60_000);
            f.wake(LookWake::Deadline);
            assert_eq!(f.attempt().observation.unwrap().deadlines_seen, 1);
            assert_eq!(sends(), 1);
        }
        // An event right at the deadline neither asks nor uses up the deadline.
        f.advance(if missed { 46 } else { 15 } * 60_000);
        f.wake(LookWake::Idle);
        assert_eq!(sends(), 1);
        f.wake(LookWake::Deadline);
        assert_eq!(sends(), 2);
        f.wake(LookWake::Idle);
        f.advance(46 * 60_000);
        f.look();
        assert_eq!(f.attempt().observation.unwrap().deadlines_seen, 3);
        assert_eq!(sends(), 2);
        assert_eq!(receipts().len(), 1);
    }
}

#[test]
fn a_silent_dot_is_asked_at_the_first_deadline_when_another_pull_is_there() {
    let f = Fixture::new();
    f.advance(2 * 60_000);
    f.pull(42, GithubRequiredCheckStatus::Passed);
    assert_eq!(f.wake(LookWake::Idle).result, ReceiptResult::Unlinked);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    f.advance(5 * 60_000);
    assert_eq!(f.look().result, ReceiptResult::Unlinked);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
    assert_eq!(f.store.data.lock().unwrap().receipts.len(), 1);
}

#[test]
fn nudge_reply_is_evidence_but_unthreaded_claims_and_other_throw_replies_are_not() {
    let f = Fixture::new();
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", None);
    f.advance(15 * 60_000);
    assert_eq!(f.look().result, ReceiptResult::Unlinked);
    let nudge = f.attempt().throw.unwrap().messages[1]
        .sent
        .clone()
        .unwrap()
        .message_id;
    f.dots.reply("#42", Some("unrelated-message"));
    assert_eq!(f.look().result, ReceiptResult::Unlinked);
    f.dots.reply("#42", Some(&nudge));
    assert_eq!(f.look().result, ReceiptResult::Done);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
}

#[test]
fn other_work_even_closed_assignment_blocks_link() {
    let f = Fixture::new();
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", Some("m-0"));
    let mut other = f.attempt();
    other.id = "other".into();
    other.work_id = "other-work".into();
    other.state = AttemptState::Moved;
    other.linked = Some(LinkedPull {
        pull: facts::pull(&f.github.pulls.lock().unwrap()[0]).pull,
        linked_by: LinkedBy::Person,
    });
    f.store.data.lock().unwrap().attempts.push(other);
    assert_ne!(f.look().result, ReceiptResult::Done);
    assert!(f.attempt().linked.is_none());
}

#[test]
fn incomplete_reads_are_unknown_not_quiet_or_permission_to_nudge() {
    for broken in 0..5 {
        let f = Fixture::new();
        match broken {
            0 => {
                f.dots.down.store(true, Ordering::SeqCst);
            }
            1 => {
                f.github.down.store(true, Ordering::SeqCst);
            }
            2 => {
                f.github.incomplete.store(true, Ordering::SeqCst);
            }
            3 => {
                f.dots.multi_member.store(true, Ordering::SeqCst);
            }
            _ => {
                f.dots.looping.store(true, Ordering::SeqCst);
            }
        }
        assert_eq!(f.look().result, ReceiptResult::Uncertain, "{broken}");
        assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn changed_account_and_stale_write_cannot_link_or_nudge() {
    let f = Fixture::new();
    *f.account.lock().unwrap() = "other-account".into();
    assert_eq!(f.look().result, ReceiptResult::Uncertain);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    *f.account.lock().unwrap() = "account".into();
    f.store.stale.store(true, Ordering::SeqCst);
    assert!(
        f.service()
            .look("work", "attempt", REPO, LookWake::Person)
            .is_err()
    );
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
}

#[test]
fn pending_checks_and_unproven_test_merge_are_never_done() {
    let f = Fixture::new();
    f.pull(42, GithubRequiredCheckStatus::Pending);
    f.dots.reply("#42", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Pending);
    f.github.pulls.lock().unwrap()[0]
        .required_checks
        .as_mut()
        .unwrap()
        .sha = GithubCommitSha::new("b".repeat(40));
    assert_eq!(f.look().result, ReceiptResult::Uncertain);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
}

#[test]
fn a_saved_reply_survives_github_failure_and_the_cursor_advances_without_losing_it() {
    let f = Fixture::new();
    f.dots.reply("#42", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Uncertain);
    f.pull(42, GithubRequiredCheckStatus::Passed);
    assert_eq!(f.look().result, ReceiptResult::Done);
    assert_eq!(
        f.attempt().observation.unwrap().after_message.as_deref(),
        Some("m-1")
    );
}

#[test]
fn ambiguous_two_proven_pulls_never_choose_one_arbitrarily() {
    let f = Fixture::new();
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.pull(43, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42 #43", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Unlinked);
    assert!(f.attempt().linked.is_none());
}

#[path = "branch_tests.rs"]
mod branch;
#[path = "edge_tests.rs"]
mod edges;
#[path = "unread_tests.rs"]
mod unread;

#[path = "review_tests.rs"]
mod review_regressions;
