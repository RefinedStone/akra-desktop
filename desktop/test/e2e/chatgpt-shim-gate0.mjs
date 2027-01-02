// 화면 시험 (plan 37 게이트 0): 실제 Gateway 의 shim host `chatgpt-poc` 에 Desktop 이 쓴다. 이 브랜치로 만든
// akra-gateway(AKRA_GATEWAY_BIN) 를 임시 AKRA_HOME, 임시 CODEX_HOME, AKRA_CHATGPT_SHIM=1 로 띄운다. 로컬 host 는
// 가짜 codex(`test/fixtures/stubCodexAppServer.mjs`) 이다. 실제 app-server, 모델 턴, 네트워크, 사용자의 `~/.codex` 와
// `~/.akra` 는 쓰지 않는다. Windows 의 Gateway pipe 는 사용자에 묶이므로, 이 사용자의 Gateway 가 돌고 있으면 시작하지
// 못한다. 창은 숨긴 채로 돌린다.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";
import { cleanupSteps, bounded } from "../fixtures/gate0Cleanup.mjs";
import { acceptConfirms } from "./fixtures/confirm.mjs";

assert.equal(process.platform, "win32", "The stub codex launcher is the Windows npm cmd shim.");
// Archival A1 gate: B1 replaces the fixed answer with the real driver.
assert.equal(process.env.AKRA_GATE0_A1, "1", "Gate 0 is A1-only; use the archived A1 Gateway binary and set AKRA_GATE0_A1=1.");
const gatewayBin = process.env.AKRA_GATEWAY_BIN;
assert.ok(gatewayBin && existsSync(gatewayBin), "AKRA_GATEWAY_BIN must point to akra-gateway built from this branch");
const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");

const POC_HOST = "chatgpt-poc";
// A1 의 고정 답이다 (`crates/outbound/src/adapter/outbound/chatgpt_shim/host.rs` 의 FAKE_AGENT_TEXT).
const FAKE_AGENT_TEXT = "ChatGPT PoC 의 가짜 답입니다. 아직 ChatGPT 로 보내지 않습니다 (plan 37 A1).";
const PROMPT = "게이트 0 의 첫 글";

// 경로가 짧아야 한다: upstream 소켓 경로는 103 바이트 한도이다.
const root = mkdtempSync(join(tmpdir(), "g0-"));
for (const dir of ["h", "codex", "profile", "tmp", "user-data", "bin/node_modules/@openai/codex/bin"]) mkdirSync(join(root, dir), { recursive: true });
const akraHome = join(root, "h");
// Gateway 가 PATH 에서 찾는 codex 이다. npm 의 표준 cmd shim 모양이어야 Gateway 가 받아들인다.
writeFileSync(join(root, "bin", "codex.cmd"), [
  "@ECHO off", "GOTO start", ":find_dp0", "SET dp0=%~dp0", "EXIT /b", ":start", "SETLOCAL", "CALL :find_dp0", "",
  "IF EXIST \"%dp0%\\node.exe\" (", "  SET \"_prog=%dp0%\\node.exe\"", ") ELSE (", "  SET \"_prog=node\"",
  "  SET PATHEXT=%PATHEXT:;.JS;=;%", ")", "",
  "endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js\" %*", "",
].join("\r\n"));
// The launcher is fixed code; this run's values live in a JSON file beside it.
const launcherDir = join(root, "bin/node_modules/@openai/codex/bin");
writeFileSync(join(launcherDir, "stub.json"), JSON.stringify({
  stub: pathToFileURL(join(desktopDir, "test", "fixtures", "stubCodexAppServer.mjs")).href,
  root, pipe: `\\\\.\\pipe\\akra-e2e-codex-${randomUUID()}`,
}));
writeFileSync(join(launcherDir, "codex.js"), [
  "const { stub, ...options } = require(\"./stub.json\");",
  "import(stub).then((m) => m.runStubCodex(process.argv.slice(2), options));", "",
].join("\n"));

const keep = /^(systemroot|windir|systemdrive|comspec|pathext)$/i;
const baseEnv = Object.fromEntries(Object.entries(process.env).filter(([key]) => keep.test(key)));
const profile = join(root, "profile");
Object.assign(baseEnv, {
  PATH: [join(root, "bin"), dirname(process.execPath), join(process.env.SystemRoot ?? "C:\\Windows", "System32")].join(";"),
  HOME: profile, USERPROFILE: profile, APPDATA: profile, LOCALAPPDATA: profile, TEMP: join(root, "tmp"), TMP: join(root, "tmp"),
  AKRA_HOME: akraHome, CODEX_HOME: join(root, "codex"),
});
// shim host 를 켠다. Dots 클라우드 host 도 켜서 그 host 가 읽기 전용으로 남는지 본다. CODEX_HOME 에 auth.json 이
// 없으므로 클라우드 host 는 접속 전에 실패하고 네트워크에 가지 않는다.
const gateway = spawn(gatewayBin, [], {
  cwd: root, env: { ...baseEnv, AKRA_CHATGPT_SHIM: "1", AKRA_DOTS_CLOUD: "1" }, windowsHide: true, stdio: ["ignore", "pipe", "pipe"],
});
const gatewayLog = [];
gateway.stderr.on("data", (chunk) => gatewayLog.push(String(chunk)));
const gatewayExit = once(gateway, "exit");
gatewayExit.catch(() => {});

const failures = [];
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${!ok && detail ? ` | ${detail}` : ""}`);
  if (!ok) failures.push(name);
};
const localMethods = () => {
  const path = join(root, "local-requests.jsonl");
  return existsSync(path) ? readFileSync(path, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line).method) : [];
};

let app;
try {
  const lines = createInterface({ input: gateway.stdout });
  const exitedEarly = gatewayExit.then(([code]) => { throw new Error(`Gateway exited before listening (${code}): ${gatewayLog.join("").slice(-2000)}`); });
  exitedEarly.catch(() => {}); // The normal exit at the end of the test is not a failure.
  const [line] = await Promise.race([once(lines, "line", { signal: AbortSignal.timeout(60_000) }), exitedEarly]);
  const endpoint = /^akra-gateway listening on (.+)$/.exec(line)?.[1];
  assert.ok(endpoint, `unexpected Gateway line: ${line}`);

  const env = { ...baseEnv, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_GATEWAY_BIN: join(root, "no-native-daemon.exe"),
    AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "user-data") };
  app = await electron.launch({ executablePath: electronPath, args: [desktopDir], env });
  const page = await app.firstWindow();
  await acceptConfirms(page);
  const pocSection = page.locator(`[data-testid="remote-host"][data-host="${POC_HOST}"]`);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });

  // 실제 Gateway 가 알린 host 마다 스위치가 생긴다. Dots 클라우드 host 에는 없다.
  await page.getByTestId("settings-open").click();
  const pocSwitch = page.getByTestId(`settings-remote-write-${POC_HOST}`);
  await pocSwitch.waitFor({ timeout: 10_000 });
  check("the real Gateway announces the shim host and its write switch is off by default", !(await pocSwitch.isChecked()));
  check("the Dots cloud host has no write switch", (await page.getByTestId("settings-remote-write-cloud").count()) === 0);
  await pocSwitch.check();
  await page.getByTestId("settings").getByTitle("닫기").click();
  await pocSection.getByTestId("remote-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 15_000 });
  check("the shim host is marked as limited writes", (await pocSection.innerText()).includes("제한된 쓰기"));

  // 새 대화를 shim host 에 만들고 입력창으로 보낸다.
  await pocSection.getByTestId("remote-new-thread").click();
  await page.getByTestId("remote-source").filter({ hasText: POC_HOST }).waitFor({ timeout: 10_000 });
  await page.waitForFunction(() => !document.querySelector('[data-testid="composer-input"]')?.disabled, null, { timeout: 10_000 });
  await page.getByTestId("composer-input").fill(PROMPT);
  await page.getByTestId("composer-send").click();
  const agent = page.getByTestId("item-agent").filter({ hasText: FAKE_AGENT_TEXT });
  await agent.waitFor({ timeout: 15_000 });
  await page.locator('[data-testid="turn"][data-status="completed"]').waitFor({ timeout: 10_000 });
  check("the fake user message is drawn like a normal thread", (await page.getByTestId("item-user").filter({ hasText: PROMPT }).count()) === 1);
  check("the fixed agent message is drawn like a normal thread", (await agent.count()) === 1);
  check("the turn ends and the composer is ready again", (await page.getByTestId("composer-interrupt").count()) === 0);
  check("no approval UI is shown", (await page.getByTestId("approvals").count()) === 0 && (await page.getByTestId("approval").count()) === 0);
  const local = localMethods();
  check("the stub is the local host, and thread/start and turn/start never reach it",
    local.includes("initialize") && !local.includes("thread/start") && !local.includes("turn/start"), local.join(","));
  const store = readFileSync(join(akraHome, "chatgpt-shim", "store.jsonl"), "utf8");
  check("the shim store keeps the user and agent items", store.includes(PROMPT) && store.includes(FAKE_AGENT_TEXT));

  // 다시 불러와도 shim 저장소에서 같은 항목을 그린다.
  await page.reload();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await pocSection.getByTestId("remote-thread-entry").first().click();
  await page.getByTestId("item-agent").filter({ hasText: FAKE_AGENT_TEXT }).waitFor({ timeout: 15_000 });
  check("the items persist after reload", (await page.getByTestId("item-user").filter({ hasText: PROMPT }).count()) === 1
    && (await page.getByTestId("composer-input").count()) === 1);

  // Dots 를 켜도 클라우드 host 는 읽기 전용이다.
  await page.getByRole("button", { name: "검색과 명령" }).click();
  await page.getByTestId("palette").getByText("Dots 켜기 / 끄기").click();
  const cloudSection = page.locator('[data-testid="remote-host"][data-host="cloud"]');
  await cloudSection.waitFor({ timeout: 15_000 });
  check("the Dots cloud host stays read-only", (await cloudSection.innerText()).includes("읽기 전용")
    && (await cloudSection.getByTestId("remote-new-thread").count()) === 0, await cloudSection.innerText());
  if (process.env.AKRA_QA_SCREENSHOT) {
    await pocSection.getByTestId("remote-thread-entry").first().click();
    await page.getByTestId("item-agent").filter({ hasText: FAKE_AGENT_TEXT }).waitFor({ timeout: 15_000 });
    await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT, animations: "disabled" });
  }
} catch (error) {
  check(`flow finished without error (${String(error).split("\n")[0]})`, false);
} finally {
  const alive = (child) => child && child.exitCode === null && child.signalCode === null;
  const killTree = (child) => {
    if (!alive(child) || !child.pid) return;
    const killed = spawnSync("taskkill.exe", ["/PID", String(child.pid), "/T", "/F"], { windowsHide: true, timeout: 10_000 });
    if (killed.error) throw killed.error;
    // The process can exit naturally while taskkill is running; verify exit below.
  };
  const waitForExit = async (child) => {
    if (alive(child)) await bounded(once(child, "exit"), 10_000, "process exit");
  };
  // Even if a window close rejects, the other process tree and orphan fixture
  // must still be cleaned up. The fixture's sentinel also works after Gateway exit.
  const errors = await cleanupSteps([
    ["fixture shutdown signal", async () => writeFileSync(join(root, "fixture.stop"), "")],
    ["Electron", async () => {
      if (!app) return;
      const child = app.process();
      try {
        if (alive(child)) {
          await bounded(Promise.all(app.windows().map((window) => window.close())), 5_000, "close Electron windows");
          await waitForExit(child);
        }
      } catch (error) {
        killTree(child);
        await waitForExit(child);
        throw error;
      }
    }],
    ["Gateway", async () => {
      killTree(gateway);
      await waitForExit(gateway);
    }],
    ["fixture processes", async () => {
      const path = join(root, "fixture-processes.jsonl");
      const deadline = Date.now() + 10_000;
      const running = () => (existsSync(path) ? readFileSync(path, "utf8").split("\n").filter(Boolean).map(Number) : []).filter((pid) => {
        try { process.kill(pid, 0); return true; } catch (error) { return error.code !== "ESRCH"; }
      });
      while (running().length && Date.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 100));
      assert.deepEqual(running(), [], "fixture process did not exit");
    }],
  ]);
  for (const error of errors) check(error, false);
  // Preserve diagnostic files if a cleanup step failed.
  if (errors.length === 0) {
    try { rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); }
    catch (error) { check("temporary directory cleanup", false, String(error)); }
  } else console.error("Gate 0 cleanup diagnostics retained:", root);
}
process.exit(failures.length === 0 ? 0 : 1);
