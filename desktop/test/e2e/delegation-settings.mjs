// #2879: real renderer/preload, fake Gateway and setting replies; no ChatGPT page or model turn.
import { clickTool } from "./fixtures/toolMenu.mjs";
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import * as fake from "../fake-gateway/fakeGateway.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const profile = await mkdtemp(join(tmpdir(), "akra-delegation-settings-"));
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.BASIC_RECORDING]);
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_USER_DATA: profile,
  AKRA_TUNNEL_HOME: join(profile, "missing-tunnel"), AKRA_DESKTOP_HIDDEN: "1" };
delete env.ELECTRON_RUN_AS_NODE;
delete env.AKRA_DESKTOP_DELEGATED_CHAT;
const app = await electron.launch({ executablePath: electronPath, args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const first = await app.firstWindow();
  await first.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  const initial = await first.evaluate(() => window.akra.delegatedChat.state());
  assert.equal(initial.enabled, false);
  assert.equal(initial.active, false);
  await first.evaluate(() => window.akra.delegatedChat.setEnabled(true).catch(() => undefined));
  assert.equal((await first.evaluate(() => window.akra.delegatedChat.state())).active, false);
  assert.equal(await first.getByTestId("delegation-toggle").count(), 0);
  console.log("PASS the real hidden/debug shell cannot activate a delegated driver");

  // Replace only the settings authority for renderer interaction coverage.
  await app.evaluate(({ BrowserWindow, ipcMain }) => {
    globalThis.fixtureDelegatedState = { enabled: false, active: false, reason: "disabled", revision: 10 };
    globalThis.fixtureDelegatedMode = "normal";
    globalThis.fixtureDelegatedCalls = [];
    const publish = (enabled, active, reason) => {
      const next = { enabled, active, reason, revision: globalThis.fixtureDelegatedState.revision + 1 };
      globalThis.fixtureDelegatedState = next;
      for (const window of BrowserWindow.getAllWindows()) window.webContents.send("akra:delegated-chat-changed", next);
      return next;
    };
    ipcMain.removeHandler("akra:delegated-chat-settings");
    ipcMain.removeHandler("akra:delegated-chat-set-enabled");
    ipcMain.handle("akra:delegated-chat-settings", () => globalThis.fixtureDelegatedState);
    ipcMain.handle("akra:delegated-chat-set-enabled", (_event, enabled) => {
      globalThis.fixtureDelegatedCalls.push(enabled);
      if (!enabled) {
        const off = publish(false, false, "disabled");
        globalThis.fixtureResolveEnable?.();
        globalThis.fixtureResolveEnable = undefined;
        return off;
      }
      if (globalThis.fixtureDelegatedMode === "save-failed") return publish(false, false, "settings_save_failed");
      if (globalThis.fixtureDelegatedMode === "cancel") return globalThis.fixtureDelegatedState;
      const on = publish(true, true, null);
      if (globalThis.fixtureDelegatedMode === "delayed") {
        return new Promise(resolve => { globalThis.fixtureResolveEnable = () => resolve(on); });
      }
      return on;
    });
  });
  await first.reload();
  await first.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  const opening = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu().getMenuItemById("new-window").click());
  const second = await opening;
  await second.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });

  await clickTool(first, "tunnel-toggle");
  await first.getByRole("button", { name: "ChatGPT 위임 설정" }).click();
  await first.waitForFunction(() => document.querySelector(".settings-nav [aria-current]")?.textContent === "연결");
  await first.getByTestId("settings-search").fill("ChatGPT 위임");
  const setToggle = async (page, value) => {
    const control = page.getByTestId("settings-delegated-chat");
    if (await control.isChecked() !== value) await control.click();
    await page.waitForFunction(expected => document.querySelector('[data-testid="settings-delegated-chat"]')?.checked === expected, value);
  };
  const toggle = first.getByTestId("settings-delegated-chat");
  await toggle.waitFor();
  assert.equal(await toggle.isChecked(), false);
  await setToggle(first, true);
  await second.getByTestId("delegation-toggle").waitFor({ state: "attached" });
  await clickTool(second, "delegation-toggle");
  await second.getByTestId("settings-open").click();
  const secondToggle = second.getByTestId("settings-delegated-chat");
  await secondToggle.waitFor();
  await second.waitForFunction(() => document.querySelector('[data-testid="settings-delegated-chat"]')?.checked === true);
  assert.equal(await secondToggle.isChecked(), true);
  await setToggle(first, false);
  await second.waitForFunction(() => !document.querySelector('[data-testid="settings-delegated-chat"]').checked);
  await second.getByTestId("delegation-toggle").waitFor({ state: "detached" });
  await second.keyboard.press("Escape");
  await second.getByRole("region", { name: "Tunnel 연결 상태" }).waitFor();
  console.log("PASS setting changes reach both windows and disabling returns an open delegation panel to Tunnel");

  await app.evaluate(() => { globalThis.fixtureDelegatedMode = "remote"; });
  await setToggle(first, true);
  await first.getByTestId("settings-delegated-chat-status").filter({ hasText: "켜짐 · 위임할 작업은 직접 선택합니다" }).waitFor();
  await setToggle(first, false);
  await app.evaluate(() => { globalThis.fixtureDelegatedMode = "save-failed"; });
  await toggle.click();
  await first.getByRole("button", { name: "끄기 다시 저장" }).waitFor();
  assert.equal(await toggle.isChecked(), false);
  await first.getByRole("button", { name: "끄기 다시 저장" }).click();
  await first.getByTestId("settings-delegated-chat-status").filter({ hasText: "새 위임을 보내지 않습니다" }).waitFor();
  console.log("PASS remote connector activation does not require a local Tunnel installation and save failure offers a safe off retry");

  await app.evaluate(() => { globalThis.fixtureDelegatedMode = "cancel"; });
  await toggle.click();
  assert.equal(await toggle.isChecked(), false);
  await app.evaluate(() => { globalThis.fixtureDelegatedMode = "delayed"; });
  await setToggle(first, true);
  await second.getByTestId("settings-open").click();
  await secondToggle.waitFor();
  await second.waitForFunction(() => document.querySelector('[data-testid="settings-delegated-chat"]').checked);
  await setToggle(second, false);
  await first.waitForFunction(() => !document.querySelector('[data-testid="settings-delegated-chat"]').checked);
  await first.getByTestId("delegation-toggle").waitFor({ state: "detached" });
  // The stale successful enable response was delivered after the newer disable event.
  assert.equal(await secondToggle.isChecked(), false);
  assert.equal((await first.evaluate(() => window.akra.delegatedChat.state())).enabled, false);
  assert.ok(!gateway.receivedMethods.some(method => method === "turn/start" || method === "turn/steer"));
  console.log("PASS cancelled enable and a late enable response cannot reverse another window's disable");

  await app.evaluate(({ BrowserWindow }) => {
    globalThis.fixtureDelegatedState = { enabled: false, active: false, reason: "stop_failed", revision: globalThis.fixtureDelegatedState.revision + 1 };
    for (const window of BrowserWindow.getAllWindows()) window.webContents.send("akra:delegated-chat-changed", globalThis.fixtureDelegatedState);
  });
  await first.getByTestId("settings-delegated-chat-status").filter({ hasText: "앱을 종료한 뒤 다시 여세요" }).waitFor();
  assert.equal(await toggle.isDisabled(), true);
  assert.equal(await first.getByRole("button", { name: "다시 연결" }).count(), 0);
  console.log("PASS a failed shutdown blocks re-enabling and explains the required restart");
} finally {
  await app.close();
  await gateway.close();
  await rm(profile, { recursive: true, force: true, maxRetries: 5 });
}
