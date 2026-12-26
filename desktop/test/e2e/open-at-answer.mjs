// 화면 시험: 안 보는 사이에 끝난 스레드를 열면 긴 답의 끝이 아니라 시작이 보인다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-open-at-answer-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const ask = (id, text) => ({ type: "userMessage", id, content: [{ type: "text", text, text_elements: [] }] });
const say = (id, text, phase) => ({ type: "agentMessage", id, text, phase });
const long = (name, lines) => `${name}의 첫 문장입니다.\n\n${Array.from({ length: lines }, (_, line) => `- ${name}의 ${line}번째 설명`).join("\n")}\n\n${name}의 끝 문장입니다.`;
const run = (id) => ({ type: "commandExecution", id, command: "npm test", cwd: "/work", processId: null, source: "agent", status: "completed", commandActions: [], aggregatedOutput: "ok", exitCode: 0, durationMs: 10 });
const work = (id) => Array.from({ length: 12 }, (_, step) => [say(`${id}-say-${step}`, `${id} 단계 ${step} 을 봅니다.`, "commentary"), run(`${id}-run-${step}`)]).flat();
const turn = (id, answer) => ({ id, status: answer ? "completed" : "inProgress", error: null, startedAt: 1, completedAt: answer ? 61 : null, durationMs: answer ? 60_000 : null,
  items: [ask(`${id}-ask`, `${id} 부탁`), ...work(id), say(`${id}-say`, `${id} 코드를 찾습니다.`, "commentary"), ...(answer ? [say(`${id}-answer`, answer, "final_answer")] : [])] });
const ids = ["other", "long", "short", "watched", "hidden", "board", "pictures"];
const threads = Object.fromEntries(ids.map((id) => [id, id === "other" ? [] : [turn(`${id}-1`)]]));
const listing = ids.map((id, index) => ({ ...listed, id, name: `스레드 ${id}`, updatedAt: 100 - index, status: id === "other" ? { type: "idle" } : { type: "active", activeFlags: [] } }));
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : listing, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listing.find(({ id }) => id === params.threadId), turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: threads[params.threadId], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

/** 턴이 끝난다. 목록과 기록도 끝난 상태가 된다. */
function finish(threadId, answer) {
  const done = turn(`${threadId}-1`, answer);
  threads[threadId] = [done];
  gateway.sendAppServerNotification("item/completed", { threadId, turnId: done.id, completedAtMs: 1, item: done.items.at(-1) });
  gateway.sendAppServerNotification("turn/completed", { threadId, turn: { ...done, items: [] } });
  gateway.sendAppServerNotification("thread/status/changed", { threadId, status: { type: "idle" } });
}

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  await page.evaluate(() => {
    window.notes = [];
    window.Notification = class { static permission = "granted"; constructor(title) { this.title = title; window.notes.push(this); } close() {} };
  });
  const entry = (id) => page.getByTestId("thread-entry").filter({ hasText: `스레드 ${id}` });
  const open = (id) => entry(id).click({ timeout: 30_000 });
  // 숨긴 창은 1초에 한 번만 그릴 수 있다. 그래서 시간이 아니라 프레임을 기다린다.
  const frames = (count) => page.evaluate(async (wanted) => { for (let frame = 0; frame < wanted; frame += 1) await new Promise(requestAnimationFrame); }, count);
  const conversation = page.getByTestId("conversation");
  /** 글의 위와 아래가 대화의 위에서 떨어진 거리와, 대화의 높이이다. */
  const place = async (text) => {
    await frames(6);
    return page.getByText(text, { exact: true }).evaluate((element) => {
      const view = document.querySelector("[data-testid=conversation]").getBoundingClientRect(), box = element.getBoundingClientRect();
      return { top: box.top - view.top, bottom: box.bottom - view.top, height: view.height };
    });
  };
  const left = () => conversation.evaluate((element) => element.scrollHeight - element.scrollTop - element.clientHeight);

  for (const id of ["long", "short"]) {
    await open(id);
    await page.getByText(`${id}-1 코드를 찾습니다.`).waitFor();
    await frames(3);
  }
  await open("other");
  await page.getByText("아직 메시지가 없습니다.").waitFor();
  finish("long", long("긴 답", 60));
  finish("short", long("짧은 답", 3));

  await open("long");
  const start = await place("긴 답의 첫 문장입니다.");
  assert.ok(start.top >= 0 && start.top <= 60, `a long answer starts at the top: ${JSON.stringify(start)}`);
  assert.equal(await page.getByTitle("맨 아래로").count(), 1);
  console.log("PASS a thread that finished unseen opens at the start of its answer");

  await conversation.evaluate((element) => { element.scrollTop += 300; });
  await frames(3);
  const read = await place("긴 답의 20번째 설명");
  await open("short");
  const whole = await place("짧은 답의 첫 문장입니다.");
  assert.ok(whole.top >= 0 && await left() <= 2, "a short answer is whole and the bottom shows");
  await open("long");
  const again = await place("긴 답의 20번째 설명");
  assert.ok(Math.abs(again.top - read.top) <= 2, `a thread that was read opens at the reading place: ${read.top} ${again.top}`);
  console.log("PASS a read thread keeps the reading place");

  // 그림은 글보다 늦게 온다. 글만으로는 답이 화면에 들어왔지만 그림이 오면 넘친다.
  await app.evaluate(({ ipcMain, nativeImage }) => {
    const picture = `data:image/png;base64,${nativeImage.createFromBitmap(Buffer.alloc(320 * 320 * 4, 128), { width: 320, height: 320 }).toPNG().toString("base64")}`;
    ipcMain.removeHandler("akra:read-answer-image");
    const ready = new Promise((resolve) => { globalThis.sendPictures = () => resolve(picture); });
    ipcMain.handle("akra:read-answer-image", () => ready);
  });
  await open("pictures");
  await page.getByText("pictures-1 코드를 찾습니다.").waitFor();
  await frames(3);
  await open("other");
  await page.getByText("아직 메시지가 없습니다.").waitFor();
  finish("pictures", "그림 셋을 만들었습니다.\n\n![하나](one.png)\n\n![둘](two.png)\n\n![셋](three.png)");
  await open("pictures");
  await place("그림 셋을 만들었습니다.");
  assert.ok(await left() <= 10 && await page.getByTestId("answer-image").count() === 0, "the text alone fits at the bottom");
  await app.evaluate(() => globalThis.sendPictures());
  await page.waitForFunction(() => document.querySelectorAll('[data-testid="answer-image"]').length === 3);
  const pictured = await place("그림 셋을 만들었습니다.");
  assert.ok(pictured.top >= 0 && pictured.top <= 60, `late images do not hide the start of the answer: ${JSON.stringify(pictured)}`);
  console.log("PASS an answer with late images shows its start");

  // 대화를 연 채 다른 앱을 쓰는 사람이다: 끝날 때에는 맨 아래를 따라가고, 알림을 누르면 답의 시작으로 간다.
  await open("watched");
  await page.getByText("watched-1 코드를 찾습니다.").waitFor();
  await frames(3);
  await page.evaluate(() => { window.notes.length = 0; });
  finish("watched", `${long("보던 답", 60)}\n\n${"창이 좁아지면 줄이 더 나뉘는 글입니다. ".repeat(40)}`);
  await page.getByText("보던 답의 끝 문장입니다.", { exact: true }).waitFor();
  await frames(4);
  assert.ok(await left() <= 2, "a conversation in view follows the bottom");
  await page.waitForFunction(() => window.notes.length === 1);
  await page.evaluate(() => window.notes[0].onclick());
  const noticed = await place("보던 답의 첫 문장입니다.");
  assert.ok(noticed.top >= 0 && noticed.top <= 60, `the notification shows the start of the answer: ${JSON.stringify(noticed)}`);
  console.log("PASS a click on the notification shows the start of the answer");

  // 답의 시작을 본 뒤에 스스로 맨 아래로 갔다. 창의 폭이 바뀌어 글의 높이가 달라져도 답의 시작으로 되돌아가지 않는다.
  await page.getByTitle("맨 아래로").click();
  await frames(6);
  assert.ok(await left() <= 2, "the button goes to the bottom");
  const height = await conversation.evaluate((element) => element.scrollHeight);
  await app.evaluate(({ BrowserWindow }) => { const [window] = BrowserWindow.getAllWindows(), [width, high] = window.getContentSize(); window.setContentSize(width - 200, high); });
  await page.waitForFunction((before) => document.querySelector("[data-testid=conversation]").scrollHeight > before, height, { polling: 100 });
  await frames(6);
  assert.ok(await left() <= 2, `the bottom stays when the window gets narrow: ${await left()}`);
  console.log("PASS the bottom that a person chose stays when the text gets taller");

  // 여러 줄을 쓰면 입력창이 위로 자란다. 맨 아래를 보고 있었으면 답의 끝이 가려지지 않고, 위를 읽고 있었으면 그 자리에 있다.
  const tall = await conversation.evaluate((element) => element.clientHeight);
  const shrunk = () => page.waitForFunction((before) => document.querySelector("[data-testid=conversation]").clientHeight < before - 60, tall, { polling: 100 });
  await page.getByTestId("composer-input").fill("줄\n".repeat(8));
  await shrunk();
  await frames(6);
  assert.ok(await left() <= 2, `a tall draft does not hide the end of the answer: ${await left()}`);
  await page.getByTestId("composer-input").fill("");
  await conversation.evaluate((element) => { element.scrollTop -= 400; });
  const reading = await place("보던 답의 50번째 설명");
  await page.getByTestId("composer-input").fill("줄\n".repeat(8));
  await shrunk();
  const kept = await place("보던 답의 50번째 설명");
  assert.ok(Math.abs(kept.top - reading.top) <= 2, `a tall draft does not move the reading place: ${reading.top} ${kept.top}`);
  await page.getByTestId("composer-input").fill("");
  console.log("PASS a tall draft keeps the end of the answer or the reading place");

  // 최소화한 창에는 프레임이 오지 않는다. 끝난 턴이 기록에 반영되기 전에 알림을 눌러도 같다.
  await open("hidden");
  await page.getByText("hidden-1 코드를 찾습니다.").waitFor();
  await frames(3);
  await page.evaluate(() => {
    window.notes.length = 0;
    const draw = window.requestAnimationFrame.bind(window), held = [];
    window.requestAnimationFrame = (callback) => held.push(callback);
    window.releaseFrames = () => { window.requestAnimationFrame = draw; for (const callback of held) draw(callback); };
  });
  finish("hidden", long("가려진 답", 60));
  await page.waitForFunction(() => window.notes.length === 1, undefined, { polling: 50 });
  await page.waitForTimeout(200);
  assert.equal(await page.getByText("가려진 답의 첫 문장입니다.", { exact: true }).count(), 0, "the finished turn waits for a frame");
  await page.evaluate(() => { window.notes[0].onclick(); setTimeout(window.releaseFrames, 200); });
  await page.getByText("가려진 답의 첫 문장입니다.", { exact: true }).waitFor();
  const late = await place("가려진 답의 첫 문장입니다.");
  assert.ok(late.top >= 0 && late.top <= 60, `a late frame does not lose the start of the answer: ${JSON.stringify(late)}`);
  console.log("PASS a notification of a hidden window shows the start of the answer");

  // 스레드를 연 채 현황판을 보는 동안 끝난다. 뒤로 가기로 돌아온다.
  await open("board");
  await page.getByText("board-1 코드를 찾습니다.").waitFor();
  await frames(3);
  await page.getByRole("button", { name: /현황판/ }).click();
  await page.getByTestId("fleet").waitFor();
  finish("board", long("현황판 뒤의 답", 60));
  await page.waitForTimeout(300);
  await page.getByTitle(/^뒤로/).click();
  const returned = await place("현황판 뒤의 답의 첫 문장입니다.");
  assert.ok(returned.top >= 0 && returned.top <= 60, `going back shows the start of the answer: ${JSON.stringify(returned)}`);
  console.log("PASS going back from another view shows the start of the answer");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
