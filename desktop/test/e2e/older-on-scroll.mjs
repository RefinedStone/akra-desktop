// 화면 시험: 대화를 위로 올리면 이전 턴을 저절로 읽고, 보던 글은 제자리에 있다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { drawAlways } from "./fixtures/hiddenWindow.mjs";
import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-older-on-scroll-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const turns = Array.from({ length: 30 }, (_, index) => 30 - index).map((number) => ({
  // 모두 같은 지난 날의 턴이다. 날짜의 줄은 읽은 첫 턴에만 있다.
  id: `turn-${number}`, status: "completed", error: null, startedAt: 86_400 * 30 + number, completedAt: null, durationMs: null,
  // 턴의 높이가 서로 다르다.
  items: [{ type: "agentMessage", id: `a-${number}`, phase: null,
    text: Array.from({ length: 5 + (number % 7) * 6 }, (_, line) => `turn ${number} line ${line}`).join("\n\n") + (number === 28 ? "\n\n![늦은 그림](late.png)" : number === 26 ? "\n\n![걸친 그림](edge.png)" : "") }],
}));
/** 화면보다 조금만 긴 대화이다. 마지막 턴은 진행 중이다. */
const shortTurns = turns.map((turn, index) => ({ ...turn, status: index === 0 ? "inProgress" : "completed",
  items: [{ type: "agentMessage", id: `s-${turn.id}`, phase: null, text: `short ${turn.id}` }] }));
let short = false;
const reads = [];
let held = Promise.withResolvers();
let fail = false;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, ...(short ? { status: { type: "active", activeFlags: [] } } : {}), turns: [] } } };
    if (method !== "thread/turns/list") return undefined;
    const from = Number(params.cursor ?? 0);
    reads.push(from);
    if (fail) return { error: { code: -32000, message: "읽기 실패" } };
    const next = from + (short ? 8 : 10);
    return { ...(from > 0 ? { replyAfter: held.promise } : {}),
      result: { data: (short ? shortTurns : turns).slice(from, next), nextCursor: next < turns.length ? String(next) : null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await app.evaluate(({ ipcMain, nativeImage }) => {
    const url = nativeImage.createFromBitmap(Buffer.alloc(240 * 200 * 4, 160), { width: 240, height: 200 }).toDataURL();
    ipcMain.removeHandler("akra:read-answer-image");
    const asked = new Map();
    ipcMain.handle("akra:read-answer-image", (_event, _folder, path) => new Promise((resolve) => asked.set(path, () => resolve(url))));
    globalThis.sendPicture = (path) => asked.get(path)();
  });
  await page.getByTestId("thread-entry").first().click();
  await page.getByText("turn 30 line 16", { exact: true }).waitFor();
  const conversation = page.getByTestId("conversation");
  await page.waitForTimeout(300);
  assert.deepEqual(reads, [0], "opening a conversation reads one page");

  // 위로 올리는 동안 턴의 그림이 늦게 온다. 읽던 글은 올린 만큼만 움직인다.
  await drawAlways(app);
  /** 1px 씩 올리다가 그림을 보낸다. 글이 올린 만큼보다 더 움직인 가장 큰 거리를 준다. */
  const climb = async (text, alt, path) => {
    const drift = text.evaluate(async (element, picture) => {
      const view = document.querySelector("[data-testid=conversation]"), frame = () => new Promise(requestAnimationFrame);
      const top = () => element.getBoundingClientRect().top, drawn = () => view.querySelector(`img[alt="${picture}"]`) !== null;
      let largest = 0;
      window.climbing = true;
      for (let left = 15, steps = 0; left > 0 && steps < 400; steps += 1) {
        if (drawn()) left -= 1;
        const before = top();
        view.scrollTop -= 1;
        await frame();
        await frame();
        largest = Math.max(largest, Math.abs(top() - before - 1));
      }
      window.climbing = false;
      return { largest, drawn: drawn() };
    }, alt);
    await page.waitForFunction(() => window.climbing);
    await app.evaluate((_, asked) => globalThis.sendPicture(asked), path);
    const { largest, drawn } = await drift;
    assert.ok(drawn, `${alt} is drawn`);
    return largest;
  };
  /** 대화의 위쪽 끝에서 잰 자리이다. */
  const placeOf = (element) => element.evaluate((each) => {
    const { top, bottom } = each.getBoundingClientRect(), view = document.querySelector("[data-testid=conversation]").getBoundingClientRect().top;
    return { top: top - view, bottom: bottom - view };
  });
  const late = page.getByText("늦은 그림", { exact: true });
  await late.waitFor({ state: "attached" });
  await conversation.evaluate((view) => { view.scrollTop -= 100; }); // 맨 아래를 따라가는 거리에서 벗어난다.
  await page.waitForTimeout(100);
  assert.ok((await placeOf(late)).bottom < 0, "the picture is above the view");
  const pushed = await climb(page.getByText("turn 30 line 0", { exact: true }), "늦은 그림", "late.png");
  assert.ok(pushed <= 3, `a late picture above does not push the text: moved ${pushed}px`);
  console.log("PASS a late picture above the view does not push the text that the person reads");

  // 턴의 끝이 화면의 위쪽 끝에 조금 남아 있다. 목록 앞의 여백과 단추만큼 어긋나게 견주면 이 턴을 화면 위에 있는 것으로 본다.
  await conversation.evaluate((view) => { view.scrollTop -= 600; });
  await page.getByText("걸친 그림", { exact: true }).waitFor({ state: "attached" });
  const edge = page.locator('[data-turn-id="turn-26"] p').last();
  await conversation.evaluate((view, top) => { view.scrollTop += top + 60; }, (await placeOf(edge)).top);
  await page.waitForTimeout(100);
  const row = await placeOf(page.locator(".turn-row").filter({ has: edge }));
  const before26 = await conversation.evaluate((view) => view.querySelector(".turn-list").offsetTop - view.offsetTop);
  assert.ok(row.bottom > 0 && row.bottom + 60 < before26, `the end of the turn is in view: ${row.bottom}px of ${before26}px`);
  const jumped = await climb(edge, "걸친 그림", "edge.png");
  assert.ok(jumped <= 3, `a picture in the turn at the edge does not move the view: moved ${jumped}px`);
  await conversation.evaluate((element) => { element.scrollTop = element.scrollHeight; });
  console.log("PASS a late picture in the turn at the upper edge does not move the view");
  /** 휠처럼 조금씩 위로 올린다. `until` 이 참이면 멈춘다. */
  const scrollUp = async (until) => {
    for (let step = 0; step < 200 && !until(); step += 1) {
      await conversation.evaluate((element) => { element.scrollTop -= 240; });
      await page.waitForTimeout(30);
    }
  };
  const line = page.getByText("turn 21 line 0", { exact: true });
  const top = () => line.evaluate((element) => element.getBoundingClientRect().top);

  await scrollUp(() => reads.length > 1);
  assert.deepEqual(reads, [0, 10]);
  await line.waitFor();
  const before = await top();
  await conversation.evaluate((element) => { element.scrollTop -= 1; });
  await page.waitForTimeout(200);
  assert.deepEqual(reads, [0, 10], "a page that is being read is not asked again");
  held.resolve();
  await page.waitForFunction(() => document.querySelector("[data-testid=conversation]").scrollTop > 2_000);
  await page.waitForTimeout(400);
  const moved = Math.abs(await top() - before);
  assert.ok(moved <= 2, `the text the person reads stays in place: moved ${moved}px`);
  assert.deepEqual(reads, [0, 10], "one page is read for one approach");
  console.log("PASS scrolling up reads the older page and keeps the place");

  fail = true;
  await scrollUp(() => reads.length > 2);
  await page.getByText("읽기 실패").waitFor();
  // 거절된 읽기는 턴을 통째로 달라고 한 번 더 묻는다.
  await scrollUp(() => reads.length > 4).catch(() => undefined);
  assert.deepEqual(reads, [0, 10, 20, 20], "a failed read is not repeated by scrolling");
  fail = false;
  held = Promise.withResolvers();
  await page.getByTestId("load-older").click();
  const last = page.getByText("turn 11 line 0", { exact: true });
  const lastTop = () => last.evaluate((element) => element.getBoundingClientRect().top);
  await page.waitForTimeout(200);
  const beforeLast = await lastTop();
  held.resolve();
  await page.getByTestId("load-older").waitFor({ state: "detached" });
  await page.waitForTimeout(400);
  const movedLast = Math.abs(await lastTop() - beforeLast);
  assert.deepEqual(reads, [0, 10, 20, 20, 20]);
  assert.ok(movedLast <= 2, `the last page keeps the place too, also when the button goes away: moved ${movedLast}px`);
  console.log("PASS a failed read waits for the button");

  // 찾은 턴으로 옮기는 스크롤은 이전 턴을 읽지 않는다. 사람이 더 올려 이전 쪽이 붙어도 지금 찾은 턴은 그대로이다.
  await page.reload();
  await page.getByTestId("thread-entry").first().waitFor();
  reads.length = 0;
  await page.getByTestId("thread-entry").first().click();
  await page.getByText("turn 30 line 16", { exact: true }).waitFor();
  await page.keyboard.press("ControlOrMeta+f");
  await page.getByTestId("find-input").fill("line 0");
  const current = () => page.evaluate(() => [...CSS.highlights.get("akra-find-current") ?? []][0]?.startContainer.textContent);
  await page.waitForFunction(() => [...CSS.highlights.get("akra-find-current") ?? []][0]?.startContainer.textContent === "turn 21 line 0");
  // 숨긴 창은 창을 다시 읽은 뒤 1초에 한 번만 그린다. 그래서 시간이 아니라 프레임을 기다린다.
  const frames = (count) => page.evaluate(async (wanted) => { for (let frame = 0; frame < wanted; frame += 1) await new Promise(requestAnimationFrame); }, count);
  await frames(6);
  assert.deepEqual(reads, [0], "going to a match does not read older turns");
  await conversation.evaluate((element) => { element.scrollTop += 120; });
  await frames(2);
  await conversation.evaluate((element) => { element.scrollTop -= 60; });
  await page.waitForFunction(() => document.querySelector("[data-testid=conversation]").scrollTop > 2_000);
  await frames(2);
  assert.deepEqual(reads, [0, 10]);
  assert.equal(await current(), "turn 21 line 0", "the current match stays the same turn");
  console.log("PASS a search keeps its match when older turns arrive");

  // 대화가 짧으면 맨 아래에 있으면서 이전 턴을 읽을 만큼 위에 있기도 하다. 읽는 동안에도 새 글을 따라간다.
  short = true;
  held = Promise.withResolvers();
  await page.reload();
  await page.getByTestId("thread-entry").first().waitFor();
  reads.length = 0;
  await page.getByTestId("thread-entry").first().click();
  await page.getByText("short turn-30", { exact: true }).waitFor();
  await frames(6);
  const left = () => conversation.evaluate((element) => element.scrollHeight - element.scrollTop - element.clientHeight);
  const range = await conversation.evaluate((element) => element.scrollHeight - element.clientHeight);
  assert.ok(range > 30 && range < 400, `the short conversation is a little longer than the view: ${range}px`);
  await conversation.evaluate((element) => { element.scrollTop -= 20; });
  await frames(3);
  assert.deepEqual(reads, [0, 8], "a small scroll up reads the older page");
  const write = async (name) => {
    gateway.sendAppServerNotification("item/completed", { threadId: listed.id, turnId: "turn-30", completedAtMs: 1, item: { type: "agentMessage", id: name, phase: "commentary",
      text: Array.from({ length: 40 }, (_, line) => `${name} ${line}`).join("\n\n") } });
    await page.getByText(`${name} 39`, { exact: true }).waitFor();
    await frames(4);
    assert.ok(await left() < 2, `the conversation follows the new text: ${await left()}px left after ${name}`);
  };
  await write("while-reading");
  held.resolve();
  await page.waitForFunction(() => document.querySelector("[data-testid=load-older]")?.disabled === false);
  await write("after-reading");
  console.log("PASS a short conversation follows new text while an older page is read");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
