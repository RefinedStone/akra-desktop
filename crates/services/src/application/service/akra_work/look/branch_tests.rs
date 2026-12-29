use super::*;

fn linked(f: &Fixture) -> Option<(u64, LinkedBy)> {
    let linked = f.attempt().linked?;
    Some((linked.pull.number, linked.linked_by))
}

#[test]
fn a_pull_on_the_asked_branch_links_without_a_threaded_reply() {
    let f = Fixture::new();
    let asked = work_branch("attempt");
    assert!(f.dots.messages.lock().unwrap()[0].text.contains(&asked));
    // Another person's PR and the PR of another throw are candidates too.
    f.pull(41, GithubRequiredCheckStatus::Passed);
    f.own_pull(42);
    f.pull(43, GithubRequiredCheckStatus::Passed);
    f.edit(43, |pull| pull.head_branch = work_branch("other"));
    let address =
        format!("[#42](https://github.com/{REPO}/pull/42) 올렸습니다. #41, #43 도 있습니다.");
    f.dots.reply(&address, None);

    let receipt = f.wake(LookWake::Idle);
    assert_eq!(receipt.result, ReceiptResult::Done);
    assert_eq!(receipt.line, "PR #42, CI 통과");
    assert_eq!(linked(&f), Some((42, LinkedBy::Branch)));
    assert_eq!(f.attempt().candidates.len(), 3);
    let chunk = f.store.data.lock().unwrap().work.chunks[0].clone();
    assert_eq!(chunk.pull.unwrap().number, 42);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
}

/// The order of the first real throw (#4448).
#[test]
fn a_pull_of_another_person_does_not_use_up_the_question_while_the_dot_works() {
    for delivers in [true, false] {
        let f = Fixture::new();
        f.advance(10_000);
        f.dots.reply("별도 서브에이전트에 맡기겠습니다", None);
        f.wake(LookWake::Idle);
        f.advance(4 * 60_000 + 31_000);
        f.pull(41, GithubRequiredCheckStatus::Passed);
        f.advance(5 * 60_000);
        assert_eq!(f.wake(LookWake::Deadline).result, ReceiptResult::Unlinked);
        assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
        assert!(f.attempt().observation.unwrap().pending_nudge.is_none());

        if delivers {
            f.advance(6 * 60_000 + 55_000);
            f.own_pull(42);
            assert_eq!(f.wake(LookWake::Idle).result, ReceiptResult::Done);
            assert_eq!(linked(&f), Some((42, LinkedBy::Branch)));
            assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
            continue;
        }
        for minutes in [15, 45] {
            f.advance(minutes * 60_000);
            assert_eq!(f.wake(LookWake::Deadline).result, ReceiptResult::Unlinked);
            assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2, "{minutes}");
        }
    }
}

#[test]
fn the_same_name_does_not_replace_any_other_condition() {
    for kind in 0..5 {
        let f = Fixture::new();
        f.own_pull(42);
        match kind {
            0 => f.edit(42, |pull| pull.head_repository_id = Some("fork".into())),
            1 => f.edit(42, |pull| pull.head_repository_id = None),
            2 => f.edit(42, |pull| pull.base_branch = "main".into()),
            3 => f.edit(42, |pull| {
                pull.opened_at = DateTime::from_timestamp_millis(START - 1).unwrap()
            }),
            _ => {
                let mut other = f.attempt();
                other.id = "other".into();
                other.linked = Some(LinkedPull {
                    pull: facts::pull(&f.github.pulls.lock().unwrap()[0]).pull,
                    linked_by: LinkedBy::Reply,
                });
                f.store.data.lock().unwrap().attempts.push(other);
            }
        }
        assert_ne!(f.look().result, ReceiptResult::Done, "{kind}");
        assert_eq!(linked(&f), None, "{kind}");
    }
}

#[test]
fn a_fork_with_the_same_name_does_not_hide_the_own_pull() {
    let f = Fixture::new();
    f.own_pull(42);
    f.own_pull(43);
    f.edit(43, |pull| pull.head_repository_id = Some("fork".into()));
    f.look();
    assert_eq!(linked(&f), Some((42, LinkedBy::Branch)));
}

#[test]
fn two_pulls_of_the_asked_branch_link_none_even_when_one_is_closed() {
    for state in [GithubPrMergeState::Open, GithubPrMergeState::Closed] {
        let f = Fixture::new();
        f.own_pull(42);
        f.own_pull(43);
        f.github.pulls.lock().unwrap()[0].state = state;
        assert_eq!(f.look().result, ReceiptResult::Unlinked);
        assert_eq!(linked(&f), None);
        let asked = f.dots.messages.lock().unwrap().last().unwrap().text.clone();
        assert!(asked.contains(&work_branch("attempt")), "{asked}");
        assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
    }
    // A second one after the link makes the result unknown. The link itself stays for a person.
    let f = Fixture::new();
    f.own_pull(42);
    f.look();
    f.own_pull(43);
    assert_eq!(f.wake(LookWake::Person).result, ReceiptResult::Uncertain);
    assert_eq!(linked(&f), Some((42, LinkedBy::Branch)));
}

#[test]
fn an_unfinished_reading_neither_links_a_branch_nor_takes_the_link_back() {
    let f = Fixture::new();
    f.own_pull(42);
    f.github.incomplete.store(true, Ordering::SeqCst);
    assert_eq!(f.look().result, ReceiptResult::Uncertain);
    assert_eq!(linked(&f), None);
    f.github.incomplete.store(false, Ordering::SeqCst);
    f.github.missing.lock().unwrap().insert(42);
    assert_eq!(f.look().result, ReceiptResult::Uncertain);
    assert_eq!(linked(&f), None);
    f.github.missing.lock().unwrap().clear();
    assert_eq!(f.look().result, ReceiptResult::Done);
    f.github.incomplete.store(true, Ordering::SeqCst);
    assert_eq!(f.look().result, ReceiptResult::Done);
    assert_eq!(linked(&f), Some((42, LinkedBy::Branch)));
}

#[test]
fn an_attempt_thrown_before_the_rule_keeps_only_a_candidate() {
    let f = Fixture::new();
    f.own_pull(42);
    let forget = |data: &mut Data| {
        data.attempts[0].throw.as_mut().unwrap().messages[0].text = "할 일".into();
    };
    forget(&mut f.store.data.lock().unwrap());
    f.dots.reply("#42", None);
    assert_eq!(f.look().result, ReceiptResult::Unlinked);
    assert_eq!(linked(&f), None);
    assert_eq!(f.attempt().candidates.len(), 1);
    let asked = f.dots.messages.lock().unwrap().last().unwrap().text.clone();
    assert!(asked.contains("#42 가 이 일의 PR 인가요?"), "{asked}");
    assert!(!asked.contains(&work_branch("attempt")), "{asked}");
}

#[test]
fn a_branch_and_a_reply_that_name_different_pulls_never_choose_one() {
    let f = Fixture::new();
    f.own_pull(42);
    f.pull(43, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#43", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Unlinked);
    assert_eq!(linked(&f), None);

    // After the link the result becomes unknown, and the link does not move to #43.
    let f = Fixture::new();
    f.own_pull(42);
    f.look();
    f.pull(43, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#43", Some("m-0"));
    assert_eq!(f.wake(LookWake::Person).result, ReceiptResult::Uncertain);
    assert_eq!(linked(&f), Some((42, LinkedBy::Branch)));
}
