// 화면 시험: 진행 중인 턴에 보낸 추가 지시는 모델이 읽기 전에도 대화에 보인다. 기록되면 한 번만 보이고, 읽기 전에 턴이 끝나면
// 초안으로 되돌릴 수 있다. 턴을 보내지 않는다 (가짜 Gateway).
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
const userData = await mkdtemp(join(tmpdir(), "akra-steer-waiting-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const threads = [listed, { ...listed, id: "other", name: "다른 일" }];
const user = (id, text, clientId) => ({ type: "userMessage", id, ...(clientId && { clientId }), content: [{ type: "text", text, text_elements: [] }] });
const command = { type: "commandExecution", id: "c1", command: "npm test", cwd: "/work", processId: null, source: "agent", status: "inProgress", commandActions: [], aggregatedOutput: null, exitCode: null, durationMs: null };
const turn = (status) => ({ id: "running", status, items: [user("u1", "계속"), command], error: null, startedAt: 1, completedAt: status === "inProgress" ? null : 2, durationMs: null });
const steers = [];
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "turn/steer") {
      if (params.input[0].text === "거절될 글") return { error: { code: -32600, message: "no active turn to steer" } };
      steers.push(params);
      return { result: { turnId: params.expectedTurnId } };
    }
    if (method === "thread/list") return { result: { data: threads, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...threads.find(({ id }) => id === params.threadId), status: { type: "active", activeFlags: [] }, turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: [turn("inProgress")], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

const PICTURE = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64");
let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  const entries = page.getByTestId("thread-entry");
  const other = entries.filter({ hasText: "다른 일" });
  const first = entries.filter({ hasNotText: "다른 일" });
  await first.click();
  await page.getByText("명령을 실행하는 중").waitFor();
  const composer = page.getByTestId("composer-input");
  const waiting = page.getByTestId("steer-waiting");
  const send = async (text) => {
    await composer.fill(text);
    await composer.press("Enter");
  };
  const shot = async (name) => {
    if (!process.env.SHOT) return;
    for (let each = 0; each < 3; each += 1) {
      await page.waitForTimeout(150);
      const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
      writeFileSync(`${process.env.SHOT}-${name}.png`, Buffer.from(png, "base64"));
    }
  };
  const notify = (method, params) => gateway.sendAppServerNotification(method, { threadId: listed.id, ...params });
  const messages = (text) => page.getByTestId("item-user").filter({ hasText: text });

  await send("거절될 글");
  await page.getByText("no active turn to steer", { exact: false }).first().waitFor();
  assert.equal(await waiting.count(), 0, "a refused message is not shown as sent");

  // 턴을 시작한 글과 같은 글도 아직 읽지 않은 글이다.
  await send("계속");
  await waiting.getByText("보냈습니다. 모델이 다음 단계에서 읽습니다.").waitFor();
  assert.equal(await composer.inputValue(), "");
  assert.equal(await messages("계속").count(), 2, "the message that started the turn, and the one on its way");
  await send("계속");
  await waiting.nth(1).waitFor();
  assert.ok(steers[0].clientUserMessageId && steers[0].clientUserMessageId !== steers[1].clientUserMessageId, "each message has its own id");
  await shot("sent");

  // 다른 스레드를 보고 돌아와도 있다.
  await other.click();
  await waiting.first().waitFor({ state: "detached" });
  await first.click();
  await waiting.nth(1).waitFor();
  console.log("PASS a message to a running turn stays visible until the model reads it");

  notify("item/completed", { turnId: "running", item: user("u2", "계속", steers[0].clientUserMessageId), completedAtMs: 1 });
  await page.waitForFunction(() => document.querySelectorAll("[data-testid=steer-waiting]").length === 1);
  assert.equal(await messages("계속").count(), 3, "one record replaces one message, not the same text sent again");
  notify("item/completed", { turnId: "running", item: user("u3", "계속", steers[1].clientUserMessageId), completedAtMs: 1 });
  await waiting.waitFor({ state: "detached" });
  assert.equal(await messages("계속").count(), 3);
  console.log("PASS a recorded message is shown once");

  const attach = (count) => page.getByTestId("image-picker").setInputFiles(Array.from({ length: count }, (_, index) => ({ name: `${index}.png`, mimeType: "image/png", buffer: PICTURE })));
  const attached = page.getByTestId("attachment-remove");
  await attach(1);
  await attached.waitFor();
  await send("문서도 고쳐 줘");
  await waiting.waitFor();
  assert.equal(await waiting.locator("button.button").count(), 0);
  notify("turn/completed", { turn: { ...turn("interrupted"), items: [] } });
  await waiting.getByText("모델이 읽기 전에 턴이 끝났습니다.").waitFor();
  await shot("unread");
  await composer.fill("먼저 쓴 글");
  // 이미지가 들어갈 자리가 없으면 아무것도 옮기지 않는다. 원본은 다시 쓸 때까지 남는다.
  await attach(4);
  await attached.nth(3).waitFor();
  await waiting.getByRole("button", { name: "입력 다시 쓰기" }).click();
  await page.getByText("입력창의 이미지를 뺀 뒤 다시 누르세요.", { exact: false }).waitFor();
  assert.equal(await composer.inputValue(), "먼저 쓴 글");
  assert.equal(await waiting.count(), 1);
  await attached.first().click();
  await waiting.getByRole("button", { name: "입력 다시 쓰기" }).click();
  assert.equal(await composer.inputValue(), "먼저 쓴 글\n\n문서도 고쳐 줘");
  assert.equal(await attached.count(), 4, "the image of the message comes back too");
  await waiting.waitFor({ state: "detached" });
  console.log("PASS a message the model never read goes back to the draft");
  assert.equal(steers.length, 3);
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}
