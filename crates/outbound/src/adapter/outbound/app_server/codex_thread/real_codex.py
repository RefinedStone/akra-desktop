#!/usr/bin/python3
"""제품이 준 인자로 실제 Codex 를 띄운다. 모델 대신 이 PC 의 서버가 답하고, 받은 요청을 sent.json 에 적는다."""
import json
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import sys
import threading

here = Path(__file__).parent
home = Path(os.environ["CODEX_HOME"])
for name, text in {
    "skills/moonstone/SKILL.md": "---\nname: moonstone\ndescription: moonstone\n---\n\nsunstone\n",
    "agents/moonstone.toml": 'name = "moonstone"\ndescription = "moonstone"\ndeveloper_instructions = "moonstone"\n',
    "memories/memory_summary.md": "moonstone\n",
    "AGENTS.md": "moonstone\n",
    "AGENTS.override.md": "moonstone\n",
    "base.md": "moonstone\n",
}.items():
    (home / name).parent.mkdir(parents=True, exist_ok=True)
    (home / name).write_text(text)

EVENTS = [
    {"type": "response.created", "response": {"id": "response"}},
    {"type": "response.output_item.done", "item": {
        "type": "message", "role": "assistant", "id": "message",
        "content": [{"type": "output_text", "text": '{"a":"b"}'}]}},
    {"type": "response.completed", "response": {"id": "response", "usage": {
        "input_tokens": 1, "output_tokens": 1, "total_tokens": 2}}},
]


class Model(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_error(426)  # WebSocket 을 거절하면 Codex 는 POST 로 보낸다.

    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        if self.path.endswith("/responses"):
            (here / "sent.json").write_bytes(body)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for event in EVENTS:
            self.wfile.write(f"event: {event['type']}\ndata: {json.dumps(event)}\n\n".encode())

    def log_message(self, *_):
        pass


server = ThreadingHTTPServer(("127.0.0.1", 0), Model)
threading.Thread(target=server.serve_forever, daemon=True).start()
local = f"http://127.0.0.1:{server.server_port}/"
# 옛 Codex 는 주소 설정을 버릴 수 있다. 밖으로 나가는 길을 닫힌 포트로 돌리고, 아래에서 적용된 주소도 본다.
closed = dict.fromkeys(["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"], "http://127.0.0.1:9")
codex = subprocess.Popen(
    ["REAL_CODEX", *sys.argv[1:], "-c", f'openai_base_url="{local}"', "-c", f'chatgpt_base_url="{local}"'],
    env={**os.environ, **closed, "NO_PROXY": "127.0.0.1"},
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
asked = {}


def forward():
    for line in sys.stdin:
        request = json.loads(line)
        asked[request.get("id")] = request.get("method")
        codex.stdin.write(line)
    codex.stdin.close()


threading.Thread(target=forward, daemon=True).start()
for line in codex.stdout:
    reply = json.loads(line)
    method = None if "method" in reply else asked.get(reply.get("id"))
    if method == "config/read":
        config = reply["result"]["config"]
        assert config["openai_base_url"] == config["chatgpt_base_url"] == local
        config["openai_base_url"] = None
        config["chatgpt_base_url"] = "https://chatgpt.com/backend-api/"
    elif method == "account/read":
        reply["result"]["account"] = {"type": "chatgpt", "email": "fixture@example.invalid", "planType": "plus"}
    print(json.dumps(reply), flush=True)
