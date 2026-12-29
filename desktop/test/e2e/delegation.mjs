import { clickTool } from "./fixtures/toolMenu.mjs";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const endpoint = fake.uniqueTestEndpoint();
const userData = await mkdtemp(join(tmpdir(), "akra-delegation-"));
const instruction = "Summarize the fixture.\nKeep line breaks.";
const conversationUrl = "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc";
const record = (id, state) => ({
  id, state, instruction_preview: `Task of ${id}\nsecond line`, caller: "akra-desktop", delivery: "observed", phase: "working",
  reason: null, conversation_url: null, outcome_unknown: false, created_at: 1795219200000, updated_at: 1795219200000,
  current_backend: "chatgpt_chat", can_cancel: ["awaiting_human", "queued"].includes(state), can_retry: state === "failed",
});
const finished = record("fixture-finished", "succeeded");
finished.conversation_url = conversationUrl;
finished.attempts = [{
  id: "fixture-browser-attempt", backend: "chatgpt_chat", delivery: "observed", phase: "complete",
  recovery: "exhausted", resumes: 2,
  observations: [{ source: "browser", at: 1795219200000, delivery: "observed", phase: "complete" }],
}];
finished.fallbacks = [{ from: "codex_thread", to: "chatgpt_chat", at: 1795219200000, reason: "quota" }];
const running = record("fixture-running", "awaiting_human");
running.reason = "login_required";
const failed = record("fixture-failed", "failed");
const records = new Map([[finished.id, finished], [running.id, running], [failed.id, failed]]);
const submissions = [];
const detailReads = [];
const cancellations = [];
const retries = [];
let migrationReason;
let attachRefused = false;
/** 조회의 종류마다 부른 수이다. `held` 에 약속을 넣으면 그 종류의 답을 그때까지 미룬다. */
const reads = {}, held = {};
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result;
const otherThread = { ...listed.data[0], id: "other-thread", name: "다른 폴더의 대화", cwd: "/work/other-app", updatedAt: 1, turns: [] };
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list" && !params.archived) return { result: { ...listed, data: [...listed.data, otherThread] } };
    if (method === "thread/resume" && params.threadId === otherThread.id) return { result: { thread: otherThread } };
  },
  kernel: {
    kernel: "fixture-repo",
    queries: {},
    onRequest(method, params) {
      if (method === "akra/kernel/attach" && attachRefused) {
        return { error: { code: -32012, message: "the repository kernel runs in another process (pid 4242)" } };
      }
      if (method === "akra/kernel/query") {
        // 입력창 옆의 dot 일은 대화를 정해서 같은 조회를 따로 부른다. 패널의 읽기와 섞지 않는다.
        const type = params.query?.source_thread_id ? "dot" : params.query?.type, replyAfter = held[type];
        reads[type] = (reads[type] ?? 0) + 1;
        switch (params.query?.type) {
          case "delegations":
            return { replyAfter, result: { type: "delegations", delegations: [...records.values()] } };
          case "delegation":
            detailReads.push(params.query.id);
            return { replyAfter, result: { type: "delegation", delegation: records.get(params.query.id) ?? null } };
          case "delegation_result":
            return { result: { type: "delegation_result", text: params.query.id === finished.id ? "First **bold** line.\n\n- one\n- two" : null } };
          case "delegation_backends":
            return { replyAfter, result: { type: "delegation_backends",
              chatgpt_chat: migrationReason
                ? { state: "unavailable", reason: migrationReason, account_match: "unknown", tunnel: { host: false, manual: false } }
                : { state: "ready", account_match: "mismatch", tunnel: { host: true, readiness: "login_required", manual: false } },
              codex_thread: { state: "unavailable", reason: "quota", circuit: "open" },
            } };
          case "delegation_my_turn":
            return { result: { type: "delegation_my_turn", items: [...records.values()]
              .filter(({ state }) => state === "awaiting_human").map(({ id, reason }) => ({ id, reason })) } };
        }
      }
      if (method === "akra/kernel/command") {
        const { command } = params;
        if (command?.type === "submit_delegation") {
          submissions.push(command);
          if (submissions.length === 1) return { result: { processed: true, failure: "fixture request failed" } };
          const delegation = record("fixture-submitted", "queued");
          records.set(delegation.id, delegation);
          return { replyAfter: held.submit, result: { processed: true, result: { type: "delegation_submitted", delegation } } };
        }
        if (command?.type === "cancel_delegation") {
          cancellations.push(command.id);
          const delegation = record(command.id, "cancelled");
          records.set(delegation.id, delegation);
          return { result: { processed: true, result: { type: "delegation_cancelled", delegation } } };
        }
        if (command?.type === "retry_delegation") {
          retries.push(command.id);
          const delegation = record("fixture-retried", "queued");
          records.set(delegation.id, delegation);
          return { result: { processed: true, result: { type: "delegation_retried", delegation } } };
        }
      }
    },
  },
});

const monitorHome = join(userData, "tunnel");
const imageHome = join(monitorHome, "image-worker");
const jobId = "1".repeat(32);
const jobDir = join(imageHome, "jobs", jobId);
const pixel = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Wl6VwwAAAAASUVORK5CYII=", "base64");
await mkdir(jobDir, { recursive: true });
await writeFile(join(jobDir, "result.png"), pixel);
await writeFile(join(jobDir, "job.json"), JSON.stringify({
  protocol: "AKRA_BROWSER_IMAGE_V1", jobId, requestId: "release-card", state: "completed",
  updatedAt: new Date().toISOString(), downloadValidated: true,
  result: { extension: ".png", mimeType: "image/png", sha256: createHash("sha256").update(pixel).digest("hex") },
}));
const env = { ...process.env, AKRA_TUNNEL_HOME: monitorHome, AKRA_IMAGE_WORKER_HOME: imageHome, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
delete env.AKRA_DESKTOP_DELEGATED_CHAT;
const portableShellProof = process.platform === "win32" && env.AKRA_E2E_TUNNEL_PORTABLE_SHELL === "1";

let app;
try {
  app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  if (portableShellProof) await app.evaluate((_electron, missingProgramFiles) => {
    process.env.ProgramFiles = missingProgramFiles;
    delete process.env.AKRA_TUNNEL_SHELL;
  }, join(userData, "no-installed-git"));
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  assert.equal(await page.getByTestId("delegation-toggle").count(), 0);

  await clickTool(page, "tunnel-toggle");
  const monitor = page.getByRole("region", { name: "Tunnel 연결 상태" });
  await monitor.getByRole("status").filter({ hasText: "Tunnel 이 설치되지 않았습니다." }).waitFor();
  await monitor.getByTestId("tunnel-facts").locator("summary").click();
  await monitor.getByText("설치 파일 없음", { exact: true }).waitFor();
  if (env.AKRA_DESKTOP_TUNNEL_RECEIPT) {
    await monitor.getByRole("button", { name: "Tunnel 설치", exact: true }).click();
    await monitor.getByText("Desktop 에서 설치", { exact: true }).waitFor({ timeout: 45_000 });
    await monitor.locator("dd").filter({ hasText: "설치됨" }).waitFor();
    assert.equal(await monitor.getByRole("button", { name: "Tunnel 설치", exact: true }).count(), 0);
    if (env.AKRA_E2E_TUNNEL_CONTROL === "1") {
      await monitor.getByLabel("Tunnel ID").fill("tunnel_0123456789abcdef0123456789abcdef");
      await monitor.getByLabel("Runtime API 키").fill("sk-test_abcdefghijklmnopqrstuvwxyz123456");
      await monitor.getByRole("button", { name: "Tunnel 설정 저장" }).click();
      await monitor.getByRole("button", { name: "Tunnel 시작", exact: true }).waitFor();
      await monitor.getByRole("button", { name: "Tunnel 중지", exact: true }).waitFor();
      const config = JSON.parse(await readFile(join(monitorHome, "config.json"), "utf8"));
      assert.equal(config.tunnelId, "tunnel_0123456789abcdef0123456789abcdef");
      assert.equal(Object.hasOwn(config, "runtimeApiKey"), false);
      if (portableShellProof) {
        assert.ok(config.defaultShell.toLowerCase().startsWith(join(userData, "tunnel-runtimes", "windows-shell").toLowerCase()),
          "Unexpected default shell: " + config.defaultShell);
        const version = execFileSync(config.defaultShell, ["--version"], { encoding: "utf8", windowsHide: true });
        assert.match(version, /GNU bash/);
      }
    }
  }
  await monitor.getByText(/새 위임을 보내지 않습니다|이 실행 환경에서는 위임을 켤 수 없습니다/).waitFor();
  await monitor.getByRole("button", { name: "이미지 작업 보기" }).click();
  await monitor.getByText("release-card").waitFor();
  await writeFile(join(jobDir, "result.png"), "broken");
  await monitor.getByRole("button", { name: "결과 미리보기" }).click();
  await monitor.getByRole("alert").filter({ hasText: "보관된 결과를 열 수 없습니다. 작업 기록을 다시 읽으세요." }).waitFor();
  await writeFile(join(jobDir, "result.png"), pixel);
  await monitor.getByRole("button", { name: "작업 기록 새로 고침" }).click();
  const preview = monitor.getByRole("img", { name: "release-card 이미지 결과" });
  await preview.waitFor();
  assert.equal(await preview.evaluate(image => image.decode().then(() => image.naturalWidth)), 1);
  await monitor.getByRole("button", { name: "작업 기록 새로 고침" }).click();
  await preview.waitFor();
  await clickTool(page, "tunnel-toggle");

  // The real IPC showed that a busy response can reject configuration before any write.
  // Exercise the retry in the renderer without starting Tunnel or sending account data.
  await app.evaluate(({ ipcMain }) => {
    const replies = ["busy", "failed", "ok"];
    ipcMain.removeHandler("akra:tunnel-observe");
    ipcMain.removeHandler("akra:tunnel-control");
    ipcMain.handle("akra:tunnel-observe", () => ({
      install: "ready", managedInstall: "installed", managedControl: true,
      connection: "offline", chatLogin: "off", delegation: "off", checkedAt: new Date().toISOString(),
    }));
    globalThis.tunnelConfigureAttempts = [];
    ipcMain.handle("akra:tunnel-control", (_event, request) => {
      if (request.operation === "configuration") return { status: "ok", configured: false };
      if (request.operation !== "configure") throw new Error("Unexpected Tunnel operation");
      globalThis.tunnelConfigureAttempts.push(request);
      return { status: replies.shift() };
    });
  });
  await clickTool(page, "tunnel-toggle");
  const tunnelId = monitor.getByLabel("Tunnel ID");
  const runtimeApiKey = monitor.getByLabel("Runtime API 키");
  const saveTunnel = monitor.getByRole("button", { name: "Tunnel 설정 저장", exact: true });
  const fixtureId = "tunnel_0123456789abcdef0123456789abcdef";
  const fixtureKey = "sk-test_abcdefghijklmnopqrstuvwxyz123456";
  await tunnelId.fill(fixtureId);
  await runtimeApiKey.fill(fixtureKey);
  await saveTunnel.click();
  await monitor.getByRole("alert").filter({ hasText: "다른 Tunnel 작업이 진행 중입니다" }).waitFor();
  assert.equal(await tunnelId.inputValue(), fixtureId);
  assert.equal(await runtimeApiKey.inputValue(), fixtureKey);
  await saveTunnel.click();
  await monitor.getByRole("alert").filter({ hasText: "Tunnel 관리 작업에 실패했습니다" }).waitFor();
  assert.equal(await runtimeApiKey.inputValue(), "");
  await tunnelId.fill(fixtureId);
  await runtimeApiKey.fill(fixtureKey);
  await saveTunnel.click();
  const start = monitor.getByRole("button", { name: "Tunnel 시작", exact: true });
  await start.waitFor();
  assert.equal(await runtimeApiKey.count(), 0);
  assert.deepEqual(await app.evaluate(() => globalThis.tunnelConfigureAttempts),
    Array(3).fill({ operation: "configure", tunnelId: fixtureId, runtimeApiKey: fixtureKey }));
  await clickTool(page, "tunnel-toggle");
  console.log("PASS busy Tunnel configuration keeps the form available for retry");

  // 시작한 뒤에는 이어질 때까지 저절로 다시 확인한다. 창으로 돌아와서 다시 읽는 동안에는 앞의 상태를 둔다.
  await app.evaluate(({ ipcMain }) => {
    globalThis.tunnelState = { connection: "offline", reason: "runtime_stopped" };
    ipcMain.removeHandler("akra:tunnel-observe");
    ipcMain.handle("akra:tunnel-observe", async () => {
      await globalThis.tunnelHeld;
      await new Promise((resolve) => { setTimeout(resolve, globalThis.tunnelDelay ?? 0); });
      if (globalThis.tunnelState === null) throw new Error("fixture");
      return { install: "ready", managedInstall: "installed", managedControl: true, chatLogin: "off", delegation: "off", checkedAt: new Date().toISOString(), ...globalThis.tunnelState };
    });
    ipcMain.removeHandler("akra:tunnel-control");
    ipcMain.handle("akra:tunnel-control", (_event, request) => {
      if (request.operation === "start") globalThis.tunnelState = { connection: "offline", reason: "runtime_unready" };
      return { status: "ok", configured: true };
    });
  });
  await clickTool(page, "tunnel-toggle");
  const verdict = (text) => monitor.getByRole("status").filter({ hasText: text });
  await verdict("Tunnel 이 꺼져 있습니다. 아래에서 시작하세요.").waitFor();
  await start.click();
  await verdict("Tunnel 이 아직 준비되지 않았습니다.").waitFor();
  // 한 번 읽는 시간이 다시 읽는 간격보다 길다.
  await app.evaluate(() => { globalThis.tunnelDelay = 3_500; globalThis.tunnelState = { connection: "connected", pollAgeSeconds: 4 }; });
  await verdict("연결되어 있습니다.").waitFor({ timeout: 15_000 });
  await app.evaluate(() => { globalThis.tunnelDelay = 0; });
  await app.evaluate(() => { globalThis.tunnelHeld = new Promise((resolve) => { globalThis.tunnelRelease = resolve; }); });
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await monitor.locator("button:disabled", { hasText: "연결 상태 새로 고침" }).waitFor();
  assert.equal(await verdict("연결되어 있습니다.").count(), 1, "reading again keeps the last state");
  await app.evaluate(() => { globalThis.tunnelState = null; globalThis.tunnelRelease(); globalThis.tunnelHeld = undefined; });
  await monitor.getByRole("alert").filter({ hasText: "지금 상태를 읽지 못했습니다." }).waitFor();
  assert.equal(await verdict("연결되어 있습니다.").count(), 0, "a failed read does not show the old state as the present one");
  await app.evaluate(() => { globalThis.tunnelState = { connection: "offline", reason: "runtime_stopped" }; });
  await clickTool(page, "tunnel-toggle");
  console.log("PASS the Tunnel panel says its conclusion, follows a start, and keeps the state while it reads");

  // Replace the login handler in this Electron test process before reloading the renderer.
  // This uses the real renderer and sandboxed preload bridge without creating a ChatGPT view.
  await app.evaluate(({ ipcMain }) => {
    ipcMain.removeHandler("akra:delegated-chat-enabled");
    ipcMain.removeHandler("akra:delegated-chat-open");
    ipcMain.handle("akra:delegated-chat-enabled", () => true);
    ipcMain.removeHandler("akra:delegated-chat-settings");
    ipcMain.handle("akra:delegated-chat-settings", () => ({ enabled: true, active: true, reason: null, revision: 1 }));
    globalThis.delegationManualOpens = [];
    ipcMain.handle("akra:delegated-chat-open", (_event, url) => {
      globalThis.delegationManualOpens.push(url ?? null);
      return globalThis.delegationManualOpens.length < 3;
    });
  });
  attachRefused = true;
  await page.reload();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  const panel = page.getByTestId("delegation-panel");
  await clickTool(page, "delegation-toggle");
  await panel.getByRole("status").filter({ hasText: "pid 4242" }).waitFor();
  attachRefused = false;
  await panel.getByRole("button", { name: "다시 시도" }).click();
  await panel.getByTestId("delegation-my-turn").waitFor();
  await clickTool(page, "delegation-toggle");
  console.log("PASS the delegation panel attaches again after a refused attach");

  await clickTool(page, "tunnel-toggle");
  await verdict("ChatGPT 에 로그인해야 합니다.").waitFor();
  await monitor.getByRole("button", { name: "위임 열기" }).click();
  const detail = panel.getByTestId("delegation-detail");
  const input = panel.getByLabel("위임 지시");
  const submit = panel.getByRole("button", { name: "텍스트 위임" });
  const login = panel.getByRole("button", { name: "ChatGPT 로그인 열기" });
  const capture = async (output, scrollTop) => {
    if (!output) return;
    await panel.locator(".delegation-lower").evaluate(async (scroll, top) => {
      scroll.scrollTop = top ? 0 : scroll.scrollHeight;
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    }, scrollTop);
    const box = await panel.boundingBox();
    assert.ok(box);
    const window = await app.browserWindow(page);
    const png = await window.evaluate(async (browserWindow, box) => {
      const image = await browserWindow.webContents.capturePage(
        { x: Math.round(box.x), y: Math.round(box.y), width: Math.round(box.width), height: Math.round(box.height) },
        { stayHidden: true },
      );
      if (image.isEmpty()) throw new Error("Delegation panel capture is empty");
      return image.toPNG().toString("base64");
    }, box);
    await writeFile(output, Buffer.from(png, "base64"));
  };
  await panel.getByTestId("delegation-backends").getByText("계정 불일치", { exact: false }).waitFor();
  await panel.getByTestId("delegation-backends").getByText("잠시 보내지 않음", { exact: false }).waitFor();
  const backendStatus = panel.getByTestId("delegation-backends");
  const refresh = panel.getByRole("button", { name: "새로 고침" });
  for (const [reason, hint] of [
    ["chat_launcher_busy", "Tunnel Launcher를 종료하면 Desktop이 작업 기록을 옮길 수 있습니다."],
    ["chat_home_migration_broken", "작업 기록의 이전 상태를 확인할 수 없어 ChatGPT 작업을 일시 중지했습니다."],
    ["chat_home_migration_unavailable", "작업 기록을 이전하지 못했습니다. Akra Desktop을 다시 시작해 주세요."],
  ]) {
    migrationReason = reason;
    await refresh.click();
    await backendStatus.getByText(hint, { exact: true }).waitFor();
  }
  migrationReason = undefined;
  await refresh.click();
  await backendStatus.getByText("계정 불일치", { exact: false }).waitFor();
  await panel.getByTestId("delegation-my-turn").getByText("ChatGPT 계정 확인 필요").waitFor();
  assert.equal(await panel.getByTestId(`delegation-job-${running.id}`).count(), 1, "a job that waits for the person is listed once, at the top");
  await capture(process.env.AKRA_E2E_DELEGATION_SCREENSHOT, true);
  await page.getByTestId("delegation-maximize").click();
  assert.equal(await page.getByTestId("right-panel").getAttribute("data-maximized"), "true");
  await page.getByTestId("delegation-restore").click();

  assert.match(await panel.getByTestId(`delegation-job-${finished.id}`).innerText(), /Task of fixture-finished/, "a row shows the instruction, not the id");
  await panel.getByTestId(`delegation-job-${finished.id}`).click();
  await detail.getByTestId("delegation-result").waitFor();
  assert.equal(await detail.getByTestId("delegation-result").locator("strong").innerText(), "bold", "the result shows its Markdown");
  assert.equal(await detail.getByTestId("delegation-result").locator("li").count(), 2);
  await page.getByTestId("composer-input").fill("쓰던 글");
  await page.getByTestId("delegation-maximize").click();
  await detail.getByRole("button", { name: "대화에 인용" }).click();
  await page.getByTestId("composer-input").waitFor();
  assert.match(await page.getByTestId("composer-input").inputValue(), /^쓰던 글\n\n> First \*\*bold\*\* line\./, "the result goes to the draft of the open conversation");
  await page.getByTestId("composer-input").fill("");
  assert.equal(await detail.getByRole("button", { name: "위임 취소" }).count(), 0);
  assert.deepEqual(await app.evaluate(() => globalThis.delegationManualOpens), []);
  await detail.getByTestId("delegation-trace").locator("> summary").click();
  await detail.getByText("전달 확인됨 · 완료 · 복구 횟수를 모두 씀 (2회)", { exact: false }).waitFor();
  await detail.getByText("Codex → ChatGPT", { exact: false }).waitFor();
  await detail.getByText("ChatGPT 화면 ·", { exact: false }).waitFor();
  await capture(process.env.AKRA_E2E_DELEGATION_DETAIL_SCREENSHOT, false);
  await detail.getByRole("button", { name: "ChatGPT 대화 열기" }).click();
  await panel.getByRole("button", { name: "새 위임", exact: true }).click();
  assert.equal(await submit.isDisabled(), true);
  console.log("PASS list, completed detail, multiline result, and no automatic login");

  await panel.getByTestId("delegation-my-turn").getByTestId(`delegation-job-${running.id}`).click();
  await detail.getByText("로그인 필요").waitFor();
  await detail.getByTestId("delegation-trace").locator("> summary").click();
  await detail.getByRole("button", { name: "이 위임의 계정 확인" }).click();
  const readCount = detailReads.length;
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  assert.equal(detailReads.length, readCount);
  running.attempts = [{ backend: "chatgpt_chat", delivery: "observed", phase: "login-window-closed", observations: [] }];
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].webContents.send("akra:delegated-chat-manual-closed"));
  await detail.getByText("login-window-closed", { exact: false }).waitFor();
  assert.deepEqual(detailReads.slice(readCount), [running.id]);
  await detail.getByRole("button", { name: "같은 위임 다시 확인" }).click();
  await login.click();
  await panel.getByRole("alert").filter({ hasText: "로그인을 열 수 없습니다" }).waitFor();
  assert.deepEqual(await app.evaluate(() => globalThis.delegationManualOpens), [conversationUrl, null, null]);
  await detail.getByRole("button", { name: "위임 취소" }).click();
  await detail.getByText("취소됨", { exact: false }).waitFor();
  assert.deepEqual(cancellations, [running.id]);
  console.log("PASS explicit login, login error, and cancellation");

  await panel.getByTestId(`delegation-job-${failed.id}`).click();
  await detail.getByRole("button", { name: "위임 다시 내기" }).click();
  await detail.getByText("Task of fixture-retried").waitFor();
  assert.deepEqual(retries, [failed.id]);

  records.set("fixture-retried", { ...record("fixture-retried", "succeeded"), phase: "complete" });
  gateway.sendKernelEvent({ type: "delegations", revision: 7 });
  await detail.getByText("완료", { exact: false }).first().waitFor();
  await panel.getByTestId("delegation-job-fixture-retried").getByText("완료", { exact: true }).waitFor();
  console.log("PASS a kernel event updates the list and the open delegation without a refresh");

  // 백엔드의 확인은 Gateway 가 Codex 를 띄우는 비싼 조회이다. 이벤트가 몰려도 부르지 않고, 장부 읽기도 쌓이지 않는다.
  const hold = (type) => { let release; held[type] = new Promise((resolve) => { release = () => { delete held[type]; resolve(); }; }); return release; };
  const settle = () => page.waitForTimeout(300);
  await settle();
  const busy = record("fixture-busy", "queued");
  records.set(busy.id, busy);
  gateway.sendKernelEvent({ type: "delegations", revision: 8 });
  await panel.getByTestId("delegation-job-fixture-busy").click();
  await detail.getByRole("button", { name: "위임 취소" }).waitFor();
  await settle();
  const before = { ...reads };
  // 첫 읽기가 도착한 것을 본 뒤에 이벤트를 보낸다. 그래서 마지막 읽기는 읽는 중에 온 이벤트가 만든 것이다.
  let release = hold("delegations");
  gateway.sendKernelEvent({ type: "delegations", revision: 9 });
  await settle();
  assert.equal(reads.delegations, before.delegations + 1);
  records.set("fixture-tail", record("fixture-tail", "queued"));
  for (let revision = 10; revision < 30; revision += 1) gateway.sendKernelEvent({ type: "delegations", revision });
  await settle();
  assert.equal(reads.delegations, before.delegations + 1, "changes during a read do not queue more reads");
  release();
  await panel.getByTestId("delegation-job-fixture-tail").waitFor();
  await settle();
  assert.equal(reads.delegations, before.delegations + 2, "one read after the held one brings the latest list");

  release = hold("delegations");
  const releaseDetail = hold("delegation");
  gateway.sendKernelEvent({ type: "delegations", revision: 30 });
  await settle();
  await detail.getByRole("button", { name: "위임 취소" }).click();
  await settle();
  assert.deepEqual(cancellations, [running.id, busy.id], "the person can cancel while the list and the detail are still being read");
  release();
  releaseDetail();
  await detail.getByText("취소됨", { exact: false }).waitFor();
  await panel.getByTestId("delegation-job-fixture-busy").getByText("취소됨", { exact: true }).waitFor();
  assert.equal(reads.delegation_backends, before.delegation_backends, "events and commands never check the backends");

  const releaseBackends = hold("delegation_backends");
  await refresh.click();
  records.set("fixture-late", record("fixture-late", "queued"));
  gateway.sendKernelEvent({ type: "delegations", revision: 31 });
  await panel.getByTestId("delegation-job-fixture-late").waitFor();
  assert.equal(reads.delegation_backends, before.delegation_backends + 1, "the person's refresh checks the backends once");
  assert.equal(await panel.locator(".work-header").getByRole("button", { name: "읽는 중…" }).isDisabled(), true, "the button shows the read");
  releaseBackends();
  await refresh.waitFor();
  await settle();
  // 상단의 로그인 창을 닫아도 상태를 한 번 다시 확인한다.
  await app.evaluate(() => { globalThis.delegationManualOpens.length = 0; });
  await login.click();
  await settle();
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].webContents.send("akra:delegated-chat-manual-closed"));
  await settle();
  assert.equal(reads.delegation_backends, before.delegation_backends + 2, "closing the login window checks the account once more");
  console.log("PASS bursts of events coalesce, never start a backend check, and never block a cancel");

  await panel.getByRole("button", { name: "새 위임", exact: true }).click();
  await input.fill(instruction);
  await panel.getByLabel("대상 대화").selectOption("continue");
  const chatInput = panel.getByLabel("ChatGPT 대화 주소");
  await chatInput.fill("https://example.test/c/12345678-1234-1234-1234-123456789abc");
  assert.equal(await submit.isDisabled(), true);
  await chatInput.fill(conversationUrl);
  await submit.click();
  await panel.getByText("fixture request failed").waitFor();
  assert.equal(await input.inputValue(), instruction);
  // 다른 폴더의 대화에 다녀오거나 패널을 닫았다 열어도 쓰던 지시와 대상이 남는다.
  const typed = (value) => page.waitForFunction((wanted) => document.querySelector(".delegation-form textarea")?.value === wanted, value);
  await page.getByTestId("thread-entry").filter({ hasText: otherThread.name }).click();
  await typed("");
  await page.getByTestId("thread-entry").filter({ hasNotText: otherThread.name }).first().click();
  await typed(instruction);
  await clickTool(page, "delegation-toggle");
  await panel.waitFor({ state: "detached" });
  await clickTool(page, "delegation-toggle");
  await typed(instruction);
  assert.equal(await chatInput.inputValue(), conversationUrl);
  await submit.click();
  await detail.getByText("Task of fixture-submitted").waitFor();
  await panel.getByRole("button", { name: "새 위임", exact: true }).click();
  assert.equal(await input.inputValue(), "");
  assert.equal(submissions.length, 2);
  assert.equal(submissions[0].instruction, instruction);
  assert.deepEqual(submissions[0].session, { mode: "continue", chat_url: conversationUrl });
  assert.ok(submissions[0].idempotency_key);
  assert.equal(submissions[0].idempotency_key, submissions[1].idempotency_key);
  assert.ok(!gateway.receivedMethods.some((method) => method === "turn/start" || method === "turn/steer"));
  console.log("PASS text submit, failure and navigation preserve the draft, and retry reuses the request key");

  // 접수를 기다리는 동안 패널을 닫아도, 접수된 지시는 다시 나오지 않는다.
  const releaseSubmit = hold("submit");
  await input.fill("닫은 뒤에 접수되는 지시");
  await submit.click();
  await panel.getByRole("button", { name: "접수 중…" }).waitFor();
  await clickTool(page, "delegation-toggle");
  await panel.waitFor({ state: "detached" });
  await clickTool(page, "delegation-toggle");
  await typed("닫은 뒤에 접수되는 지시");
  releaseSubmit();
  await typed("");
  assert.equal(submissions.length, 3);
  console.log("PASS a submission that ends after the panel was closed clears its draft");
  console.log(await panel.innerText());
} finally {
  if (app) await app.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
