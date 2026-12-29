// 화면 시험: 터미널에서 고른 출력을 복사하고, 붙여넣고, 대화에 넣는다. 셸을 띄우지 않는다 (main 의 터미널 IPC 를 시험용으로 바꾼다).
// 사용자의 클립보드도 읽거나 쓰지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-terminal-clipboard-"));
/** 대화를 읽는 답을 미룬다. */
let held = null;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer: (method) => method === "thread/resume" && held
    ? { ...fake.loadReplayTable(fake.INTERRUPTED_TURN_RECORDING).get(method), replyAfter: held.promise } : undefined,
});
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
    let nextId = 1;
    ipcMain.handle("akra:terminal-open", () => ({ ok: true, id: nextId++, cwd: globalThis.terminalFolder ?? "fixture", shell: "fixture" }));
    ipcMain.removeAllListeners("akra:terminal-write");
    ipcMain.on("akra:terminal-write", (_event, _id, data) => globalThis.terminalWrites.push(data));
  });
  await page.evaluate(() => {
    window.copied = [];
    window.pastes = 0;
    navigator.clipboard.writeText = async (text) => { window.copied.push(text); };
    document.addEventListener("paste", (event) => {
      if (!event.isTrusted) return;
      window.pastes += 1;
      event.preventDefault();
      event.stopImmediatePropagation();
    }, true);
  });
  const writes = () => app.evaluate(() => globalThis.terminalWrites.splice(0));
  const nextWrites = async () => {
    const deadline = performance.now() + 10_000;
    let found = await writes();
    while (found.length === 0 && performance.now() < deadline) {
      await page.waitForTimeout(25);
      found = await writes();
    }
    // 두 번째 입력이 늦게 오면 그것도 받는다.
    await page.waitForTimeout(200);
    return [...found, ...await writes()];
  };
  const terminal = page.locator('[data-testid="terminal-view"]:not([hidden])');
  const output = (id, text) => app.evaluate(({ BrowserWindow }, [to, data]) => BrowserWindow.getAllWindows()[0].webContents.send("akra:terminal-data", to, data), [id, text]);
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
  await output(1, "$ cargo test\r\nerror[E0308]: mismatched types\r\n");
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
    if (windows) {
      await page.keyboard.press("Control+Shift+v");
      assert.equal(await page.evaluate(() => window.pastes), 2, "Ctrl+Shift+V pastes on Windows too");
      await select("error[E0308]");
      await page.keyboard.press("Control+Shift+c");
      assert.equal(await page.evaluate(() => window.copied.at(-1)), "error[E0308]");
      assert.deepEqual(await writes(), []);
    }
    const paste = (text) => terminal.locator("textarea").evaluate((input, pasted) => {
      const clipboardData = new DataTransfer();
      clipboardData.setData("text/plain", pasted);
      input.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
    }, text);
    await paste("pasted text");
    assert.deepEqual(await nextWrites(), ["pasted text"], "a paste event reaches the shell");

    // 셸은 붙여 넣은 줄을 받는 대로 실행한다. 여러 줄이면 먼저 묻고, 한 줄이면 끝의 줄바꿈을 뺀다.
    await paste("cargo fmt\r\n");
    assert.deepEqual(await nextWrites(), ["cargo fmt"], "one line waits for Enter");
    const ask = page.getByTestId("confirm");
    await paste("cargo fmt\ncargo test\n");
    await ask.getByText("2줄입니다.").waitFor();
    assert.match(await ask.innerText(), /cargo fmt\ncargo test/);
    await page.keyboard.press("Escape");
    await ask.waitFor({ state: "detached" });
    await page.waitForTimeout(200);
    assert.deepEqual(await writes(), [], "a cancelled paste runs nothing");
    assert.ok(await terminal.evaluate((element) => element.contains(document.activeElement)), "the terminal has the focus again");
    await paste("cargo fmt\ncargo test\n");
    await ask.getByRole("button", { name: "붙여넣기" }).click();
    assert.deepEqual(await nextWrites(), ["cargo fmt\rcargo test\r"]);
    // 묶음 붙여넣기를 켠 프로그램은 스스로 기다리므로 묻지 않는다.
    await output(1, "\x1b[?2004h");
    await terminal.evaluate(async (element) => { while (!element.akraTerminal.modes.bracketedPasteMode) await new Promise(requestAnimationFrame); });
    await paste("cargo fmt\ncargo test\n");
    assert.deepEqual(await nextWrites(), ["\x1b[200~cargo fmt\rcargo test\r\x1b[201~"]);
    assert.equal(await ask.count(), 0);
    await output(1, "\x1b[?2004l");
    console.log("PASS several pasted lines run only after the question");
  }
  console.log("PASS terminal copy and paste keys");

  // 진짜 파일을 고른 입력 칸의 File 만 경로를 안다.
  const dropped = join(userData, "it's a log.txt");
  await writeFile(dropped, "log");
  await page.evaluate(() => document.body.append(Object.assign(document.createElement("input"), { type: "file", id: "real-file", hidden: true })));
  await page.locator("#real-file").setInputFiles(dropped);
  await terminal.evaluate((element) => {
    const dataTransfer = new DataTransfer();
    dataTransfer.items.add(document.getElementById("real-file").files[0]);
    element.querySelector(".xterm-screen").dispatchEvent(new DragEvent("drop", { dataTransfer, bubbles: true, cancelable: true }));
  });
  assert.deepEqual(await nextWrites(), [`'${dropped.replaceAll("'", windows ? "''" : "'\\''")}' `], "a dropped file writes its path and runs nothing");
  console.log("PASS a file dropped on the terminal writes its path");

  const quote = page.getByTestId("terminal-quote");
  await select("error[E0308]:");
  await page.waitForTimeout(100);
  assert.equal(await quote.count(), 0, "without an open conversation there is nothing to add to");
  held = Promise.withResolvers();
  await page.getByTestId("thread-entry").first().click();
  await page.getByText("읽는 중…", { exact: true }).first().waitFor();
  assert.equal(await quote.count(), 0, "a conversation that is not read yet shows no draft to add to");
  held.resolve();
  held = null;
  const composer = page.getByTestId("composer-input");
  await composer.waitFor();
  await quote.waitFor();
  // 복사로 선택을 푼 뒤 같은 낱말을 다시 골라도 단추가 보인다.
  const cell = (column, row) => terminal.evaluate((element, [x, y]) => {
    const screen = element.querySelector(".xterm-screen").getBoundingClientRect(), view = element.akraTerminal;
    return { x: screen.left + (screen.width / view.cols) * (x + 0.5), y: screen.top + (screen.height / view.rows) * (y + 0.5) };
  }, [column, row]);
  const pickWord = async () => {
    const at = await cell(2, 1);
    await page.mouse.dblclick(at.x, at.y);
  };
  await terminal.evaluate((element) => element.akraTerminal.clearSelection());
  await quote.waitFor({ state: "detached" });
  await pickWord();
  await quote.waitFor();
  if (!mac) {
    await page.keyboard.press("Control+Shift+c");
    await quote.waitFor({ state: "detached" });
    await pickWord();
    await quote.waitFor();
  }
  await select("error[E0308]");
  await composer.fill("왜 실패하나요?");
  await quote.click();
  assert.equal(await composer.inputValue(), "왜 실패하나요?\n\n터미널 출력:\n```\nerror[E0308]\n```\n\n", "the output joins the draft and nothing is sent");
  await page.waitForFunction(() => document.activeElement?.getAttribute("data-testid") === "composer-input");
  if (process.env.SHOT) for (let shot = 0; shot < 3; shot += 1) {
    await page.waitForTimeout(150);
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    (await import("node:fs")).writeFileSync(process.env.SHOT, Buffer.from(png, "base64"));
  }

  // 고른 줄을 새 출력이 바꾸면, 단추는 지금 화면에 고른 것으로 보이는 글을 넣는다.
  await composer.fill("");
  await output(1, "\x1b[2;1Hwarn_[W0001]\x1b[4;1H");
  await terminal.evaluate(async (element) => { while (!element.akraTerminal.buffer.active.getLine(1).translateToString(true).startsWith("warn_")) await new Promise(requestAnimationFrame); });
  await quote.click();
  assert.match(await composer.inputValue(), /\nwarn_\[W0001\]\n/, "the button reads the selection as it is now");

  // 두 탭이 저마다 고른 것을 기억한다.
  await page.getByTestId("terminal-add").click();
  await quote.waitFor({ state: "detached" });
  await page.waitForTimeout(200);
  await output(2, "second tab output\r\n");
  await terminal.evaluate(async (element) => { while (!element.akraTerminal.buffer.active.getLine(0).translateToString(true).startsWith("second")) await new Promise(requestAnimationFrame); });
  await select("second tab");
  await quote.waitFor();
  await page.getByTestId("terminal-tab").first().click();
  await composer.fill("");
  await quote.click();
  assert.match(await composer.inputValue(), /warn_/, "going back to a tab brings back its own selection");

  // 끌어서 고른 줄이 스크롤백 밖으로 나가면 단추도 없어진다.
  const from = await cell(0, 1), to = await cell(6, 1);
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(to.x, to.y, { steps: 3 });
  await page.mouse.up();
  await quote.waitFor();
  await output(1, "line\r\n".repeat(10_200));
  await quote.waitFor({ state: "detached" });
  assert.ok(!gateway.receivedMethods.some((method) => method === "turn/start" || method === "turn/steer"));
  console.log("PASS selected terminal output joins the draft of the open conversation");

  // 탭이 많아도 이름은 한 줄이고, 뒤의 단추와 고른 탭은 보이는 자리에 있다.
  await app.evaluate(() => { globalThis.terminalFolder = "/work/a-worktree-with-a-very-long-name"; });
  const tabs = page.getByTestId("terminal-tab");
  while (await tabs.count() < 12) {
    const count = await tabs.count();
    await page.getByTestId("terminal-add").click();
    await tabs.nth(count).filter({ hasText: "a-worktree" }).waitFor();
  }
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].webContents.send("akra:terminal-exit", 12, 0));
  await tabs.last().filter({ hasText: "(끝남)" }).waitFor();
  const bar = await page.evaluate(() => {
    const header = document.querySelector(".terminal-dock header"), { left, right, top, bottom } = header.getBoundingClientRect();
    const inside = (element) => { const box = element.getBoundingClientRect(); return box.left >= left && box.right <= right && box.top >= top && box.bottom <= bottom; };
    return { tall: [...header.querySelectorAll(".terminal-tab")].filter((tab) => tab.scrollHeight > tab.clientHeight + 1 || tab.clientHeight > 24).length,
      reachable: ["terminal-add", "terminal-hide"].every((id) => inside(header.querySelector(`[data-testid="${id}"]`))) && inside(header.querySelector(".selected")),
      height: bottom - top, scrolled: document.scrollingElement.scrollLeft + document.body.scrollLeft };
  });
  assert.deepEqual({ ...bar, height: bar.height <= 64 }, { tall: 0, reachable: true, height: true, scrolled: 0 }, JSON.stringify(bar));
  // 고른 탭은 탭 영역 안에 있다: 새 탭, 첫 탭, 그리고 폭이 바뀌어 줄이 바뀐 뒤.
  const selectedShown = () => page.waitForFunction(() => {
    const row = document.querySelector(".terminal-tabs").getBoundingClientRect(), tab = document.querySelector(".terminal-tab.selected").getBoundingClientRect();
    return tab.top >= row.top - 1 && tab.bottom <= row.bottom + 1;
  }, undefined, { timeout: 10_000 });
  await selectedShown();
  await tabs.first().focus();
  await page.keyboard.press("Enter");
  await selectedShown();
  await tabs.nth(7).click();
  await selectedShown();
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setContentSize(640, 480));
  await page.waitForFunction(() => window.innerWidth < 900);
  await selectedShown();
  await tabs.nth(7).click({ trial: true });
  console.log("PASS twelve terminal tabs stay on one line each and push no button away");
} finally {
  if (app) await app.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
