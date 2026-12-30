// Run only through the private Win32 desktop fixture, never on the user's input desktop.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { closeApp } from "./closeApp.mjs";
import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../../fake-gateway/fakeGateway.ts";

if (process.platform !== "win32" || !process.env.AKRA_E2E_PRIVATE_DESKTOP?.startsWith("akra-accelerator-")) {
  throw new Error("This fixture requires the private Win32 desktop runner");
}
const desktopDir = resolve(fileURLToPath(new URL("../../../", import.meta.url)));
const root = await mkdtemp(join(tmpdir(), "akra-accelerator-"));
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING]);
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint,
  AKRA_DESKTOP_USER_DATA: join(root, "user-data"), AKRA_HOME: root };
delete env.ELECTRON_RUN_AS_NODE;
delete env.AKRA_DESKTOP_HIDDEN;
const app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir], env });
console.log("NATIVE_ELECTRON_PID=" + await app.evaluate(() => process.pid));
try {
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await app.evaluate(({ Menu }) => {
    const item = Menu.getApplicationMenu().getMenuItemById("new-window");
    globalThis.acceleratorClicks = 0;
    const click = item.click;
    item.click = (...args) => { globalThis.acceleratorClicks += 1; return click(...args); };
  });
  const window = await app.browserWindow(page);
  console.log("PRIVATE_WINDOW=" + JSON.stringify(await window.evaluate(window => {
    window.show(); window.focus(); window.webContents.focus();
    return { visible: window.isVisible(), focused: window.isFocused(), rendererFocused: window.webContents.isFocused() };
  })));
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
  await closeApp(app);
  await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5 });
}
