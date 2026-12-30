// Run through the private Win32 desktop fixture, never on the user's input desktop.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { closeApp } from "./closeApp.mjs";
import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../../fake-gateway/fakeGateway.ts";

function verifyPrivateDesktop() {
  const expected = process.env.AKRA_E2E_PRIVATE_DESKTOP;
  const python = process.env.AKRA_E2E_DESKTOP_PYTHON;
  if (process.platform !== "win32" || !expected?.startsWith("akra-accelerator-") || !python) {
    throw new Error("This fixture requires the private Win32 desktop runner");
  }
  // The probe inherits this Node process's actual Win32 desktop. It refuses the input desktop.
  const probe = spawnSync(python, [fileURLToPath(new URL("./newWindowAccelerator.py", import.meta.url)),
    "--verify-private-desktop", expected], { encoding: "utf8", windowsHide: true, timeout: 10_000 });
  if (probe.error || probe.status !== 0) throw new Error("Private desktop verification failed: " + (probe.error ?? probe.stderr));
  const state = JSON.parse(probe.stdout);
  assert.equal(state.desktop, expected);
  assert.equal(state.isolated, true);
  assert.notEqual(state.inputDesktop, expected);
}

verifyPrivateDesktop();
const desktopDir = resolve(fileURLToPath(new URL("../../../", import.meta.url)));
let root;
let gateway;
let app;
try {
  root = await mkdtemp(join(tmpdir(), "akra-accelerator-"));
  gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING]);
  const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint,
    AKRA_DESKTOP_USER_DATA: join(root, "user-data"), AKRA_HOME: root };
  delete env.ELECTRON_RUN_AS_NODE;
  delete env.AKRA_DESKTOP_HIDDEN;
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir], env });
  console.log("NATIVE_ELECTRON_PID=" + await app.evaluate(() => process.pid));
  const page = await app.firstWindow();
  // Fault injection proves Job Object cleanup even when JavaScript finally cannot run.
  if (process.env.AKRA_E2E_ACCELERATOR_TEST_CRASH === "1") process.exit(77);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await app.evaluate(({ Menu }) => {
    const item = Menu.getApplicationMenu().getMenuItemById("new-window");
    globalThis.acceleratorClicks = 0;
    const click = item.click;
    item.click = (...args) => { globalThis.acceleratorClicks += 1; return click(...args); };
  });
  const window = await app.browserWindow(page);
  verifyPrivateDesktop();
  console.log("PRIVATE_WINDOW=" + JSON.stringify(await window.evaluate(window => {
    window.show(); window.focus(); window.webContents.focus();
    return { visible: window.isVisible(), focused: window.isFocused(), rendererFocused: window.webContents.isFocused() };
  })));
  verifyPrivateDesktop();
  const [second] = await Promise.all([
    app.waitForEvent("window", { timeout: 10_000 }),
    window.evaluate(window => {
      window.webContents.sendInputEvent({ type: "keyDown", keyCode: "N", modifiers: ["control", "shift"] });
      window.webContents.sendInputEvent({ type: "keyUp", keyCode: "N", modifiers: ["control", "shift"] });
    }),
  ]);
  await second.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.waitForTimeout(250);
  assert.deepEqual(await app.evaluate(({ BrowserWindow }) => ({
    windows: BrowserWindow.getAllWindows().length, clicks: globalThis.acceleratorClicks,
  })), { windows: 2, clicks: 1 });
  console.log("PASS Electron Ctrl+Shift+N accelerator invokes the existing menu once and opens exactly one window");
} finally {
  try {
    if (app) await closeApp(app);
  } finally {
    try {
      await gateway?.close();
    } finally {
      if (root) await rm(root, { recursive: true, force: true, maxRetries: 5 });
    }
  }
}
