// Uses real CLI, Gateway and Desktop processes with a fake browser driver.
// The isolated profile has a synthetic account, no cloud host and an empty Codex stub.
import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { basename, delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { setTimeout as delay } from "node:timers/promises";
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

async function waitFor(check, message) {
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    if (await check()) return;
    await delay(100);
  }
  throw new Error(message);
}

async function storedTurn(id) {
  const file = join(env.AKRA_HOME, "chatgpt-shim", "store.jsonl");
  const contents = await readFile(file, "utf8");
  return contents.split("\n").slice(0, -1).map(JSON.parse)
    .findLast((record) => record.record === "turn" && record.id === id);
}

async function startGateway() {
  child = spawn(gateway, [], { env, cwd: workspace, windowsHide: true, stdio: ["ignore", "pipe", "inherit"] });
  await once(child.stdout, "data", { signal: AbortSignal.timeout(8_000) });
  child.stdout.resume();
}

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
  await startGateway();
  assert.equal((await web("status")).account, "auth_required");
  await writeFile(join(codex, "auth.json"), JSON.stringify({
    tokens: { account_id: account, access_token: "fixture-only" },
  }));
  assert.equal((await web("status")).account, "identity_available");

  const mcp = await socketAt(endpoint, "chatgpt-poc");
  assert.equal((await rpc(mcp, "akra/web-conversation/request-approval", {})).error?.code, -32601);
  assert.ok((await rpc(mcp, "akra/mcp/call", {
    server: "akra", tool: "web-runtime/start-tunnel", arguments: {},
  })).error);
  mcp.terminate();
  const submitted = [];
  const stopped = [];
  const conversationUrl = "https://chatgpt.com/c/00000000-0000-4000-8000-000000000001";
  const completed = new Set();
  let holdSubmitReceipt = false;
  let holdStatus = false;
  let blockedStatus = 0;
  let approvalCard;
  let clickBeforeDisconnect = false;
  const approvalRequests = [];
  const clicks = [];
  function answer(driver, raw) {
    const request = JSON.parse(raw.toString());
    const method = request.method?.split("/").at(-1);
    const job = request.params?.jobId;
    let result;
    switch (method) {
      case "status":
        if (holdStatus) {
          blockedStatus += 1;
          return;
        }
        result = { state: "ready", accountMatch: "match" };
        break;
      case "submit":
        submitted.push(job);
        if (holdSubmitReceipt) return;
        result = { delivery: "observed", phase: "working", conversationUrl };
        break;
      case "observe":
        result = approvalCard
          ? { delivery: "observed", phase: "blocked", reason: "chat_approval", conversationUrl, approval: approvalCard }
          : { delivery: "observed", phase: completed.has(job) ? "complete" : "working", conversationUrl };
        break;
      case "readResult": result = { text: agentAnswer }; break;
      case "resolveApproval":
        approvalRequests.push(request.params);
        if (clickBeforeDisconnect) clicks.push(request.params.cardId);
        return;
      case "stop":
        stopped.push(job);
        result = {};
        break;
    }
    driver.send(JSON.stringify({ jsonrpc: "2.0", id: request.id,
      ...(result ? { result } : { error: { code: -32601, message: "fixture method unavailable" } }),
    }));
  }
  async function connectDriver() {
    const driver = await socketAt(endpoint, "akra-control");
    const registration = await rpc(driver, "akra/delegationDriver/register", {
      role: "webHost", protocolVersion: 1, accountBoundSubmit: true, nativeWebApproval: true,
    });
    assert.equal(registration.result?.protocolVersion, 1);
    driver.on("message", (raw) => answer(driver, raw));
    return driver;
  }
  const firstDriver = await connectDriver();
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
  completed.add(secondId);
  await waitFor(async () => (await storedTurn(secondId))?.status === "completed",
    "The second turn did not complete before a client reconnected");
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

  holdSubmitReceipt = true;
  await writeFile(requestFile, JSON.stringify({
    requestId: "web-handoff-lost-response", target: { mode: "existing", threadId: first.threadId },
    prompt: "Lose the submit acknowledgement",
  }));
  const lost = await web("submit", requestFile);
  await waitFor(() => submitted.includes(lost.turnId), "The browser driver did not receive the send");
  const before = await storedTurn(lost.turnId);
  assert.equal(before.sendStarted, true);
  assert.equal(before.sendObserved, false);
  await stop(child);
  firstDriver.terminate();
  await startGateway();
  completed.add(lost.turnId);
  const recoveryDriver = await connectDriver();
  await waitFor(async () => (await storedTurn(lost.turnId))?.status === "completed",
    "Gateway did not recover the existing turn after restart");
  const replay = await web("submit", requestFile);
  assert.deepEqual([replay.threadId, replay.turnId, replay.state, replay.delivery],
    [first.threadId, lost.turnId, "completed", "observed"]);
  assert.deepEqual(submitted, [first.turnId, secondId, lost.turnId]);
  console.log("PASS Gateway restart recovers a sent turn whose response was lost without sending it again");

  holdStatus = true;
  await writeFile(requestFile, JSON.stringify({
    requestId: "web-handoff-before-send", target: { mode: "existing", threadId: first.threadId },
    prompt: "Interrupt before recording the send intent",
  }));
  const beforeSend = await web("submit", requestFile);
  await waitFor(() => blockedStatus > 0, "The browser driver did not receive the account check");
  assert.equal((await storedTurn(beforeSend.turnId))?.sendStarted, false);
  await stop(child);
  recoveryDriver.terminate();
  await startGateway();
  await waitFor(async () => (await storedTurn(beforeSend.turnId))?.status === "failed",
    "Gateway did not close the proven unsent turn during startup");
  const unsent = await web("submit", requestFile);
  assert.deepEqual([unsent.threadId, unsent.turnId, unsent.state, unsent.delivery],
    [first.threadId, beforeSend.turnId, "failed", "not_sent"]);
  assert.deepEqual(submitted, [first.turnId, secondId, lost.turnId]);
  console.log("PASS Gateway reports a proven unsent turn after restart without dispatching it");

  await writeFile(join(env.AKRA_HOME, "chatgpt-shim", "tools.json"), JSON.stringify({
    version: 2,
    toolHosts: [{ id: "fixture", name: "Fixture Tool", appId: "fixture-app", label: "Fixture Tool", location: "local" }],
  }));
  holdStatus = false;
  holdSubmitReceipt = false;
  let approvalDriver = await connectDriver();
  for (const clicked of [false, true]) {
    clickBeforeDisconnect = clicked;
    approvalCard = { id: "fixture-card-" + clicked, app: "Fixture Tool", tool: "read_file", details: "Fixture interaction" };
    await writeFile(requestFile, JSON.stringify({
      requestId: "fixture-approval-crash-" + clicked,
      target: { mode: "new", workspace, taskId, toolHostId: "fixture" },
      prompt: "Exercise the approval journal", approvalHandoff: "chatgpt_poc",
    }));
    const approved = await web("submit", requestFile);
    let pending;
    await waitFor(async () => {
      pending = (await web("read", approved.threadId)).pendingApproval;
      return pending?.turnId === approved.turnId;
    }, "No pending web approval");
    const decision = ["request-approval", approved.threadId, approved.turnId, pending.approvalId, "allow_once"];
    assert.equal((await web(...decision)).confirmationRequested, true);
    await waitFor(() => approvalRequests.some(request => request.jobId === approved.turnId),
      "The Web Host did not receive the approval confirmation");
    const request = approvalRequests.find(request => request.jobId === approved.turnId);
    assert.equal(request.nativeConfirmation.app, approvalCard.app);
    assert.deepEqual((await storedTurn(approved.turnId)).approvalClicks.map(entry => entry.state), ["intent"]);
    await stop(child);
    approvalDriver.terminate();
    await startGateway();
    approvalDriver = await connectDriver();
    await waitFor(async () => (await storedTurn(approved.turnId))?.status === "failed",
      "The recovered turn did not stop at the old card");
    assert.deepEqual((await storedTurn(approved.turnId)).approvalClicks.map(entry => entry.state), ["unknown"]);
    assert.equal((await web("read", approved.threadId)).pendingApproval, null);
    await assert.rejects(() => web(...decision), error => {
      assert.equal(JSON.parse(error.stdout).error.code, "web_request_failed");
      return true;
    });
    assert.equal(approvalRequests.filter(request => request.jobId === approved.turnId).length, 1);
    assert.equal(clicks.filter(cardId => cardId === approvalCard.id).length, Number(clicked));
  }
  console.log("PASS Gateway restart preserves the unknown result before and after a simulated approval click");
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
