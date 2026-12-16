// Hidden Electron smoke against the repository fake Gateway, without a real account or model turn.
import { strict as assert } from "node:assert";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-gateway-window-"));
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, fake.BASIC_RECORDING, {
  hosts: ["cloud"],
  dots: [{ id: "fixture-dot", displayName: "Fixture", status: "active", kind: "orbit", paused: false,
    rootThreadId: "fixture-thread", messagingRoomId: "fixture-room" }],
});
const env = {
  ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1",
  AKRA_DESKTOP_USER_DATA: userData, AKRA_HOME: userData,
};
delete env.ELECTRON_RUN_AS_NODE;

async function until(name, condition) {
  const deadline = Date.now() + 15_000;
  while (!condition() && Date.now() < deadline) await sleep(25);
  assert.ok(condition(), name);
  console.log("PASS " + name);
}
const initializations = () => gateway.receivedMethods.filter(method => method === "initialize").length;
const count = () => gateway.activeConnectionCount();
const connected = page => page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
let app;
try {
  app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const first = await app.firstWindow();
  await connected(first);
  await until("main window initializes on one transport", () => count() === 1 && initializations() === 1);

  const beforeReload = initializations();
  await first.reload();
  await connected(first);
  await until("reload replaces the owned connection exactly once", () => count() === 1 && initializations() === beforeReload + 1);

  const beforeSecond = initializations();
  const another = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu()?.getMenuItemById("new-window")?.click());
  const second = await another;
  await connected(second);
  await until("two app windows own two transports", () => count() === 2 && initializations() === beforeSecond + 1);

  // Crash only the isolated newly created renderer. The first window must remain functional.
  const secondWindow = await app.browserWindow(second);
  await secondWindow.evaluate(win => win.webContents.forcefullyCrashRenderer());
  await until("renderer crash releases only that window's transport", () => count() === 1);
  await connected(first);
  assert.equal(initializations(), beforeSecond + 1);

  await secondWindow.evaluate(win => win.destroy());
  const beforeReconnect = initializations();
  gateway.disconnectClients();
  await until("the surviving window reconnects", () => count() === 1 && initializations() === beforeReconnect + 1);
  await connected(first);

  const beforeDot = initializations();
  const dotOpening = app.waitForEvent("window");
  assert.equal(await first.evaluate(() => window.akra.dots.openWindow("cloud", "fixture-dot")), true);
  const dot = await dotOpening;
  await dot.getByTestId("dot-window").waitFor({ timeout: 15_000 });
  await until("a detached Dot connects only to its named host", () =>
    gateway.activeConnectionCount("cloud") === 1 && count() === 1 && initializations() === beforeDot);
  await dot.close();
  await until("closing a detached Dot leaves the main connection alone", () =>
    gateway.activeConnectionCount("cloud") === 0 && count() === 1);
  assert.ok(![...gateway.receivedMethods, ...gateway.remoteReceivedMethods].some(method => method === "turn/start" || method === "turn/steer"));
  await first.close();
  await until("window close releases the final transport", () => count() === 0);
} finally {
  try { await app?.close(); }
  finally {
    await gateway.close();
    rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
  }
}
