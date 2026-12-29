#[cfg(unix)]
use super::test_support::Fixture;
use super::*;

/// 검토 service 가 주는 지시문과 같은 파일이다.
#[cfg(unix)]
const ISSUE_DRAFT_REVIEW_SKILL_TEXT: &str =
    include_str!("../../../../../../../assets/app-server/skills/akra-issue-draft-review/SKILL.md");

#[cfg(unix)]
mod binding_admission;

#[test]
fn codex_thread_capabilities_do_not_claim_defensive_isolation() {
    use crate::application::port::outbound::agent_backend_port::AgentBackendPort;
    assert!(
        !CodexThreadDriver::default()
            .capabilities()
            .defensive_isolation
    );
}

#[test]
#[ignore = "requires pinned stock Codex; opens an ephemeral thread without starting a turn"]
fn real_no_turn_empty_profile_isolation() {
    crate::test_utils::install_test_runtime_roots();
    // 시험용 임시 홈은 실행 사이에 남는다. 빈 profile 을 보려면 먼저 비운다.
    let home = crate::runtime_roots::codex_home().unwrap();
    assert!(home.starts_with(crate::test_utils::platform_safe_temp_dir()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();
    CodexThreadBackend::default().probe().unwrap();
}

#[cfg(unix)]
fn run(
    backend: &CodexThreadBackend,
    cancel: &AtomicBool,
    started: impl FnOnce(),
) -> CodexThreadOutcome {
    let draft = r#"{"title":"Trusted title","body":"Run with [masked-1]."}"#;
    backend.run(
        CodexThreadRequest {
            effort: None,
            model: Some("fixture-model"),
            developer_instructions: ISSUE_DRAFT_REVIEW_SKILL_TEXT,
            text: draft,
            output_schema: None,
        },
        cancel,
        Duration::from_secs(5),
        started,
    )
}

#[cfg(unix)]
#[test]
fn quota_probe_reads_once_without_preparing_a_thread() {
    for (scenario, quota) in [
        ("completed", IssueAccountQuota::Allowed),
        ("quota_exhausted", IssueAccountQuota::Exhausted),
        ("quota_reply_lost", IssueAccountQuota::Unknown),
    ] {
        let fixture = Fixture::new(scenario);
        let read = fixture.backend().read_account_quota();
        assert_eq!(read, quota, "{scenario}: {}", fixture.calls());
        assert_eq!(
            fixture.calls().lines().collect::<Vec<_>>(),
            [
                "initialize",
                "initialized",
                "config/read",
                "account/read",
                "account/rateLimits/read"
            ]
        );
    }
}

#[cfg(unix)]
#[test]
fn fixture_classifies_terminal_receipts_and_accepts_only_final_text() {
    for (scenario, reason) in [
        ("completed", None),
        ("approval", None),
        ("quota", Some(EndReason::Quota)),
        ("failed", Some(EndReason::Transient)),
        ("unknown", Some(EndReason::Unknown)),
        ("interrupted", Some(EndReason::Interrupted)),
        ("exit_after_start", Some(EndReason::Interrupted)),
        ("bad_policy", Some(EndReason::Unavailable)),
        ("no_mcp_isolation", Some(EndReason::Unavailable)),
        ("malformed_disabled_mcp", Some(EndReason::Unavailable)),
        ("mixed_mcp", Some(EndReason::Unavailable)),
        ("paginated_mcp", Some(EndReason::Unavailable)),
        ("unexpected_instructions", Some(EndReason::Unavailable)),
    ] {
        let fixture = Fixture::new(scenario);
        let result = run(&fixture.backend(), &AtomicBool::new(false), || {});
        let expected = match reason {
            None => CodexThreadOutcome::Complete(r#"{"suggestions":[]}"#.into()),
            Some(reason) => CodexThreadOutcome::End {
                reason,
                delivery: if reason == EndReason::Unavailable {
                    Delivery::NotSent
                } else {
                    Delivery::Observed
                },
            },
        };
        assert_eq!(result, expected, "{scenario}: {}", fixture.calls());
        assert_eq!(
            fixture
                .calls()
                .lines()
                .filter(|method| *method == "turn/start")
                .count(),
            usize::from(reason != Some(EndReason::Unavailable))
        );
    }
}

/// 까닭이 없으면 "답하지 못했다" 뒤에 무엇을 고칠지 알 수 없다.
#[cfg(unix)]
#[test]
fn a_failed_read_tells_the_words_of_the_provider() {
    let fixture = Fixture::new("failed");
    let request = AkraWorkBotRequest {
        instructions: ISSUE_DRAFT_REVIEW_SKILL_TEXT,
        data: r#"{"title":"Trusted title","body":"Run with [masked-1]."}"#,
        output_schema: json!({"type": "object"}),
        model: None,
    };
    let cancel = AtomicBool::new(false);
    let failed = fixture
        .backend()
        .read(request, &cancel, Duration::from_secs(5));
    assert_eq!(
        failed.unwrap_err().to_string(),
        "akra_work_bot_ended: Transient fixture failure"
    );
}

/// 준비하는 동안 사람이 Codex 를 껐다.
#[cfg(unix)]
#[test]
fn a_cancel_while_the_thread_is_prepared_never_starts_a_turn() {
    let fixture = Fixture::new("held_thread");
    let cancel = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let read = scope.spawn(|| run(&fixture.backend(), &cancel, || panic!("a turn started")));
        while !fixture.calls().contains("thread/start") {
            assert!(!read.is_finished());
            std::thread::sleep(Duration::from_millis(5));
        }
        cancel.store(true, Ordering::Release);
        fixture.release();
        assert_eq!(
            read.join().unwrap(),
            CodexThreadOutcome::End {
                reason: EndReason::Interrupted,
                delivery: Delivery::NotSent
            }
        );
    });
    assert!(!fixture.calls().contains("turn/start"));
}

#[cfg(unix)]
#[test]
fn fixture_interrupts_exact_turn_and_never_resumes() {
    let fixture = Fixture::new("cancel");
    let cancel = AtomicBool::new(false);
    let result = run(&fixture.backend(), &cancel, || {
        cancel.store(true, Ordering::Release)
    });
    assert_eq!(
        result,
        CodexThreadOutcome::End {
            reason: EndReason::Interrupted,
            delivery: Delivery::Observed
        }
    );
    assert_eq!(
        fixture
            .calls()
            .lines()
            .filter(|method| *method == "turn/interrupt")
            .count(),
        1
    );
    assert!(!fixture.calls().contains("resume"));
}

#[cfg(unix)]
#[test]
fn missing_executable_is_unavailable_before_send() {
    let backend = CodexThreadBackend {
        fixture: Some(PathBuf::from("/__akra_d2_missing_fixture__")),
    };
    assert_eq!(backend.readiness(), Err(UNAVAILABLE));
    assert_eq!(
        run(&backend, &AtomicBool::new(false), || panic!(
            "must not send"
        )),
        CodexThreadOutcome::End {
            reason: EndReason::Unavailable,
            delivery: Delivery::NotSent
        },
    );
}

#[cfg(unix)]
#[tokio::test]
async fn codex_thread_switches_off_the_users_mcp_servers_before_a_thread() {
    use crate::application::port::outbound::agent_backend_port::AgentBackendPort;
    use crate::domain::delegation::BackendState;

    // The user's own MCP server is switched off by name; the plugin is off by feature.
    let fixture = Fixture::new("user_mcp");
    assert_eq!(
        fixture.driver().health().await.status.state,
        BackendState::Ready
    );
    assert!(fixture.calls().contains("thread/start"));
    assert_eq!(
        fixture
            .calls()
            .lines()
            .filter(|call| *call == "initialize")
            .count(),
        1
    );
    assert!(!fixture.calls().contains("turn/start"));

    // A name Codex cannot address in an override is never started around.
    let fixture = Fixture::new("user_mcp_bad_name");
    assert_eq!(
        fixture.driver().health().await.status.state,
        BackendState::Unavailable
    );
    assert!(
        fixture.calls().is_empty(),
        "invalid name must fail before spawn"
    );
    let fixture = Fixture::new("unknown_effective_mcp");
    assert_eq!(fixture.backend().readiness(), Err(CONFIG_INCOMPATIBLE));
    assert!(!fixture.calls().contains("account/read"));
    assert!(!fixture.calls().contains("thread/start"));
}

#[cfg(unix)]
#[tokio::test]
async fn codex_thread_auth_gate_requires_chatgpt_subscription_before_send() {
    use crate::application::port::outbound::agent_backend_port::AgentBackendPort;
    use crate::domain::delegation::BackendState;

    let ready = Fixture::new("completed");
    let health = ready.driver().health().await;
    assert_eq!(health.status.state, BackendState::Ready);
    assert!(health.status.reason.is_none());
    assert!(ready.calls().contains("config/read\naccount/read\n"));
    assert!(!ready.calls().contains("account/login/start"));
    assert!(!ready.calls().contains("turn/start"));

    for (scenario, expected_reason) in [
        ("auth_refused", UNAVAILABLE),
        ("auth_missing", AUTH_UNAVAILABLE),
        ("auth_api_key", AUTH_UNAVAILABLE),
        ("auth_tools_enabled", CONFIG_INCOMPATIBLE),
        ("wrong_endpoint", CONFIG_INCOMPATIBLE),
        ("pinned_api_endpoint", CONFIG_INCOMPATIBLE),
    ] {
        let fixture = Fixture::new(scenario);
        let health = fixture.driver().health().await;
        assert_eq!(health.status.state, BackendState::Unavailable, "{scenario}");
        assert_eq!(
            health.status.reason.as_deref(),
            Some(expected_reason),
            "{scenario}"
        );
        assert_eq!(
            run(&fixture.backend(), &AtomicBool::new(false), || panic!(
                "must not send"
            )),
            CodexThreadOutcome::End {
                reason: EndReason::Unavailable,
                delivery: Delivery::NotSent
            },
        );
        let calls = fixture.calls();
        assert!(!calls.contains("thread/start"));
        assert!(!calls.contains("turn/start"));
        assert!(!calls.contains("account/login/start"));
    }
}

#[cfg(windows)]
#[test]
fn codex_thread_compares_windows_paths_without_the_verbatim_prefix() {
    let sent = Path::new(r"\\?\C:\Users\Op\AppData\Local\Temp\akra-delegation-1\work");
    assert_eq!(
        comparable_path(r"C:\Users\op\AppData\Local\Temp\akra-delegation-1\work"),
        comparable_path_of(sent)
    );
    assert!(
        Path::new(&comparable_path(
            r"C:\Users\Op\AppData\Local\Temp\akra-delegation-1\work\AGENTS.md"
        ))
        .starts_with(comparable_path_of(sent))
    );
}

#[test]
fn mcp_names_are_collected_before_spawn_and_bad_config_fails_closed() {
    let directory = IsolatedDirectory::create().unwrap();
    let home = directory.root.join("fixture-config");
    fs::create_dir(&home).unwrap();
    assert!(configured_mcp_overrides(&home).unwrap().is_empty());
    fs::write(
        home.join("config.toml"),
        r#"
[mcp_servers.zed]
command = "fixture"
[mcp_servers.already_off]
enabled = false
[profiles.work.mcp_servers.alpha]
command = "fixture"
"#,
    )
    .unwrap();
    assert_eq!(
        configured_mcp_overrides(&home).unwrap(),
        [
            "mcp_servers.alpha.enabled=false",
            "mcp_servers.zed.enabled=false"
        ]
    );
    fs::write(
        home.join("config.toml"),
        "[mcp_servers.'bad.name']\ncommand='x'",
    )
    .unwrap();
    assert!(configured_mcp_overrides(&home).is_err());
    fs::write(home.join("config.toml"), "[").unwrap();
    assert!(configured_mcp_overrides(&home).is_err());
}

#[test]
fn only_actual_global_instruction_sources_are_allowed() {
    let directory = IsolatedDirectory::create().unwrap();
    let global = directory.home.join("AGENTS.md");
    fs::write(&global, "fixture").unwrap();
    let unrelated = directory.cwd.join("AGENTS.md");
    fs::write(&unrelated, "fixture").unwrap();
    assert!(allowed_instruction_sources(&json!([]), &directory.home));
    assert!(allowed_instruction_sources(
        &json!([global]),
        &directory.home
    ));
    assert!(!allowed_instruction_sources(
        &json!([unrelated]),
        &directory.home
    ));
    assert!(!allowed_instruction_sources(
        &json!(["AGENTS.md"]),
        &directory.home
    ));
    assert!(!allowed_instruction_sources(&json!(null), &directory.home));
    assert!(!allowed_instruction_sources(
        &json!([null]),
        &directory.home
    ));
}

#[test]
fn disabled_mcp_status_requires_complete_empty_capabilities_and_no_cursor() {
    let server =
        json!({"runtimeStatus":"disabled", "tools":{}, "resources":[], "resourceTemplates":[]});
    assert!(disabled_mcp_status(
        &json!({"data":[server.clone()], "nextCursor":null})
    ));
    assert!(!disabled_mcp_status(&json!({"data":[server.clone()]})));
    assert!(!disabled_mcp_status(
        &json!({"data":[server.clone()], "nextCursor":"more"})
    ));
    assert!(!disabled_mcp_status(
        &json!({"data":[{"runtimeStatus":"disabled"}], "nextCursor":null})
    ));
    assert!(!disabled_mcp_status(
        &json!({"data":[server, {"runtimeStatus":"ready"}], "nextCursor":null})
    ));
}

#[cfg(windows)]
#[test]
fn windows_unc_verbatim_paths_preserve_share_identity() {
    assert_eq!(
        comparable_path(r"\\?\UNC\SERVER\Share\work"),
        comparable_path(r"\\server\share\work")
    );
}
