use super::*;
use tokio::io::DuplexStream;

#[derive(Clone, Copy, Debug)]
enum Scenario {
    Success,
    ApiKey,
    Config,
    Version,
    Workspace,
    Mcp,
    Tool,
    Approval,
    WrongTurn,
    Failed,
}

fn effective_config() -> Value {
    let features = DISABLED_FEATURES
        .iter()
        .map(|name| (name.to_string(), json!(false)))
        .collect::<serde_json::Map<_, _>>();
    json!({"features":features,"mcp_servers":{},"cloud":{"skills":{"enabled":false}},"skills":{"include_instructions":false},
        "model_provider":"openai","chatgpt_base_url":super::super::CHATGPT_BASE_URL,
        "openai_base_url":super::super::OPENAI_BASE_URL,"web_search":"disabled"})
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
                json!({"config":config})
            }
            "account/read" => {
                assert_eq!(params["refreshToken"], false);
                json!({"account":{"type":if matches!(scenario,Scenario::ApiKey) {"apiKey"} else {"chatgpt"}}})
            }
            "thread/start" => {
                assert_eq!(params["permissions"], ":read-only");
                assert_eq!(params["approvalPolicy"], "never");
                assert_eq!(params["ephemeral"], true);
                assert_eq!(params["modelProvider"], "openai");
                assert_eq!(params["model"], "fixture-model");
                assert_eq!(params["allowProviderModelFallback"], false);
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
                json!({"cwd":cwd,"model":"fixture-model","modelProvider":"openai","approvalPolicy":"never",
                    "sandbox":{"type":"readOnly","networkAccess":false},"activePermissionProfile":{"id":":read-only"},
                    "runtimeWorkspaceRoots":roots,"instructionSources":[],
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
            "thread/unsubscribe" => json!({"status":"unsubscribed"}),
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
        ),
    )
    .await
    .unwrap();
    drop(rpc);
    (result, peer.await.unwrap())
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
        Scenario::Version,
        Scenario::Workspace,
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
            Scenario::ApiKey | Scenario::Config | Scenario::Version
        ) {
            assert!(
                !calls.iter().any(|call| call == "thread/start"),
                "{scenario:?}"
            );
        }
    }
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
        assert_eq!(result.usage.unwrap().input_tokens, Some(120));
        assert_eq!(calls.iter().filter(|call| *call == "turn/start").count(), 1);
        assert!(!calls.iter().any(|call| call.contains("Approval")));
    }
}

#[tokio::test]
#[ignore = "uses pinned stock Codex 0.171.0 with a new empty Codex home; initialize/config/thread/start/MCP inventory only, no model turn"]
async fn native_auxiliary_real_no_turn_empty_profile() {
    let directory = IsolatedDirectory::create().unwrap();
    let home = directory.root.join("codex-home");
    std::fs::create_dir(&home).unwrap();
    let mut child = start_process(&directory, &home).expect("pinned stock Codex process");
    let mut rpc = process_rpc(&mut child).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        initialize(&mut rpc, &home, &directory.cwd)
            .await
            .expect("experimental handshake and verified effective config");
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
