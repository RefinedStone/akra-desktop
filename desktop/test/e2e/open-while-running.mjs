// 화면 시험: 진행 중인 턴의 맨 아래에서 명령의 출력을 펴면, 새 글이 와도 편 자리에 머문다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-open-while-running-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const command = { type: "commandExecution", id: "run", command: "npm test", cwd: "/work", processId: null, source: "agent", status: "inProgress",
  commandActions: [], aggregatedOutput: Array.from({ length: 200 }, (_, line) => `output ${line}`).join("\n"), exitCode: null, durationMs: null };
const turn = { id: "turn-1", status: "inProgress", error: null, startedAt: 1, completedAt: null, durationMs: null, items: [
  { type: "userMessage", id: "ask", content: [{ type: "text", text: "시험을 돌려 줘", text_elements: [] }] },
  { type: "agentMessage", id: "say", phase: "commentary", text: Array.from({ length: 30 }, (_, line) => `앞의 글 ${line}`).join("\n\n") }, command] };
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method) {
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, status: { type: "active", activeFlags: [] }, turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: [turn], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  await page.getByTestId("thread-entry").first().click({ timeout: 30_000 });
  const line = page.getByTestId("item-command").getByRole("button").first();
  await line.waitFor();
  // 숨긴 창은 1초에 한 번만 그릴 수 있다. 그래서 시간이 아니라 프레임을 기다린다.
  const frames = (count) => page.evaluate(async (wanted) => { for (let frame = 0; frame < wanted; frame += 1) await new Promise(requestAnimationFrame); }, count);
  await frames(6);
  const top = () => line.evaluate((element) => element.getBoundingClientRect().top);
  let writing = "next";
  const delta = (text) => gateway.sendAppServerNotification("item/agentMessage/delta", { threadId: listed.id, turnId: "turn-1", itemId: writing, delta: `${text}\n\n` });
  const write = async (name) => {
    for (let part = 0; part < 3; part += 1) delta(`${name} ${part}`);
    await page.getByText(`${name} 2`).waitFor();
    await frames(3);
  };
  const startWriting = (id) => {
    writing = id;
    gateway.sendAppServerNotification("item/started", { threadId: listed.id, turnId: "turn-1", startedAtMs: 1, item: { type: "agentMessage", id, text: "", phase: "commentary" } });
  };
  startWriting("next");
  await write("처음 글");
  const before = await top();

  // 새 글을 그릴 프레임이 이미 예약된 때에 편다. 글이 계속 오는 턴에서는 늘 이렇다.
  await page.evaluate(() => {
    const draw = window.requestAnimationFrame.bind(window), held = [];
    window.requestAnimationFrame = (callback) => held.push(callback);
    window.heldFrames = () => held.length;
    window.releaseFrames = () => { window.requestAnimationFrame = draw; for (const callback of held) draw(callback); };
  });
  delta("먼저 온 글");
  await page.waitForFunction(() => window.heldFrames() > 0, undefined, { polling: 50 });
  await line.evaluate((element) => element.click());
  await page.evaluate(() => window.releaseFrames());
  await page.getByText("output 0").waitFor();
  await page.getByText("먼저 온 글").waitFor();
  await frames(3);
  await write("이어지는 글");
  assert.ok(Math.abs(await top() - before) <= 2, `the opened command stays in place: moved ${await top() - before}px`);
  console.log("PASS an opened item stays in place while the turn goes on");

  await page.getByTitle("맨 아래로").click();
  await frames(4);
  await write("마지막 글");
  const left = await page.getByTestId("conversation").evaluate((element) => element.scrollHeight - element.scrollTop - element.clientHeight);
  assert.ok(left <= 10, `at the bottom the conversation follows the new text again: ${left}px left`);
  console.log("PASS the bottom follows new text again");

  const picture = await page.evaluate(() => {
    const canvas = document.createElement("canvas");
    canvas.width = 600;
    canvas.height = 400;
    canvas.getContext("2d").fillRect(0, 0, 600, 400);
    return canvas.toDataURL("image/png");
  });
  gateway.sendAppServerNotification("item/completed", { threadId: listed.id, turnId: "turn-1", completedAtMs: 1,
    item: { type: "userMessage", id: "picture", content: [{ type: "image", url: picture }] } });
  const image = page.getByTestId("sent-image");
  await image.locator("img").evaluate((element) => element.decode());
  startWriting("last");
  await write("그림 뒤의 글");
  const imageTop = () => image.evaluate((element) => element.getBoundingClientRect().top);
  const imageBefore = await imageTop();
  await image.click();
  await frames(3);
  await write("그림을 키운 뒤의 글");
  assert.ok(Math.abs(await imageTop() - imageBefore) <= 2, `the enlarged image stays in place: moved ${await imageTop() - imageBefore}px`);
  console.log("PASS an enlarged image stays in place while the turn goes on");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
