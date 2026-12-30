// 화면 시험: 두 창이 같은 목록을 쓴다. 한 창이 붙인 읽지 않음 표시, 고정한 도구, 켠 호스트를 다른 창이 바로 보이고, 자기 것을
// 적을 때 지우지 않는다. 모델은 부르지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";

import { closeApp } from "./fixtures/closeApp.mjs";
import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const root = await mkdtemp(join(tmpdir(), "akra-two-windows-"));
const template = (await readFile(new URL("../fake-gateway/fixtures/thread-start.jsonl", import.meta.url), "utf8"))
  .trim().split(/\r?\n/).map((line) => JSON.parse(JSON.parse(line).text)).find((frame) => frame.result?.thread).result;
const known = (id) => ({ ...template.thread, id, name: `${id} thread`, cwd: root, gitInfo: null, turns: [], status: { type: "notLoaded" } });
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING], {
  hosts: ["claude"],
  appServer(method, params, _id, host) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : (host === "claude" ? ["asked"] : ["one", "two", "three"]).map(known), nextCursor: null } };
    if (method === "thread/resume") return { result: { ...template, cwd: root, thread: known(params.threadId) } };
    if (method === "thread/read") return { result: { thread: known(params.threadId) } };
    if (method === "thread/turns/list") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "user-data"), AKRA_HOME: root };
delete env.ELECTRON_RUN_AS_NODE;

const app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const ready = async (page) => {
    page.setDefaultTimeout(15_000);
    await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
    await row(page, "three").waitFor();
    return page;
  };
  const row = (page, name) => page.getByTestId("thread-entry").filter({ hasText: `${name} thread` });
  const unread = (page, name) => row(page, name).getByLabel("읽지 않음");
  const mark = async (page, name) => {
    await row(page, name).click({ button: "right" });
    await page.getByTestId("thread-menu-unread").click();
    await unread(page, name).waitFor();
  };
  const first = await ready(await app.firstWindow());
  // renderer 의 전용 요청도 앱 메뉴의 같은 click 을 딱 한 번 부른다.
  await app.evaluate(({ Menu }) => {
    const item = Menu.getApplicationMenu().getMenuItemById("new-window");
    if (!item) throw new Error("new-window menu is missing");
    globalThis.newWindowClicks = 0;
    const click = item.click;
    item.click = (...args) => { globalThis.newWindowClicks += 1; return click(...args); };
  });
  // 사람이 명령 팔레트를 열고 새 창을 검색한 다음 결과를 고르는 경로이다.
  await first.keyboard.press(process.platform === "darwin" ? "Meta+k" : "Control+k");
  const palette = first.getByTestId("palette");
  await palette.getByRole("textbox").fill("새 창");
  const newWindowResult = palette.getByRole("button", { name: /^새 창/ });
  await newWindowResult.waitFor();
  assert.equal(await newWindowResult.count(), 1);
  const [opened] = await Promise.all([app.waitForEvent("window"), newWindowResult.click()]);
  await palette.waitFor({ state: "detached" });
  const second = await ready(opened);
  const expectWindows = async (count, clicks) => {
    // IPC와 새 창 로딩을 마친 뒤에도 중복 창이 뒤늦게 생기지 않는다.
    await first.waitForTimeout(250);
    assert.deepEqual(await app.evaluate(({ BrowserWindow }) => ({
      count: BrowserWindow.getAllWindows().length, clicks: globalThis.newWindowClicks,
      visible: BrowserWindow.getAllWindows().some(window => window.isVisible()),
    })), { count, clicks, visible: false });
  };
  await expectWindows(2, 1);
  console.log("PASS palette search and selection calls the existing menu once and opens one hidden window");

  // 두 창에서 하나씩 표시한다. 두 창 모두 둘을 보인다.
  await mark(first, "one");
  await mark(second, "two");
  await unread(second, "one").waitFor();
  await unread(first, "two").waitFor();
  // 한 창에서 읽으면 다른 창의 표시도 없어진다.
  await row(first, "two").click();
  await unread(second, "two").waitFor({ state: "detached" });
  assert.equal(await unread(second, "one").count(), 1);

  // 도구를 하나씩 고정한다.
  const pin = async (page, name) => {
    await page.getByTestId("tools-more").click();
    await page.getByRole("button", { name: `${name} 고정`, exact: true }).click();
    await page.keyboard.press("Escape");
  };
  await pin(first, "문서");
  await second.getByTestId("documents-toggle").waitFor();
  await pin(second, "업무");
  await first.getByTestId("work-toggle").waitFor();
  assert.ok(await first.getByTestId("documents-toggle").isVisible());

  // 한 창에서 Claude 를 켜면 다른 창에서도 켜진다.
  const toggleClaude = async (page) => {
    await page.getByTestId("settings-open").click();
    await page.getByTestId("settings-remote-write-claude").click();
    await page.getByTestId("settings").getByRole("button", { name: "닫기", exact: true }).click();
  };
  await second.getByTestId("claude-offer-open").click();
  await second.getByTestId("confirm").getByRole("button", { name: "켜기" }).click();
  const claude = (page) => page.getByTestId("remote-thread-entry").filter({ hasText: "asked thread" });
  await claude(first).waitFor();
  assert.equal(await first.getByTestId("claude-offer").count(), 0);
  // 끄면 다른 창이 보이던 Claude 대화도 닫힌다. 쓰던 글은 남는다.
  await claude(second).click();
  await second.getByTestId("composer-input").fill("a letter to Claude");
  await toggleClaude(first);
  await claude(second).waitFor({ state: "detached" });
  await second.getByTestId("home").waitFor();
  await toggleClaude(first);
  await claude(second).click();
  await second.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "a letter to Claude");

  // 다시 읽어도 남은 표시는 하나이다.
  await second.reload();
  await ready(second);
  await unread(second, "one").waitFor();
  assert.equal(await unread(second, "two").count(), 0);
  console.log("PASS two windows share unread marks, pinned tools and hosts");

  const fromMenu = app.waitForEvent("window");
  const accelerator = await app.evaluate(({ Menu }) => {
    const item = Menu.getApplicationMenu().getMenuItemById("new-window");
    item.click();
    return item.accelerator;
  });
  const third = await ready(await fromMenu);
  assert.equal(accelerator, "CmdOrCtrl+Shift+N");
  await expectWindows(3, 2);
  console.log("PASS existing application menu opens exactly one window");

  // 숨긴 창은 OS 포커스를 받지 못한다. 실제 키 입력 대신 메뉴의 바인딩과 renderer 의 중복 처리 방지를 검사한다.
  const shortcut = await first.evaluate(() => {
    const event = new KeyboardEvent("keydown", { key: "N", code: "KeyN", shiftKey: true,
      ctrlKey: !navigator.userAgent.includes("Mac"), metaKey: navigator.userAgent.includes("Mac"),
      bubbles: true, cancelable: true });
    document.body.dispatchEvent(event);
    return { prevented: event.defaultPrevented };
  });
  assert.equal(shortcut.prevented, false);
  await expectWindows(3, 2);
  console.log("PASS CmdOrCtrl+Shift+N stays menu-owned without a duplicate renderer request (physical shortcut not exercised)");

  await first.keyboard.press(process.platform === "darwin" ? "Meta+k" : "Control+k");
  await palette.getByRole("textbox").fill("new window");
  await newWindowResult.waitFor();
  assert.equal(await newWindowResult.count(), 1);
  const [fromEnglish] = await Promise.all([app.waitForEvent("window"), newWindowResult.click()]);
  await ready(fromEnglish);
  await palette.waitFor({ state: "detached" });
  await expectWindows(4, 3);
  console.log("PASS English new window search finds the same command once and opens exactly one window");

  const [fromIpc] = await Promise.all([app.waitForEvent("window"), first.evaluate(() => window.akra.newWindow())]);
  await ready(fromIpc);
  await expectWindows(5, 4);
  console.log("PASS direct renderer IPC also opens exactly one window");

  // main 의 거부 경계: 실제 child frame, 등록되지 않은 창, owner 없는 WebContents, 앱을 떠난 등록 창이다.
  await first.evaluate(() => { const frame = document.createElement("iframe"); frame.id = "new-window-subframe"; document.body.append(frame); });
  const firstId = await (await app.browserWindow(first)).evaluate(window => window.id);
  const thirdId = await (await app.browserWindow(third)).evaluate(window => window.id);
  const otherFile = join(root, "not-the-app.html");
  await writeFile(otherFile, "<!doctype html><title>Not the app renderer</title>");
  const denied = await app.evaluate(async ({ BrowserWindow, WebContentsView, ipcMain }, { firstId, thirdId, otherUrl }) => {
    const first = BrowserWindow.fromId(firstId);
    const child = first.webContents.mainFrame.frames[0];
    if (!child) throw new Error("child frame is missing");
    const counts = [];
    const request = (sender, senderFrame) => {
      ipcMain.emit("akra:new-window", { sender, senderFrame });
      counts.push(globalThis.newWindowClicks);
    };
    request(first.webContents, child);
    const other = new BrowserWindow({ show: false, webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false } });
    const detached = new WebContentsView({ webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false } });
    try {
      await other.loadURL("about:blank");
      request(other.webContents, other.webContents.mainFrame);
      if (BrowserWindow.fromWebContents(detached.webContents)) throw new Error("detached contents acquired an owner");
      request(detached.webContents, detached.webContents.mainFrame);
      const third = BrowserWindow.fromId(thirdId);
      await third.loadURL("about:blank");
      request(third.webContents, third.webContents.mainFrame);
      await third.loadURL(otherUrl);
      request(third.webContents, third.webContents.mainFrame);
    } finally {
      other.destroy();
      detached.webContents.close();
    }
    return counts;
  }, { firstId, thirdId, otherUrl: pathToFileURL(otherFile).href });
  assert.deepEqual(denied, [4, 4, 4, 4, 4]);
  await expectWindows(5, 4);
  console.log("PASS subframe, non-main window, ownerless contents, non-app URL and another local file cannot invoke the menu");
} finally {
  await closeApp(app);
  await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5 }).catch(() => undefined);
}
