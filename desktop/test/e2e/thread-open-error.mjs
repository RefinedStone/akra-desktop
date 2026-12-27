// 화면 시험: 스레드를 열지 못하면 이유와 "다시 시도" 가 있고, 읽는 동안에도 이름이 위에 있다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-open-error-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const thread = { ...listed, id: "broken", name: "열리지 않는 대화", status: { type: "idle" } };
const other = { ...thread, id: "late", name: "늦게 열리는 대화" };
const turn = { id: "turn-1", status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [{ type: "agentMessage", id: "a", phase: "final_answer", text: "돌아온 답" }] };
const reason = "rollout file is damaged at line 3120";
let damaged = true, broken = null, hold = null;
const slow = Promise.withResolvers(), late = Promise.withResolvers();
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "experimentalFeature/list") {
      const reply = broken ? { error: { code: -32603, message: broken } } : { result: { data: [], nextCursor: null } };
      return hold ? { replyAfter: hold, ...reply } : reply;
    }
    if (method === "thread/list") return { result: { data: params.archived ? [] : [thread, other], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") {
      if (params.threadId === other.id) return { replyAfter: late.promise, result: { thread: { ...other, turns: [] } } };
      return damaged ? { error: { code: -32000, message: reason } } : { replyAfter: slow.promise, result: { thread: { ...thread, turns: [] } } };
    }
    if (method === "thread/turns/list") return { result: { data: [turn], nextCursor: null, backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(20_000);
  const title = page.getByTestId("gateway-info").getByText(thread.name, { exact: true });
  const problem = page.getByTestId("thread-open-error"), retry = page.getByTestId("thread-reopen");

  await page.getByTestId("thread-entry").filter({ hasText: thread.name }).click({ timeout: 30_000 });
  await problem.getByText(reason).waitFor();
  await title.waitFor();
  assert.equal(await page.getByTestId("thread-fork").count(), 0, "a thread that is not open cannot be forked");
  await retry.click();
  await retry.and(page.locator(":enabled")).waitFor();
  await problem.getByText(reason).waitFor();
  console.log("PASS a thread that does not open says why and keeps its name");

  damaged = false;
  await retry.click();
  await retry.and(page.locator(":disabled")).waitFor();
  // 응답을 기다리는 동안에도 이름은 있고, 분기는 할 수 없다.
  assert.equal(await title.count(), 1);
  assert.equal(await page.getByTestId("thread-fork").count(), 0);
  slow.resolve();
  await page.getByText("돌아온 답", { exact: true }).waitFor();
  assert.equal(await problem.count(), 0);
  await page.getByTestId("thread-fork").waitFor();
  console.log("PASS the same place opens the thread again");

  const composerBottom = () => page.locator(".composer-area").evaluate((area) => Math.round(area.getBoundingClientRect().bottom));
  const settled = await composerBottom();
  await page.getByTestId("thread-entry").filter({ hasText: other.name }).click();
  await page.getByText("불러오는 중…", { exact: true }).waitFor();
  assert.equal(await composerBottom(), settled, "the composer stays at the bottom while a thread loads");
  late.resolve();
  await page.getByText("돌아온 답", { exact: true }).waitFor();
  assert.equal(await composerBottom(), settled);
  console.log("PASS the composer does not move while a thread loads");

  // Codex 가 설정 파일을 읽지 못하면 대화마다 실패하는 대신 창 위에서 파일과 줄을 말한다.
  await app.evaluate(({ ipcMain }) => {
    globalThis.files = [];
    ipcMain.removeHandler("akra:open-answer-file");
    ipcMain.handle("akra:open-answer-file", (_event, ...file) => { globalThis.files.push(file); });
  });
  const path = "C:\\Users\\me\\.codex\\config.toml", variant = "unknown variant `nevr`";
  const warn = (params) => gateway.sendAppServerNotification("configWarning", { summary: "Invalid configuration; using defaults.", details: null, ...params });
  const banner = page.getByTestId("config-problem");
  const badLine = { path, range: { start: { line: 9, column: 1 }, end: { line: 9, column: 2 } }, details: `${path}:9:1: old` };
  warn(badLine);
  await page.waitForTimeout(500);
  assert.equal(await banner.count(), 0, "a file that was repaired after Codex started is not a problem");
  broken = "Method not found";
  warn(badLine);
  await page.waitForTimeout(500);
  assert.equal(await banner.count(), 0, "a request that failed for another reason says nothing about the file");
  broken = `failed to reload config: ${path}:2:19: ${variant}`;
  warn(badLine);
  await banner.getByText("config.toml 2번째 줄: unknown variant `nevr`", { exact: true }).waitFor();
  assert.equal(await banner.count(), 1, "a warning without a file is not shown");
  if (process.env.SHOT) for (let shot = 0; shot < 3; shot += 1) {
    await page.waitForTimeout(700);
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    writeFileSync(process.env.SHOT, Buffer.from(png, "base64"));
  }
  await banner.getByRole("button", { name: "파일 열기" }).click();
  await page.waitForTimeout(200);
  assert.deepEqual(await app.evaluate(() => globalThis.files), [["", path, 2]]);
  // 늦게 온 옛 답은 새 답을 덮지 않는다.
  const oldAnswer = Promise.withResolvers();
  hold = oldAnswer.promise;
  broken = null;
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await page.waitForTimeout(200);
  hold = null;
  broken = `failed to reload config: ${path}:7:1: ${variant}`;
  await banner.getByRole("button", { name: "다시 확인" }).click();
  await banner.getByText("config.toml 7번째 줄: unknown variant `nevr`", { exact: true }).waitFor();
  oldAnswer.resolve();
  await page.waitForTimeout(300);
  assert.equal(await banner.count(), 1, "the older answer does not close the banner");
  broken = null;
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await page.getByText("Codex 설정을 읽었습니다. 이제 대화를 열 수 있습니다.", { exact: true }).waitFor();
  assert.equal(await banner.count(), 0, "a repaired file needs no click after the person comes back");
  console.log("PASS a broken Codex configuration names the file and the line until it is repaired");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
