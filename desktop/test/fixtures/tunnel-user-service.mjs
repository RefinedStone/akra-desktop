import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { copyFile, link, mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const desktop = fileURLToPath(new URL("../../", import.meta.url));
const electron = createRequire(new URL("../../package.json", import.meta.url))("electron");
const parent = await realpath(tmpdir());
const root = await mkdtemp(join(parent, "akra-tunnel-service-smoke-"));
const processes = new Set();
const trace = join(root, "trace");
const receipt = join(root, "receipt.json");
const runtimeStore = join(root, "store");
const home = join(root, "profile");
const selection = { location: "managed", home, receipt, runtimeStore };

async function fixture() {
  const sha256 = "0".repeat(64);
  const sourceCommit = "1".repeat(40);
  const installed = join(runtimeStore, sha256);
  const nodeEntry = process.platform === "win32" ? "manager/node/node.exe" : "manager/node/node";
  const managerEntry = "manager/dist/cli.js";
  const entries = [
    nodeEntry, managerEntry,
    process.platform === "win32" ? "home/bin/tunnel-client.exe" : "home/bin/tunnel-client",
    "home/runtime/cokacremote/dist/src/stdio-server.js",
  ];
  for (const entry of entries) {
    const path = join(installed, entry);
    await mkdir(dirname(path), { recursive: true });
    if (entry === nodeEntry) await link(process.execPath, path).catch(() => copyFile(process.execPath, path));
    else await writeFile(path, "");
  }
  const manifest = { schemaVersion: 1, sourceCommit, platform: process.platform, architecture: process.arch };
  await writeFile(receipt, JSON.stringify({ ...manifest, source: "fixture.tar.gz", sha256, bytes: 1 }));
  await writeFile(join(installed, "bundle.json"), JSON.stringify({
    ...manifest, nodeEntry, managerEntry, desktopControlVersion: 1, desktopManagedOwnershipVersion: 1,
  }));
  const fixtureProcess = [
    'const { appendFileSync, existsSync, rmSync, writeFileSync } = require("node:fs");',
    'const { join } = require("node:path");',
    'const intent = join(process.env.AKRA_TUNNEL_HOME, "owned");',
    'if (process.argv[2] !== "desktop-managed-control") process.exit(3);',
    'process.on("message", ({ id, operation }) => {',
    '  appendFileSync(' + JSON.stringify(trace) + ', operation + "\\n");',
    '  if (operation === "start") writeFileSync(intent, "1");',
    '  if (operation === "stop") rmSync(intent, { force: true });',
    '  const running = existsSync(intent);',
    '  process.send(operation === "status" ? { id, ok: true, running, ready: running, owner: running ? "akra" : "available" } : { id, ok: true });',
    '});',
  ].join("\n");
  await writeFile(join(installed, managerEntry), fixtureProcess);
}

async function launch(selection, name) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) =>
    !["ELECTRON_RUN_AS_NODE", "NODE_OPTIONS"].includes(key.toUpperCase())));
  const child = spawn(electron, [desktop, "--akra-tunnel-service", "--user-data-dir=" + join(root, name)], {
    windowsHide: true, env: { ...env, AKRA_TUNNEL_SHELL: process.execPath },
    stdio: ["ignore", "ignore", "inherit", "ipc"],
  });
  processes.add(child);
  const exit = once(child, "exit");
  child.once("exit", () => processes.delete(child));

  async function request(message) {
    const reply = once(child, "message", { signal: AbortSignal.timeout(7_500) });
    child.send(message);
    const [response] = await Promise.race([reply, exit.then(([code]) => {
      throw new Error("Tunnel supervisor exited before responding (" + code + ")");
    })]);
    return response;
  }

  assert.deepEqual(await request(selection), { status: "ready" });
  return {
    child, exit, request,
    shutdown: async () => {
      child.send({ id: 99, operation: "shutdown" });
      assert.deepEqual(await exit, [0, null]);
    },
  };
}

try {
  const remote = await launch({ location: "remote" }, "remote");
  assert.deepEqual(await remote.request({ id: 1, operation: "start" }), { id: 1, status: "unavailable" });
  assert.deepEqual(await remote.request({ id: 2, operation: "status" }),
    { id: 2, status: "ok", owner: "remote", running: null, ready: null });
  await remote.shutdown();
  assert.equal(await readFile(trace, "utf8").catch(() => ""), "");

  await fixture();
  const first = await launch(selection, "first");
  assert.deepEqual(await first.request({ id: 1, operation: "start" }), { id: 1, status: "ok" });
  assert.deepEqual(await first.request({ id: 2, operation: "status" }),
    { id: 2, status: "ok", owner: "akra", running: true, ready: true });
  first.child.disconnect();

  const competing = await launch(selection, "competing");
  assert.deepEqual(await competing.request({ id: 1, operation: "start" }), { id: 1, status: "busy" });
  await competing.shutdown();
  assert.equal(first.child.exitCode, null, "the supervisor must outlive its caller");
  first.child.kill();
  await first.exit;

  const restarted = await launch(selection, "restarted");
  assert.deepEqual(await restarted.request({ id: 1, operation: "status" }),
    { id: 1, status: "ok", owner: "akra", running: true, ready: true });
  assert.deepEqual(await restarted.request({ id: 2, operation: "stop" }), { id: 2, status: "ok" });
  assert.deepEqual(await restarted.request({ id: 3, operation: "status" }),
    { id: 3, status: "ok", owner: "available", running: false, ready: false });
  await restarted.shutdown();
  const operations = (await readFile(trace, "utf8")).trim().split("\n");
  assert.equal(operations.filter(operation => operation === "start").length, 1);
  assert.equal(operations.filter(operation => operation === "stop").length, 1);
  console.log("Windowless Tunnel supervisor: start, status, detach, cross-process exclusion, restart, stop, remote isolation passed.");
} finally {
  await Promise.all([...processes].map(child => {
    const exited = once(child, "exit");
    child.kill();
    return exited;
  }));
  const resolved = await realpath(root);
  if (dirname(resolved) === parent && basename(resolved).startsWith("akra-tunnel-service-smoke-")) {
    await rm(resolved, { recursive: true, force: true, maxRetries: 6 });
  }
}
