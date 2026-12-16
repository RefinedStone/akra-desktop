//! Contract only. The scenario names are shared with policy tests, not policy decisions.
use super::*;

fn contract() -> Value {
    serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/goal_contract_v1.json"
    ))
    .unwrap()
}

#[test]
fn list_matches_the_desktop_fixture_without_turns_or_writes() {
    let journal = Journal::default();
    let host = service(&journal);
    let mut driver = Driver::default();
    let mut book = Book::default();
    for key in ["B", "A"] {
        let mut room = driver.room(&format!("conversation-{key}")).unwrap();
        room.backend = "chatgpt-poc".into();
        room.host = format!("device-{key}");
        let mut goal = Goal::create(format!("other-{key}"), "같은 제목".into(), room, 1000);
        goal.backend_id = Some("test".into());
        goal.project = Some(ProjectLink {
            id: "sample".into(),
            after: vec![],
        });
        goal.phase = Phase::Review;
        goal.reason = "계획 확인".into();
        goal.tasks.push(Task {
            id: "T1".into(),
            title: "합성 계획".into(),
            scope: "대상 파일".into(),
            deliverables: vec!["변경 내역".into()],
            acceptance_criteria: vec!["직접 확인".into()],
            ..Task::default()
        });
        book.goals.push(goal);
    }
    journal.save(&mut book).unwrap();
    let list = host
        .control(&mut driver, &json!({"action":"list"}), 2000)
        .unwrap();
    assert_eq!(list, contract()["snapshot"]);
    assert_eq!(book, journal.load().unwrap());
    assert!(driver.sends.is_empty());
}

#[test]
fn projection_does_not_copy_journal_or_infer_execution_from_a_reconnect() {
    let driver = Driver::default();
    for key in contract()["scenarios"].as_array().unwrap() {
        let mut room = driver.room("thread").unwrap();
        let mut goal = Goal::create("example".into(), "goal".into(), room.clone(), 100);
        goal.initial_options = Some((false, false));
        goal.guidance = Some("internal-guidance".into());
        goal.terminal_evidence_key = Some("internal-evidence".into());
        goal.artifact_baseline = Some("internal-artifact".into());
        goal.last = Some("internal-last".into());
        goal.continuations.push(Continuation {
            task_id: "T1".into(),
            sequence: Some(77),
            remaining: Some("internal-continuation".into()),
            intent_at: 90,
            send_started_at: None,
            received_at: None,
            response_started_at: None,
            verified_progress_at: None,
            verification: None,
        });
        match key.as_str().unwrap() {
            "normal" => {}
            "deliveryUnknown" => {
                goal.phase = Phase::Uncertain;
                goal.active = Some("internal-active".into());
                goal.recovery = Some(RecoveryStatus {
                    state: RecoveryState::DeliveryUnknown,
                    next_action: RecoveryAction::Observe,
                    page_observed_at: None,
                    marker_observed_at: None,
                    tunnel_observed_at: None,
                    next_check_at: None,
                    can_stop: false,
                });
            }
            "stopped" => goal.phase = Phase::Stopped,
            "invalidScope" => {
                room.cwd = "other".into();
                assert!(!verify::bind_result(&mut goal, &room));
                continue;
            }
            "reconnected" => {
                goal.phase = Phase::Uncertain;
                goal.record_event(EventKind::Reconnected, "다시 연결", 110);
            }
            other => panic!("uncovered scenario {other}"),
        }
        let book = Book {
            goals: vec![goal],
            ..Book::default()
        };
        let journal = json!(book);
        let view = GoalService::snapshot(&book);
        assert!(view.get("projects").is_none() && view.get("replayed").is_none());
        assert!(!view.to_string().contains("internal-"));
        let item = &view["goals"][0];
        for field in [
            "active",
            "last",
            "scope",
            "target",
            "execution",
            "verifiedSteps",
            "deferred",
            "initialOptions",
            "guidance",
            "advice",
            "artifactBaseline",
            "sendRecorded",
            "receiptRecorded",
            "responseRecorded",
            "terminalEvidenceKey",
        ] {
            assert!(item.get(field).is_none(), "{field}");
        }
        let attempt = &item["continuations"][0];
        assert_eq!(attempt["intentAt"], 90);
        assert!(attempt.get("remaining").is_none() && attempt.get("sequence").is_none());
        assert_eq!(journal["goals"][0]["continuations"][0]["sequence"], 77);
        assert_eq!(item["phase"], journal["goals"][0]["phase"]);
        assert_eq!(item["canRetryNotSent"], false);
        assert_eq!(item["hasActive"], key == "deliveryUnknown");
        assert!(item.get("manualConversationUrl").is_none());
        if key == "deliveryUnknown" {
            assert_eq!(item["turnBlock"]["reason"], "deliveryUnknown");
        }
    }
}

#[test]
fn capacity_keeps_zero_revision_and_unknown_readings_not_extra_host_fields() {
    let known = json!({"reason":"stale","token":"synthetic","revision":0,"used":null,"external":null,"own":false});
    let mut incoming = known.clone();
    incoming["privateDiagnostic"] = json!("internal-diagnostic");
    assert_eq!(wire::capacity(incoming), known);
}
