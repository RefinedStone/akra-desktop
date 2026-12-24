// 화면 시험: 터미널에서 고른 출력을 복사하고, 붙여넣고, 대화에 넣는다. 셸을 띄우지 않는다 (main 의 터미널 IPC 를 시험용으로 바꾼다).
// 사용자의 클립보드도 읽거나 쓰지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-terminal-clipboard-"));
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING]);
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
const mac = process.platform === "darwin", windows = process.platform === "win32";

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await app.evaluate(({ ipcMain }) => {
    globalThis.terminalWrites = [];
    ipcMain.removeHandler("akra:terminal-open");
    ipcMain.handle("akra:terminal-open", () => ({ ok: true, id: 1, cwd: "fixture", shell: "fixture" }));
    ipcMain.removeAllListeners("akra:terminal-write");
    ipcMain.on("akra:terminal-write", (_event, _id, data) => globalThis.terminalWrites.push(data));
  });
  await page.evaluate(() => {
    window.copied = [];
    window.pastes = 0;
    navigator.clipboard.writeText = async (text) => { window.copied.push(text); };
    document.addEventListener("paste", (event) => { window.pastes += 1; event.preventDefault(); event.stopImmediatePropagation(); }, true);
  });
  const writes = () => app.evaluate(() => globalThis.terminalWrites.splice(0));
  const terminal = page.getByTestId("terminal-view");
  const select = (text) => terminal.evaluate((element, needle) => {
    const view = element.akraTerminal, buffer = view.buffer.active;
    for (let line = 0; line < buffer.length; line += 1) {
      const at = buffer.getLine(line).translateToString(true).indexOf(needle);
      if (at >= 0) { view.select(at, line, needle.length); return; }
    }
    throw new Error("text not found");
  }, text);

  await page.getByTestId("terminal-toggle").click();
  await terminal.waitFor();
  await page.waitForFunction(() => document.querySelector('[data-testid="terminal-view"]').akraTerminal);
  await page.waitForTimeout(200);
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].webContents.send("akra:terminal-data", 1, "$ cargo test\r\nerror[E0308]: mismatched types\r\n"));
  await page.waitForFunction(() => document.querySelector('[data-testid="terminal-view"]').akraTerminal.buffer.active.getLine(1).translateToString(true).includes("E0308"));
  await terminal.locator("textarea").focus();
  await writes();

  // 고른 글이 없으면 Ctrl+C 는 늘 명령을 끊는다.
  await page.keyboard.press("Control+c");
  assert.deepEqual(await writes(), ["\x03"], "without a selection Ctrl+C interrupts");

  if (!mac) {
    await select("error[E0308]: mismatched types");
    await page.keyboard.press(windows ? "Control+c" : "Control+Shift+c");
    assert.deepEqual(await writes(), [], "copying a selection does not interrupt the running command");
    assert.deepEqual(await page.evaluate(() => window.copied), ["error[E0308]: mismatched types"]);
    await page.keyboard.press("Control+c");
    assert.deepEqual(await writes(), ["\x03"], "the next Ctrl+C interrupts again: copying clears the selection");

    await page.keyboard.press(windows ? "Control+v" : "Control+Shift+v");
    assert.equal(await page.evaluate(() => window.pastes), 1, "the paste key pastes once");
    assert.deepEqual(await writes(), [], "the paste key does not send a control character");
  }
  console.log("PASS terminal copy and paste keys");

  const quote = page.getByTestId("terminal-quote");
  await select("error[E0308]");
  await page.waitForTimeout(100);
  assert.equal(await quote.count(), 0, "without an open conversation there is nothing to add to");
  await page.getByTestId("thread-entry").first().click();
  const composer = page.getByTestId("composer-input");
  await composer.waitFor();
  await composer.fill("왜 실패하나요?");
  await quote.click();
  assert.equal(await composer.inputValue(), "왜 실패하나요?\n\n터미널 출력:\n```\nerror[E0308]\n```\n\n", "the output joins the draft and nothing is sent");
  await page.waitForFunction(() => document.activeElement?.getAttribute("data-testid") === "composer-input");
  if (process.env.SHOT) for (let shot = 0; shot < 3; shot += 1) {
    await page.waitForTimeout(150);
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    (await import("node:fs")).writeFileSync(process.env.SHOT, Buffer.from(png, "base64"));
  }
  await terminal.evaluate((element) => element.akraTerminal.clearSelection());
  await quote.waitFor({ state: "detached" });
  assert.ok(!gateway.receivedMethods.some((method) => method === "turn/start" || method === "turn/steer"));
  console.log("PASS selected terminal output joins the draft of the open conversation");
} finally {
  if (app) await app.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true });
}
