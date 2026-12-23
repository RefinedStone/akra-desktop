//! 실제 `claude` 를 부르지 않는다. 문서의 메시지 형식을 내보내는 셸 스크립트로 시험한다.
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::thread;

use super::*;
use crate::adapter::outbound::app_server::{
    AppServerPlanningWorkerAdapter, PlanningThreadLauncher, PlanningWorkerContract,
};
use crate::application::port::conversation_stream::conversation_stream_channel;
use crate::application::port::outbound::planning_worker_port::{
    PlanningWorkerOperation, PlanningWorkerPort, PlanningWorkerRequest,
};
use crate::domain::planning::PostTurnContinuationGate;
use crate::domain::turn_terminal::ConversationTurnErrorInfo;

pub(super) const INIT: &str = r#"printf '{"type":"system","subtype":"init","session_id":"%s","cwd":"%s","model":"claude-test"}\n' "$session" "$PWD""#;
pub(super) const SUCCESS: &str = r#"printf '{"type":"result","subtype":"success","is_error":false,"result":"done","session_id":"%s"}\n' "$session""#;

pub(super) struct TestDirectory(pub(super) PathBuf);

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) struct Fixture {
    pub(super) root: TestDirectory,
    pub(super) adapter: ClaudeCliWorkerAdapter,
}

struct Run {
    result: Result<ConversationTurnTerminalReceipt>,
    events: Vec<ConversationStreamEvent>,
}

fn full_access() -> WorkerExecutionPolicy {
    WorkerExecutionPolicy {
        approval: ConversationRuntimeApprovalPolicy::Never,
        sandbox: ConversationRuntimeSandboxPolicy::DangerFullAccess,
    }
}

fn workspace_write() -> ConversationRuntimeSandboxPolicy {
    ConversationRuntimeSandboxPolicy::WorkspaceWrite {
        network_access: None,
        writable_roots: None,
        writable_roots_truncated: false,
        exclude_tmpdir_env_var: None,
        exclude_slash_tmp: None,
    }
}

impl Fixture {
    /// `body` 앞에서 인자와 stdin 을 파일로 남기고 `$session` 을 정한다.
    pub(super) fn new(body: &str) -> Self {
        let root = TestDirectory(std::env::temp_dir().join(format!("akra-claude-{}", new_uuid())));
        let bin = root.0.join("claude");
        let log = root.0.display();
        std::fs::create_dir_all(root.0.join("work")).unwrap();
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{log}/args'\ncat > '{log}/stdin'\n\
                 session=\nprevious=\nfor arg in \"$@\"; do\n\
                 case \"$previous\" in --session-id|--resume) session=$arg ;; esac\n\
                 previous=$arg\ndone\n{body}\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut adapter = ClaudeCliWorkerAdapter::new(full_access(), WorkerStopSignal::default());
        adapter.executable = Some(bin);
        Self { root, adapter }
    }

    pub(super) fn cwd(&self) -> String {
        self.root.0.join("work").display().to_string()
    }

    pub(super) fn logged(&self, name: &str) -> String {
        std::fs::read_to_string(self.root.0.join(name)).unwrap_or_default()
    }

    fn run_new(&self) -> Run {
        self.collect(|sender| {
            self.adapter.run_authorized_isolated_new_thread_stream(
                ParallelAgentWorkerStreamRequest {
                    engine: Default::default(),
                    cwd: &self.cwd(),
                    evidence_incoming_root: None,
                    prompt: "do the task",
                    developer_instructions: "worker contract",
                    service_name: "akra-parallel-worker",
                },
                sender,
                &|| Ok(()),
            )
        })
    }

    fn run_resumed(&self, thread_id: &str) -> Run {
        self.collect(|sender| {
            self.adapter.run_isolated_resumed_thread_stream(
                ParallelAgentWorkerResumeRequest {
                    cwd: &self.cwd(),
                    evidence_incoming_root: None,
                    thread_id,
                    prompt: "the answer",
                    developer_instructions: "worker contract",
                    service_name: "parallel-answer",
                },
                sender,
                &|| Ok(()),
            )
        })
    }

    fn collect(
        &self,
        run: impl FnOnce(ConversationStreamSender) -> Result<ConversationTurnTerminalReceipt>,
    ) -> Run {
        let (sender, receiver) = conversation_stream_channel();
        let reader = thread::spawn(move || receiver.into_iter().collect());
        let result = run(sender);
        Run {
            result,
            events: reader.join().unwrap(),
        }
    }
}

#[test]
fn a_new_turn_reports_its_session_messages_and_confirmed_completion() {
    let fixture = Fixture::new(&format!(
        r#"{INIT}
printf '%s\n' '{{"type":"assistant","uuid":"m1","parent_tool_use_id":null,"message":{{"content":[{{"type":"text","text":"working"}},{{"type":"tool_use","id":"t1","name":"Bash","input":{{"command":"cargo test"}}}},{{"type":"tool_use","id":"t2","name":"Write","input":{{"file_path":"/w/.akra/planning/result-output.md"}}}}]}}}}'
printf '%s\n' '{{"type":"assistant","uuid":"m2","parent_tool_use_id":"t1","message":{{"content":[{{"type":"text","text":"subagent"}}]}}}}'
printf '%s\n' '{{"type":"system","subtype":"permission_denied","tool_name":"WebFetch"}}'
printf '%s\n' '{{"type":"a_future_kind"}}'
echo not-json
{SUCCESS}"#
    ));

    let run = fixture.run_new();

    let receipt = run.result.unwrap();
    assert!(receipt.is_completed_and_confirmed());
    assert_eq!(
        receipt.observations.changed_planning_file_paths,
        [".akra/planning/result-output.md"]
    );
    let session = claude_session_id(&receipt.thread_id).unwrap();
    assert!(is_session_uuid(session));
    assert!(matches!(
        &run.events[0],
        ConversationStreamEvent::AttachmentObserved { .. }
    ));
    assert!(matches!(
        &run.events[1],
        ConversationStreamEvent::ThreadPrepared { thread_id, cwd, runtime_envelope, .. }
            if *thread_id == receipt.thread_id
                && *cwd == fixture.cwd()
                && runtime_envelope.applied.model
                    == ConversationRuntimeObservedValue::Observed("claude-test".to_string())
    ));
    assert!(matches!(
        &run.events[2],
        ConversationStreamEvent::TurnStarted { turn_id, .. } if *turn_id == receipt.turn_id
    ));
    let texts: Vec<_> = run
        .events
        .iter()
        .filter_map(|event| match event {
            ConversationStreamEvent::AgentMessageCompleted { text, .. } => Some(text.as_str()),
            ConversationStreamEvent::ToolActivity { activity } => Some(activity.text.as_str()),
            ConversationStreamEvent::StatusUpdated { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        texts,
        [
            "working",
            "cargo test",
            "/w/.akra/planning/result-output.md",
            "Claude worker policy denied `WebFetch`"
        ]
    );
    assert_eq!(
        run.events.last(),
        Some(&ConversationStreamEvent::TurnTerminal {
            receipt: receipt.clone()
        })
    );

    // 프롬프트는 stdin 으로만 간다.
    assert_eq!(fixture.logged("stdin"), "do the task");
    let args = fixture.logged("args");
    assert!(!args.contains("do the task"));
    assert!(args.contains("worker contract"));
    assert!(args.contains("--strict-mcp-config\n--disallowedTools\nMonitor\n"));
    assert!(args.contains("--permission-prompts\nnone\n--setting-sources\nuser\n--permission-mode\nbypassPermissions\n"));
}

#[test]
fn a_resumed_turn_reuses_the_exact_session_and_rejects_other_ids() {
    let fixture = Fixture::new(&format!("{INIT}\n{SUCCESS}"));
    let session = "11111111-2222-4333-8444-555555555555";

    let run = fixture.run_resumed(&claude_thread_id(session));

    assert_eq!(run.result.unwrap().thread_id, claude_thread_id(session));
    // 덧붙인 시스템 프롬프트는 세션에 남지 않으므로 재개할 때도 준다.
    assert!(fixture.logged("args").contains(&format!(
        "--resume\n{session}\n--append-system-prompt\nworker contract\n"
    )));
    assert_eq!(fixture.logged("stdin"), "the answer");

    let fixture = Fixture::new(INIT);
    for thread_id in [
        "codex-thread",
        "claude-",
        "claude---fork-session",
        "claude-../a.jsonl",
    ] {
        assert!(fixture.run_resumed(thread_id).result.is_err());
    }
    assert_eq!(fixture.logged("args"), "");
}

#[test]
fn a_turn_without_clean_success_never_completes() {
    let outcome = |body: &str| {
        let receipt = Fixture::new(&format!("{INIT}\n{body}"))
            .run_new()
            .result
            .unwrap();
        assert!(!receipt.is_completed_and_confirmed());
        receipt.outcome
    };

    // API 오류도 subtype 은 success 이다.
    let failed = outcome(
        r#"printf '{"type":"result","subtype":"success","is_error":true,"api_error_status":429,"result":"limit","session_id":"%s"}\n' "$session"; exit 1"#,
    );
    let error = failed.observed_error().unwrap();
    assert_eq!(error.message, "limit");
    assert_eq!(
        error.info,
        Some(ConversationTurnErrorInfo::UsageLimitExceeded)
    );

    let failed = outcome(
        r#"printf '{"type":"result","subtype":"error_max_turns","is_error":true,"errors":["a","b"],"session_id":"%s"}\n' "$session"; exit 1"#,
    );
    assert_eq!(failed.observed_error().unwrap().message, "a; b");

    for body in [
        "exit 0",
        &format!("{SUCCESS}\nexit 3"),
        r#"printf '{"type":"result","subtype":"success","is_error":false,"session_id":"other"}\n'"#,
        r#"printf '{"type":"result","subtype":"success","session_id":"%s"}\n' "$session"; exit 143"#,
    ] {
        assert!(!matches!(
            outcome(body),
            ConversationTurnTerminalOutcome::Completed
        ));
    }
}

#[test]
fn the_last_result_decides_when_claude_answers_again_after_background_work() {
    let fixture = Fixture::new(&format!(
        "{INIT}\n{SUCCESS}\n{}",
        r#"printf '{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["late"],"session_id":"%s"}\n' "$session"; exit 1"#
    ));

    let receipt = fixture.run_new().result.unwrap();

    assert_eq!(receipt.outcome.observed_error().unwrap().message, "late");
}

#[test]
fn a_launch_that_does_not_start_the_requested_session_fails_before_the_turn() {
    for (body, expected) in [
        ("echo 'unknown option' >&2; exit 1", "unknown option"),
        (
            r#"printf '{"type":"system","subtype":"init","session_id":"other","cwd":"%s"}\n' "$PWD""#,
            "different session",
        ),
        (
            r#"printf '{"type":"system","subtype":"init","session_id":"%s","cwd":"/"}\n' "$session""#,
            "leased worktree",
        ),
        ("echo not-json", "exited before its turn started"),
    ] {
        let run = Fixture::new(body).run_new();
        let error = run.result.unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
        assert!(matches!(
            run.events.as_slice(),
            [ConversationStreamEvent::Failed { .. }]
        ));
    }

    let mut fixture = Fixture::new("sleep 30");
    fixture.adapter.init_timeout = Duration::from_millis(300);
    let error = fixture.run_new().result.unwrap_err().to_string();
    assert!(error.contains("in time"), "{error}");
}

#[test]
fn a_denied_start_does_not_launch_claude() {
    let fixture = Fixture::new(INIT);
    let run = fixture.collect(|sender| {
        fixture.adapter.run_authorized_isolated_new_thread_stream(
            ParallelAgentWorkerStreamRequest {
                engine: Default::default(),
                cwd: &fixture.cwd(),
                evidence_incoming_root: None,
                prompt: "do the task",
                developer_instructions: "",
                service_name: "test",
            },
            sender,
            &|| anyhow::bail!("epoch closed"),
        )
    });

    assert!(run.result.unwrap_err().to_string().contains("epoch closed"));
    assert_eq!(fixture.logged("args"), "");
}

#[test]
fn a_stop_request_ends_the_running_turn_and_its_children() {
    for stop_all in [true, false] {
        // 자식이 돌기 시작한 뒤에 멈춘다. 멈춘 뒤에는 자식의 다음 명령도 시작하면 안 된다.
        let fixture = Fixture::new(&format!(
            "(: > \"$PWD/running\"; sleep 2; touch \"$PWD/late\") &\n\
             while [ ! -e \"$PWD/running\" ]; do sleep 0.01; done\n{INIT}\nwait"
        ));
        let stop = fixture.adapter.stop.clone();
        let (sender, receiver) = conversation_stream_channel();
        let watcher = thread::spawn(move || {
            let mut thread = String::new();
            for event in receiver {
                match event {
                    ConversationStreamEvent::ThreadPrepared { thread_id, .. } => thread = thread_id,
                    ConversationStreamEvent::TurnStarted { .. } if stop_all => stop.stop_all(),
                    ConversationStreamEvent::TurnStarted { turn_id, .. } => {
                        stop.stop_turn(&thread, &turn_id);
                    }
                    _ => {}
                }
            }
        });
        let started = Instant::now();
        let receipt = fixture
            .adapter
            .run_isolated_new_thread_stream(
                ParallelAgentWorkerStreamRequest {
                    engine: Default::default(),
                    cwd: &fixture.cwd(),
                    evidence_incoming_root: None,
                    prompt: "do the task",
                    developer_instructions: "",
                    service_name: "test",
                },
                sender,
            )
            .unwrap();
        watcher.join().unwrap();

        assert_eq!(
            receipt.outcome,
            ConversationTurnTerminalOutcome::Interrupted
        );
        assert!(started.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(2_500));
        assert!(!Path::new(&fixture.cwd()).join("late").exists());
    }
}

#[test]
fn a_narrower_codex_policy_also_narrows_the_claude_worker() {
    let mut fixture = Fixture::new("");
    let turn = Turn {
        cwd: "/w",
        evidence_root: None,
        prompt: "",
        service_name: "test",
        session: Session::New {
            developer_instructions: "",
        },
        environment: Vec::new(),
        continuation_permit: None,
        approvals: None,
    };
    let args = |adapter: &ClaudeCliWorkerAdapter| adapter.permission_args(&turn).unwrap().join(" ");

    fixture.adapter.policy.approval = ConversationRuntimeApprovalPolicy::OnRequest;
    assert_eq!(
        args(&fixture.adapter),
        "--setting-sources user --permission-mode acceptEdits"
    );

    fixture.adapter.policy.sandbox = workspace_write();
    let restricted = args(&fixture.adapter);
    assert!(
        restricted.starts_with("--restricted --tools Bash,")
            && !restricted.contains("setting-sources")
    );
    let settings: serde_json::Value =
        serde_json::from_str(restricted.split_once("--settings ").unwrap().1).unwrap();
    assert_eq!(settings["sandbox"]["failIfUnavailable"], true);
    assert_eq!(settings["sandbox"]["allowUnsandboxedCommands"], false);
    assert_eq!(settings["sandbox"]["filesystem"]["allowWrite"], json!([]));

    for sandbox in [
        ConversationRuntimeSandboxPolicy::ReadOnly {
            network_access: None,
        },
        ConversationRuntimeSandboxPolicy::Unknown {
            policy_type: "future".to_string(),
        },
    ] {
        fixture.adapter.policy.sandbox = sandbox;
        assert_eq!(
            args(&fixture.adapter),
            "--restricted --tools Read,Grep,Glob --permission-mode dontAsk"
        );
    }
}

#[test]
fn a_stop_lets_claude_end_its_own_shell_commands_first() {
    // 실제 Claude 는 SIGTERM 을 받으면 다른 세션에서 도는 셸 명령을 끝낸다. 여기서는 신호가 먼저 오는지 본다.
    let fixture = Fixture::new(&format!(
        "trap 'touch \"$PWD/cleaned\"; exit 143' TERM\n{INIT}\nsleep 30 &\nwait"
    ));
    let stop = fixture.adapter.stop.clone();
    let (sender, receiver) = conversation_stream_channel();
    let watcher = thread::spawn(move || {
        for event in receiver {
            if matches!(event, ConversationStreamEvent::TurnStarted { .. }) {
                stop.stop_all();
            }
        }
    });

    let receipt = fixture
        .adapter
        .run_isolated_new_thread_stream(
            ParallelAgentWorkerStreamRequest {
                engine: Default::default(),
                cwd: &fixture.cwd(),
                evidence_incoming_root: None,
                prompt: "do the task",
                developer_instructions: "",
                service_name: "test",
            },
            sender,
        )
        .unwrap();
    watcher.join().unwrap();

    assert_eq!(
        receipt.outcome,
        ConversationTurnTerminalOutcome::Interrupted
    );
    assert!(Path::new(&fixture.cwd()).join("cleaned").exists());
}

#[test]
fn the_worker_environment_turns_background_work_off_and_drops_openai_keys() {
    let fixture = Fixture::new("");
    let request = Turn {
        cwd: &fixture.cwd(),
        evidence_root: None,
        prompt: "",
        service_name: "test",
        session: Session::Resumed {
            session_id: "id",
            developer_instructions: None,
        },
        environment: Vec::new(),
        continuation_permit: None,
        approvals: None,
    };
    let command = fixture.adapter.command(&request, "id").unwrap();
    let value = |name: &str| {
        command
            .get_envs()
            .find(|(key, _)| *key == name)
            .and_then(|(_, value)| value)
    };

    assert_eq!(
        value("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS"),
        Some("1".as_ref())
    );
    assert_eq!(
        value("AKRA_HOME").map(PathBuf::from),
        crate::configuration::akra_home_dir().ok()
    );
    assert_eq!(value("OPENAI_API_KEY"), None);
    assert_eq!(value("CODEX_API_KEY"), None);
}

fn planning_launcher(fixture: Fixture) -> (TestDirectory, ClaudePlanningThreadLauncher) {
    let skill = fixture.root.0.join("SKILL.md");
    std::fs::write(&skill, "planning skill").unwrap();
    let mut launcher = ClaudePlanningThreadLauncher::new(
        full_access(),
        PlanningWorkerContract {
            service_name: "akra-planning-worker",
            developer_instructions: "planning only",
            skill_path: skill.display().to_string(),
        },
    );
    launcher.worker.executable = fixture.adapter.executable;
    (fixture.root, launcher)
}

fn planning_worker(fixture: Fixture) -> (TestDirectory, AppServerPlanningWorkerAdapter) {
    let (root, launcher) = planning_launcher(fixture);
    (
        root,
        AppServerPlanningWorkerAdapter::new(Arc::new(launcher)),
    )
}

fn planning_request(
    root: &TestDirectory,
    continuation_permit: Option<PostTurnContinuationPermit>,
) -> PlanningWorkerRequest {
    PlanningWorkerRequest {
        workspace_directory: root.0.join("work").display().to_string(),
        operation: PlanningWorkerOperation::RefreshQueue,
        prompt: "refresh the queue".to_string(),
        parent_thread_id: Some("parent-thread".to_string()),
        parent_turn_id: Some("parent-turn".to_string()),
        continuation_permit,
    }
}

#[test]
fn a_planning_turn_keeps_the_planning_contract_and_leaves_no_session() {
    let (root, worker) = planning_worker(Fixture::new(&format!(
        "{INIT}\nprintf '{{\"type\":\"assistant\",\"message\":{{\"id\":\"m\",\"content\":[{{\"type\":\"text\",\"text\":\"%s %s\"}}]}}}}\\n' \
         \"$AKRA_PLANNING_TOOL_PARENT_THREAD_ID\" \"$AKRA_PLANNING_TOOL_PARENT_TURN_ID\"\n{SUCCESS}"
    )));

    let response = worker
        .run_planning_session(planning_request(&root, None))
        .unwrap();

    assert_eq!(
        response.final_agent_message.as_deref(),
        Some("parent-thread parent-turn")
    );
    let read = |name: &str| std::fs::read_to_string(root.0.join(name)).unwrap();
    assert_eq!(read("stdin"), "planning skill\n\nrefresh the queue");
    assert!(read("args").contains("--no-session-persistence\n"));
    assert!(read("args").ends_with("--append-system-prompt\nplanning only\n"));
}

#[test]
fn the_blocks_of_one_message_stay_one_answer() {
    let block = |message: &str, text: &str| {
        format!(
            r#"printf '%s\n' '{{"type":"assistant","uuid":"u","message":{{"id":"{message}","content":[{{"type":"text","text":"{text}"}}]}}}}'"#
        )
    };
    let (root, worker) = planning_worker(Fixture::new(&format!(
        "{INIT}\n{}\n{}\n{}\n{SUCCESS}",
        block("first", "thinking"),
        block("last", "commands"),
        block("last", "closing words"),
    )));

    let response = worker
        .run_planning_session(planning_request(&root, None))
        .unwrap();

    assert_eq!(
        response.final_agent_message.as_deref(),
        Some("commands\nclosing words")
    );
}

#[test]
fn a_superseded_planning_turn_stops_with_its_child() {
    let (root, launcher) = planning_launcher(Fixture::new(&format!(
        "(: > \"$PWD/running\"; sleep 2; touch \"$PWD/late\") &\n\
         while [ ! -e \"$PWD/running\" ]; do sleep 0.01; done\n{INIT}\nwait"
    )));
    let gate = PostTurnContinuationGate::default();
    let permit = gate.capture();
    let work = root.0.join("work");
    let (sender, receiver) = conversation_stream_channel();
    let superseder = thread::spawn(move || {
        for event in receiver {
            if matches!(event, ConversationStreamEvent::TurnStarted { .. }) {
                gate.advance();
            }
        }
    });

    let receipt = launcher
        .run_hidden_planning_thread(
            &work.display().to_string(),
            "refresh the queue",
            None,
            None,
            sender,
            Some(permit),
        )
        .unwrap();
    superseder.join().unwrap();

    assert_eq!(
        receipt.outcome,
        ConversationTurnTerminalOutcome::Interrupted
    );
    thread::sleep(Duration::from_millis(2_500));
    assert!(!work.join("late").exists());
}
