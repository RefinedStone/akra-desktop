// 화면 시험: 고른 턴까지의 대화로 갈래를 만들고, 지난 질문을 고쳐 새 갈래에서 다시 묻는다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-fork-here-"));
const SOURCE = "01a1abfb-8f0a-7581-a8e4-c2953347f470";
const recorded = JSON.parse(JSON.parse((await readFile(fake.THREAD_START_RECORDING, "utf8")).split(/\r?\n/)[1]).text).result.thread;
const thread = (id, forkedFromId = null) => ({ ...recorded, id, sessionId: id, name: id === SOURCE ? "원본" : `갈래 ${id}`, forkedFromId, turns: [] });
const PICTURE = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=";
const user = (id, text, ...images) => ({ type: "userMessage", id, clientId: null, content: [{ type: "text", text, text_elements: [] }, ...images.map((url) => ({ type: "image", url }))] });
const answer = (id, text) => ({ type: "agentMessage", id, text, phase: "final_answer", memoryCitation: null, delivery: null, questions: null });
const turn = (id, items, status = "completed") => ({ id, itemsView: "full", status, error: null, startedAt: 1, completedAt: status === "completed" ? 2 : null, durationMs: null, items });
const turns = [
  turn("t1", [user("u1", "첫 질문"), answer("a1", "첫 답")]),
  turn("t2", [user("u2", "둘째 질문", PICTURE), answer("a2", "둘째 답"), user("u2b", "덧붙인 말"), answer("a2b", "둘째 답의 끝")]),
  turn("t3", [user("u3", "셋째 질문"), answer("a3", "셋째 답")], "inProgress"),
];
const forks = [];
let holdFork = null;
const modelCalls = [];
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method.startsWith("turn/")) modelCalls.push(method);
    if (method === "thread/list") return { result: { data: [thread(SOURCE)], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: thread(params.threadId, params.threadId === SOURCE ? null : SOURCE) } };
    if (method === "thread/turns/list") {
      const child = forks.find((fork) => fork.id === params.threadId);
      const shown = child ? turns.slice(0, turns.findIndex(({ id }) => id === child.lastTurnId) + 1) : turns;
      return { result: { data: [...shown].reverse(), nextCursor: null, backwardsCursor: null } };
    }
    if (method === "thread/fork") {
      const id = `child-${forks.length + 1}`;
      forks.push({ id, lastTurnId: params.lastTurnId });
      return { ...(holdFork && { replyAfter: holdFork }), result: { thread: thread(id, SOURCE), model: "m", modelProvider: "openai", serviceTier: null, disabledPluginIds: [], cwd: recorded.cwd, instructionSources: [], approvalPolicy: "untrusted", approvalsReviewer: "user", sandbox: { type: "readOnly", networkAccess: false }, reasoningEffort: "low" } };
    }
    if (method === "thread/unsubscribe") return { result: { status: "unsubscribed" } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  const shown = page.getByTestId("turn");
  const openSource = async () => {
    await page.getByTestId("thread-entry").filter({ hasText: "원본" }).click();
    await page.waitForFunction(() => document.querySelectorAll("[data-testid=turn]").length === 3);
  };
  const forked = async (count, lastTurnId, turnsShown) => {
    await page.getByTestId("forked-from-banner").waitFor();
    await page.waitForFunction((expected) => document.querySelectorAll("[data-testid=turn]").length === expected, turnsShown);
    assert.equal(forks.length, count);
    assert.equal(forks.at(-1).lastTurnId, lastTurnId);
  };
  const composer = page.getByTestId("composer-input");
  const menuAt = async (text) => {
    await page.getByText(text, { exact: true }).click({ button: "right" });
    await page.getByTestId("conversation-menu").waitFor();
  };
  const shot = async (name) => {
    if (!process.env.SHOT) return;
    for (let each = 0; each < 3; each += 1) {
      await page.waitForTimeout(150);
      const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
      writeFileSync(`${process.env.SHOT}-${name}.png`, Buffer.from(png, "base64"));
    }
  };

  await openSource();
  await menuAt("첫 답");
  await page.getByRole("menuitem", { name: "여기서 갈래" }).click();
  await forked(1, "t1", 1);
  await page.getByText("고른 턴까지의 대화로 분기했습니다. 그 뒤에 고친 파일은 되돌리지 않습니다.").waitFor();
  assert.equal(await composer.inputValue(), "");
  console.log("PASS a fork ends at the chosen turn");

  await openSource();
  // 질문의 단추 줄은 다음 글의 줄 여백(약 4px)까지만 내려온다. 글자를 가리지 않는다.
  const covered = await page.locator(".message-tools").evaluateAll((rows) => rows.map((row) => row.getBoundingClientRect().bottom - row.parentElement.nextElementSibling.getBoundingClientRect().top));
  assert.ok(covered.length > 0 && covered.every((px) => px <= 5), String(covered));
  // 첫 질문의 앞에는 나눌 턴이 없다. 턴 가운데에 덧붙인 말은 그 앞에서 나눌 수 없다.
  assert.equal(await shown.nth(0).getByTestId("message-edit").count(), 0);
  assert.equal(await shown.nth(1).getByTestId("message-edit").count(), 1);
  assert.equal(await shown.nth(1).getByTestId("item-user").nth(1).getByTestId("message-edit").count(), 0);
  await composer.fill("원본의 초안");
  await shown.nth(1).getByTestId("item-user").first().hover();
  await shot("hover");
  await shown.nth(1).getByTestId("message-edit").click();
  await forked(2, "t1", 1);
  assert.equal(await composer.inputValue(), "둘째 질문\n\n덧붙인 말", "the question waits in the draft of the new thread");
  assert.deepEqual(await page.locator('[data-testid="attachments"] img').evaluateAll((images) => images.map((image) => image.src)), [PICTURE], "with its image");
  await shot("edited");
  await openSource();
  assert.equal(await composer.inputValue(), "원본의 초안", "the draft of the source stays");
  assert.equal(await page.getByTestId("attachments").count(), 0);
  console.log("PASS an earlier question is edited in a new fork");

  await menuAt("셋째 답");
  assert.equal(await page.getByRole("menuitem", { name: "여기서 갈래" }).count(), 0, "a running turn is not a place to fork");
  await page.getByRole("menuitem", { name: "채팅 브랜치" }).click();
  await forked(3, "t2", 2);
  await openSource();
  await menuAt("셋째 질문");
  await page.getByRole("menuitem", { name: "고쳐서 갈래" }).click();
  await forked(4, "t2", 2);
  assert.equal(await composer.inputValue(), "셋째 질문");
  console.log("PASS a running turn forks at the turn before it");

  // 응답이 오기 전에 사이드바에서 새 갈래를 열고 글을 쓴다. 늦은 응답은 그 글을 덮지 않는다.
  await openSource();
  let release;
  holdFork = new Promise((resolve) => { release = resolve; });
  await menuAt("둘째 질문");
  await page.getByRole("menuitem", { name: "고쳐서 갈래" }).click();
  // 창을 보고 있어도 시간이 지나서 사라지지 않는다.
  await page.evaluate(() => { document.hasFocus = () => true; });
  const progress = page.locator(".toast").filter({ hasText: "분기하는 중…" });
  await progress.waitFor();
  await page.waitForTimeout(3_500);
  assert.equal(await progress.count(), 1);
  while (forks.length < 5) await new Promise((resolve) => setTimeout(resolve, 20));
  gateway.sendAppServerNotification("thread/started", { thread: thread("child-5", SOURCE) });
  await page.getByTestId("thread-entry").filter({ hasText: "갈래 child-5" }).click();
  await page.waitForFunction(() => document.querySelectorAll("[data-testid=turn]").length === 1);
  await composer.fill("먼저 쓴 글");
  release();
  await page.getByText("새 대화로 분기했습니다. 다른 화면으로 이동해서 사이드바에만 넣었습니다.").waitFor();
  assert.equal(await progress.count(), 0, "the result takes the place of the progress");
  assert.equal(await composer.inputValue(), "먼저 쓴 글");
  console.log("PASS a late answer keeps what the person wrote in the fork");
  assert.deepEqual(modelCalls, [], "nothing is sent to the model");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}
