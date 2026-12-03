use super::*;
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
    CodexThreadBackend::default().probe().unwrap();
}

#[cfg(unix)]
pub(crate) struct Fixture(IsolatedDirectory);

#[cfg(unix)]
impl Fixture {
    pub(crate) fn new(scenario: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let directory = IsolatedDirectory::create().unwrap();
        let path = directory.root.join("codex-fixture");
        // This fixture is executed by its shebang, including from a Windows checkout in WSL.
        let fixture = include_str!("fixture.py")
            .replace("\r\n", "\n")
            .replace("D2_SCENARIO", scenario);
        fs::write(&path, fixture).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        Self(directory)
    }
    fn backend(&self) -> CodexThreadBackend {
        CodexThreadBackend {
            fixture: Some(self.0.root.join("codex-fixture")),
        }
    }
    pub(crate) fn driver(&self) -> CodexThreadDriver {
        CodexThreadDriver::fixture(self.0.root.join("codex-fixture"))
    }

    pub(crate) fn calls(&self) -> String {
        fs::read_to_string(self.0.root.join("calls")).unwrap_or_default()
    }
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
            model: Some("fixture-model"),
            developer_instructions:
                crate::application::service::issue_review::ISSUE_DRAFT_REVIEW_SKILL_TEXT,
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
        assert_eq!(fixture.backend().read_account_quota(), quota, "{scenario}");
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
    assert!(!fixture.calls().contains("turn/start"));

    // A name Codex cannot address in an override is never started around.
    let fixture = Fixture::new("user_mcp_bad_name");
    assert_eq!(
        fixture.driver().health().await.status.state,
        BackendState::Unavailable
    );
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

    for scenario in [
        "auth_refused",
        "auth_missing",
        "auth_api_key",
        "auth_tools_enabled",
    ] {
        let fixture = Fixture::new(scenario);
        let health = fixture.driver().health().await;
        assert_eq!(health.status.state, BackendState::Unavailable, "{scenario}");
        assert_eq!(health.status.reason.as_deref(), Some(AUTH_UNAVAILABLE));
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
