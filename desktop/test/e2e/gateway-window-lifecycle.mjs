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
  dotMessages: [{ id: "fixture-message", createdAt: "2026-11-14T01:00:05Z", author: "Fixture",
    fromDot: true, text: "Synthetic Dot reply" }],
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
/** 창마다 안정 API 접속과, 기록을 읽고 대화를 찾는 실험 API 접속이 하나씩이다. */
const PER_WINDOW = 2;
const connected = page => page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
let app;
try {
  app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const first = await app.firstWindow();
  await connected(first);
  await until("main window initializes once on each of its transports", () => count() === PER_WINDOW && initializations() === PER_WINDOW);

  const beforeReload = initializations();
  const firstOwner = await app.browserWindow(first);
  await first.evaluate(() => window.akra.browser.show("default", { x: 0, y: 0, width: 200, height: 100 }, null));
  const browserViewId = await firstOwner.evaluate(win => win.contentView.children.find(child => child.webContents)?.webContents.id);
  assert.ok(browserViewId, "the initial renderer owns a native browser view");

  // Delay the real renderer entry script. A committed navigation must release the previous
  // document's resources even when the next document has not run a single line of renderer code.
  const entryUrl = await first.evaluate(() => document.querySelector('script[type="module"][src]')?.src);
  assert.ok(entryUrl, "the built renderer has a module entry");
  await firstOwner.evaluate(async (win, url) => {
    await win.webContents.session.clearCache();
    win.webContents.session.webRequest.onBeforeRequest({ urls: [url] }, (details, callback) => {
      if (details.webContentsId === win.webContents.id) win.once("akra-e2e-release-renderer", () => callback({}));
      else callback({});
    });
  }, entryUrl);
  await first.reload({ waitUntil: "commit" });
  await until("navigation retires the previous connection before ready", () => count() === 0 && initializations() === beforeReload);
  await first.waitForFunction(() => document.readyState === "interactive", null, { timeout: 15_000 });
  assert.equal(await app.evaluate(({ webContents }, id) => webContents.fromId(id) == null, browserViewId), true,
    "navigation retired the previous native browser view before ready");
  assert.equal(await firstOwner.evaluate(win => {
    const resumed = win.emit("akra-e2e-release-renderer");
    win.webContents.session.webRequest.onBeforeRequest(null);
    return resumed;
  }), true, "the module request was held");
  await connected(first);
  await until("reload replaces the owned connections exactly once", () => count() === PER_WINDOW && initializations() === beforeReload + PER_WINDOW);

  const beforeSecond = initializations();
  const another = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu()?.getMenuItemById("new-window")?.click());
  const second = await another;
  await connected(second);
  await until("two app windows own their own transports", () => count() === 2 * PER_WINDOW && initializations() === beforeSecond + PER_WINDOW);

  // Crash only the isolated newly created renderer. The first window must remain functional.
  const secondWindow = await app.browserWindow(second);
  await secondWindow.evaluate(win => win.webContents.forcefullyCrashRenderer());
  await until("renderer crash releases only that window's transports", () => count() === PER_WINDOW);
  await connected(first);
  assert.equal(initializations(), beforeSecond + PER_WINDOW);

  await secondWindow.evaluate(win => win.destroy());
  const beforeReconnect = initializations();
  gateway.disconnectClients();
  await until("the surviving window reconnects", () => count() === PER_WINDOW && initializations() === beforeReconnect + PER_WINDOW);
  await connected(first);

  const beforeDot = initializations();
  const beforeRemote = gateway.remoteReceivedMethods.filter(method => method === "initialize").length;
  const dotOpening = app.waitForEvent("window");
  assert.equal(await first.evaluate(() => window.akra.dots.openWindow("cloud", "fixture-dot")), true);
  const dot = await dotOpening;
  await dot.getByTestId("dot-view").getByText("Fixture", { exact: true }).waitFor({ timeout: 15_000 });
  await dot.getByTestId("dot-message").getByText("Synthetic Dot reply").waitFor({ timeout: 15_000 });
  await until("a detached Dot initializes and renders only through its named host", () =>
    gateway.activeConnectionCount("cloud") === 1 && count() === PER_WINDOW && initializations() === beforeDot &&
    gateway.remoteReceivedMethods.filter(method => method === "initialize").length === beforeRemote + 1);
  await dot.close();
  await until("closing a detached Dot leaves the main window's connections alone", () =>
    gateway.activeConnectionCount("cloud") === 0 && count() === PER_WINDOW);
  assert.ok(![...gateway.receivedMethods, ...gateway.remoteReceivedMethods].some(method => method === "turn/start" || method === "turn/steer"));
  await first.close();
  await until("window close releases the final transports", () => count() === 0);
} finally {
  try { await app?.close(); }
  finally {
    await gateway.close();
    rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
  }
}
