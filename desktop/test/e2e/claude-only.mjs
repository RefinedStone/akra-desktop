// 화면 시험: Codex 대화가 없고 Claude Code 대화만 있는 PC. 목록의 글, 새 스레드의 폴더, 지운 폴더의 대화를 본다. 모델은 부르지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdir, mkdtemp, readFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { closeApp } from "./fixtures/closeApp.mjs";
import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const HOST = "claude";
const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const root = await mkdtemp(join(tmpdir(), "akra-claude-only-"));
const [kept, gone] = ["kept", "gone"].map((name) => join(root, name));
await mkdir(kept);
const template = (await readFile(new URL("../fake-gateway/fixtures/thread-start.jsonl", import.meta.url), "utf8"))
  .trim().split(/\r?\n/).map((line) => JSON.parse(JSON.parse(line).text)).find((frame) => frame.result?.thread).result;
const thread = (id, cwd) => ({ ...template.thread, id, name: id, cwd, gitInfo: null, turns: [], akraRecap: null });
const listed = [thread("one-in-kept", kept), thread("two-in-kept", kept), thread("one-in-gone", gone)];
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING], {
  hosts: [HOST],
  appServer(method, params, _id, host) {
    if (method === "thread/list") return { result: { data: host === HOST ? listed : [], nextCursor: null } };
    if (host !== HOST) return undefined;
    const known = listed.find(({ id }) => id === params.threadId);
    if (method === "thread/resume") return { result: { ...template, cwd: known.cwd, model: "claude", thread: known } };
    if (method === "thread/read") return { result: { thread: { ...known, sessionId: "0f4b7a52-1111-4222-8333-944455556666", status: { type: "idle" } } } };
    if (method === "thread/turns/list") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "user-data"), AKRA_HOME: root };
delete env.ELECTRON_RUN_AS_NODE;

const app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  const nothing = page.getByText("아직 대화가 없습니다."), noCodex = page.getByText("Codex 대화는 아직 없습니다.");
  const picker = page.getByTestId("home").locator(".home-pickers .picker").first();
  const folders = async () => {
    await picker.locator(":scope > button").click();
    const titles = (await picker.getByRole("option").allInnerTexts()).filter((text) => text.includes(root));
    await page.keyboard.press("Escape");
    return titles.map((text) => [kept, gone].find((folder) => text.includes(folder)));
  };
  await nothing.waitFor();
  assert.deepEqual(await folders(), [], "conversations of Claude stay out while it is not shown");

  await page.getByTestId("claude-offer-open").click();
  await page.getByTestId("confirm").getByRole("button", { name: "켜기" }).click();
  await noCodex.waitFor();
  assert.equal(await nothing.count(), 0);
  await picker.locator(":scope > button").click();
  await picker.getByRole("option").filter({ hasText: kept }).waitFor();
  await picker.getByRole("option").filter({ hasText: gone }).waitFor({ state: "detached" });
  await page.keyboard.press("Escape");
  assert.deepEqual(await folders(), [kept], "a folder with two conversations is in the list once, and a deleted folder is not");
  console.log("PASS the list and the folders know that only Claude has conversations");

  const row = (id) => page.getByTestId("remote-thread-entry").filter({ hasText: id });
  const terminal = page.getByTestId("claude-terminal"), missing = page.getByTestId("claude-folder-missing");
  await row("one-in-kept").click();
  await terminal.waitFor();
  assert.equal(await missing.count(), 0);
  await row("one-in-gone").click();
  await missing.waitFor();
  assert.equal(await terminal.count(), 0);
  await page.getByTestId("composer-input").fill("쓰다 만 질문");
  await row("two-in-kept").click();
  await terminal.waitFor();
  await missing.waitFor({ state: "detached" });
  await row("one-in-gone").getByTestId("unsent-mark").waitFor();
  assert.equal(await page.getByTestId("unsent-mark").count(), 1);
  await row("one-in-gone").click();
  await missing.waitFor();
  await mkdir(gone);
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await terminal.waitFor();
  console.log("PASS only the conversation whose folder is gone hides the terminal, until the folder is back");

  await app.evaluate(({ ipcMain }, low) => {
    ipcMain.removeHandler("akra:free-space");
    ipcMain.handle("akra:free-space", (_event, folder) => ({ drive: "D:", free: (folder === low ? 1 : 50) * 1024 ** 3 }));
  }, kept);
  await row("two-in-kept").click();
  await page.getByTestId("low-disk").filter({ hasText: "D: 에 남은 공간 1.0 GB" }).waitFor();
  await row("one-in-gone").click();
  await page.getByTestId("low-disk").waitFor({ state: "detached" });
  console.log("PASS the free space is that of the folder of the open conversation of Claude");

  await page.getByTestId("settings-open").click();
  await page.getByTestId(`settings-remote-write-${HOST}`).uncheck();
  await page.getByTestId("settings").getByTitle("닫기").click();
  await nothing.waitFor();
  await page.getByTestId("new-folder-thread").click();
  assert.deepEqual(await folders(), [], "the folders leave with Claude");
  console.log("PASS turning Claude off takes its folders away");
} finally {
  await closeApp(app);
  await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5 });
}
