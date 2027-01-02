// 화면 시험: Windows 의 고대비 모드는 배경색을 지운다. 상태 점, 고른 것, diff 의 바뀐 줄이 그래도 보인다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-high-contrast-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const threads = ["열린 것", "끝난 것"].map((name, index) => ({ ...listed, id: `t${index}`, name, turns: [] }));
const turns = [{ id: "turn", status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [
  { type: "userMessage", id: "q", content: [{ type: "text", text: "고쳐 주세요", text_elements: [] }] },
  { type: "fileChange", id: "f", status: "completed", changes: [{ path: "src/total.ts", kind: { type: "update", move_path: null }, diff: "@@ -1,2 +1,2 @@\n const a = 1;\n-const b = 2;\n+const b = 3;\n" }] }] }];
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : threads, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: threads.find(({ id }) => id === params.threadId) } };
    if (method === "thread/turns/list") return { result: { data: turns, nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(20_000);
  const row = (name) => page.getByTestId("thread-entry").filter({ hasText: name });
  await row("열린 것").click({ timeout: 30_000 });
  const file = page.getByTestId("diff-file").first();
  await page.getByTestId("turn-changes").first().waitFor();
  if (!await file.isVisible()) await page.getByTestId("turn-changes").first().click();
  if (await file.getAttribute("open") === null) await file.locator("summary").click();
  await file.getByText("const b = 3;").waitFor();
  for (const status of [{ type: "active", activeFlags: [] }, { type: "idle" }]) {
    threads[1].updatedAt = Math.floor(Date.now() / 1000);
    gateway.sendAppServerNotification("thread/status/changed", { threadId: "t1", status });
    await page.waitForTimeout(300);
  }
  const mark = row("끝난 것").locator(".status-mark-unread");
  await mark.waitFor();

  await page.emulateMedia({ forcedColors: "active", colorScheme: "dark" });
  /** 화면에 그린 색이다. 고대비 모드가 지운 배경은 바탕색(Canvas)이다. */
  const colors = await page.evaluate(() => {
    const probe = document.body.appendChild(document.createElement("i"));
    const system = (name) => { probe.style.color = name; return getComputedStyle(probe).color; };
    const found = { canvas: system("Canvas"), highlight: system("Highlight") };
    probe.remove();
    return found;
  });
  const style = (target, name) => target.evaluate((element, property) => getComputedStyle(element)[property], name);
  assert.notEqual(colors.canvas, colors.highlight);
  assert.equal(await style(mark, "backgroundColor"), colors.highlight, "the dot of an unread conversation");
  for (const [target, what] of [[row("열린 것"), "the open conversation"], [page.locator(".segmented button.selected").first(), "the chosen grouping"]]) {
    assert.deepEqual([await style(target, "outlineStyle"), await style(target, "outlineColor")], ["solid", colors.highlight], what);
  }
  assert.equal(await style(row("끝난 것"), "outlineStyle"), "none", "only the chosen row has the line");
  const line = (text) => style(file.locator("[data-line]").filter({ hasText: text }).first(), "backgroundColor");
  const [same, removed, added] = [await line("const a = 1;"), await line("const b = 2;"), await line("const b = 3;")];
  assert.equal(new Set([same, removed, added]).size, 3, `the changed lines of a diff differ from the others: ${[same, removed, added]}`);
  await row("끝난 것").click({ modifiers: ["ControlOrMeta"] });
  await page.getByTestId("chosen-threads").waitFor();
  assert.equal(await style(row("끝난 것"), "outlineStyle"), "dashed", "a row chosen together differs from the open one");
  assert.equal(await style(row("열린 것"), "outlineStyle"), "solid", "the open row keeps its own line");
  console.log("PASS high contrast keeps the dots, the chosen rows and the changed lines");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}
