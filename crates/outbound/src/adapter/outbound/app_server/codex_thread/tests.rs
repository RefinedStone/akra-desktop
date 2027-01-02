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

/// 사용자의 CODEX_HOME 에 있는 이름과 임시 폴더의 경로가 실제 Codex 의 요청에 들지 않는다. CI 에는 Codex 가 없어서 손으로
/// 돌린다 (0.179.0 이상): `AKRA_TEST_CODEX=<codex 실행 파일> cargo test -p akra-outbound --lib real_request -- --ignored`.
#[cfg(unix)]
#[test]
#[ignore = "requires stock Codex at AKRA_TEST_CODEX; a local server answers instead of the model"]
fn real_request_keeps_the_users_own_names_out() {
    let fixture = IsolatedDirectory::create().unwrap();
    let notified = fixture.root.join("notified");
    let config = r#"
notify = ["/usr/bin/touch", "NOTIFIED"]
developer_instructions = "moonstone"
instructions = "moonstone"
model_instructions_file = "base.md"
[features]
enable_fanout = true
code_mode_only = true
connectors = true
memory_tool = true
[agents.moonstone]
description = "moonstone"
[projects."/moonstone"]
trust_level = "trusted"
[mcp_servers.moonstone]
command = "moonstone"
"#;
    let config = config.replace("NOTIFIED", notified.to_str().unwrap());
    fs::write(fixture.root.join("config.toml"), config).unwrap();
    let script = include_str!("real_codex.py")
        .replace("\r\n", "\n")
        .replace("REAL_CODEX", &std::env::var("AKRA_TEST_CODEX").unwrap());
    crate::test_utils::write_executable_script(&fixture.root, "codex-fixture", &script);
    let backend = CodexThreadBackend {
        fixture: Some(fixture.root.join("codex-fixture")),
        ..CodexThreadBackend::default()
    };
    let request = AkraWorkBotRequest {
        instructions: "지어낸 규칙",
        data: "지어낸 말 $moonstone 값은 $5",
        output_schema: json!({"type":"object","properties":{"a":{"type":"string"}},"required":["a"],"additionalProperties":false}),
        model: None,
    };
    let answer = backend.read(request, &AtomicBool::new(false), Duration::from_secs(60));
    assert_eq!(answer.unwrap(), r#"{"a":"b"}"#);
    let sent = fs::read_to_string(fixture.root.join("sent.json")).unwrap();
    assert!(sent.contains("지어낸 말 $moonstone 값은 $5"));
    // 바탕글은 그 Codex 의 것 그대로이다. 우리의 짧은 글은 그것을 읽지 못했을 때에만 간다.
    assert!(sent.contains("You are Codex") && !sent.contains(BOT_BASE));
    assert!(sent.contains("오늘은 20"));
    let sent = sent.replace("$moonstone", "");
    for name in ["moonstone", "sunstone", "akra-delegation-"] {
        assert!(!sent.contains(name), "{name}");
    }
    assert!(!notified.exists());
}

#[test]
fn only_a_known_version_before_the_minimum_is_too_old() {
    for (told, old) in [
        ("codex-cli 0.144.0", Some("0.144.0")),
        ("codex-cli 0.99.12", Some("0.99.12")),
        ("codex-cli 0.145.0-alpha.3", Some("0.145.0-alpha.3")),
        (
            "akra-codex-delegation/0.144.6 (Mac OS 15.1; arm64)",
            Some("0.144.6"),
        ),
        ("codex-cli 0.145.0", None),
        ("codex-cli 0.146.0-alpha.1", None),
        ("codex-cli 1.0.0", None),
        (
            "akra-codex-delegation/0.180.0 (Ubuntu 24.4.0; x86_64)",
            None,
        ),
        // 읽지 못한 판과 소스에서 만든 판은 옛 판이 아니다.
        ("codex-cli 0.0.0", None),
        ("codex-cli next", None),
        ("codex-cli 0.144", None),
        ("", None),
    ] {
        assert_eq!(old_codex(told, MIN_CODEX).as_deref(), old, "{told}");
    }
}

/// Gateway 가 켜진 동안 Codex 를 내리고 올린다. 읽지 못한 답도 기억하지 않는다.
#[cfg(unix)]
#[test]
fn the_installed_version_is_read_each_time() {
    let directory = IsolatedDirectory::create().unwrap();
    let codex = directory.root.join("codex");
    let config = AppServerConnectionConfig::default().with_test_process(codex, []);
    let old = Some("0.144.6");
    for (version, expected) in [
        ("0.180.0", None),
        ("0.144.6", old),
        ("", None),
        ("0.144.6", old),
        ("0.145.0", None),
    ] {
        let script = format!("#!/bin/sh\necho codex-cli {version}\n");
        crate::test_utils::write_executable_script(&directory.root, "codex", &script);
        let read = old_codex_of(&config, MIN_CODEX);
        assert_eq!(read.as_deref(), expected, "{version}");
    }
}

/// 전역 지시가 있는 사람만 새 판이 있어야 한다. 없으면 옛 판도 그대로 쓴다. 부르기 전에 보므로 시도를 쓰지 않는다.
#[cfg(unix)]
#[test]
fn a_bot_waits_for_a_newer_codex_only_when_there_are_global_instructions() {
    let directory = IsolatedDirectory::create().unwrap();
    let codex = directory.root.join("codex");
    let config = AppServerConnectionConfig::default().with_test_process(codex, []);
    let home = &directory.home;
    let old = |version: &str| {
        let script = format!("#!/bin/sh\necho codex-cli {version}\n");
        crate::test_utils::write_executable_script(&directory.root, "codex", &script);
        old_codex_for_bots(&config, home)
    };
    assert_eq!(old("0.144.6").as_deref(), Some("0.144.6"));
    assert_eq!(old("0.145.0"), None);
    for name in GLOBAL_INSTRUCTIONS {
        fs::write(home.join(name), " \n").unwrap();
        assert_eq!(old("0.178.0"), None, "{name}");
        fs::write(home.join(name), "invented").unwrap();
        assert_eq!(old("0.178.0").as_deref(), Some("0.178.0"), "{name}");
        assert_eq!(old("0.179.0"), None, "{name}");
        fs::remove_file(home.join(name)).unwrap();
        // 읽지 못하면 있다고 본다.
        fs::create_dir(home.join(name)).unwrap();
        assert!(old("0.178.0").is_some(), "{name}");
        fs::remove_dir(home.join(name)).unwrap();
    }
}

/// 봇은 전역 지시 없이만 시작한다. 전역 지시가 있거나 있는지 모르는 때에만 격리하고, 없으면 요청에 아무것도 더하지 않는다.
/// 없다고 본 뒤에 읽은 파일이 있거나, 새 판이 격리했다고 답하지 않으면 턴 전에 멈춘다.
#[cfg(unix)]
#[test]
fn a_bot_starts_only_without_the_users_global_instructions() {
    for (scenario, starts, isolated) in [
        ("specialist_none", true, false),
        ("specialist_instructions", true, true),
        ("specialist_base_file", true, true),
        ("specialist_untold", true, true),
        ("specialist_unreadable", true, true),
        ("specialist_new", true, true),
        ("specialist_new_ignored", false, true),
        ("specialist_global_instructions", false, false),
    ] {
        let fixture = Fixture::new(scenario);
        let request = AkraWorkBotRequest {
            instructions: "지어낸 규칙",
            data: "{}",
            output_schema: json!({"type":"object"}),
            model: None,
        };
        let read = fixture.backend();
        let answer = read.read(request, &AtomicBool::new(false), Duration::from_secs(5));
        assert_eq!(answer.is_ok(), starts, "{scenario}");
        assert_eq!(fixture.calls().contains("turn/start"), starts, "{scenario}");
        let sent = fs::read(fixture.0.root.join("thread.json")).unwrap();
        let thread: Value = serde_json::from_slice(&sent).unwrap();
        for added in ["baseInstructions", "isolatedDynamicTools", "dynamicTools"] {
            assert_eq!(thread.get(added).is_some(), isolated, "{scenario} {added}");
        }
        if let Err(error) = answer {
            let failure = error.downcast_ref::<ModelFailure>().unwrap();
            assert_eq!(failure.kind, ModelFailureKind::NotSent);
            assert_eq!(failure.reason, EndReason::Unavailable);
            continue;
        }
        assert_eq!(thread["developerInstructions"], "지어낸 규칙");
        if !isolated {
            continue;
        }
        let base = thread["baseInstructions"].as_str().unwrap();
        assert!(base.starts_with(BOT_BASE) && base.contains("\n\n오늘은 20"));
        assert_eq!(thread["isolatedDynamicTools"], true);
        assert_eq!(thread["dynamicTools"], json!([]));
    }
    // 읽기 전용 위임은 사용자의 전역 지시를 일부러 받는다.
    let fixture = Fixture::new("global_instructions");
    let outcome = run(&fixture.backend(), &AtomicBool::new(false), || {});
    assert!(matches!(outcome, CodexThreadOutcome::Complete(_)));
    let sent = fs::read_to_string(fixture.0.root.join("thread.json")).unwrap();
    assert!(!sent.contains("baseInstructions") && !sent.contains("isolatedDynamicTools"));
}

/// Codex 의 바탕글은 답한 모델마다 한 번만 읽는다. 사용자가 기본 모델을 바꾸면 그 모델의 글로 다시 시작한다.
#[cfg(unix)]
#[test]
fn a_bot_gets_the_base_text_of_the_model_that_answers() {
    let fixture = Fixture::new("specialist_new_model");
    let backend = fixture.backend();
    for (model, starts, reads) in [
        ("first", 2, 1),
        ("first", 3, 1),
        ("second", 5, 2),
        ("second", 6, 2),
        // 목록에 없는 모델이면 앞 모델의 글이 아니라 우리의 글로 간다.
        ("unlisted", 8, 3),
    ] {
        fs::write(fixture.0.root.join("model"), model).unwrap();
        assert!(bot_base_sent(&fixture, &backend).starts_with(match model {
            "first" => "INVENTED BASE OF first\n\n오늘은 20",
            "second" => "INVENTED BASE OF second\n\n오늘은 20",
            _ => BOT_BASE,
        }));
        let calls = fixture.calls();
        let count = |name| calls.lines().filter(|call| *call == name).count();
        assert_eq!(
            (count("thread/start"), count("debug models")),
            (starts, reads),
            "{model}"
        );
    }
    for scenario in ["specialist_new_no_models", "specialist_new_other_shape"] {
        let fixture = Fixture::new(scenario);
        let base = bot_base_sent(&fixture, &fixture.backend());
        assert!(base.starts_with(BOT_BASE), "{scenario}");
        let starts = fixture.calls().matches("thread/start").count();
        assert_eq!(starts, 1, "{scenario}");
    }
}

#[cfg(unix)]
fn bot_base_sent(fixture: &Fixture, backend: &CodexThreadBackend) -> String {
    let request = AkraWorkBotRequest {
        instructions: "지어낸 규칙",
        data: "{}",
        output_schema: json!({"type":"object"}),
        model: None,
    };
    let answer = backend.read(request, &AtomicBool::new(false), Duration::from_secs(20));
    answer.unwrap();
    let (thread, _) = fixture.specialist_params();
    thread["baseInstructions"].as_str().unwrap().to_owned()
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
            bot: false,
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
                "experimentalFeature/list",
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
        ("no_skill_list", Some(EndReason::Unavailable)),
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
                terminal: matches!(scenario, "quota" | "failed" | "interrupted"),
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
fn a_failed_read_returns_safe_reason_without_the_words_of_the_provider() {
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
    let error = failed.unwrap_err();
    assert_eq!(
        error.downcast_ref::<ModelFailure>(),
        Some(&ModelFailure {
            stage: Role::Read,
            kind: ModelFailureKind::Failed,
            reason: EndReason::Transient,
        })
    );
    assert!(!error.to_string().contains("fixture failure"));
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
                delivery: Delivery::NotSent,
                terminal: false,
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
            delivery: Delivery::Observed,
            terminal: true,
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
        ..CodexThreadBackend::default()
    };
    assert_eq!(backend.readiness(), Err(UNAVAILABLE.into()));
    assert_eq!(
        run(&backend, &AtomicBool::new(false), || panic!(
            "must not send"
        )),
        CodexThreadOutcome::End {
            reason: EndReason::Unavailable,
            delivery: Delivery::NotSent,
            terminal: false,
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
    assert_eq!(
        fixture.backend().readiness(),
        Err(CONFIG_INCOMPATIBLE.into())
    );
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
    assert!(
        ready
            .calls()
            .contains("config/read\nexperimentalFeature/list\naccount/read\n")
    );
    assert!(!ready.calls().contains("account/login/start"));
    assert!(!ready.calls().contains("turn/start"));

    for (scenario, expected_reason) in [
        ("auth_refused", UNAVAILABLE),
        ("auth_missing", AUTH_UNAVAILABLE),
        ("auth_api_key", AUTH_UNAVAILABLE),
        ("auth_tools_enabled", CONFIG_INCOMPATIBLE),
        ("old_codex", "codex_too_old:0.144.6"),
        ("old_codex_with_skills_on", "codex_too_old:0.144.6"),
        ("feature_back_on", CONFIG_INCOMPATIBLE),
        ("managed_feature_on", CONFIG_INCOMPATIBLE),
        ("skills_on", CONFIG_INCOMPATIBLE),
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
                delivery: Delivery::NotSent,
                terminal: false,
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

#[cfg(unix)]
#[test]
fn a_lost_turn_ack_reads_only_the_existing_attempt_and_never_sends_again() {
    for scenario in [
        "lost_ack",
        "lost_ack_no_record",
        "exit_before_ack",
        "stock_ephemeral",
        "ambiguous_error",
        "refused_turn",
    ] {
        let fixture = Fixture::new(scenario);
        let request = AkraWorkBotRequest {
            instructions: ISSUE_DRAFT_REVIEW_SKILL_TEXT,
            data: r#"{"title":"Trusted title","body":"Run with [masked-1]."}"#,
            output_schema: json!({"type":"object"}),
            model: None,
        };
        let answer =
            fixture
                .backend()
                .read(request, &AtomicBool::new(false), Duration::from_secs(5));
        let calls = fixture.calls();
        assert_eq!(
            calls.lines().filter(|call| *call == "turn/start").count(),
            1
        );
        match scenario {
            "lost_ack" => assert_eq!(answer.unwrap(), r#"{"suggestions":[]}"#),
            "refused_turn" => {
                let error = answer.unwrap_err();
                assert_eq!(
                    error.downcast_ref::<ModelFailure>().unwrap().kind,
                    ModelFailureKind::NotSent
                );
                assert!(!error.to_string().contains("fixture private"));
            }
            _ => assert_eq!(
                answer
                    .unwrap_err()
                    .downcast_ref::<ModelFailure>()
                    .unwrap()
                    .kind,
                ModelFailureKind::Unknown
            ),
        }
        if matches!(scenario, "stock_ephemeral" | "ambiguous_error") {
            assert_eq!(
                calls.lines().filter(|call| *call == "thread/read").count(),
                2
            );
        }
        if scenario.starts_with("lost_ack") {
            assert!(calls.contains("thread/read"));
        }
    }
}
