import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { on, once } from "node:events";
import { mkdtemp, realpath, rename, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { setTimeout } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { WebSocketServer } from "ws";
import { acquireHostLease, selectChatHome } from "akra-tunnel-core/chat";

const desktop = fileURLToPath(new URL("../../", import.meta.url));
const electron = createRequire(new URL("../../package.json", import.meta.url))("electron");
const parent = await realpath(tmpdir());
const root = await mkdtemp(join(parent, "akra-web-host-smoke-"));
const endpoint = process.platform === "win32" ? "\\\\.\\pipe\\akra-web-host-smoke-" + process.pid : join(root, "gateway.sock");
const daemon = createServer();
const sockets = new WebSocketServer({ server: daemon });
const children = new Set();
const registered = new Set();
let allowRegistration = true;
let generation = 0;
daemon.listen(endpoint);
await once(daemon, "listening");
sockets.on("connection", (ws, request) => {
  assert.equal(request.url, "/host/akra-control");
  ws.on("close", () => registered.delete(ws));
  ws.on("message", raw => {
    const message = JSON.parse(raw.toString());
    if (message.method === "akra/delegationDriver/register") {
      assert.deepEqual(message.params, { protocolVersion: 1, role: "webHost", accountBoundSubmit: true, nativeWebApproval: true });
      if (allowRegistration) registered.add(ws);
      ws.send(JSON.stringify({ jsonrpc: "2.0", id: message.id,
        ...(allowRegistration
          ? { result: { protocolVersion: 1, generation: String(++generation) } }
          : { error: { code: -32602, message: "fixture registration refused" } }),
      }));
    }
  });
});

async function launch() {
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) =>
    !["ELECTRON_RUN_AS_NODE", "ELECTRON_RENDERER_URL", "NODE_OPTIONS", "AKRA_DESKTOP_TUNNEL_RECEIPT"].includes(key.toUpperCase())));
  const child = spawn(electron, [desktop, "--akra-web-host"], {
    cwd: desktop, windowsHide: true, stdio: ["ignore", "ignore", "inherit", "ipc"],
    env: { ...env, AKRA_WEB_HOST_DESKTOP_DATA: join(root, "desktop-data"), AKRA_HOME: join(root, "akra"),
      AKRA_TUNNEL_HOME: join(root, "tunnel"), AKRA_GATEWAY_ENDPOINT: endpoint },
  });
  children.add(child);
  const exit = once(child, "exit");
  child.once("exit", () => children.delete(child));
  async function message() {
    const reply = once(child, "message", { signal: AbortSignal.timeout(7_500) });
    return (await Promise.race([reply, exit.then(([code]) => {
      throw new Error("Web Host exited before replying (" + code + ")");
    })]))[0];
  }
  const initial = await message();
  let nextId = 0;
  return {
    child, initial, exit,
    async status() {
      const result = message();
      child.send({ id: ++nextId, operation: "status" });
      return await result;
    },
    async shutdown() {
      child.send({ id: ++nextId, operation: "shutdown" });
      assert.deepEqual(await exit, [0, null]);
    },
  };
}

async function waitForRegistered(host) {
  for (let attempt = 0; attempt < 35; attempt++) {
    const status = await host.status();
    if (status.registered) return;
    await setTimeout(50);
  }
  throw new Error("Web Host did not register");
}

async function observe(socket) {
  const messages = on(socket, "message", { signal: AbortSignal.timeout(5_000) });
  socket.send(JSON.stringify({ jsonrpc: "2.0", id: "fixture-observe", method: "akra/delegationDriver/observe",
    params: { jobId: "fixture-not-submitted" } }));
  for await (const [raw] of messages) {
    const reply = JSON.parse(raw.toString());
    if (reply.id === "fixture-observe") return reply;
  }
  throw new Error("Web Host did not answer the reverse request");
}

async function verifyReverseRoute() {
  assert.equal(registered.size, 1);
  assert.deepEqual(await observe([...registered][0]), {
    jsonrpc: "2.0", id: "fixture-observe",
    result: { delivery: "uncertain", phase: "unreachable", reason: "chat_job_missing" },
  });
}

try {
  // Model a profile whose journal was already moved by Desktop. Native rename
  // is unnecessary for this isolated setup with no concurrent writer.
  const journalHome = join(root, "desktop-data", "chat-host");
  const journal = await selectChatHome({
    sourceHome: join(root, "tunnel"), destinationHome: journalHome,
    renameNoReplace: rename,
  });
  assert.equal(journal.state, "migrated");
  await journal.lease.release();

  const first = await launch();
  assert.deepEqual(first.initial, { status: "ready" });
  await waitForRegistered(first);
  await verifyReverseRoute();

  const duplicate = await launch();
  assert.deepEqual(duplicate.initial, { status: "busy" });
  assert.deepEqual(await duplicate.exit, [0, null]);
  await verifyReverseRoute();

  assert.equal(await acquireHostLease(journalHome), null);
  allowRegistration = false;
  const reconnection = once(sockets, "connection", { signal: AbortSignal.timeout(5_000) });
  [...registered][0].terminate();
  const [refused] = await reconnection;
  assert.equal((await observe(refused)).error?.message, "Chat driver registration is unavailable");
  assert.equal((await first.status()).registered, false);
  const released = await acquireHostLease(journalHome);
  assert.ok(released, "the disconnected driver still owns the journal");
  await released.release();

  allowRegistration = true;
  refused.terminate();
  await waitForRegistered(first);
  await verifyReverseRoute();
  await first.shutdown();
  const replacement = await launch();
  assert.deepEqual(replacement.initial, { status: "ready" });
  await waitForRegistered(replacement);
  await verifyReverseRoute();
  await replacement.shutdown();
  console.log("Independent Web Host: local reverse RPC, exclusive browser profile, disconnect, and replacement passed.");
} finally {
  await Promise.all([...children].map(child => {
    const exited = once(child, "exit");
    child.kill();
    return exited;
  }));
  for (const ws of sockets.clients) ws.terminate();
  sockets.close();
  daemon.close();
  const resolved = await realpath(root);
  if (dirname(resolved) === parent && basename(resolved).startsWith("akra-web-host-smoke-")) {
    await rm(resolved, { recursive: true, force: true, maxRetries: 6 });
  }
}
