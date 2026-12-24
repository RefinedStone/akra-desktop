// 화면 시험: Gateway 가 잠깐 끊겨도 쓰던 글을 이어서 쓴다. 막는 것은 보내기뿐이다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-type-offline-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const thread = { ...listed, id: "open", name: "열린 대화", cwd: "/work/shop" };
const turn = { id: "turn-1", status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000,
  items: [{ type: "userMessage", id: "q", content: [{ type: "text", text: "첫 부탁", text_elements: [] }] }, { type: "agentMessage", id: "a", text: "첫 답", phase: "final_answer" }] };
const sent = [];
const endpoint = fake.uniqueTestEndpoint();
const start = () => fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [thread], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...thread, turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: [turn], nextCursor: null, backwardsCursor: null } };
    if (method === "turn/start") sent.push(params);
    return undefined;
  },
});
let gateway = await start();
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  const phase = (text) => page.getByTestId("connection-phase").filter({ hasText: text }).waitFor({ timeout: 30_000 });
  const input = page.getByTestId("composer-input");
  const focused = () => page.evaluate(() => document.activeElement?.getAttribute("data-testid"));

  /** 끊기 전, 끊긴 동안, 다시 이은 뒤에 이어서 친다. 입력창을 다시 누르지 않는다. */
  const typeThroughRestart = async (label) => {
    await input.click();
    await page.keyboard.type("끊기 전 ");
    await gateway.close();
    await phase("끊김");
    await page.keyboard.type("끊긴 동안 ");
    assert.equal(await input.inputValue(), "끊기 전 끊긴 동안 ", `${label}: the person keeps typing while the Gateway is away`);
    assert.equal(await page.getByTestId("composer-send").isDisabled(), true, `${label}: nothing can be sent`);
    await page.keyboard.press("Enter");
    assert.equal(await input.inputValue(), "끊기 전 끊긴 동안 ", `${label}: Enter keeps the draft`);
    gateway = await start();
    await phase("연결됨");
    await page.waitForFunction(() => !document.querySelector("[data-testid=composer-send]")?.disabled);
    await page.keyboard.type("이은 뒤");
    assert.equal(await input.inputValue(), "끊기 전 끊긴 동안 이은 뒤", `${label}: the caret stays after the Gateway is back`);
    assert.equal(await focused(), "composer-input");
    assert.deepEqual(sent, []);
    console.log(`PASS ${label}: typing goes on while the Gateway restarts`);
  };

  await phase("연결됨");
  await page.getByTestId("thread-entry").first().click();
  await page.getByText("첫 답", { exact: true }).waitFor();
  await typeThroughRestart("thread");
  // 새 스레드 화면은 폴더를 골라야 보낼 수 있다.
  await page.getByTestId("new-thread").first().click();
  await page.waitForFunction(() => document.querySelector("[data-testid=composer-input]")?.value === "");
  await typeThroughRestart("new thread");
} finally {
  await app?.close();
  await gateway.close().catch(() => undefined);
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
