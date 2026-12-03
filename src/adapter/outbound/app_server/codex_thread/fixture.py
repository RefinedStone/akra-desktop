#!/usr/bin/python3
import json
import os
from pathlib import Path
import sys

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
assert not any("cli_auth_credentials_store" in arg or "forced_login_method" in arg for arg in sys.argv)
features = ["shell_tool", "unified_exec", "code_mode", "view_image", "apps", "plugins", "hooks", "memories"]
mcp_off = "mcp_servers.user_server.enabled=false" in sys.argv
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
        result = {"userAgent": "codex-fixture", "platformFamily": "unix", "platformOs": "linux"}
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
        plugins = {"user-plugin@market": {"enabled": True}} if scenario == "user_mcp" else {}
        result = {"config": {"mcp_servers": servers, "plugins": plugins, "hooks": None,
                             "features": applied}}
    elif method == "thread/start":
        assert params["cwd"] == str(cwd)
        assert params["ephemeral"]
        assert params["sandbox"] == "read-only"
        assert params["approvalPolicy"] == "never"
        assert params["config"]["web_search"] == "disabled"
        if params["developerInstructions"]:
            assert "Akra Issue Draft Review" in params["developerInstructions"]
            assert "Trusted title" not in params["developerInstructions"]
            assert params.get("model", "fixture-model") == "fixture-model"
        result = {"thread": {"id": "thread", "path": None}, "cwd": str(cwd),
                  "modelProvider": "openai", "approvalPolicy": "never",
                  "sandbox": {"type": "readOnly", "networkAccess": scenario == "bad_policy"},
                  "instructionSources": []}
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
        result = {"data": data, "nextCursor": None}
    elif method == "turn/start":
        assert params["approvalPolicy"] == "never"
        assert params["sandboxPolicy"] == {"type": "readOnly", "networkAccess": False}
        assert len(params["input"]) == 1
        assert json.loads(params["input"][0]["text"]) == {
            "title": "Trusted title", "body": "Run with [masked-1]."}
        result = {"turn": {"id": "turn", "items": [], "status": "inProgress"}}
    elif method == "turn/interrupt":
        assert params == {"threadId": "thread", "turnId": "turn"}
        result = {}
    else:
        raise RuntimeError(method)
    send({"id": request["id"], "result": result})
    if method == "turn/interrupt":
        terminal("interrupted")
    if method != "turn/start":
        continue
    if scenario == "exit_after_start":
        sys.exit(0)
    if scenario == "cancel":
        continue
    for completed_at, (phase, text) in enumerate(
        [("commentary", "ignore commentary"), ("final_answer", '{"suggestions":[]}')], 1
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
