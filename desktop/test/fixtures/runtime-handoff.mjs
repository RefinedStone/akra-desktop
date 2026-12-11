import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { access, mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import WebSocket from "ws";
import { stageManagedTunnel } from "./managed-tunnel.mjs";

assert.ok(process.argv[2], "Pass the built akra-gateway executable");
const native = resolve(process.argv[2]);
const desktop = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const electron = createRequire(new URL("../../package.json", import.meta.url))("electron");
const parent = await realpath(tmpdir());
const root = await mkdtemp(join(parent, "akra-rt-"));
const desktopData = join(root, "desktop-data");
const home = join(root, "tunnel");
const trace = join(root, "trace");
const receipt = join(root, "tunnel.json");
const firstRepo = join(root, "repo-a");
const secondRepo = join(root, "repo-b");
const env = Object.fromEntries(Object.entries(process.env).filter(([name]) =>
  !/^(?:AKRA_|CODEX_|NODE_OPTIONS$|ELECTRON_RUN_AS_NODE$|ELECTRON_RENDERER_URL$|PATH$)/i.test(name)));
Object.assign(env, {
  AKRA_HOME: join(root, "akra"), CODEX_HOME: join(root, "codex"), PATH: root,
  AKRA_GATEWAY_BIN: native, AKRA_WEB_RUNTIME_DESKTOP_DATA: desktopData,
  AKRA_TUNNEL_HOME: home, AKRA_DESKTOP_TUNNEL_RECEIPT: receipt,
});
const children = new Set();

function launch(program, args, cwd = desktop, overrides = {}) {
  const child = spawn(program, args, { env: { ...env, ...overrides }, cwd, windowsHide: true,
    stdio: ["ignore", "ignore", "inherit"] });
  const exit = once(child, "exit");
  children.add(child);
  child.once("exit", () => children.delete(child));
  return { process: child, exit };
}

function runtime(cwd, operation) {
  return JSON.parse(execFileSync(native, ["web-runtime", operation], {
    env, cwd, encoding: "utf8", windowsHide: true, timeout: 12_000, stdio: ["ignore", "pipe", "pipe"],
  }));
}

async function runtimeReady(cwd) {
  for (let attempt = 0; attempt < 40; attempt++) {
    try { return runtime(cwd, "status"); } catch { await delay(100); }
  }
  throw new Error("Runtime did not publish its private endpoint");
}

async function controlConnection(endpoint) {
  const socket = new WebSocket("ws://localhost/host/akra-control", {
    createConnection: () => connect(endpoint),
  });
  socket.on("error", () => {});
  await once(socket, "open", { signal: AbortSignal.timeout(4_000) });
  return socket;
}

async function controlRequest(socket, method, params = {}) {
  const answer = once(socket, "message", { signal: AbortSignal.timeout(4_000) });
  socket.send(JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }));
  return JSON.parse((await answer)[0].toString()).result;
}

async function registration(endpoint) {
  const socket = await controlConnection(endpoint);
  try {
    return (await controlRequest(socket, "akra/gateway/control/status")).driver?.generation;
  } finally {
    socket.terminate();
  }
}

try {
  await Promise.all([home, firstRepo, secondRepo].map(path => mkdir(path)));
  await stageManagedTunnel({ trace, receipt, runtimeStore: join(desktopData, "tunnel-runtimes") });
  const endpoint = execFileSync(native, ["--print-endpoint"], { env, encoding: "utf8", windowsHide: true }).trim();
  env.AKRA_GATEWAY_ENDPOINT = endpoint;
  launch(native, []);

  // The creator is a standalone process. Both short-lived CLI clients attach to the same runtime.
  const owner = launch(electron, [desktop, "--akra-runtime-supervisor"]);
  const initial = await runtimeReady(firstRepo);
  assert.equal(initial.supervisorPid, owner.process.pid);
  if (process.argv.includes("--rollback")) {
    const legacy = join(desktopData, "Partitions", "akra-delegated-chat-v1");
    await mkdir(legacy, { recursive: true });
    const original = join(legacy, "fixture-original");
    await writeFile(original, "original browser profile");
    const previous = await controlConnection(endpoint);
    try {
      const registrationBefore = await controlRequest(previous, "akra/delegationDriver/register",
        { role: "webHost", protocolVersion: 1 });
      assert.equal(runtime(firstRepo, "start-web").status, "unavailable");
      assert.equal(await registration(endpoint), registrationBefore.generation);
      assert.equal(runtime(firstRepo, "status").webHostPid, null);
      assert.equal(await readFile(original, "utf8"), "original browser profile");
      assert.deepEqual(await controlRequest(previous, "akra/delegationDriver/unregister"), {});
    } finally {
      previous.terminate();
    }
  }
  assert.equal(runtime(firstRepo, "start-web").status, "ok");
  assert.equal(runtime(firstRepo, "start-tunnel").status, "ok");
  const generation = await registration(endpoint);
  assert.equal(typeof generation, "string");

  if (process.argv.includes("--desktop-window")) {
    const { _electron } = await import("playwright-core");
    const client = await _electron.launch({
      executablePath: electron, args: [desktop], cwd: desktop, timeout: 15_000,
      env: { ...env, PATH: process.env.PATH, AKRA_DESKTOP_USER_DATA: desktopData, AKRA_DESKTOP_HIDDEN: "1" },
    });
    try {
      const window = await client.firstWindow({ timeout: 10_000 });
      await window.waitForFunction(() => Boolean(window.akra?.tunnel));
      const response = await window.evaluate(() => window.akra.tunnel.control({ operation: "configuration" }));
      assert.equal(response.status, "ok");
    } finally {
      await client.close();
    }
    assert.equal(await registration(endpoint), generation);
    assert.equal(runtime(firstRepo, "status").supervisorPid, owner.process.pid);
    console.log("The Desktop window attached to the running Tunnel supervisor and quit without changing its ownership.");
  }

  const competing = launch(electron, [desktop, "--akra-runtime-supervisor"], secondRepo);
  assert.deepEqual(await competing.exit, [0, null]);
  const firstStatus = runtime(firstRepo, "status");
  const reattached = runtime(secondRepo, "status");
  assert.deepEqual(reattached, firstStatus);
  assert.equal(reattached.supervisorPid, owner.process.pid);
  assert.ok(reattached.webHostPid);
  assert.equal(reattached.webRegistered, true);
  assert.equal(reattached.watchingTunnel, true);
  assert.equal(await registration(endpoint), generation);
  assert.equal(runtime(secondRepo, "tunnel-status").owner, "akra");

  assert.equal(runtime(secondRepo, "shutdown").status, "ok");
  assert.deepEqual(await owner.exit, [0, null]);
  await assert.rejects(access(join(home, "owned")));

  // A replacement can observe external ownership but cannot stop it on exit.
  const marker = join(home, "external");
  await writeFile(marker, "external launcher");
  const replacement = launch(electron, [desktop, "--akra-runtime-supervisor"]);
  assert.equal((await runtimeReady(secondRepo)).supervisorPid, replacement.process.pid);
  assert.equal(runtime(secondRepo, "tunnel-status").owner, "external");
  assert.equal(runtime(secondRepo, "shutdown").status, "ok");
  assert.deepEqual(await replacement.exit, [0, null]);
  assert.equal(await readFile(marker, "utf8"), "external launcher");
  const operations = (await readFile(trace, "utf8")).trim().split("\n");
  assert.equal(operations.filter(operation => operation === "start").length, 1);
  assert.equal(operations.filter(operation => operation === "stop").length, 1);
  console.log("The windowless supervisor survived two repository clients, kept one Web Host generation, and stopped only its own Tunnel.");
} finally {
  await Promise.all([...children].map(child => {
    const exit = once(child, "exit");
    child.kill();
    return exit;
  }));
  const resolved = await realpath(root);
  if (dirname(resolved) === parent && basename(resolved).startsWith("akra-rt-")) {
    await rm(resolved, { recursive: true, force: true, maxRetries: 6 });
  }
}
