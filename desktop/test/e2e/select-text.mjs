// 화면 시험: Ctrl+A 는 창 전체가 아니라 누른 글을 고른다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-select-text-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const turn = (id, items) => ({ id, status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [
  { type: "userMessage", id: `${id}-q`, content: [{ type: "text", text: `${id} 질문`, text_elements: [] }] }, ...items] });
const turns = [
  turn("둘째", [{ type: "fileChange", id: "f", status: "completed", changes: [{ path: "src/total.ts", kind: { type: "update", move_path: null }, diff: "@@ -1,2 +1,2 @@\n const a = 1;\n-const b = 2;\n+const b = 3;\n" },
      { path: "src/end.ts", kind: { type: "update", move_path: null }, diff: `@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+${"z".repeat(1_200)}\n` }] },
    { type: "agentMessage", id: "a2", phase: "final_answer", text: "둘째 답" }]),
  turn("첫째", [{ type: "agentMessage", id: "a1", phase: "final_answer", text: "첫째 답의 처음\n\n```ts\nif (ok) {\n  total = 1;\n\n}\n```\n\n첫째 답의 끝" }]),
];
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [{ ...listed, id: "t", name: "고르기" }], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, id: "t", name: "고르기", turns: [] } } };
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
  await page.getByTestId("thread-entry").filter({ hasText: "고르기" }).click({ timeout: 30_000 });
  /** 누른 뒤에 Ctrl+A 를 차례로 눌러서 고른 글이다. */
  const selected = async (target, times = 1) => {
    await target.click();
    for (let press = 0; press < times; press += 1) await page.keyboard.press("ControlOrMeta+a");
    return page.evaluate(() => getSelection().toString().trimEnd());
  };
  const code = "if (ok) {\n  total = 1;\n\n}", answer = `첫째 답의 처음\n\n${code}\n첫째 답의 끝`;
  assert.equal(await selected(page.getByText("첫째 답의 끝", { exact: true })), answer);
  assert.equal(await selected(page.getByText("첫째 질문", { exact: true }).last()), "첫째 질문");
  assert.equal(await selected(page.locator(".markdown pre")), code, "code keeps its indents and empty lines");
  assert.equal(await selected(page.locator(".markdown pre"), 2), answer, "a second press takes the text around the code");
  assert.equal(await selected(page.locator(".markdown pre"), 4), answer, "and never more than the answer");
  console.log("PASS Ctrl+A selects the message or the code that was pressed");

  const file = page.getByTestId("diff-file");
  if (!await file.first().isVisible()) await page.getByTestId("turn-changes").first().click();
  if (await file.first().getAttribute("open") === null) await file.first().locator("summary").click();
  // 좌우로 보인다. 누른 쪽의 코드만 고르고, 다시 누르면 양쪽을 고른다.
  assert.equal(await selected(file.first().getByText("const b = 2;")), "const a = 1;\nconst b = 2;");
  assert.equal(await selected(file.first().getByText("const b = 3;")), "const a = 1;\nconst b = 3;");
  await page.keyboard.press("ControlOrMeta+a");
  assert.equal(await page.evaluate(() => getSelection().anchorNode.className), "diff-lines diff-patch");
  console.log("PASS Ctrl+A in a diff selects the side that was pressed");

  // 라이브러리가 diff 안에 스스로 그리는 글도 화면의 언어이다.
  if (await file.nth(1).getAttribute("open") === null) await file.nth(1).locator("summary").click();
  await file.nth(1).getByText("파일 끝에 줄바꿈 없음", { exact: true }).waitFor();
  await file.nth(1).getByRole("button", { name: "줄 전체 보기" }).click();
  await file.nth(1).getByText("z".repeat(1_200), { exact: true }).waitFor();
  console.log("PASS the texts of the diff library are in the language of the screen");

  // 여러 턴을 끌어서 고르면 답 아래의 버튼 글자는 들어가지 않는다.
  await page.evaluate(() => {
    const all = document.querySelectorAll("[data-testid=turn]"), range = document.createRange();
    range.setStart(all[0], 0);
    range.setEnd(all[1], all[1].childNodes.length);
    getSelection().removeAllRanges();
    getSelection().addRange(range);
  });
  const dragged = await page.evaluate(() => getSelection().toString());
  assert.ok(dragged.includes("첫째 답의 끝") && dragged.includes("둘째 답") && !dragged.includes("복사"), dragged);

  // 입력창의 것은 그대로이다. 고를 글이 없는 곳에서는 고르지 않는다.
  await page.getByTestId("composer-input").fill("쓰던 글");
  await page.keyboard.press("ControlOrMeta+a");
  assert.deepEqual(await page.getByTestId("composer-input").evaluate((input) => [input.selectionStart, input.selectionEnd]), [0, 4]);
  await page.evaluate(() => getSelection().removeAllRanges());
  await page.getByTestId("thread-entry").focus();
  await page.keyboard.press("ControlOrMeta+a");
  assert.equal(await page.evaluate(() => getSelection().toString()), "");
  console.log("PASS the message box keeps its own Ctrl+A, and a list selects nothing");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}
