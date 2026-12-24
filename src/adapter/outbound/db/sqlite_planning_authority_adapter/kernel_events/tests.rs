use crate::adapter::outbound::db::sqlite_planning_authority_adapter::*;
use crate::application::port::outbound::kernel_event_log_port::KernelEventLogPort;
use crate::domain::kernel_event::{KernelEvent, RecordedKernelEvent};

struct Workspace(std::path::PathBuf);

impl Workspace {
    fn new(label: &str) -> Self {
        let path = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-evidence-kernel-events-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn name(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn record(sequence: i64, event: KernelEvent) -> RecordedKernelEvent {
    RecordedKernelEvent {
        sequence,
        recorded_at: "2026-11-23T00:00:00Z".into(),
        event,
    }
}

#[test]
fn attention_reopens_terminal_receipts_and_clears_only_the_retried_thread() {
    use crate::adapter::inbound::kernel_protocol::AttentionCause;
    use crate::composition::attention::stored_items;
    use crate::domain::kernel_event::TurnEndOutcome;
    let directory = Workspace::new("attention-retry");
    let workspace = directory.name();
    let store = SqlitePlanningAuthorityAdapter::new();
    let ended = |id: &str, outcome| KernelEvent::TurnEnded {
        thread_id: id.to_owned(),
        turn_id: format!("{id}-turn"),
        op_id: None,
        outcome: Some(outcome),
    };
    store
        .append_kernel_events(
            &workspace,
            &[
                record(1, ended("a", TurnEndOutcome::Failed)),
                record(2, ended("b", TurnEndOutcome::Interrupted)),
                record(3, ended("c", TurnEndOutcome::Completed)),
                record(4, ended("d", TurnEndOutcome::Lost)),
            ],
        )
        .unwrap();
    let before = stored_items(&workspace, vec![]).unwrap();
    assert_eq!(
        before.iter().map(|item| item.cause).collect::<Vec<_>>(),
        [
            AttentionCause::TurnFailed,
            AttentionCause::TurnInterrupted,
            AttentionCause::TurnLost
        ]
    );
    let live_retry = record(
        5,
        KernelEvent::TurnStarted {
            thread_id: "a".into(),
            turn_id: "retry".into(),
            op_id: None,
        },
    );
    let live_failure = record(6, ended("e", TurnEndOutcome::Failed));
    let pending = stored_items(&workspace, vec![live_retry.clone(), live_failure]).unwrap();
    assert_eq!(
        pending
            .iter()
            .map(|item| item.subject.id.as_str())
            .collect::<Vec<_>>(),
        ["b", "d", "e"]
    );
    store
        .append_kernel_events(
            &workspace,
            &[record(
                5,
                KernelEvent::TurnStarted {
                    thread_id: "a".into(),
                    turn_id: "retry".into(),
                    op_id: None,
                },
            )],
        )
        .unwrap();
    assert_eq!(
        stored_items(
            &workspace,
            vec![record(1, ended("a", TurnEndOutcome::Failed)), live_retry]
        )
        .unwrap(),
        before[1..]
    );
}

#[test]
fn attention_merges_live_turns_when_an_unrelated_event_is_stored_first() {
    use crate::composition::attention::stored_items;
    use crate::domain::kernel_event::TurnEndOutcome;

    let directory = Workspace::new("attention-journal-gap");
    let workspace = directory.name();
    let store = SqlitePlanningAuthorityAdapter::new();
    let ended = |id: &str| KernelEvent::TurnEnded {
        thread_id: id.to_owned(),
        turn_id: format!("{id}-turn"),
        op_id: None,
        outcome: Some(TurnEndOutcome::Failed),
    };
    store
        .append_kernel_events(
            &workspace,
            &[
                record(1, ended("a")),
                record(2, ended("b")),
                record(
                    9,
                    crate::domain::kernel_event::sample_issue_binding_pause_event(),
                ),
            ],
        )
        .unwrap();
    let live_retry = record(
        5,
        KernelEvent::TurnStarted {
            thread_id: "a".into(),
            turn_id: "retry".into(),
            op_id: None,
        },
    );
    let live_failure = record(6, ended("c"));
    let pending = stored_items(&workspace, vec![live_retry.clone(), live_failure.clone()]).unwrap();
    assert_eq!(
        pending
            .iter()
            .map(|item| item.subject.id.as_str())
            .collect::<Vec<_>>(),
        ["b", "c"],
        "an unrelated stored sequence cannot acknowledge a pending retry or failure"
    );
    store
        .append_kernel_events(&workspace, &[live_retry, live_failure])
        .unwrap();
    assert_eq!(
        stored_items(&workspace, vec![]).unwrap(),
        pending,
        "recorder catch-up must not change the already published attention state"
    );
}

#[test]
fn attention_merges_by_thread_without_reviving_an_older_live_failure() {
    use crate::composition::attention::stored_items;
    use crate::domain::kernel_event::TurnEndOutcome;

    let directory = Workspace::new("attention-stored-retry-gap");
    let workspace = directory.name();
    let store = SqlitePlanningAuthorityAdapter::new();
    let ended = |id: &str| KernelEvent::TurnEnded {
        thread_id: id.to_owned(),
        turn_id: format!("{id}-turn"),
        op_id: None,
        outcome: Some(TurnEndOutcome::Failed),
    };
    store
        .append_kernel_events(
            &workspace,
            &[
                record(1, ended("a")),
                record(
                    7,
                    KernelEvent::TurnStarted {
                        thread_id: "a".into(),
                        turn_id: "newer-retry".into(),
                        op_id: None,
                    },
                ),
                record(8, ended("c")),
                record(
                    10,
                    crate::domain::kernel_event::sample_issue_binding_pause_event(),
                ),
            ],
        )
        .unwrap();
    let items = stored_items(
        &workspace,
        vec![record(9, ended("b")), record(5, ended("a"))],
    )
    .unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item.subject.id.as_str())
            .collect::<Vec<_>>(),
        ["c", "b"],
        "the stored retry suppresses only its thread, not another pending failure"
    );
}
