// 등록의 MCP 서버(번들된 browserMcp.js)를 codex 대신 띄워 frame 을 주고받는다 (plan 36 화면 시험 공용).
import { spawn } from "node:child_process";
import { join } from "node:path";
import { createInterface } from "node:readline";

export function agentUiMcp(desktopDir, sessionFile) {
  const child = spawn(process.execPath, [join(desktopDir, "out/main/browserMcp.js")], {
    env: { ...process.env, AKRA_AGENT_SESSION_FILE: sessionFile }, stdio: "pipe", windowsHide: true,
  });
  const waiting = new Map();
  createInterface({ input: child.stdout }).on("line", (line) => {
    const frame = JSON.parse(line);
    waiting.get(frame.id)?.(frame);
  });
  let id = 0;
  const request = (method, params) => new Promise((resolve, reject) => {
    const current = ++id;
    const timer = setTimeout(() => reject(new Error(`MCP ${method} timed out`)), 20_000);
    waiting.set(current, (frame) => { clearTimeout(timer); resolve(frame); });
    child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: current, method, params })}\n`);
  });
  const tool = async (name, args, threadId) => {
    const frame = await request("tools/call", { name, arguments: args, _meta: { threadId } });
    const text = frame.result?.content?.[0]?.text;
    return { ...(text ? JSON.parse(text) : { error: frame.error }), isError: frame.result?.isError === true };
  };
  const initialize = () => request("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "agent-ui-e2e", version: "1" } });
  return { child, request, tool, initialize };
}
