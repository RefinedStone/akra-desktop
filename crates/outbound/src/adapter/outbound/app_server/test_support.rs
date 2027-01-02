//! 가짜 Codex 실행 파일과, 그것을 여는 adapter 이다.
#[cfg(unix)]
use super::{
    CodexAppServerAdapter, connection::AppServerConnectionConfig,
    execution_policy::AppServerExecutionPolicy,
};
#[cfg(unix)]
use serde_json::Value;
#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
pub fn test_adapter_with_fake(fake_codex: &FakeCodex) -> CodexAppServerAdapter {
    CodexAppServerAdapter::with_configs(
        "test-client",
        "test-version",
        fake_codex.connection_config(),
        AppServerExecutionPolicy::default(),
    )
}

#[cfg(unix)]
pub struct FakeCodex {
    pub temp_dir: PathBuf,
    codex_path: PathBuf,
    log_path: PathBuf,
    scenario: String,
    marker_path: PathBuf,
    process_path: Option<std::ffi::OsString>,
}

#[cfg(unix)]
impl FakeCodex {
    pub fn install(name: &str) -> Self {
        Self::install_with_scenario(name, "")
    }

    pub fn install_with_scenario(name: &str, scenario: &str) -> Self {
        let temp_dir = unique_temp_dir(name);
        let log_path = temp_dir.join("requests.jsonl");
        let marker_path = temp_dir.join("scenario-marker");
        let codex_path =
            crate::test_utils::write_executable_script(&temp_dir, "codex", fake_codex_script());

        Self {
            temp_dir,
            codex_path,
            log_path,
            scenario: scenario.to_string(),
            marker_path,
            process_path: std::env::var_os("PATH"),
        }
    }

    pub fn connection_config(&self) -> AppServerConnectionConfig {
        let mut environment = vec![
            (
                "AKRA_FAKE_APP_SERVER_LOG".into(),
                self.log_path.as_os_str().to_owned(),
            ),
            (
                "AKRA_FAKE_APP_SERVER_SCENARIO".into(),
                self.scenario.as_str().into(),
            ),
            (
                "AKRA_FAKE_APP_SERVER_MARKER".into(),
                self.marker_path.as_os_str().to_owned(),
            ),
        ];
        if let Some(path) = &self.process_path {
            environment.push(("PATH".into(), path.clone()));
        }
        AppServerConnectionConfig::default().with_test_process(self.codex_path.clone(), environment)
    }

    pub fn logged_requests(&self) -> Vec<Value> {
        fs::read_to_string(&self.log_path)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).expect("logged request should be JSON"))
            .collect()
    }

    pub fn logged_methods(&self) -> Vec<String> {
        self.logged_requests()
            .into_iter()
            .map(|request| {
                request["method"]
                    .as_str()
                    .expect("logged request should include method")
                    .to_string()
            })
            .collect()
    }
}

#[cfg(unix)]
impl Drop for FakeCodex {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.temp_dir);
    }
}

#[cfg(unix)]
pub fn unique_temp_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock should be after epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "app-server-mod-{name}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&path).expect("temp dir should be created");
    path
}

pub fn fake_codex_script() -> &'static str {
    r#"#!/usr/bin/env python3
import json
import os
import sys
import time

log_path = os.environ.get("AKRA_FAKE_APP_SERVER_LOG")
scenario = os.environ.get("AKRA_FAKE_APP_SERVER_SCENARIO", "")
marker_path = os.environ.get("AKRA_FAKE_APP_SERVER_MARKER")

selection_peer = scenario.startswith("cli_selection")
sticky = {"model": "gpt-featured", "effort": "low"}
if scenario == "cli_selection_drift":
    sticky["effort"] = "medium"
if selection_peer and os.path.exists(log_path):
    with open(log_path, encoding="utf-8") as previous:
        for line in previous:
            record = json.loads(line)
            if record.get("method") == "fake/settings":
                sticky = record["params"]

def log_request(request):
    if not log_path:
        return
    with open(log_path, "a", encoding="utf-8") as handle:
        handle.write(json.dumps(request, sort_keys=True) + "\n")

def send(value):
    sys.stdout.write(json.dumps(value) + "\n")
    sys.stdout.flush()

def send_error(request_id, message):
    send({
        "id": request_id,
        "error": {
            "message": message,
        },
    })

def should_fail_once(expected):
    if scenario != expected:
        return False
    if not marker_path:
        return True
    if os.path.exists(marker_path):
        return False
    with open(marker_path, "w", encoding="utf-8") as handle:
        handle.write(expected)
    return True

def thread_record(thread_id, params=None):
    params = params or {}
    cwd = params.get("cwd") or os.environ.get("AKRA_CONFORMANCE_CWD") or "/repo"
    name = "Fake " + thread_id
    return {
        "id": thread_id,
        "name": name,
        "preview": "Preview for " + thread_id,
        "cwd": cwd,
        "source": "vscode",
        "modelProvider": "openai",
        "updatedAt": 1770000000,
        "path": "/tmp/" + thread_id + ".jsonl",
        "status": {"type": "idle"},
        "gitInfo": {"branch": "main"},
        "turns": [],
    }

def runtime_envelope(params, default_model):
    sandbox_type = {
        "read-only": "readOnly",
        "workspace-write": "workspaceWrite",
        "danger-full-access": "dangerFullAccess",
    }.get(params.get("sandbox"), "readOnly")
    sandbox = {"type": sandbox_type}
    roots = (params.get("config") or {}).get("sandbox_workspace_write", {}).get("writable_roots")
    if sandbox_type == "workspaceWrite" and roots is not None:
        if scenario == "evidence_root_replaced":
            os.rename(roots[0], roots[0] + ".moved")
            os.mkdir(roots[0], 0o700)
        if scenario != "evidence_root_missing":
            sandbox["writableRoots"] = roots + (["/"] if scenario == "evidence_root_broad" else [])
    return {
        "approvalPolicy": params.get("approvalPolicy") or "on-request",
        "approvalsReviewer": params.get("approvalsReviewer") or "user",
        "cwd": params.get("cwd") or os.environ.get("AKRA_CONFORMANCE_CWD") or "/repo",
        "model": params.get("model") or default_model,
        "modelProvider": "openai",
        "reasoningEffort": "medium",
        "sandbox": sandbox,
        "serviceTier": None,
    }

def send_settings(thread_id, model, cwd):
    send({
        "method": "thread/settings/updated",
        "params": {
            "threadId": thread_id,
            "threadSettings": {
                "model": model,
                "modelProvider": "openai",
                "effort": "medium",
                "serviceTier": None,
                "cwd": cwd,
                "approvalPolicy": "on-request",
                "approvalsReviewer": "user",
                "sandboxPolicy": {"type": "readOnly"},
                "activePermissionProfile": None,
                "collaborationMode": {},
            },
        },
    })

interrupted_turn = None
reads_after_interrupt = 0

for line in sys.stdin:
    request = json.loads(line)
    log_request(request)
    method = request.get("method")
    if method == "initialized" and should_fail_once("invalid_utf8_once"):
        # Let the client finish its handshake before the connection fails.
        time.sleep(0.1)
        sys.stdout.buffer.write(b"\xff\n")
        sys.stdout.flush()
    if "id" not in request:
        continue

    request_id = request["id"]
    params = request.get("params") or {}

    if method == "initialize":
        experimental = params.get("capabilities", {}).get("experimentalApi", False)
        send({
            "id": request_id,
            "result": {
                "userAgent": "codex-app-server/fake",
                "platformFamily": "unix",
                "platformOs": "linux-x64",
            },
        })
    elif method == "thread/list":
        if scenario == "fail_thread_list_always":
            send_error(request_id, "forced thread/list failure")
            continue
        if should_fail_once("fail_thread_list_once"):
            send_error(request_id, "forced one-time thread/list failure")
            continue
        send({
            "id": request_id,
            "result": {
                "data": ([thread_record("waiting-thread")] if scenario == "continuation_archived" else []) if scenario.startswith("continuation_") else [thread_record("listed-thread")],
                "nextCursor": None if scenario.startswith("continuation_") else "cursor-next",
            },
        })
    elif method == "config/read" and scenario.startswith("continuation_implementation"):
        send({"id":request_id, "result":{"config":{"model":"gpt-default","model_reasoning_effort":"low"}}})
    elif method == "model/list":
        if selection_peer:
            second = params.get("cursor") == "next-page"
            efforts = ["medium", "xhigh"] if second else ["low", "medium"]
            send({"id": request_id, "result": {
                "data": [{
                    "model": "model-B" if second else "gpt-featured",
                    "defaultReasoningEffort": "medium",
                    "supportedReasoningEfforts": [{"reasoningEffort": e} for e in efforts],
                }],
                "nextCursor": None if second else "next-page",
            }})
            continue
        if scenario.startswith("continuation_implementation"):
            if scenario == "continuation_implementation_catalog_error":
                send_error(request_id, "catalog offline")
                continue
            if scenario == "continuation_implementation_race":
                with open(log_path + ".catalog-pending", "w", encoding="utf-8") as handle:
                    handle.write("pending response")
                deadline = time.monotonic() + 10
                while not os.path.exists(log_path + ".catalog-release"):
                    if time.monotonic() > deadline:
                        raise RuntimeError("test settings writer did not release catalog")
                    time.sleep(0.01)
            send({"id":request_id,"result":{"data":[
                {"model":"gpt-default","hidden":False,"isDefault":True,"defaultReasoningEffort":"low",
                 "supportedReasoningEfforts":[{"reasoningEffort":"low"}]},
                {"model":"gpt-5.4","hidden":False,"isDefault":False,"defaultReasoningEffort":"medium",
                 "supportedReasoningEfforts":[{"reasoningEffort":"medium"},{"reasoningEffort":"ultra"}]}
            ],"nextCursor":None}})
            continue
        if scenario.startswith("cli_empty_"):
            if scenario == "cli_empty_unsupported":
                send_error(request_id, "sensitive catalog error")
                continue
            next_cursor = "next" if not params.get("cursor") or scenario == "cli_empty_loop" else None
            send({"id": request_id, "result": {"data": [] if next_cursor else [{
                "model": "test-model", "hidden": scenario == "cli_empty_hidden",
                "supportedReasoningEfforts": [{"reasoningEffort": "ultra"}],
            }], "nextCursor": next_cursor}})
            continue
        if scenario in ["planning_default_model", "planning_unsupported_default_model"]:
            if params.get("cursor") == "next-page":
                model = "gpt-applied"
                effort = "low" if scenario == "planning_unsupported_default_model" else "medium"
                next_cursor = None
            else:
                model, effort, next_cursor = "gpt-featured", "medium", "next-page"
        else:
            model, effort, next_cursor = "gpt-5.4", "medium", None
        send({
            "id": request_id,
            "result": {
                "data": [{
                    "model": model,
                    "isDefault": model == "gpt-featured",
                    "hidden": False,
                    "supportedReasoningEfforts": [{"reasoningEffort": effort}],
                }],
                "nextCursor": next_cursor,
            },
        })
    elif method == "thread/name/set":
        send({"id": request_id, "result": {}})
    elif method == "thread/unarchive":
        send({"id": request_id, "result": {"thread": thread_record(params.get("threadId"))}})
    elif method == "thread/read":
        record = thread_record(params.get("threadId", "read-thread"))
        if scenario == "cli_empty_stale":
            record["reasoningEffort"] = "low"
        if scenario == "cli_empty_read_invalid_id":
            record["id"] += " "
        if scenario == "cli_selection_busy":
            record["status"] = {"type":"active","activeFlags":[]}
        if scenario == "continuation_read_mismatch":
            record["id"] = "another-thread"
        if scenario == "continuation_cwd_mismatch":
            record["cwd"] = "/other"
        if scenario == "stream_contract_violation_unreadable" and params.get("includeTurns"):
            send_error(request_id, "forced thread/read failure")
            continue
        if scenario == "stream_contract_violation_ephemeral":
            if params.get("includeTurns"):
                send_error(request_id, "ephemeral threads do not support includeTurns")
                continue
            # The interrupt answer comes before the turn ends.
            reads_after_interrupt += 1
            if reads_after_interrupt == 1:
                record["status"] = {"type": "active", "activeFlags": []}
        if interrupted_turn and params.get("includeTurns"):
            # The interrupt answer comes before the turn ends.
            reads_after_interrupt += 1
            status = "inProgress" if reads_after_interrupt == 1 else "interrupted"
            record["turns"] = [{"id": interrupted_turn, "items": [], "status": status}]
        send({"id": request_id, "result": {"thread": record}})
    elif method == "thread/start":
        if scenario.startswith("cli_empty_"):
            if scenario == "cli_empty_lost":
                break
            result = runtime_envelope(params, "default-model")
            thread_id = "0193cbe0-ea92-7c6a-8a87-412058bfbf5a"
            if scenario == "cli_empty_blank_id":
                thread_id = " "
            if scenario == "cli_empty_noncanonical_id":
                thread_id = thread_id.upper()
            result["thread"] = thread_record(thread_id, params)
            result["reasoningEffort"] = "ultra"
            if scenario == "cli_empty_fallback":
                result["model"] = "fallback"
            if scenario == "cli_empty_missing":
                del result["reasoningEffort"]
            send({"id": request_id, "result": result})
            continue
        if scenario == "pre_thread_response_settings":
            send_settings("started-thread", "stale-before-response", params.get("cwd") or "/repo")
        send({
            "id": request_id,
            "result": {
                "thread": thread_record("started-thread", params),
                **runtime_envelope(params, "gpt-applied"),
            },
        })
    elif method == "thread/settings/update" and selection_peer:
        if scenario == "cli_selection_stable" and not experimental:
            send_error(request_id, "thread/settings/update requires experimentalApi")
            continue
        if scenario == "cli_selection_old" or (scenario == "cli_selection_lost_restore" and sticky["model"] == "model-B"):
            send_error(request_id, "settings not applied")
            continue
        sticky.update({key: params[key] for key in sticky})
        log_request({"method": "fake/settings", "params": sticky})
        send({"id": request_id, "result": {}})
    elif method == "thread/resume":
        if selection_peer:
            log_request({"method": "fake/before_resume", "params": sticky})
            sticky["model"] = params.get("model") or sticky["model"]
            record = thread_record(params["threadId"])
            if scenario == "cli_selection_busy_resume":
                record["status"] = {"type":"active","activeFlags":[]}
            send({"id": request_id, "result": {
                "thread": record,
                **runtime_envelope(params, sticky["model"]),
                "reasoningEffort": sticky["effort"],
            }})
            continue
        if scenario.startswith("continuation_implementation"):
            # Each isolated connection is a new process. Preserve the thread's prior
            # turn override on disk, as a real backend does across resume.
            with open(log_path + ".effective", encoding="utf-8") as handle:
                retained = json.load(handle)
            result = runtime_envelope(params, retained["model"])
            result["reasoningEffort"] = retained["effort"]
            result["thread"] = thread_record(params["threadId"], params)
            send({"id":request_id,"result":result})
            continue
        if scenario == "pre_thread_response_settings":
            send_settings(params.get("threadId", "resumed-thread"), "stale-before-response", params.get("cwd") or "/repo")
        send({
            "id": request_id,
            "result": {
                "thread": thread_record("another-thread" if scenario == "continuation_resume_mismatch" else params.get("threadId", "resumed-thread")),
                **runtime_envelope(params, "gpt-resumed"),
            },
        })
    elif method == "turn/start":
        if selection_peer:
            sticky.update({key: params[key] for key in sticky if key in params})
            log_request({"method": "fake/settings", "params": sticky})
        if scenario in ["fail_turn_start", "continuation_fail_turn_start", "cli_selection_error"]:
            send_error(request_id, "forced turn/start failure")
            continue
        thread_id = params.get("threadId", "started-thread")
        turn_id = "turn-" + str(request_id)
        if scenario.startswith("continuation_implementation"):
            effective = {"model":"gpt-default", "effort":"low"}
            if os.path.exists(log_path + ".effective"):
                with open(log_path + ".effective", encoding="utf-8") as handle:
                    effective = json.load(handle)
            for field in ("model", "effort"):
                if params.get(field) is not None:
                    effective[field] = params[field]
            with open(log_path + ".effective", "w", encoding="utf-8") as handle:
                json.dump(effective, handle)
        if scenario == "early_runtime_envelope":
            requested_model = params.get("model") or "gpt-applied"
            send({
                "method": "thread/settings/updated",
                "params": {
                    "threadId": thread_id,
                    "threadSettings": {
                        "model": requested_model,
                        "modelProvider": "openai",
                        "effort": params.get("effort"),
                        "serviceTier": None,
                        "cwd": "/repo",
                        "approvalPolicy": params.get("approvalPolicy") or "on-request",
                        "approvalsReviewer": params.get("approvalsReviewer") or "user",
                        "sandboxPolicy": params.get("sandboxPolicy") or {"type": "readOnly"},
                        "activePermissionProfile": None,
                        "collaborationMode": {},
                    },
                },
            })
            send({
                "method": "model/rerouted",
                "params": {
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "fromModel": requested_model,
                    "toModel": "gpt-rerouted",
                    "reason": "highRiskCyberActivity",
                },
            })
            send({
                "method": "thread/status/changed",
                "params": {
                    "threadId": thread_id,
                    "status": {
                        "type": "active",
                        "activeFlags": ["waitingOnApproval"],
                    },
                },
            })
        send({
            "id": request_id,
            "result": {
                "turn": {
                    "id": turn_id,
                },
            },
        })
        if scenario == "non_retry_error_without_end":
            send({"method": "error", "params": {
                "threadId": thread_id, "turnId": turn_id, "willRetry": False,
                "error": {"message": "forced stream failure"}}})
            continue
        if scenario.startswith("stream_contract_violation"):
            send({"method": "item/completed", "params": {"item": {"id": "unscoped"}}})
            continue
        if scenario != "early_runtime_envelope":
            send({
                "method": "item/started",
                "params": {
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "startedAtMs": 0,
                    "item": {
                        "type": "agentMessage",
                        "id": "agent-1",
                        "phase": "commentary",
                        "text": "",
                    },
                },
            })
            send({
                "method": "item/agentMessage/delta",
                "params": {
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "itemId": "agent-1",
                    "delta": "fake delta",
                },
            })
            send({
                "method": "item/completed",
                "params": {
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "completedAtMs": 1,
                    "item": {
                        "type": "agentMessage",
                        "id": "agent-1",
                        "phase": "final",
                        "text": "fake final response",
                    },
                },
            })
        if scenario == "conformance_usage_retry":
            counter = {"cachedInputTokens":0,"inputTokens":60,"outputTokens":0,"reasoningOutputTokens":0,"totalTokens":60}
            for _ in range(2):
                send({"method":"thread/tokenUsage/updated","params":{"threadId":thread_id,"turnId":turn_id,"tokenUsage":{"last":counter,"total":counter,"modelContextWindow":1000}}})
        if scenario in ["conformance_approval", "conformance_cancel_race"]:
            send({"id":"conformance-approval","method":"item/commandExecution/requestApproval","params":{
                "threadId":thread_id,"turnId":turn_id,"itemId":"command-1","startedAtMs":1,"command":"fixture only","availableDecisions":["accept","decline"]}})
            # The peer cannot complete before the approval is accepted or cancelled.
            answer = json.loads(sys.stdin.readline())
            log_request(answer)
            expected = "decline" if scenario == "conformance_cancel_race" else "accept"
            if answer.get("id") != "conformance-approval" or answer.get("result",{}).get("decision") != expected:
                sys.exit(3)
        if scenario in ["terminal_retry_completed", "conformance_usage_retry"]:
            send({
                "method": "error",
                "params": {
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "willRetry": True,
                    "error": {
                        "message": "temporary fake retry",
                        "codexErrorInfo": "serverOverloaded",
                    },
                },
            })
        terminal_status = {
            "terminal_interrupted": "interrupted",
            "cli_selection_interrupted": "interrupted",
            "cli_selection_failed": "failed",
            "terminal_failed": "failed",
            "terminal_unknown": "inProgress",
        }.get(scenario, "completed")
        terminal_turn = {
            "id": turn_id,
            "items": [],
            "status": terminal_status,
        }
        if terminal_status == "failed":
            terminal_turn["error"] = {
                "message": "forced terminal failure",
                "codexErrorInfo": "serverOverloaded",
            }
        send({
            "method": "turn/completed",
            "params": {
                "threadId": thread_id,
                "turn": terminal_turn,
            },
        })
        if should_fail_once("slow_client_disconnected_once"):
            # Another client's turn fills the pipe of the idle client. The proxy child lives until somebody
            # reads the pipe, and then its connection is gone. The sleep is longer than the drain after a turn.
            time.sleep(1)
            for _ in range(2000):
                send({"method": "item/agentMessage/delta", "params": {
                    "threadId": thread_id, "turnId": "other-client-turn", "itemId": "agent-2", "delta": "x" * 100}})
            break
    elif method == "thread/archive":
        if scenario == "fail_thread_archive":
            send_error(request_id, "forced thread/archive failure")
            continue
        send({
            "id": request_id,
            "result": {},
        })
    elif method == "turn/interrupt":
        interrupted_turn = params.get("turnId")
        send({
            "id": request_id,
            "result": {},
        })
    else:
        send({
            "id": request_id,
            "error": {
                "message": "unexpected method " + str(method),
            },
        })
"#
}
