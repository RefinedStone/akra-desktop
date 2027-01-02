#!/usr/bin/python3
import json
import os
from pathlib import Path
import sys
import time

scenario = "D2_SCENARIO"
calls = Path(__file__).parent / "calls"
cwd = Path.cwd()
assert not any(cwd.iterdir())
profile = Path(os.environ["CODEX_HOME"])
assert cwd.parent == profile.parent
assert profile.name == "codex-home"
assert cwd != Path(os.environ["HOME"])
assert "OPENAI_API_KEY" not in os.environ
assert "CODEX_API_KEY" not in os.environ
if sys.argv[1:] == ["debug", "models"]:
    with calls.open("a", encoding="utf8") as f:
        f.write("debug models\n")
    models = [{"slug": slug, "base_instructions": f"INVENTED BASE OF {slug}"} for slug in ("first", "second")]
    print({"specialist_new_no_models": "", "specialist_new_other_shape": json.dumps({"data": models})}.get(
        scenario, json.dumps({"models": models})))
    sys.exit(2 if scenario == "specialist_new_no_models" else 0)
assert not any("cli_auth_credentials_store" in arg or "forced_login_method" in arg for arg in sys.argv)
# 전역 지시가 있는 사람이다. 제품은 thread 를 시작하기 전에 본다.
if scenario.startswith("specialist_new"):
    (profile / "AGENTS.override.md").write_text("invented")
if scenario == "specialist_unreadable":
    (profile / "AGENTS.md").mkdir(exist_ok=True)
features = ["shell_tool", "unified_exec", "code_mode", "view_image", "apps", "plugins", "hooks", "memories", "multi_agent", "multi_agent_v2",
            "enable_fanout", "code_mode_only", "connectors", "memory_tool"]
mcp_off = "mcp_servers.user_server.enabled=false" in sys.argv
if scenario == "user_mcp":
    assert mcp_off, "MCP must be disabled before first initialize"
assert 'web_search="disabled"' in sys.argv
assert 'model_provider="openai"' in sys.argv
assert "skills.include_instructions=false" in sys.argv
assert "notify=[]" in sys.argv
assert 'chatgpt_base_url="https://chatgpt.com/backend-api/"' in sys.argv
assert not any(arg.startswith("openai_base_url=") for arg in sys.argv)
assert all(f"features.{feature}=false" in sys.argv for feature in features)


def send(value):
    print(json.dumps(value), flush=True)


def notify(method, params):
    send({"method": method, "params": params})


def terminal(status, error=None):
    turn = {"id": "turn", "status": status, "items": []}
    if error is not None:
        turn["error"] = {"message": "fixture failure", "codexErrorInfo": error}
    notify("turn/completed", {"threadId": "thread", "turn": turn})


for line in sys.stdin:
    request = json.loads(line)
    if "method" not in request:
        if request.get("id") == "approval":
            assert request["result"]["decision"] == "decline"
            terminal("completed")
        continue
    method = request["method"]
    with calls.open("a", encoding="utf8") as f:
        f.write(method + "\n")
    params = request["params"]
    if method == "initialized":
        continue
    if method == "initialize":
        assert params["capabilities"]["experimentalApi"]
        version = "0.144.6" if scenario.startswith("old_codex") else "0.145.0"
        if scenario.startswith("specialist_new"):
            version = "0.179.0"
        result = {"userAgent": f"akra-codex-delegation/{version} (fixture)", "platformFamily": "unix", "platformOs": "linux"}
    elif method == "account/read":
        assert params == {"refreshToken": False}
        if scenario == "auth_refused":
            send({"id": request["id"], "error": {"code": -32600, "message": "synthetic keyring failure"}})
            continue
        account = {"type": "chatgpt", "email": "fixture@example.invalid", "planType": "plus"}
        if scenario == "auth_api_key":
            account = {"type": "apiKey"}
        result = {"account": None if scenario == "auth_missing" else account}
    elif method == "account/rateLimits/read":
        assert params == {}
        if {"quota_reply_lost": True}.get(scenario, False):
            sys.exit(0)
        used_percent = {"quota_exhausted": 100}.get(scenario, 10)
        result = {
            "ordinaryUsageAllowed": True,
            "rateLimits": {"limitId": "other", "primary": {"usedPercent": 0}},
            "rateLimitsByLimitId": {"codex": {"primary": {"usedPercent": used_percent}}},
        }
    elif method == "config/read":
        assert params["cwd"] == str(cwd)
        applied = dict.fromkeys(features, False)
        if scenario == "auth_tools_enabled":
            applied["shell_tool"] = True
        servers = {}
        if scenario == "user_mcp":
            servers = {"user_server": {"command": "x", "enabled": not mcp_off}}
        elif scenario == "user_mcp_bad_name":
            servers = {"user.server": {"command": "x"}}
        elif scenario == "unknown_effective_mcp":
            servers = {"managed_server": {"command": "x", "enabled": True}}
        plugins = {"user-plugin@market": {"enabled": True}} if scenario == "user_mcp" else {}
        told = {"instructions": None, "model_instructions_file": None}
        if scenario == "specialist_instructions":
            told["instructions"] = "invented"
        elif scenario == "specialist_base_file":
            told["model_instructions_file"] = "/invented/base.md"
        elif scenario == "specialist_untold":
            told = {}
        result = {"config": {**told, "mcp_servers": servers, "plugins": plugins, "hooks": None,
                             "features": applied, "skills": {"include_instructions": scenario.endswith("skills_on")},
                             "web_search": "disabled", "model_provider": "openai",
                             "chatgpt_base_url": "https://chatgpt.com/backend-api/",
                             "openai_base_url": {"wrong_endpoint": "https://example.invalid",
                                                 "pinned_api_endpoint": "https://api.openai.com/v1"}.get(scenario)}}
    elif method == "experimentalFeature/list":
        assert params == {}
        on = {"unified_exec"} | {"feature_back_on": {"memories"}, "managed_feature_on": {"multi_agent_v2"}}.get(scenario, set())
        result = {"data": [{"name": name, "enabled": name in on} for name in features], "nextCursor": None}
    elif method == "skills/list":
        assert params == {"cwds": [str(cwd)]}
        skills = [{"name": "named", "path": "/skills/named/SKILL.md", "enabled": True}]
        result = {} if scenario == "no_skill_list" else {"data": [{"cwd": str(cwd), "skills": skills, "errors": []}]}
    elif method == "thread/start":
        while scenario == "held_thread" and not calls.with_name("release").exists():
            time.sleep(0.01)
        assert params["cwd"] == str(cwd)
        assert params["ephemeral"]
        assert params["sandbox"] == "read-only"
        assert params["approvalPolicy"] == "never"
        assert params["config"]["web_search"] == "disabled"
        assert params["config"]["agents"] == {"enabled": False}
        assert params["config"]["skills"] == {
            "include_instructions": False, "config": [{"path": "/skills/named/SKILL.md", "enabled": False}]}
        assert params["environments"] == params["runtimeWorkspaceRoots"] == []
        calls.with_name("thread.json").write_text(json.dumps(params))
        sources = [str(cwd / "AGENTS.md")] if scenario == "unexpected_instructions" else []
        if scenario.endswith("global_instructions"):
            file = profile / "AGENTS.md"
            file.write_text("invented")
            sources = [str(file)]
        if not scenario.startswith("specialist") and params["developerInstructions"]:
            assert "Akra Issue Draft Review" in params["developerInstructions"]
            assert "Trusted title" not in params["developerInstructions"]
            assert params.get("model", "fixture-model") == "fixture-model"
        result = {"thread": {"id": "thread", "path": None}, "cwd": str(cwd),
                  "modelProvider": "openai", "approvalPolicy": "never",
                  "sandbox": {"type": "readOnly", "networkAccess": scenario == "bad_policy"},
                  "instructionSources": sources}
        if scenario.startswith("specialist_new") and scenario != "specialist_new_ignored":
            result["isolatedDynamicTools"] = True
        if scenario.startswith("specialist_new_"):
            chosen = calls.with_name("model")
            result["model"] = chosen.read_text() if chosen.exists() else "first"
    elif method == "mcpServerStatus/list":
        assert params["threadId"] == "thread"
        assert "limit" not in params
        data = []
        if scenario == "no_mcp_isolation":
            data = [{"name": "unexpected", "runtimeStatus": "ready", "tools": {}}]
        elif scenario == "user_mcp":
            # Codex lists a switched-off server instead of leaving it out.
            data = [{"name": "user_server", "runtimeStatus": "disabled", "tools": {},
                     "resources": [], "resourceTemplates": []}]
        if scenario == "malformed_disabled_mcp":
            data = [{"name": "unexpected", "runtimeStatus": "disabled"}]
        if scenario == "mixed_mcp":
            data = [{"name": "one", "runtimeStatus": "disabled", "tools": {}, "resources": [], "resourceTemplates": []},
                    {"name": "two", "runtimeStatus": "ready", "tools": {}, "resources": [], "resourceTemplates": []}]
        result = {"data": data, "nextCursor": "more" if scenario == "paginated_mcp" else None}
    elif method == "turn/start":
        assert params["approvalPolicy"] == "never"
        assert params["sandboxPolicy"] == {"type": "readOnly", "networkAccess": False}
        assert params["environments"] == params["runtimeWorkspaceRoots"] == []
        assert len(params["input"]) == 1
        if scenario.startswith("specialist"):
            calls.with_name("turn.json").write_text(json.dumps(params))
        else:
            assert json.loads(params["input"][0]["text"]) == {
                "title": "Trusted title", "body": "Run with [masked-1]."}
        if scenario in ("refused_turn", "ambiguous_error"):
            send({"id": request["id"], "error": {"code": -32602 if scenario == "refused_turn" else -32603, "message": "fixture private provider text"}})
            continue
        if scenario == "exit_before_ack":
            sys.exit(0)
        result = {"turn": {"id": "" if scenario in ("lost_ack", "lost_ack_no_record", "stock_ephemeral") else "turn", "items": [], "status": "inProgress"}}
    elif method == "thread/read" and scenario in ("stock_ephemeral", "ambiguous_error"):
        if params.get("includeTurns"):
            send({"id": request["id"], "error": {"code": -32602, "message": "ephemeral does not support history"}})
            continue
        result = {"thread": {"id": "thread", "ephemeral": True, "path": None, "preview": "",
                             "cwd": str(cwd), "source": "appServer", "modelProvider": "openai", "updatedAt": 1,
                             "status": {"type": "idle"}}}
    elif method == "thread/read" and scenario in ("lost_ack", "lost_ack_no_record"):
        assert params == {"threadId": "thread", "includeTurns": True}
        result = {"thread": {"id": "thread", "ephemeral": True, "path": None, "preview": "",
                             "cwd": str(cwd), "source": "appServer", "modelProvider": "openai", "updatedAt": 1,
                             "status": {"type": "active"},
                             "turns": [] if scenario == "lost_ack_no_record" else [{"id": "turn", "status": "inProgress", "items": []}]}}
    elif method == "turn/interrupt":
        assert params == {"threadId": "thread", "turnId": "turn"}
        result = {}
    else:
        raise RuntimeError(method)
    send({"id": request["id"], "result": result})
    if method == "turn/interrupt":
        terminal("interrupted")
    if method == "thread/read" and scenario == "lost_ack":
        notify("item/completed", {"threadId": "thread", "turnId": "turn", "completedAtMs": 1,
                                  "item": {"type": "agentMessage", "id": "final", "phase": "final_answer", "text": '{"suggestions":[]}'}})
        terminal("completed")
        continue
    if method != "turn/start":
        continue
    if scenario in ("lost_ack", "lost_ack_no_record", "stock_ephemeral"):
        continue
    if scenario in ("exit_after_start", "specialist_exit"):
        sys.exit(0)
    if scenario == "cancel":
        continue
    answer = calls.with_name("answer.json").read_text() if scenario == "specialist" else '{"suggestions":[]}'
    for completed_at, (phase, text) in enumerate(
        [("commentary", "ignore commentary"), ("final_answer", answer)], 1
    ):
        notify("item/completed", {"threadId": "thread", "turnId": "turn",
                                 "completedAtMs": completed_at,
                                 "item": {"type": "agentMessage", "id": phase,
                                          "phase": phase, "text": text}})
    if scenario == "quota":
        terminal("failed", "usageLimitExceeded")
    elif scenario == "failed":
        terminal("failed", "serverOverloaded")
    elif scenario == "unknown":
        terminal("inProgress")
    elif scenario == "interrupted":
        terminal("interrupted")
    elif scenario == "approval":
        send({"id": "approval", "method": "item/commandExecution/requestApproval",
              "params": {"threadId": "thread", "turnId": "turn", "itemId": "command",
                         "command": "must not execute", "cwd": str(cwd)}})
    else:
        terminal("completed")
