// X3: actual Electron window lifecycle and supported Tray menu. Native dialog choices
// and hide/show are instrumented; the page broker and Gateway are fakes, not installed-account proof.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";
import { clickTool } from "./fixtures/toolMenu.mjs";

const root = await mkdtemp(join(tmpdir(), "akra-exit-"));
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING]);
const env = { ...process.env, AKRA_GATEWAY_BIN: process.execPath, AKRA_GATEWAY_ENDPOINT: gateway.endpoint,
  AKRA_HOME: root, AKRA_TUNNEL_HOME: root, AKRA_DESKTOP_USER_DATA: root, AKRA_DESKTOP_HIDDEN: "1" };
delete env.ELECTRON_RUN_AS_NODE;
let app;
try {
  // The real transport starts "node desktop-browser-bridge" in the isolated working directory.
  await writeFile(join(root, "desktop-browser-bridge"), `
    const send = value => console.log(JSON.stringify(value));
    require("node:readline").createInterface({ input: process.stdin }).on("line", line => {
      const { id, command } = JSON.parse(line);
      send({ id, result: command === "prepare" ? { registrationId: "fixture", sessionFile: "unused" } : {} });
    });
    send({ type: "ready" });
  `);
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"),
    args: [join(fileURLToPath(import.meta.url), "../../.."), ...(process.env.CI ? ["--no-sandbox"] : [])], cwd: root, env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15000);
  const connected = p => p.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await connected(page);
  await app.evaluate(({ BrowserWindow, dialog, ipcMain, Tray }) => {
    const owner = BrowserWindow.getAllWindows()[0];
    const state = globalThis.exitTest = { owner, choice: "취소", dialogs: [], shown: 0, hidden: 0 };
    ipcMain.on("akra:report-working", (event, _, threads) => {
      if (event.sender === owner.webContents) state.active = threads;
    });
    dialog.showMessageBoxSync = (...args) => {
      const options = args.at(-1);
      state.dialogs.push(options);
      return options.buttons.indexOf(state.choice);
    };
    // Real Tray, real menu. Count visibility requests without putting a test window on the user's desktop.
    const setMenu = Tray.prototype.setContextMenu;
    Tray.prototype.setContextMenu = function(menu) { state.menu = menu; return setMenu.call(this, menu); };
    owner.isVisible = () => state.shown === state.hidden;
    owner.hide = () => { state.hidden++; owner.emit("hide"); };
    owner.show = () => { state.shown++; owner.emit("show"); };
  });
  await clickTool(page, "browser-toggle");
  await page.locator('[data-testid="browser-slot"][data-active-profile="default"]').waitFor();
  const thread = "desktop-browser-42";
  await page.evaluate(async id => {
    const agent = window.akra.browser.agent;
    const prepared = await agent.prepare(["browser"]);
    await agent.setActiveThread(id);
    await agent.bind(prepared.registrationId, id);
  }, thread);
  const activate = async id => {
    gateway.sendAppServerNotification("thread/status/changed", { threadId: id, status: { type: "active", activeFlags: [] } });
    for (let i = 0; i < 120; i++) {
      if (await app.evaluate((_, key) => globalThis.exitTest.active?.includes(key), id)) return;
      await page.waitForTimeout(50);
    }
    assert.fail("renderer did not report the active thread");
  };
  await activate("independent");
  await activate(thread);
  const other = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu().getMenuItemById("new-window").click());
  const second = await other;
  await connected(second);
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows().find(w => w !== globalThis.exitTest.owner).close());
  assert.equal(await app.evaluate(() => globalThis.exitTest.dialogs.length), 0);

  const warning = await app.evaluate(() => {
    const s = globalThis.exitTest;
    s.owner.close();
    return s.dialogs.at(-1);
  });
  assert.equal(warning.defaultId, warning.cancelId);
  assert.match(warning.detail, /내장 브라우저 · 대화 desktop-browser-42/);
  assert.doesNotMatch(warning.detail, /independent/);
  assert.equal((await page.evaluate(() => window.akra.browser.agent.status())).phase, "active");
  await app.evaluate(({ app }) => app.quit());
  assert.equal(await app.evaluate(() => globalThis.exitTest.dialogs.length), 2);
  if (["win32", "darwin"].includes(process.platform)) {
    assert.ok(warning.buttons.includes("트레이로 최소화"));
    const counts = await app.evaluate(({ app }) => {
      const s = globalThis.exitTest;
      s.choice = "트레이로 최소화";
      app.quit();
      s.menu.items[0].click();
      return [s.hidden, s.shown];
    });
    assert.deepEqual(counts, [1, 1]);
    // Starting the app again shows the tray window; the second process ends without a window of its own.
    await app.evaluate(({ app }) => app.quit());
    const again = spawn(createRequire(import.meta.url)("electron"), [join(fileURLToPath(import.meta.url), "../../..")],
      { cwd: root, env, stdio: "ignore", windowsHide: true });
    assert.equal((await once(again, "exit", { signal: AbortSignal.timeout(15_000) }))[0], 0);
    for (let i = 0; i < 100 && await app.evaluate(() => globalThis.exitTest.shown) < 2; i++) await page.waitForTimeout(50);
    assert.deepEqual(await app.evaluate(({ BrowserWindow }) =>
      [globalThis.exitTest.hidden, globalThis.exitTest.shown, BrowserWindow.getAllWindows().length]), [2, 2, 1]);
    assert.equal((await page.evaluate(() => window.akra.browser.agent.status())).phase, "active");
  } else {
    assert.deepEqual(warning.buttons, ["취소", "창 닫기"]);
  }
  const exit = once(app.process(), "exit", { signal: AbortSignal.timeout(15_000) });
  await app.evaluate(({ app }) => {
    globalThis.exitTest.choice = "종료";
    setImmediate(() => app.quit());
  });
  assert.equal((await exit)[0], 0);
  app = null;
  assert.ok(!gateway.receivedMethods.includes("turn/start"));
  console.log("PASS: window ownership, cancel, supported tray restore and explicit ADE quit");
} finally {
  if (app) await app.evaluate(({ app }) => app.exit(1)).catch(() => {});
  await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 6 });
}
