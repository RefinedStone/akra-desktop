// 화면 시험: 진행 중인 턴의 단계 묶음은 단계 사이에도 접히지 않고 최근 단계를 보인다. 지난 묶음에는 실패한 단계와 사람이 펼친 단계만 남는다.
// 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-live-steps-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const command = (id, status = "completed") => ({ type: "commandExecution", id, command: `check ${id}`, cwd: "/work", processId: null, source: "agent", status,
  commandActions: [{ type: "unknown", command: `check ${id}` }], aggregatedOutput: status === "inProgress" ? null : `output of ${id}`, exitCode: status === "inProgress" ? null : status === "failed" ? 1 : 0, durationMs: status === "inProgress" || id === "6" ? null : 400 });
const turn = { id: "turn-1", status: "inProgress", error: null, startedAt: 1, completedAt: null, durationMs: null, items: [
  { type: "userMessage", id: "ask", content: [{ type: "text", text: "시험을 돌려 줘", text_elements: [] }] }, command("1"), command("2", "failed")] };
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method) {
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, status: { type: "active", activeFlags: [] }, turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: [turn], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
const send = (kind, item) => gateway.sendAppServerNotification(`item/${kind}`, { threadId: listed.id, turnId: "turn-1", ...(kind === "started" ? { startedAtMs: 1 } : { completedAtMs: 2 }), item });

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  await page.getByTestId("thread-entry").first().click({ timeout: 30_000 });
  const group = page.getByTestId("item-activity").first();
  const summary = group.locator(".activity-summary");
  const rows = () => group.locator(".step-line code").allTextContents();
  const said = (count) => summary.filter({ hasText: `명령 ${count}개 실행` }).waitFor();
  await said(2);
  assert.deepEqual(await rows(), ["check 1", "check 2"]);

  const seen = [];
  for (let id = 3; id <= 7; id += 1) {
    send("started", command(String(id), "inProgress"));
    await said(id);
    await group.locator('[data-status="running"]').getByRole("img", { name: "실행 중" }).waitFor();
    seen.push((await rows()).length);
    send("completed", command(String(id)));
    await group.locator('[data-status="running"]').waitFor({ state: "detached" });
    seen.push((await rows()).length);
  }
  assert.deepEqual(seen, [3, 3, 3, 3, 4, 4, 4, 4, 4, 4], "the group keeps its height between two steps");
  assert.deepEqual(await rows(), ["check 2", "check 5", "check 6", "check 7"], "the failed step stays beside the last three");
  assert.deepEqual(await group.locator(".step-line .badge").allTextContents(), ["실패"], "only a step that failed has a mark");
  const ends = await group.locator(".step-line").evaluateAll((lines) => lines.map((line) => Math.round(line.getBoundingClientRect().right - line.lastElementChild.getBoundingClientRect().right)));
  assert.equal(new Set(ends).size, 1, `the arrows are in one column: ${ends}`);
  console.log("PASS a running group does not close between two steps");

  // 포커스를 둔 줄이 사라지면 키보드로 열 수 없다.
  await group.getByRole("button", { name: "check 5" }).focus();
  for (const id of ["8", "9"]) { send("started", command(id, "inProgress")); send("completed", command(id)); }
  await said(9);
  assert.ok(await group.getByRole("button", { name: "check 5" }).evaluate((element) => element === document.activeElement), "the focused step keeps the focus");
  await page.keyboard.press("Enter");
  await group.getByText("output of 5").waitFor();
  assert.deepEqual(await rows(), ["check 2", "check 5", "check 7", "check 8", "check 9"], "an opened step stays");
  await group.getByText("output of 5").waitFor();

  send("started", { type: "agentMessage", id: "say", text: "", phase: "commentary" });
  gateway.sendAppServerNotification("item/agentMessage/delta", { threadId: listed.id, turnId: "turn-1", itemId: "say", delta: "다음은 문서를 봅니다." });
  await page.getByText("다음은 문서를 봅니다.").waitFor();
  assert.deepEqual(await rows(), ["check 2", "check 5"], "a group that ended keeps the failed step and the opened step");
  await group.getByText("output of 5").waitFor();
  if (process.env.AKRA_QA_SCREENSHOT_DIR) {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(join(process.env.AKRA_QA_SCREENSHOT_DIR, "live-steps.png"), Buffer.from(png, "base64"));
  }
  await summary.click();
  assert.equal((await rows()).length, 9);
  await summary.click();
  assert.deepEqual(await rows(), ["check 2"], "a group that the person closed keeps only the failed step");
  console.log("PASS a group that ended shows what failed, and all steps on demand");

  const thoughts = page.getByTestId("item-thought");
  const think = (id, delta) => gateway.sendAppServerNotification("item/reasoning/summaryTextDelta", { threadId: listed.id, turnId: "turn-1", itemId: id, summaryIndex: 0, delta });
  send("started", { type: "reasoning", id: "t1", summary: [], content: [] });
  think("t1", "**Read");
  await thoughts.filter({ hasText: /Read$/ }).waitFor();
  think("t1", "ing the docs**");
  await thoughts.filter({ hasText: /: Reading the docs$/ }).waitFor();
  send("completed", { type: "reasoning", id: "t1", summary: ["**Reading the docs**"], content: [] });
  send("completed", command("10"));
  send("started", { type: "reasoning", id: "t2", summary: [], content: [] });
  think("t2", "**Reading the docs**");
  // `rg` 는 찾은 것이 없으면 1 로 끝난다. 실패가 아니다.
  send("completed", { ...command("11", "failed"), command: "rg nothing src", commandActions: [{ type: "unknown", command: "rg nothing src" }], aggregatedOutput: "" });
  await page.getByTestId("item-activity").nth(1).locator(".activity-summary").filter({ hasText: "명령 2개 실행" }).waitFor();
  assert.equal(await thoughts.count(), 1, "the same thought is shown once");
  const long = `${"W".repeat(130)} ${"긴 생각입니다. ".repeat(60)}끝입니다.`;
  send("completed", { type: "reasoning", id: "t3", summary: [long], content: [] });
  await thoughts.nth(1).locator("summary").filter({ hasText: "WWW" }).click();
  await thoughts.nth(1).getByText("끝입니다.").waitFor();
  assert.ok(await thoughts.nth(1).evaluate((element) => element.scrollWidth <= element.clientWidth), "a long word does not leave the row");
  if (process.env.AKRA_QA_SCREENSHOT_DIR) {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(join(process.env.AKRA_QA_SCREENSHOT_DIR, "thoughts.png"), Buffer.from(png, "base64"));
  }
  console.log("PASS a thought shows its title, and a long one opens");

  const lookup = page.getByTestId("item-activity").nth(1);
  assert.equal(await lookup.locator(".step-line").count(), 0, "a search that found nothing is not kept as a failure");
  assert.equal(await lookup.locator(".badge").count(), 0);
  await lookup.locator(".activity-summary").click();
  await lookup.getByRole("button", { name: "rg nothing src" }).click();
  await lookup.locator(".step-note").filter({ hasText: "종료 코드 1" }).waitFor();
  console.log("PASS a search that found nothing is not a failure");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
