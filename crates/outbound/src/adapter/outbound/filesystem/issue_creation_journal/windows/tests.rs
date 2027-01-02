use super::test_support::*;
use super::*;
use crate::application::port::outbound::issue_creation_journal_port::IssueCreationJournalPort;
use crate::application::port::outbound::issue_creation_provenance_port::IssueCreationProvenancePort;
use crate::domain::issue_creation::IssueCreationIntentState;
use crate::domain::issue_work::IssueFieldHash;
use std::process::{Command, Stdio};

#[test]
fn absent_provenance_is_read_only_and_sent_is_visible_under_reservation() {
    let fixture = Fixture::new();
    let adapter = fixture.adapter();
    assert!(
        adapter
            .read_records(&fixture.workspace())
            .unwrap()
            .is_empty()
    );
    let empty = adapter.load(&fixture.source()).unwrap();
    assert!(!empty.unresolved && empty.created_issue_ids.is_empty());
    assert!(!fixture.runtime().join(JOURNAL_NAME).exists());
    let mut tx = adapter.begin(&fixture.workspace()).unwrap();
    let sent = fixture.sent();
    tx.save(&sent).unwrap();
    assert_eq!(
        adapter.read_records(&fixture.workspace()).unwrap(),
        vec![sent.clone()]
    );
    assert!(adapter.load(&fixture.source()).unwrap().unresolved);
    assert!(Transaction::open(fixture.runtime(), fixture.workspace(), Duration::ZERO).is_err());
    drop(tx);
    assert_eq!(
        fixture
            .adapter()
            .begin(&fixture.workspace())
            .unwrap()
            .records()
            .unwrap(),
        vec![sent]
    );
}

#[test]
fn an_acknowledged_attempt_does_not_hold_other_issues() {
    let fixture = Fixture::new();
    let adapter = fixture.adapter();
    let mut tx = adapter.begin(&fixture.workspace()).unwrap();
    let mut lost = fixture.sent();
    lost.state = IssueCreationIntentState::NeedsConfirmation;
    tx.save(&lost).unwrap();
    assert!(adapter.load(&fixture.source()).unwrap().unresolved);
    let mut next = lost.clone();
    next.intent_id = "next-intent".into();
    next.predecessor_intent_id = Some(lost.intent_id.clone());
    next.state = IssueCreationIntentState::Prepared;
    next.approved = None;
    tx.save(&next).unwrap();
    assert!(!adapter.load(&fixture.source()).unwrap().unresolved);
}

#[test]
fn corrupt_payload_schema_legacy_and_hardlink_fail_closed() {
    for sql in [
        "UPDATE issue_creation_journal SET payload = X'FF'",
        "DELETE FROM issue_creation_journal",
        "UPDATE issue_creation_journal SET payload = zeroblob(8388609)",
        "PRAGMA user_version = 2",
        "CREATE TABLE unexpected (v TEXT)",
    ] {
        let fixture = Fixture::new();
        let adapter = fixture.adapter();
        adapter
            .begin(&fixture.workspace())
            .unwrap()
            .save(&fixture.sent())
            .unwrap();
        Connection::open(fixture.runtime().join(JOURNAL_NAME))
            .unwrap()
            .execute_batch(sql)
            .unwrap();
        assert!(adapter.load(&fixture.source()).is_err(), "{sql}");
        assert!(adapter.begin(&fixture.workspace()).is_err(), "{sql}");
    }
    let fixture = Fixture::new();
    let path = fixture.runtime().join("issue-create-intents.jsonl");
    fs::write(&path, b"retain legacy").unwrap();
    assert!(fixture.adapter().load(&fixture.source()).is_err());
    assert!(fixture.adapter().begin(&fixture.workspace()).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"retain legacy");
    fs::remove_file(path).unwrap();
    fixture
        .adapter()
        .begin(&fixture.workspace())
        .unwrap()
        .save(&fixture.sent())
        .unwrap();
    let alias = fixture.runtime().join("alias.db");
    fs::hard_link(fixture.runtime().join(JOURNAL_NAME), &alias).unwrap();
    assert!(fixture.adapter().load(&fixture.source()).is_err());
    assert!(fixture.adapter().begin(&fixture.workspace()).is_err());
}

#[test]
fn changed_approval_cannot_replace_durable_intent() {
    let fixture = Fixture::new();
    let adapter = fixture.adapter();
    let mut tx = adapter.begin(&fixture.workspace()).unwrap();
    let sent = fixture.sent();
    tx.save(&sent).unwrap();
    let mut changed = sent.clone();
    let approved = changed.approved.as_mut().unwrap();
    approved.shared_copy.title = "different".into();
    approved.approval.shared_copy_hash =
        IssueFieldHash::of_fields(&approved.shared_copy.title, &approved.shared_copy.body);
    assert!(tx.save(&changed).is_err());
    assert_eq!(tx.records().unwrap(), vec![sent]);
}

const CHILD_ROOT: &str = "AKRA_TEST_CREATE_JOURNAL_CHILD_ROOT";
#[test]
#[ignore = "child process fixture"]
fn child_holds_sent_creation_lease() {
    let root = std::env::var_os(CHILD_ROOT).expect("fixture root");
    let fixture = std::mem::ManuallyDrop::new(Fixture(PathBuf::from(root)));
    let adapter = fixture.adapter();
    let mut tx = adapter.begin(&fixture.workspace()).unwrap();
    tx.save(&fixture.sent()).unwrap();
    fs::write(fixture.0.join("ready"), b"sent").unwrap();
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[test]
fn forced_process_exit_releases_lease_but_preserves_sent() {
    let fixture = Fixture::new();
    let mut child=Command::new(std::env::current_exe().unwrap())
        .args(["--ignored","--exact","adapter::outbound::filesystem::issue_creation_journal::windows::tests::child_holds_sent_creation_lease"])
        .env(CHILD_ROOT,&fixture.0).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let start = Instant::now();
    while !fixture.0.join("ready").exists() && start.elapsed() < Duration::from_secs(20) {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let ready = fixture.0.join("ready").exists();
    let held =
        ready && Transaction::open(fixture.runtime(), fixture.workspace(), Duration::ZERO).is_err();
    let _ = child.kill();
    child.wait().unwrap();
    assert!(ready && held);
    assert!(
        fixture
            .adapter()
            .load(&fixture.source())
            .unwrap()
            .unresolved
    );
    assert_eq!(
        fixture
            .adapter()
            .begin(&fixture.workspace())
            .unwrap()
            .records()
            .unwrap(),
        vec![fixture.sent()]
    );
}
