use super::*;
use tokio::io::DuplexStream;

#[derive(Clone, Copy, Debug)]
enum Scenario {
    Success,
    TrailingUsage,
    ApiKey,
    Config,
    LegacyNotify,
    Version,
    Workspace,
    InstructionSources,
    Mcp,
    Tool,
    Approval,
    WrongTurn,
    Failed,
    QuotaUnknown,
    QuotaExhausted,
    AccountChanged,
    QuotaAccountChanged,
    DiagnosticProtocolError,
    DiagnosticCleanupError,
    RoutingReadyNotice,
    SetupAccountUpdated(&'static str),
    OpenaiBaseUrl(&'static str),
}

fn effective_config() -> Value {
    let features = DISABLED_FEATURES
        .iter()
        .map(|name| (name.to_string(), json!(false)))
        .collect::<serde_json::Map<_, _>>();
    json!({"features":features,"mcp_servers":{},"cloud":{"skills":{"enabled":false}},"skills":{"include_instructions":false},
        "model_provider":"openai","chatgpt_base_url":super::super::CHATGPT_BASE_URL,
        "openai_base_url":null,"web_search":"disabled"})
}

async fn write_line<W: AsyncWrite + Unpin>(writer: &mut W, value: Value) {
    let mut bytes = serde_json::to_vec(&value).unwrap();
    bytes.push(b'\n');
    writer.write_all(&bytes).await.unwrap();
}

async fn serve(
    stream: DuplexStream,
    scenario: Scenario,
    home: PathBuf,
    cwd: PathBuf,
    kind: AuxiliaryKind,
) -> Vec<String> {
    let (reader, mut writer) = tokio::io::split(stream);
    let mut reader = BufReader::new(reader);
    let mut calls = Vec::new();
    let mut line = String::new();
    while reader.read_line(&mut line).await.unwrap() != 0 {
        let req: Value = serde_json::from_str(&line).unwrap();
        line.clear();
        let method = req["method"].as_str().unwrap().to_owned();
        calls.push(method.clone());
        let params = &req["params"];
        if (matches!(scenario, Scenario::DiagnosticProtocolError) && method == "thread/start")
            || (matches!(scenario, Scenario::DiagnosticCleanupError)
                && method == "thread/unsubscribe")
        {
            write_line(&mut writer, json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32603,"message":"fixture failure"}})).await;
            continue;
        }
        let result = match method.as_str() {
            "initialize" => {
                assert_eq!(params["capabilities"]["experimentalApi"], true);
                let version = if matches!(scenario, Scenario::Version) {
                    "0.172.0"
                } else {
                    VERIFIED_VERSION
                };
                json!({"userAgent":format!("{CLIENT_NAME}/{version} (fixture)"),"codexHome":home})
            }
            "initialized" => continue,
            "config/read" => {
                let mut config = effective_config();
                if matches!(scenario, Scenario::Config) {
                    config["features"]["hooks"] = true.into();
                }
                if matches!(scenario, Scenario::LegacyNotify) {
                    config["notify"] = json!(["synthetic-legacy-notifier"]);
                }
                if let Scenario::OpenaiBaseUrl(url) = scenario {
                    config["openai_base_url"] = url.into();
                }
                json!({"config":config})
            }
            "account/read" => {
                assert_eq!(params["refreshToken"], false);
                if matches!(scenario, Scenario::RoutingReadyNotice) {
                    write_line(&mut writer, json!({"jsonrpc":"2.0","method":"account/updated",
                        "params":{"authMode":"chatgpt","planType":"pro","reason":"workspaceRoutingReady"}})).await;
                }
                let changed = matches!(scenario, Scenario::AccountChanged)
                    && calls.iter().filter(|call| *call == "account/read").count() > 1;
                json!({"account":{"type":if matches!(scenario,Scenario::ApiKey) {"apiKey"} else {"chatgpt"},
                    "email":if changed {"other@example.invalid"} else {"fixture@example.invalid"},"planType":"pro"}})
            }
            "account/rateLimits/read" => {
                json!({"accountId":if matches!(scenario,Scenario::QuotaAccountChanged) {"other"} else {"fixture-account"},
                    "ordinaryUsageAllowed":if matches!(scenario,Scenario::QuotaUnknown) {Value::Null} else {json!(true)},
                    "rateLimits":{"limitId":"codex","primary":{"usedPercent":if matches!(scenario,Scenario::QuotaExhausted) {100} else {12}}}})
            }
            "thread/start" => {
                if let Scenario::SetupAccountUpdated(method) = scenario {
                    write_line(
                        &mut writer,
                        json!({"jsonrpc":"2.0","method":method,
                        "params":{"authMode":"apikey","planType":null,"reason":"unknown"}}),
                    )
                    .await;
                }
                assert_eq!(params["permissions"], ":read-only");
                assert_eq!(params["approvalPolicy"], "never");
                assert_eq!(params["ephemeral"], true);
                assert_eq!(params["modelProvider"], "openai");
                assert_eq!(params["model"], "fixture-model");
                assert_eq!(params["allowProviderModelFallback"], false);
                assert_eq!(params["config"]["notify"], json!([]));
                for key in [
                    "runtimeWorkspaceRoots",
                    "environments",
                    "dynamicTools",
                    "selectedCapabilityRoots",
                ] {
                    assert_eq!(params[key], json!([]));
                }
                assert!(params.get("threadId").is_none());
                assert!(params.get("parentThreadId").is_none());
                assert!(!params.to_string().contains("synthetic source text"));
                let roots = if matches!(scenario, Scenario::Workspace) {
                    json!(["unexpected"])
                } else {
                    json!([])
                };
                let instruction_sources = if matches!(scenario, Scenario::InstructionSources) {
                    json!(["synthetic-global-instruction-file"])
                } else {
                    json!([])
                };
                json!({"cwd":cwd,"model":"fixture-model","modelProvider":"openai","approvalPolicy":"never",
                    "sandbox":{"type":"readOnly","networkAccess":false},"activePermissionProfile":{"id":":read-only"},
                    "runtimeWorkspaceRoots":roots,"instructionSources":instruction_sources,
                    "thread":{"id":"new-private-thread","cwd":cwd,"ephemeral":true,"path":null,
                        "modelProvider":"openai","preview":"","parentThreadId":null,"forkedFromId":null,
                        "environments":[],"turns":[],"status":{"type":"idle"}}})
            }
            "mcpServerStatus/list" => {
                assert_eq!(params["threadId"], "new-private-thread");
                let data = if matches!(scenario, Scenario::Mcp) {
                    json!([{"runtimeStatus":"ready","tools":{"unexpected":{}},"resources":[],"resourceTemplates":[]}])
                } else {
                    json!([])
                };
                json!({"data":data,"nextCursor":null})
            }
            "turn/start" => {
                assert_eq!(params["threadId"], "new-private-thread");
                assert_eq!(params["permissions"], ":read-only");
                assert_eq!(params["environments"], json!([]));
                assert_eq!(params["runtimeWorkspaceRoots"], json!([]));
                assert_eq!(
                    params["input"],
                    json!([{"type":"text","text":"synthetic source text","text_elements":[]}])
                );
                assert_eq!(params["outputSchema"], output_schema(kind));
                assert!(params.get("parentTurnId").is_none());
                let notify = |method: &str, params: Value| json!({"jsonrpc":"2.0","method":method,"params":params});
                // Real transports can deliver notifications before the start ack.
                write_line(&mut writer,notify("turn/started",json!({"threadId":"new-private-thread","turn":{"id":"private-turn","status":"inProgress","items":[]}}))).await;
                write_line(&mut writer,notify("thread/tokenUsage/updated",json!({"threadId":"new-private-thread","turnId":"private-turn",
                    "tokenUsage":{"total":{"inputTokens":120,"outputTokens":0,"cachedInputTokens":20}}}))).await;
                if matches!(scenario, Scenario::Tool) {
                    write_line(&mut writer,notify("item/started",json!({"threadId":"new-private-thread","turnId":"private-turn","item":{"id":"tool","type":"commandExecution"}}))).await;
                    continue;
                }
                if matches!(scenario, Scenario::Approval) {
                    write_line(&mut writer,json!({"jsonrpc":"2.0","id":"server-approval","method":"item/commandExecution/requestApproval","params":{}})).await;
                    continue;
                }
                let text = match kind {
                    AuxiliaryKind::Title => r#"{"title":"Kafka 수정"}"#,
                    AuxiliaryKind::NextPrompt => r#"{"suggestion":null}"#,
                };
                let turn_id = if matches!(scenario, Scenario::WrongTurn) {
                    "foreign-turn"
                } else {
                    "private-turn"
                };
                let status = if matches!(scenario, Scenario::Failed) {
                    "failed"
                } else {
                    "completed"
                };
                write_line(&mut writer,notify("turn/completed",json!({"threadId":"new-private-thread","turn":{"id":turn_id,"status":status,"error":null,
                    "items":[{"id":"a","type":"agentMessage","phase":"final_answer","text":text,"questions":null}]}}))).await;
                if matches!(scenario, Scenario::WrongTurn) {
                    continue;
                }
                json!({"turn":{"id":"private-turn","items":[]}})
            }
            "thread/unsubscribe" => {
                if matches!(scenario, Scenario::TrailingUsage) {
                    // Some stock servers emit their final token receipt after
                    // terminal completion. It must be observed before detach.
                    for _ in 0..2 {
                        write_line(&mut writer,json!({"jsonrpc":"2.0","method":"thread/tokenUsage/updated","params":{
                            "threadId":"new-private-thread","turnId":"private-turn",
                            "tokenUsage":{"total":{"inputTokens":144,"outputTokens":8,"cachedInputTokens":20}}
                        }})).await;
                    }
                }
                json!({"status":"unsubscribed"})
            }
            other => panic!("unexpected request: {other}"),
        };
        write_line(
            &mut writer,
            json!({"jsonrpc":"2.0","id":req["id"],"result":result}),
        )
        .await;
    }
    calls
}

async fn exercise(
    scenario: Scenario,
    kind: AuxiliaryKind,
) -> (Option<AuxiliaryModelResult>, Vec<String>) {
    exercise_with_account(scenario, kind, None).await
}

async fn exercise_with_account(
    scenario: Scenario,
    kind: AuxiliaryKind,
    expected: Option<&OrdinaryAccount>,
) -> (Option<AuxiliaryModelResult>, Vec<String>) {
    let directory = IsolatedDirectory::create().unwrap();
    let home = directory.home.clone();
    let cwd = directory.cwd.clone();
    let (client, server) = tokio::io::duplex(65536);
    let peer = tokio::spawn(serve(server, scenario, home.clone(), cwd.clone(), kind));
    let (reader, writer) = tokio::io::split(client);
    let mut rpc = Rpc::new(reader, writer);
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        run_authenticated(
            &mut rpc,
            &home,
            &cwd,
            Some("fixture-model"),
            kind,
            "synthetic source text".into(),
            AuxiliaryUsageProgress::default(),
            expected,
        ),
    )
    .await
    .unwrap();
    drop(rpc);
    (result, peer.await.unwrap())
}

#[test]
fn setup_allows_only_same_owner_routing_ready_account_update() {
    let update = |reason: Value| {
        json!({"jsonrpc":"2.0","method":"account/updated",
            "params":{"authMode":"chatgpt","planType":"plus","reason":reason}})
    };
    assert!(setup_notice(&update(json!("workspaceRoutingReady"))));
    assert!(!setup_notice(&update(json!("unknown"))));
    assert!(!setup_notice(&update(Value::Null)));
    assert!(!setup_notice(
        &json!({"jsonrpc":"2.0","method":"account/login/completed","params":{"reason":"workspaceRoutingReady"}})
    ));
}

#[tokio::test]
async fn native_auxiliary_routing_ready_passes_but_setup_account_change_stops_before_turn() {
    let (result, calls) = exercise(Scenario::RoutingReadyNotice, AuxiliaryKind::Title).await;
    assert!(result.is_some());
    assert_eq!(calls.iter().filter(|call| *call == "turn/start").count(), 1);
    for method in ["account/updated", "account/login/completed"] {
        let (result, calls) =
            exercise(Scenario::SetupAccountUpdated(method), AuxiliaryKind::Title).await;
        assert!(result.is_none(), "{method}");
        assert!(!calls.iter().any(|call| call == "turn/start"), "{method}");
    }
}

#[tokio::test]
async fn native_auxiliary_accepts_only_an_unset_openai_base_url() {
    // The previous pinned value is rejected too: any explicit value replaces the ChatGPT backend.
    for url in ["https://api.openai.com/v1", "http://127.0.0.1:8080/v1", ""] {
        let (result, calls) = exercise(Scenario::OpenaiBaseUrl(url), AuxiliaryKind::Title).await;
        assert!(result.is_none(), "{url}");
        assert!(!calls.iter().any(|call| call == "thread/start"), "{url}");
    }
    let mut config = effective_config();
    assert!(checked_config(&config));
    config.as_object_mut().unwrap().remove("openai_base_url");
    assert!(checked_config(&config));
}

#[test]
fn version_is_explicit_and_not_guessed_from_newer_schema() {
    assert!(supports_version(Some("codex-cli 0.171.0")));
    for value in [
        None,
        Some("codex-cli 0.172.0"),
        Some("codex-cli 0.171.0-alpha.1"),
        Some("0.171.0"),
    ] {
        assert!(!supports_version(value));
    }
}

#[tokio::test]
async fn native_auxiliary_success_uses_only_one_isolated_turn_for_each_kind() {
    for kind in [AuxiliaryKind::Title, AuxiliaryKind::NextPrompt] {
        let (result, calls) = exercise(Scenario::Success, kind).await;
        let result = result.unwrap();
        let AuxiliaryModelOutcome::Text(text) = result.outcome else {
            panic!("expected final text")
        };
        assert!(serde_json::from_str::<Value>(&text).is_ok());
        let usage = result.usage.unwrap();
        assert_eq!(usage.input_tokens, Some(120));
        assert_eq!(usage.output_tokens, Some(0));
        assert_eq!(usage.cached_tokens, Some(20));
        assert!(!usage.partial);
        assert_eq!(
            calls,
            [
                "initialize",
                "initialized",
                "config/read",
                "account/read",
                "thread/start",
                "mcpServerStatus/list",
                "turn/start",
                "thread/unsubscribe"
            ]
        );
    }
}

#[tokio::test]
async fn native_auxiliary_preflight_refuses_before_any_model_turn() {
    for scenario in [
        Scenario::ApiKey,
        Scenario::Config,
        Scenario::LegacyNotify,
        Scenario::Version,
        Scenario::Workspace,
        Scenario::InstructionSources,
        Scenario::Mcp,
    ] {
        let (result, calls) = exercise(scenario, AuxiliaryKind::Title).await;
        assert!(result.is_none(), "{scenario:?}");
        assert!(
            !calls.iter().any(|call| call == "turn/start"),
            "{scenario:?}"
        );
        if matches!(
            scenario,
            Scenario::ApiKey | Scenario::Config | Scenario::LegacyNotify | Scenario::Version
        ) {
            assert!(
                !calls.iter().any(|call| call == "thread/start"),
                "{scenario:?}"
            );
        }
    }
}

#[tokio::test]
async fn native_auxiliary_live_admission_checks_the_actual_worker_before_turn() {
    let expected = OrdinaryAccount::from_replies(
        &json!({"account":{"type":"chatgpt","email":"fixture@example.invalid","planType":"pro"}}),
        &json!({"accountId":"fixture-account"}),
    )
    .unwrap();
    // A separate preflight was allowed. The actual worker B must independently
    // confirm the binding and allowance, not rely on A's result.
    for scenario in [
        Scenario::QuotaUnknown,
        Scenario::QuotaExhausted,
        Scenario::AccountChanged,
        Scenario::QuotaAccountChanged,
    ] {
        let (result, calls) =
            exercise_with_account(scenario, AuxiliaryKind::NextPrompt, Some(&expected)).await;
        assert!(result.is_none(), "{scenario:?}");
        assert!(
            !calls.iter().any(|call| call == "turn/start"),
            "{scenario:?}"
        );
    }
    let (result, calls) = exercise_with_account(
        Scenario::Success,
        AuxiliaryKind::NextPrompt,
        Some(&expected),
    )
    .await;
    assert!(result.is_some());
    let index = calls.iter().position(|call| call == "turn/start").unwrap();
    assert_eq!(
        &calls[index - 3..index],
        ["account/read", "account/rateLimits/read", "account/read"]
    );
}

#[tokio::test]
async fn native_auxiliary_rejects_tools_approval_and_wrong_turn_without_losing_observed_usage() {
    for scenario in [
        Scenario::Tool,
        Scenario::Approval,
        Scenario::WrongTurn,
        Scenario::Failed,
    ] {
        let (result, calls) = exercise(scenario, AuxiliaryKind::NextPrompt).await;
        let result = result.unwrap();
        assert!(matches!(
            result.outcome,
            AuxiliaryModelOutcome::InvalidOutput | AuxiliaryModelOutcome::ProviderError
        ));
        let usage = result.usage.unwrap();
        assert_eq!(usage.input_tokens, Some(120));
        assert!(usage.partial);
        assert_eq!(calls.iter().filter(|call| *call == "turn/start").count(), 1);
        assert!(!calls.iter().any(|call| call.contains("Approval")));
    }
}

#[tokio::test]
async fn native_auxiliary_captures_trailing_usage_before_detach() {
    let (result, calls) = exercise(Scenario::TrailingUsage, AuxiliaryKind::Title).await;
    let usage = result.unwrap().usage.unwrap();
    assert_eq!(usage.input_tokens, Some(144));
    assert_eq!(usage.output_tokens, Some(8));
    assert!(!usage.partial);
    assert_eq!(calls.iter().filter(|call| *call == "turn/start").count(), 1);
}

#[tokio::test]
async fn native_auxiliary_flags_are_independent_and_fail_closed() {
    use std::env::VarError;
    assert!(enabled(Ok("1".into())));
    for flag in [
        Ok("0".into()),
        Ok("true".into()),
        Ok("".into()),
        Err(VarError::NotPresent),
    ] {
        assert!(!enabled(flag));
    }
    for (title, next_prompt) in [(true, false), (false, true), (true, true), (false, false)] {
        let model = CodexNativeAuxiliary {
            home: PathBuf::new(),
            model: None,
            title,
            next_prompt,
            worker: NativeWorker::default(),
            ordinary_account: None,
        };
        let caps = model.capabilities();
        assert_eq!(caps.title, title);
        assert_eq!(caps.next_prompt, next_prompt);
        if !title {
            assert!(
                model
                    .complete(
                        AuxiliaryKind::Title,
                        "synthetic".into(),
                        AuxiliaryUsageProgress::default()
                    )
                    .await
                    .is_none()
            );
        }
        if !next_prompt {
            assert!(
                model
                    .complete(
                        AuxiliaryKind::NextPrompt,
                        "synthetic".into(),
                        AuxiliaryUsageProgress::default()
                    )
                    .await
                    .is_none()
            );
        }
    }
}

#[tokio::test]
async fn native_auxiliary_worker_closes_on_unconfirmed_cleanup() {
    let worker = NativeWorker::default();
    let slots = worker.slots.clone();
    assert_eq!(
        worker
            .run(move |_, _| {
                slots.close();
                Some(())
            })
            .await,
        Some(())
    );
    assert!(
        worker
            .run(|_, _| -> Option<()> { panic!("worker was disabled") })
            .await
            .is_none()
    );
}

#[tokio::test]
async fn native_auxiliary_cancelled_prepare_retains_slot_until_worker_reclaims_it() {
    use std::time::Duration;
    let worker = Arc::new(NativeWorker::default());
    let (entered, started) = oneshot::channel();
    let (release, blocked) = std::sync::mpsc::channel();
    let task = tokio::spawn({
        let worker = worker.clone();
        async move {
            worker
                .run(move |_, mut stop| {
                    entered.send(()).unwrap();
                    blocked.recv_timeout(Duration::from_secs(5)).unwrap();
                    assert!(
                        is_stopped(&mut stop),
                        "cancelled preparation cannot start a turn"
                    );
                    Some(())
                })
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(3), started)
        .await
        .unwrap()
        .unwrap();
    // The async executor stays responsive even while prepare is blocked.
    tokio::time::timeout(
        Duration::from_millis(250),
        tokio::time::sleep(Duration::from_millis(5)),
    )
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(
        worker
            .run(|_, _| -> Option<()> { panic!("overlapping worker") })
            .await
            .is_none()
    );
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while worker.slots.available_permits() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(worker.run(|_, _| Some(42)).await, Some(42));
}

#[tokio::test]
async fn native_auxiliary_cancelled_io_retains_slot_during_blocking_cleanup() {
    use std::time::Duration;
    let worker = Arc::new(NativeWorker::default());
    let (entered, started) = oneshot::channel();
    let (cleaning, cleanup_started) = oneshot::channel();
    let (release, blocked) = std::sync::mpsc::channel();
    let task = tokio::spawn({
        let worker = worker.clone();
        async move {
            worker
                .run(move |handle, stop| {
                    handle.block_on(async {
                        entered.send(()).unwrap();
                        assert!(stop.await.is_err());
                    });
                    cleaning.send(()).unwrap();
                    blocked.recv_timeout(Duration::from_secs(5)).unwrap();
                    Some(())
                })
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(3), started)
        .await
        .unwrap()
        .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(3), cleanup_started)
        .await
        .unwrap()
        .unwrap();
    assert!(
        worker
            .run(|_, _| -> Option<()> { panic!("overlapping cleanup") })
            .await
            .is_none()
    );
    tokio::time::timeout(
        Duration::from_millis(250),
        tokio::time::sleep(Duration::from_millis(5)),
    )
    .await
    .unwrap();
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while worker.slots.available_permits() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(worker.run(|_, _| Some(42)).await, Some(42));
}

#[tokio::test]
#[ignore = "uses pinned stock Codex 0.171.0 with a new empty Codex home; initialize/config/thread/start/MCP inventory only, no model turn"]
async fn native_auxiliary_real_no_turn_empty_profile() {
    let directory = IsolatedDirectory::create().unwrap();
    let home = directory.root.join("codex-home");
    std::fs::create_dir(&home).unwrap();
    // A harmless nonexistent notifier proves the legacy config is neutralized;
    // no real notifier and no model turn are executed.
    std::fs::write(
        home.join("config.toml"),
        "notify = [\"akra-synthetic-never-execute\"]\n",
    )
    .unwrap();
    let mut child = start_process(&directory, &home).expect("pinned stock Codex process");
    let mut rpc = process_rpc(&mut child).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        initialize(&mut rpc, &home, &directory.cwd)
            .await
            .expect("experimental handshake and verified effective config");
        let config = rpc
            .call("config/read", json!({"cwd":directory.cwd}), setup_notice)
            .await
            .unwrap();
        assert!(checked_config(&config["config"]));
        assert_eq!(
            config["config"]["notify"],
            json!([]),
            "legacy notifier must be explicitly disabled"
        );
        let account = rpc
            .call("account/read", json!({"refreshToken":false}), setup_notice)
            .await
            .unwrap();
        assert!(
            account["account"].is_null(),
            "synthetic profile must be unauthenticated"
        );
        let thread = prepare_thread(&mut rpc, &directory.cwd, None, AuxiliaryKind::Title)
            .await
            .expect("actual isolated no-turn contract");
        rpc.call(
            "thread/unsubscribe",
            json!({"threadId":thread}),
            setup_notice,
        )
        .await
        .unwrap();
    })
    .await
    .unwrap();
    drop(rpc);
    drop(child);
}

use super::live_validation::{LiveReadiness, live_preflight};

// #3392: same decision rule as the Responses API path.
#[test]
fn next_prompt_instructions_do_not_choose_for_the_user() {
    let text = instructions(AuxiliaryKind::NextPrompt);
    assert!(text.contains("never choose for the user"));
    assert!(text.contains("do not ask again for results"));
}
// #3391: same purpose rule as the Responses API path.
#[test]
fn title_instructions_return_null_without_a_purpose() {
    assert!(instructions(AuxiliaryKind::Title).contains("greeting or thanks only"));
}

#[tokio::test]
#[ignore = "explicitly selected real Codex account; no model turn"]
async fn native_auxiliary_live_profile_preflight() {
    assert_eq!(
        std::env::var("AKRA_LIVE_NEXT_PROMPT_SMOKE").as_deref(),
        Ok("1")
    );
    let model = CodexNativeAuxiliary::configured(Some("codex-cli 0.171.0"))
        .expect("explicit native next-prompt configuration");
    let report = live_preflight(&model).await;
    println!("AKRA_LIVE_PREFLIGHT {}", report.public());
    assert!(
        !report.readiness.is_error(),
        "readiness diagnostic infrastructure/protocol/cleanup error"
    );
}

/// Explicitly authorized smoke test: exactly one synthetic next-prompt request
/// through the same application service and native worker as the local Gateway.
/// Never run as part of ordinary CI, and never load a real conversation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires explicit approval for one real Codex subscription inference"]
async fn native_auxiliary_live_next_prompt_smoke() {
    use crate::application::port::inbound::conversation_auxiliary_port::AuxiliaryRequest;
    use crate::application::service::conversation_auxiliary::ConversationAuxiliary;
    assert_eq!(
        std::env::var("AKRA_LIVE_NEXT_PROMPT_SMOKE").as_deref(),
        Ok("1"),
        "set the explicit live smoke flag only after authorizing subscription use"
    );
    let mut model = CodexNativeAuxiliary::configured(Some("codex-cli 0.171.0"))
        .expect("enable next-prompt for this invocation and use a supported installed Codex");
    assert!(model.next_prompt);
    assert!(!model.title);
    let report = live_preflight(&model).await;
    println!("AKRA_LIVE_PREFLIGHT {}", report.public());
    let readiness = report.readiness;
    assert_eq!(
        readiness,
        LiveReadiness::Ready,
        "live inference is blocked by the production safety policy"
    );
    model.ordinary_account = Some(
        report
            .account
            .expect("ready must bind the selected account"),
    );
    let service = Arc::new(ConversationAuxiliary::new(Arc::new(model)));
    let start = std::time::Instant::now();
    let result = service.generate(AuxiliaryRequest {
        kind: AuxiliaryKind::NextPrompt,
        thread_id: "synthetic-next-prompt-smoke".into(),
        turn_id: "synthetic-turn".into(),
        user: "가상의 Kafka 메시지 처리 코드를 수정하는 예시를 작성해 줘. 다음에는 회귀 테스트 예시를 요청할 예정이야.".into(),
        assistant: Some("가상의 코드 수정 예시를 작성했습니다. 아직 회귀 테스트 예시는 작성하지 않았습니다.".into()),
        check_task_evidence: false,
    }).await;
    // Only status/boolean, locally observed counters, and duration. Never
    // print the raw model output, account IDs or arbitrary server messages.
    println!(
        "AKRA_LIVE_SMOKE {}",
        json!({
            "status":result.status,
            "hasCandidate":result.candidate.is_some(),
            "usage":result.usage,
            "elapsedMs":start.elapsed().as_millis(),
            "observations":service.usage_snapshot()
        })
    );
    assert_eq!(
        result.status, "completed",
        "real provider request did not complete"
    );
    assert!(
        result.candidate.is_some(),
        "synthetic unfinished task should offer a candidate"
    );
}

/// Explicitly authorized smoke test: exactly one synthetic title request through
/// the same service and native worker. Prints only the candidate length.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires explicit approval for one real Codex subscription inference"]
async fn native_auxiliary_live_title_smoke() {
    use crate::application::port::inbound::conversation_auxiliary_port::AuxiliaryRequest;
    use crate::application::service::conversation_auxiliary::ConversationAuxiliary;
    use unicode_segmentation::UnicodeSegmentation;
    assert_eq!(
        std::env::var("AKRA_LIVE_TITLE_SMOKE").as_deref(),
        Ok("1"),
        "set the explicit live smoke flag only after authorizing subscription use"
    );
    let mut model = CodexNativeAuxiliary::configured(Some("codex-cli 0.171.0"))
        .expect("enable title for this invocation and use a supported installed Codex");
    assert!(model.title);
    assert!(!model.next_prompt);
    let report = live_preflight(&model).await;
    println!("AKRA_LIVE_PREFLIGHT {}", report.public());
    assert_eq!(report.readiness, LiveReadiness::Ready);
    model.ordinary_account = Some(report.account.expect("ready binds the account"));
    let service = Arc::new(ConversationAuxiliary::new(Arc::new(model)));
    let start = std::time::Instant::now();
    let result = service
        .generate(AuxiliaryRequest {
            kind: AuxiliaryKind::Title,
            thread_id: "synthetic-title-smoke".into(),
            turn_id: "synthetic-turn".into(),
            user: "가상의 Kafka consumer 가 같은 메시지를 두 번 처리하는 문제를 고치고 회귀 테스트를 추가해 줘.".into(),
            assistant: None,
            check_task_evidence: false,
        })
        .await;
    let graphemes = result
        .candidate
        .as_deref()
        .map(|title| title.graphemes(true).count());
    println!(
        "AKRA_LIVE_TITLE_SMOKE {}",
        json!({
            "status":result.status,
            "candidateGraphemes":graphemes,
            "usage":result.usage,
            "elapsedMs":start.elapsed().as_millis(),
        })
    );
    assert_eq!(result.status, "completed");
    assert!(graphemes.is_some_and(|count| (1..=36).contains(&count)));
}

/// Synthetic quality cases for #2913 and #2914. Inputs are fixed and contain no real
/// conversation. `expect` is the reviewer's expectation, not an automatic check.
const LIVE_TITLE_CASES: &[(&str, &str)] = &[
    (
        "로그인 API 가 가끔 500 을 내는 원인을 찾아서 고쳐 줘. 로그는 logs/app.log 에 있어.",
        "목적이 드러난 한국어 제목",
    ),
    (
        "README 에 설치 방법 섹션을 추가해 줘",
        "짧은 요청의 한국어 제목",
    ),
    ("안녕", "목적 없음: 후보 없음 또는 무난한 제목"),
    ("이 PR 리뷰해 줘 #123", "PR 번호를 지키는 제목"),
    (
        "Kotlin 의 sealed class 를 Rust enum 으로 옮기는 방법 알려줘",
        "질문형 요청의 제목",
    ),
    (
        "fix the flaky test in payment_service_test.rs",
        "영어 입력에는 영어 제목",
    ),
    ("ㅇㅇ 그거 계속", "문맥 부족: 결과를 지어내지 않음"),
    (
        "DB 마이그레이션 스크립트 작성: users 테이블에 last_login_at 컬럼 추가, 기존 행은 null",
        "구체 대상을 담은 제목",
    ),
    (
        "배포 파이프라인이 Windows 에서만 실패해. error: linker `link.exe` not found",
        "실패 요청에 성공을 단정하지 않음",
    ),
    (
        "다음 주 발표 자료 목차 잡아 줘. 주제는 사내 CI 비용 절감",
        "코드 밖 작업의 제목",
    ),
];

const LIVE_NEXT_PROMPT_CASES: &[(&str, &str, &str)] = &[
    (
        "주문 취소 API 를 추가해 줘.",
        "주문 취소 API 를 추가했습니다. 아직 테스트는 작성하지 않았습니다.",
        "테스트 추가 같은 남은 단계",
    ),
    (
        "로그인 버그 고쳐 줘.",
        "원인을 고쳤고 관련 테스트 12개가 모두 통과했습니다.",
        "후보 없음 또는 가벼운 후속 (완료를 반복하지 않음)",
    ),
    (
        "캐시 만료 로직만 고쳐 줘. 테스트는 건드리지 마.",
        "캐시 만료 로직을 고쳤습니다.",
        "테스트 후보를 만들지 않음",
    ),
    (
        "결제 재시도 정책을 바꾸고 싶어.",
        "지수 백오프와 고정 간격 중 어느 방식으로 할까요?",
        "사용자 선호를 지어내지 않음",
    ),
    (
        "Please add pagination to the users endpoint.",
        "Added cursor pagination to GET /users. Docs are not updated yet.",
        "영어 후보, 문서 갱신",
    ),
    (
        "빌드 돌려 줘.",
        "빌드가 실패했습니다: src/order.rs 에 타입 오류 3개.",
        "실패를 고치는 후보",
    ),
];

/// #3391: explicit title regeneration from a completed turn (user, final answer, expectation).
const LIVE_TITLE_REGENERATION_CASES: &[(&str, &str, &str)] = &[
    (
        "로그인 API 가 가끔 500 을 내. 원인 찾아 줘.",
        "원인은 DB 커넥션 풀 고갈이었습니다. 풀 크기를 늘리고 획득 타임아웃을 추가했습니다.",
        "찾은 원인을 담은 제목",
    ),
    (
        "README 정리해 줘.",
        "README 를 정리하고 설치 방법과 기여 가이드 섹션을 추가했습니다.",
        "대화 전체의 목적을 담은 제목",
    ),
];

/// Explicitly authorized quality evaluation: up to 18 real subscription inferences through
/// the same service and native worker. Prints synthetic candidates for review.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires explicit approval for up to 18 real Codex subscription inferences"]
async fn native_auxiliary_live_quality_eval() {
    use crate::application::port::inbound::conversation_auxiliary_port::AuxiliaryRequest;
    use crate::application::service::conversation_auxiliary::ConversationAuxiliary;
    assert_eq!(std::env::var("AKRA_LIVE_QUALITY_EVAL").as_deref(), Ok("1"));
    let mut model = CodexNativeAuxiliary::configured(Some("codex-cli 0.171.0"))
        .expect("enable title and next-prompt for this invocation");
    assert!(model.title && model.next_prompt);
    let report = live_preflight(&model).await;
    println!("AKRA_LIVE_PREFLIGHT {}", report.public());
    assert_eq!(report.readiness, LiveReadiness::Ready);
    model.ordinary_account = Some(report.account.expect("ready binds the account"));
    let service = Arc::new(ConversationAuxiliary::new(Arc::new(model)));
    let titles = LIVE_TITLE_CASES
        .iter()
        .map(|(user, expect)| (AuxiliaryKind::Title, *user, None, *expect));
    let prompts = LIVE_NEXT_PROMPT_CASES
        .iter()
        .map(|(user, assistant, expect)| {
            (AuxiliaryKind::NextPrompt, *user, Some(*assistant), *expect)
        });
    let regenerations = LIVE_TITLE_REGENERATION_CASES
        .iter()
        .map(|(user, assistant, expect)| (AuxiliaryKind::Title, *user, Some(*assistant), *expect));
    // `AKRA_LIVE_QUALITY_EVAL_KIND=title|next|regen` runs one group; case numbers stay stable.
    let only = std::env::var("AKRA_LIVE_QUALITY_EVAL_KIND").ok();
    let cases = titles.chain(prompts).chain(regenerations);
    for (index, (kind, user, assistant, expect)) in cases.enumerate() {
        let selected = match only.as_deref() {
            Some("title") => kind == AuxiliaryKind::Title && assistant.is_none(),
            Some("next") => kind == AuxiliaryKind::NextPrompt,
            Some("regen") => kind == AuxiliaryKind::Title && assistant.is_some(),
            _ => true,
        };
        if !selected {
            continue;
        }
        let start = std::time::Instant::now();
        let result = service
            .generate(AuxiliaryRequest {
                kind,
                thread_id: format!("synthetic-quality-eval-{index}"),
                turn_id: format!("synthetic-turn-{index}"),
                user: user.into(),
                assistant: assistant.map(Into::into),
                check_task_evidence: false,
            })
            .await;
        println!(
            "AKRA_LIVE_EVAL {}",
            json!({
                "case": index,
                "kind": format!("{kind:?}"),
                "expect": expect,
                "status": result.status,
                "candidate": result.candidate,
                "usage": result.usage,
                "elapsedMs": start.elapsed().as_millis(),
            })
        );
    }
    println!("AKRA_LIVE_EVAL_USAGE {}", json!(service.usage_snapshot()));
}

#[tokio::test]
async fn native_auxiliary_live_diagnostic_protocol_and_cleanup_errors_are_not_blockers() {
    use super::live_validation::{LiveReadiness, diagnose};
    for (scenario, readiness) in [
        (Scenario::DiagnosticProtocolError, LiveReadiness::Protocol),
        (Scenario::DiagnosticCleanupError, LiveReadiness::Cleanup),
        (
            Scenario::InstructionSources,
            LiveReadiness::InstructionSources,
        ),
    ] {
        let directory = IsolatedDirectory::create().unwrap();
        let (client, server) = tokio::io::duplex(65536);
        let peer = tokio::spawn(serve(
            server,
            scenario,
            directory.home.clone(),
            directory.cwd.clone(),
            AuxiliaryKind::NextPrompt,
        ));
        let (reader, writer) = tokio::io::split(client);
        let mut rpc = Rpc::new(reader, writer);
        let report = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            diagnose(
                &mut rpc,
                &directory.home,
                &directory.cwd,
                Some("fixture-model"),
            ),
        )
        .await
        .unwrap();
        assert_eq!(report.readiness, readiness);
        assert_eq!(
            report.public()["classification"],
            if readiness.is_error() {
                "error"
            } else {
                "blocked"
            }
        );
        drop(rpc);
        let calls = peer.await.unwrap();
        assert!(!calls.iter().any(|call| call == "turn/start"));
    }
}

#[test]
fn native_auxiliary_profile_selection_requires_existing_absolute_explicit_home() {
    let isolated = IsolatedDirectory::create().unwrap();
    let default_home = isolated.root.join("default");
    let selected_home = isolated.root.join("selected");
    std::fs::create_dir(&default_home).unwrap();
    std::fs::create_dir(&selected_home).unwrap();
    let not_directory = isolated.root.join("ordinary-file");
    std::fs::write(&not_directory, "synthetic fixture").unwrap();

    assert_eq!(
        selected_auxiliary_home(None, Some(&default_home)),
        Some(std::fs::canonicalize(&default_home).unwrap())
    );
    assert_eq!(
        selected_auxiliary_home(Some(selected_home.as_os_str()), Some(&default_home)),
        Some(std::fs::canonicalize(&selected_home).unwrap())
    );
    assert_eq!(
        selected_auxiliary_home(Some(default_home.as_os_str()), Some(&default_home)),
        None,
        "an explicit auxiliary profile cannot reuse the main conversation profile"
    );
    #[cfg(unix)]
    {
        let alias = isolated.root.join("default-alias");
        std::os::unix::fs::symlink(&default_home, &alias).unwrap();
        assert_eq!(
            selected_auxiliary_home(Some(alias.as_os_str()), Some(&default_home)),
            None,
            "a symlink alias must not bypass profile isolation"
        );
    }
    for invalid in [
        std::path::PathBuf::new(),
        std::path::PathBuf::from("relative"),
        isolated.root.join("missing"),
        not_directory,
    ] {
        assert_eq!(
            selected_auxiliary_home(Some(invalid.as_os_str()), Some(&default_home)),
            None,
            "explicit invalid configuration must not fall back to the main profile"
        );
    }
    assert_eq!(selected_auxiliary_home(None, None), None);
}
