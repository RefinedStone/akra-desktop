// Needs desktop/node_modules (cd desktop && npm ci) for the ws package.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { DEFAULT_QUERIES, parseArgs, probe } from "./gateway-probe.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../../../..");
const scratch = mkdtempSync(join(tmpdir(), "gateway-probe-test-"));
after(() => rmSync(scratch, { recursive: true, force: true }));

/**
 * A stand-in Gateway: it serves the kernel methods on $AKRA_HOME/run/gateway.sock and records its home and pid.
 * `silent` accepts the socket but never answers the WebSocket handshake.
 */
function fakeGateway(name, { failQuery = false, attachDelayMs = 0, silent = false } = {}) {
  const path = join(scratch, name);
  writeFileSync(path, `#!/usr/bin/env node
const { createRequire } = require("node:module");
const { mkdirSync, writeFileSync } = require("node:fs");
const { createServer } = require("node:http");
const { WebSocketServer } = createRequire(${JSON.stringify(join(root, "desktop/package.json"))})("ws");
const home = process.env.AKRA_HOME;
writeFileSync(${JSON.stringify(join(scratch, `${name}.home`))}, home);
writeFileSync(${JSON.stringify(join(scratch, `${name}.pid`))}, String(process.pid));
mkdirSync(home + "/run", { recursive: true });
const listening = () => console.log("akra-gateway listening on " + home);
if (${silent}) require("node:net").createServer(() => {}).listen(home + "/run/gateway.sock", listening);
const server = ${silent} ? null : createServer().listen(home + "/run/gateway.sock", listening);
const sockets = server && new WebSocketServer({ server });
sockets?.on("connection", (socket) => socket.on("message", (data) => {
  const { id, method, params } = JSON.parse(String(data));
  const attached = { jsonrpc: "2.0", id, result: { kernel: "k", workspace: params.workspace } };
  if (method === "akra/kernel/attach") return setTimeout(() => socket.send(JSON.stringify(attached)), ${attachDelayMs});
  if (${failQuery}) return socket.send(JSON.stringify({ jsonrpc: "2.0", id, error: { code: -32602, message: "bad query" } }));
  socket.send(JSON.stringify({ jsonrpc: "2.0", id, result: { type: params.query.type } }));
}));
process.on("SIGTERM", () => process.exit(0));
`);
  chmodSync(path, 0o755);
  return path;
}

test("options default to the repository, its debug Gateway, and two queries", () => {
  const options = parseArgs([], "/repo");
  assert.equal(options.workspace, "/repo");
  assert.equal(options.gateway, join("/repo", "target", "debug", "akra-gateway"));
  assert.deepEqual(options.queries, DEFAULT_QUERIES);
  assert.deepEqual(parseArgs(["--query", "sessions", "--query", "issues"], "/repo").queries, ["sessions", "issues"]);
  assert.throws(() => parseArgs(["--turn"], "/repo"), /unknown option --turn/);
  assert.throws(() => parseArgs(["--query"], "/repo"), /--query needs a value/);
  assert.throws(() => parseArgs(["--query", "issues", "--query", "issues"], "/repo"), /--query issues is given twice/);
});

const gone = (pid) => {
  try {
    process.kill(pid, 0);
    return false;
  } catch {
    return true;
  }
};

const options = (gateway, extra = {}) => ({ ...parseArgs(["--gateway", gateway, "--wait-ms", "0"], root), ...extra });

test("attaches, queries, stops the Gateway, and removes its short home", { skip: process.platform === "win32" }, async () => {
  const gateway = fakeGateway("ok-gateway");
  const result = await probe({ ...parseArgs(["--gateway", gateway, "--wait-ms", "0"], root), workspace: "/work" }, root);
  assert.equal(result.ok, true);
  assert.deepEqual(result.attach, { ok: true, result: { kernel: "k", workspace: "/work" } });
  assert.deepEqual(result.queries, { parallel: { ok: true, result: { type: "parallel" } }, planning: { ok: true, result: { type: "planning" } } });
  const home = readFileSync(join(scratch, "ok-gateway.home"), "utf8");
  assert.match(home, /^\/(private\/)?tmp\/ak\./);
  assert.equal(existsSync(home), false);
});

test("a failed query makes the result not ok", { skip: process.platform === "win32" }, async () => {
  const gateway = fakeGateway("bad-gateway", { failQuery: true });
  const result = await probe(parseArgs(["--gateway", gateway, "--wait-ms", "0", "--query", "issues"], root), root);
  assert.equal(result.ok, false);
  assert.deepEqual(result.queries.issues, { ok: false, error: { code: -32602, message: "bad query" } });
});

test("a slow attach gets its own time limit", { skip: process.platform === "win32" }, async () => {
  const gateway = fakeGateway("slow-gateway", { attachDelayMs: 300 });
  const result = await probe(options(gateway, { requestTimeoutMs: 50, attachTimeoutMs: 5_000 }), root);
  assert.equal(result.attach.ok, true);
  assert.equal(result.ok, true);
});

test("a WebSocket handshake without an answer times out and still cleans up", { skip: process.platform === "win32" }, async () => {
  const gateway = fakeGateway("silent-gateway", { silent: true });
  await assert.rejects(probe(options(gateway, { openTimeoutMs: 200 }), root), /did not accept the WebSocket in 200 ms/);
  assert.equal(existsSync(readFileSync(join(scratch, "silent-gateway.home"), "utf8")), false);
  assert.equal(gone(Number(readFileSync(join(scratch, "silent-gateway.pid"), "utf8"))), true);
});

test("SIGTERM stops the Gateway and removes the home before the probe exits", { skip: process.platform === "win32" }, async () => {
  const gateway = fakeGateway("signal-gateway");
  const script = fileURLToPath(new URL("./gateway-probe.mjs", import.meta.url));
  const child = spawn(process.execPath, [script, "--gateway", gateway, "--wait-ms", "60000"], { cwd: root, stdio: "ignore" });
  const exited = new Promise((resolveExit) => child.once("exit", (code) => resolveExit(code)));
  const pidFile = join(scratch, "signal-gateway.pid");
  while (!existsSync(pidFile)) await new Promise((wait) => setTimeout(wait, 20));
  child.kill("SIGTERM");
  assert.equal(await exited, 143);
  assert.equal(existsSync(readFileSync(join(scratch, "signal-gateway.home"), "utf8")), false);
  assert.equal(gone(Number(readFileSync(pidFile, "utf8"))), true);
});

test("a missing Gateway binary names the build command", { skip: process.platform === "win32" }, async () => {
  await assert.rejects(probe(parseArgs(["--gateway", join(scratch, "none")], root), root), /cargo build --bin akra-gateway/);
});
