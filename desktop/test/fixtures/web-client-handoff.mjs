// Uses real CLI, Gateway and Desktop processes with a fake browser driver.
// The isolated profile has a synthetic account, no cloud host and an empty Codex stub.
import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { mkdir, mkdtemp, realpath, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { basename, delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { _electron as electron } from "playwright-core";
import WebSocket from "ws";
import { cleanupSteps } from "./gate0Cleanup.mjs";

assert.ok(process.argv[2] && process.argv[3], "Pass the built akra and akra-gateway executables");
assert.equal(process.platform, "win32", "The stub uses the Windows npm cmd shim");
const cli = resolve(process.argv[2]);
const gateway = resolve(process.argv[3]);
const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const parent = await realpath(tmpdir());
const root = await mkdtemp(join(parent, "akra-web-handoff-"));
const workspace = join(root, "workspace");
const codex = join(root, "codex");
const account = "web-handoff-fixture";
const agentAnswer = "Reply from the fixture Web Host";
const env = Object.fromEntries(Object.entries(process.env).filter(([key]) =>
  !/^(AKRA_|CODEX_|OPENAI_|ELECTRON_|PATH$)/i.test(key)));
Object.assign(env, {
  AKRA_HOME: join(root, "akra"),
  CODEX_HOME: codex,
  AKRA_CHATGPT_SHIM: "1",
  AKRA_DESKTOP_HIDDEN: "1",
  AKRA_DESKTOP_USER_DATA: join(root, "desktop"),
  PATH: [root, dirname(process.execPath), join(process.env.SystemRoot ?? "C:\\Windows", "System32")].join(delimiter),
});
const native = promisify(execFile);
const run = async (command, args) => (await native(command, args, {
  cwd: workspace, env, windowsHide: true, encoding: "utf8", timeout: 20_000,
})).stdout.trim();
const web = async (...args) => JSON.parse(await run(cli, ["web", ...args]));
const rawSockets = new Set();
let child;
let desktopProcess;

async function stop(childProcess) {
  if (!childProcess?.pid || childProcess.exitCode !== null || childProcess.signalCode !== null) return;
  const exited = once(childProcess, "exit", { signal: AbortSignal.timeout(8_000) });
  const taskkill = join(env.SystemRoot ?? env.SYSTEMROOT ?? "C:\\Windows", "System32", "taskkill.exe");
  await native(taskkill, ["/PID", String(childProcess.pid), "/T", "/F"], { windowsHide: true, timeout: 5_000 })
    .catch((error) => { if (childProcess.exitCode === null && childProcess.signalCode === null) throw error; });
  await exited;
}

async function installStubCodex() {
  const launcher = join(root, "node_modules", "@openai", "codex", "bin");
  await mkdir(launcher, { recursive: true });
  await writeFile(join(root, "codex.cmd"), [
    "@ECHO off", "GOTO start", ":find_dp0", "SET dp0=%~dp0", "EXIT /b", ":start", "SETLOCAL", "CALL :find_dp0", "",
    "IF EXIST \"%dp0%\\node.exe\" (", "  SET \"_prog=%dp0%\\node.exe\"", ") ELSE (", "  SET \"_prog=node\"",
    "  SET PATHEXT=%PATHEXT:;.JS;=;%", ")", "",
    "endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js\" %*", "",
  ].join("\r\n"));
  await writeFile(join(launcher, "codex.js"), [
    'const { stub, ...options } = require("./stub.json");',
    "import(stub).then((m) => m.runStubCodex(process.argv.slice(2), options));",
  ].join("\n"));
  await writeFile(join(launcher, "stub.json"), JSON.stringify({
    stub: new URL("./stubCodexAppServer.mjs", import.meta.url).href,
    root, pipe: `\\\\.\\pipe\\akra-handoff-codex-${randomUUID()}`,
  }));
}

async function socketAt(endpoint, host) {
  const socket = new WebSocket(`ws://localhost/host/${host}`, {
    createConnection: () => connect(endpoint), handshakeTimeout: 4_000,
  });
  rawSockets.add(socket);
  socket.on("error", () => {});
  await once(socket, "open", { signal: AbortSignal.timeout(4_000) });
  return socket;
}

async function rpc(socket, method, params) {
  const reply = once(socket, "message", { signal: AbortSignal.timeout(4_000) });
  socket.send(JSON.stringify({ jsonrpc: "2.0", id: "fixture", method, params }));
  const [message] = await reply;
  const result = JSON.parse(message.toString());
  assert.equal(result.id, "fixture");
  return result;
}

try {
  await mkdir(workspace);
  await mkdir(codex);
  await mkdir(env.AKRA_DESKTOP_USER_DATA);
  const task = JSON.parse(await run(cli, [
    "kernel", "planning", "create_task", "--workspace", workspace,
    "--task", JSON.stringify({ title: "Web handoff fixture task" }), "--json",
  ]));
  const taskId = task.result?.task_id;
  assert.ok(taskId);
  await installStubCodex();
  const endpoint = await run(gateway, ["--print-endpoint"]);
  child = spawn(gateway, [], { env, cwd: workspace, windowsHide: true, stdio: ["ignore", "pipe", "inherit"] });
  await once(child.stdout, "data", { signal: AbortSignal.timeout(8_000) });
  child.stdout.resume();
  assert.equal((await web("status")).account, "auth_required");
  await writeFile(join(codex, "auth.json"), JSON.stringify({
    tokens: { account_id: account, access_token: "fixture-only" },
  }));
  assert.equal((await web("status")).account, "identity_available");

  const driver = await socketAt(endpoint, "akra-control");
  const registration = await rpc(driver, "akra/delegationDriver/register", {
    role: "webHost", protocolVersion: 1, accountBoundSubmit: true, nativeWebApproval: true,
  });
  assert.equal(registration.result?.protocolVersion, 1);
  const mcp = await socketAt(endpoint, "chatgpt-poc");
  assert.equal((await rpc(mcp, "akra/web-conversation/request-approval", {})).error?.code, -32601);
  assert.ok((await rpc(mcp, "akra/mcp/call", {
    server: "akra", tool: "web-runtime/start-tunnel", arguments: {},
  })).error);
  mcp.terminate();
  const submitted = [];
  const stopped = [];
  const conversationUrl = "https://chatgpt.com/c/00000000-0000-4000-8000-000000000001";
  let finish = false;
  driver.on("message", (raw) => {
    const request = JSON.parse(raw.toString());
    const method = request.method?.split("/").at(-1);
    const job = request.params?.jobId;
    let result;
    switch (method) {
      case "status": result = { state: "ready", accountMatch: "match" }; break;
      case "submit":
        submitted.push(job);
        result = { delivery: "observed", phase: "working", conversationUrl };
        break;
      case "observe":
        result = { delivery: "observed", phase: finish ? "complete" : "working", conversationUrl };
        break;
      case "readResult": result = { text: agentAnswer }; break;
      case "stop":
        stopped.push(job);
        result = {};
        break;
    }
    driver.send(JSON.stringify({ jsonrpc: "2.0", id: request.id,
      ...(result ? { result } : { error: { code: -32601, message: "fixture method unavailable" } }),
    }));
  });
  const requestFile = join(root, "request.json");
  await writeFile(requestFile, JSON.stringify({
    requestId: "web-handoff-test-one", target: { mode: "new", workspace, taskId }, prompt: "From CLI",
  }));
  const first = await web("submit", requestFile);
  assert.equal(first.delivery, "queued");
  assert.equal((await web("submit", requestFile)).turnId, first.turnId);
  console.log("PASS CLI submits with Desktop absent and reuses the same request and turn IDs");

  const app = await electron.launch({
    executablePath: createRequire(import.meta.url)("electron"),
    args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])],
    env: { ...env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_GATEWAY_BIN: join(root, "no-second-gateway") },
    timeout: 15_000,
  });
  desktopProcess = app.process();
  const page = await app.firstWindow({ timeout: 15_000 });
  page.setDefaultTimeout(8_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 15_000 });
  await page.getByTestId("settings-open").click();
  await page.getByTestId("settings-remote-write-chatgpt-poc").check({ timeout: 12_000 });
  await page.getByTestId("settings").getByTitle("닫기").click();
  const poc = page.locator('[data-testid="remote-host"][data-host="chatgpt-poc"]');
  await poc.getByTestId("remote-thread-entry").first().click({ timeout: 12_000 });
  const firstTurn = page.locator(`[data-turn-id="${first.turnId}"]`);
  await firstTurn.waitFor();
  await page.getByTestId("composer-interrupt").click({ timeout: 8_000 });
  await page.locator(`[data-turn-id="${first.turnId}"][data-status="interrupted"]`).waitFor();
  assert.equal((await web("read", first.threadId)).turns[0].state, "interrupted");
  assert.deepEqual(stopped, [first.turnId]);

  await page.getByTestId("composer-input").fill("From Desktop");
  await page.getByTestId("composer-send").click();
  const secondTurn = page.getByTestId("turn").last();
  await secondTurn.getByText("From Desktop", { exact: true }).waitFor();
  const secondId = await secondTurn.getAttribute("data-turn-id");
  assert.ok(secondId && secondId !== first.turnId);
  const closed = once(desktopProcess, "exit", { signal: AbortSignal.timeout(10_000) });
  await page.close();
  await closed;
  finish = true;
  const watched = (await run(cli, ["web", "watch", first.threadId, secondId, "12"])).split("\n").map(JSON.parse);
  assert.equal(watched.at(-1).turn.turnId, secondId);
  assert.equal(watched.at(-1).turn.state, "completed");
  assert.equal(watched.at(-1).turn.delivery, "observed");
  const snapshot = await web("read", first.threadId);
  assert.equal(snapshot.taskId, taskId);
  assert.deepEqual(snapshot.turns.map((turn) => [turn.turnId, turn.state]), [
    [first.turnId, "interrupted"], [secondId, "completed"],
  ]);
  assert.ok(snapshot.messages.some(({ text }) => text === agentAnswer));
  assert.equal(snapshot.turns[1].requestId, null);
  assert.equal(snapshot.turns[1].delivery, "observed");
  assert.deepEqual(submitted, [first.turnId, secondId]);
  console.log("PASS Desktop interrupts the CLI turn and CLI reads the completed Desktop turn after the app exits");
} catch (error) {
  console.error(error);
  process.exitCode = 1;
} finally {
  for (const socket of rawSockets) socket.terminate();
  const errors = await cleanupSteps([
    ["Codex stub", () => writeFile(join(root, "fixture.stop"), "")],
    ["Desktop", () => stop(desktopProcess)],
    ["Gateway", () => stop(child)],
    ["fixture profile", async () => {
      const resolved = await realpath(root);
      assert.equal(dirname(resolved), parent);
      assert.ok(basename(resolved).startsWith("akra-web-handoff-"));
      await rm(resolved, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
    }],
  ]);
  if (errors.length) {
    console.error(errors.join("\n"));
    process.exitCode = 1;
  }
}
