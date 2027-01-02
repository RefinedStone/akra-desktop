//! Contract only. The scenario names are shared with policy tests, not policy decisions.
use super::*;

fn contract() -> Value {
    serde_json::from_str(include_str!(
        "../../../../../../../tests/fixtures/goal_contract_v1.json"
    ))
    .unwrap()
}

#[test]
fn list_matches_the_desktop_fixture_without_turns_or_writes() {
    assert_list_matches_fixture("snapshot");
}

#[test]
fn restored_delivery_unknown_list_matches_the_desktop_fixture_without_resending() {
    assert_list_matches_fixture("deliveryUnknownSnapshot");
}

fn assert_list_matches_fixture(snapshot_name: &str) {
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
        if snapshot_name == "deliveryUnknownSnapshot" && key == "A" {
            goal.phase = Phase::Uncertain;
            goal.reason = "전송 여부 확인 중".into();
            goal.approved = true;
            goal.active = Some("internal-active".into());
            goal.recovery = Some(RecoveryStatus {
                next_check_at: Some(1500),
                ..delivery_unknown()
            });
            goal.continuations.push(Continuation {
                task_id: "T1".into(),
                sequence: Some(77),
                remaining: Some("internal-continuation".into()),
                intent_at: 1100,
                send_started_at: Some(1101),
                received_at: None,
                response_started_at: None,
                verified_progress_at: None,
                verification: None,
            });
        }
        book.goals.push(goal);
    }
    journal.save(&mut book).unwrap();
    let list = host
        .control(&mut driver, &json!({"action":"list"}), 2000)
        .unwrap();
    assert_eq!(list, contract()[snapshot_name]);
    assert_eq!(book, journal.load().unwrap());
    assert!(driver.sends.is_empty());
}

fn delivery_unknown() -> RecoveryStatus {
    RecoveryStatus {
        state: RecoveryState::DeliveryUnknown,
        next_action: RecoveryAction::Observe,
        page_observed_at: None,
        marker_observed_at: None,
        tunnel_observed_at: None,
        next_check_at: None,
        can_stop: false,
    }
}

#[test]
fn projection_shows_why_a_tool_receipt_is_limited() {
    let room = Driver::default().room("thread").unwrap();
    let mut goal = Goal::create("example".into(), "goal".into(), room, 100);
    goal.tool_receipt.limit = Some(ToolReceiptLimit::LegacyReader);
    let view = GoalService::snapshot(&Book {
        goals: vec![goal],
        ..Book::default()
    });
    assert_eq!(view["goals"][0]["toolReceipt"]["limit"], "legacyReader");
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
                goal.recovery = Some(delivery_unknown());
            }
            "stopped" => goal.phase = Phase::Stopped,
            "invalidScope" => {
                room.cwd = "other".into();
                let before = goal.clone();
                assert!(!verify::bind_result(&mut goal, &room));
                assert_eq!(
                    goal, before,
                    "a rejected observation changes no journal state"
                );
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
            "verificationFailures",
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

#[test]
fn nested_goal_wire_preserves_legacy_names_null_and_omission() {
    let room = Driver::default().room("thread").unwrap();
    let goal = Goal::create("example".into(), "goal".into(), room, 100);
    // Four object levels (goal → verification → source → tree) on the public wire.
    // Populate the records from fixed synthetic data, not by serializing them as expected values.
    let mut record = json!(goal);
    let task = json!({"id":"T1", "title":"sample", "dependsOn":[], "acceptanceCriteria":[]});
    let criteria = json!([{"index":0, "source":"githubCheck", "status":"pending"}]);
    let verification = json!({
        "planVersion":1, "taskId":"T1", "attempt":2, "status":"pending", "criteria":criteria,
        "source":{"tree":{"head_commit_sha":"a".repeat(40), "tree_sha":"b".repeat(40), "worktree_clean":true},
            "githubRepository":null},
        "nextCheckAt":null,
    });
    let pull = json!({
        "link":{"repository":"example/app", "number":1, "base":"dev", "head":"a".repeat(40),
            "reviewIndex":null, "mergeIndex":0},
        "taskId":"T1", "attempt":2, "planVersion":1, "linkedAt":100, "receipt":null, "nextCheckAt":200,
    });
    let mut history = pull.clone();
    history["receipt"] = json!({
        "mergeCommit":"b".repeat(40), "mergedAt":99, "mergedBy":"example", "reviewer":null,
        "reviewedAt":null, "checks":["Dev Gate"], "failedChecks":[], "observedAt":100,
    });
    let handoff = json!({
        "from":"old", "to":"new", "stage":"ready", "requestedAt":80, "firstAttempt":null,
        "receivedAt":null, "verifiedAt":95,
    });
    let attempt = json!({
        "taskId":"T1", "intentAt":70, "sendStartedAt":null, "receivedAt":null, "responseStartedAt":null,
        "verifiedProgressAt":null, "verification":{"at":80, "result":"noProgress"},
    });
    let pairs = [
        ("tasks", json!([task])),
        ("planBeforeEdit", json!([task])),
        ("verification", verification),
        ("pull", pull),
        ("pullHistory", json!([history])),
        ("handoff", handoff),
        ("continuations", json!([attempt])),
    ];
    for (key, expected) in &pairs {
        record[*key] = expected.clone();
    }
    record["continuations"][0]["remaining"] = json!("internal");
    record["continuations"][0]["sequence"] = json!(2);
    let goal: Goal = serde_json::from_value(record).unwrap();
    let projected = GoalService::snapshot(&Book {
        goals: vec![goal],
        ..Book::default()
    });
    for (key, expected) in &pairs {
        assert_eq!(&projected["goals"][0][*key], expected, "{key}");
    }
}

#[test]
fn the_reason_a_person_wrote_for_a_plan_change_is_sent_as_written() {
    let mut driver = Driver::default();
    let room = driver.room("conversation-A").unwrap();
    let mut goal = Goal::create("goal-A".into(), "목표".into(), room, 1000);
    goal.host = "도구 없음".into();
    for (stored, sent, code) in [
        ("사용자 취소", "사용자 취소", json!(null)),
        (
            "사용자가 작업 계획을 수정했습니다.",
            GoalText::PlanEdited.english(),
            json!({"code": GoalText::PlanEdited}),
        ),
    ] {
        let journal = Journal::default();
        let host = service(&journal);
        goal.plan_change_reason = Some(stored.into());
        let mut book = Book::default();
        book.goals.push(goal.clone());
        journal.save(&mut book).unwrap();
        let list = host
            .control(&mut driver, &json!({"action": "list"}), 2000)
            .unwrap();
        assert_eq!(list["goals"][0]["planChangeReason"], sent);
        assert_eq!(list["goals"][0]["planChangeReasonText"], code);
        assert_eq!(list["goals"][0]["host"], "No tools");
        assert_eq!(
            list["goals"][0]["hostText"],
            json!({"code": "no_tool_host"})
        );
    }
}
