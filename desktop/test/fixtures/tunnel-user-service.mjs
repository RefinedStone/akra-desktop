import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, realpath, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { stageManagedTunnel } from "./managed-tunnel.mjs";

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

  await stageManagedTunnel({ trace, receipt, runtimeStore });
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
