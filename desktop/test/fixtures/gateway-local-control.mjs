import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, realpath, rm } from "node:fs/promises";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { setTimeout } from "node:timers/promises";
import WebSocket from "ws";

assert.ok(process.argv[2], "Pass the built akra-gateway executable");
const executable = resolve(process.argv[2]);
const parent = await realpath(tmpdir());
const home = await mkdtemp(join(parent, "akra-control-"));
const env = Object.fromEntries(Object.entries(process.env).filter(([name]) =>
  !/^(?:AKRA_|CODEX_|PATH$)/i.test(name)));
// The supervisor cannot resolve Codex. The Gateway must still serve its real IPC endpoint.
Object.assign(env, { AKRA_HOME: home, CODEX_HOME: join(home, "codex"), PATH: home });
const sockets = new Set();
let child;
let exited;
try {
  const endpoint = execFileSync(executable, ["--print-endpoint"], {
    env, encoding: "utf8", windowsHide: true, timeout: 5_000,
  }).trim();
  child = spawn(executable, [], { env, windowsHide: true, stdio: ["ignore", "pipe", "inherit"] });
  exited = once(child, "exit");
  await Promise.race([
    (async () => {
      for await (const chunk of child.stdout) {
        if (chunk.toString().includes("akra-gateway listening on")) return;
      }
      throw new Error("Gateway closed before accepting connections");
    })(),
    setTimeout(8_000, undefined, { ref: false }).then(() => { throw new Error("Gateway did not become available"); }),
  ]);

  async function control() {
    const socket = new WebSocket("ws://localhost/host/akra-control", {
      createConnection: () => connect(endpoint), handshakeTimeout: 4_000,
    });
    sockets.add(socket);
    socket.on("error", () => {});
    await once(socket, "open", { signal: AbortSignal.timeout(4_000) });
    let nextId = 0;
    return async (method, params = {}) => {
      const id = ++nextId;
      const incoming = once(socket, "message", { signal: AbortSignal.timeout(4_000) });
      socket.send(JSON.stringify({ jsonrpc: "2.0", id, method, params }));
      const message = JSON.parse((await incoming)[0].toString());
      assert.equal(message.id, id);
      return message;
    };
  }

  const owner = await control();
  const observer = await control();
  const method = "akra/delegationDriver/register";
  const options = { role: "webHost", protocolVersion: 1 };
  const { result } = await owner(method, options);
  assert.equal(result.protocolVersion, 1);
  assert.equal((await observer(method, options)).error?.code, -32602);
  let state;
  for (let attempt = 0; attempt < 30; attempt++) {
    state = (await observer("akra/gateway/control/status")).result;
    if (state.codex === "unavailable") break;
    await setTimeout(50);
  }
  assert.equal(state.codex, "unavailable");
  assert.equal(state.account, "auth_required");
  assert.equal(state.driver.generation, result.generation);
  assert.equal((await observer("thread/list")).error?.data?.retryable, true);
  console.log("Gateway control: Windows pipe or Unix socket works with Codex absent, and duplicates are rejected.");
} finally {
  for (const socket of sockets) socket.terminate();
  if (child?.pid && child.exitCode === null && child.signalCode === null) child.kill();
  await exited;
  const resolved = await realpath(home);
  if (dirname(resolved) === parent && basename(resolved).startsWith("akra-control-")) {
    await rm(resolved, { recursive: true, force: true, maxRetries: 6 });
  }
}
