// Needs desktop/node_modules (cd desktop && npm ci) for the ws package.
import assert from "node:assert/strict";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { DEFAULT_QUERIES, parseArgs, probe } from "./gateway-probe.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../../../..");
const scratch = mkdtempSync(join(tmpdir(), "gateway-probe-test-"));
after(() => rmSync(scratch, { recursive: true, force: true }));

/** A stand-in Gateway: it serves the kernel methods on $AKRA_HOME/run/gateway.sock and records its home. */
function fakeGateway(name, { failQuery = false } = {}) {
  const path = join(scratch, name);
  writeFileSync(path, `#!/usr/bin/env node
const { createRequire } = require("node:module");
const { mkdirSync, writeFileSync } = require("node:fs");
const { createServer } = require("node:http");
const { WebSocketServer } = createRequire(${JSON.stringify(join(root, "desktop/package.json"))})("ws");
const home = process.env.AKRA_HOME;
writeFileSync(${JSON.stringify(join(scratch, `${name}.home`))}, home);
mkdirSync(home + "/run", { recursive: true });
const server = createServer().listen(home + "/run/gateway.sock", () => console.log("akra-gateway listening on " + home));
const sockets = new WebSocketServer({ server });
sockets.on("connection", (socket) => socket.on("message", (data) => {
  const { id, method, params } = JSON.parse(String(data));
  if (method === "akra/kernel/attach") return socket.send(JSON.stringify({ jsonrpc: "2.0", id, result: { kernel: "k", workspace: params.workspace } }));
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
  assert.equal(options.gateway, "/repo/target/debug/akra-gateway");
  assert.deepEqual(options.queries, DEFAULT_QUERIES);
  assert.deepEqual(parseArgs(["--query", "sessions", "--query", "issues"], "/repo").queries, ["sessions", "issues"]);
  assert.throws(() => parseArgs(["--turn"], "/repo"), /unknown option --turn/);
  assert.throws(() => parseArgs(["--query"], "/repo"), /--query needs a value/);
});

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

test("a missing Gateway binary names the build command", { skip: process.platform === "win32" }, async () => {
  await assert.rejects(probe(parseArgs(["--gateway", join(scratch, "none")], root), root), /cargo build --bin akra-gateway/);
});
