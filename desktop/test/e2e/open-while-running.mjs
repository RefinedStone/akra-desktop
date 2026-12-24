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
  const before = await top();
  await line.click();
  await page.getByText("output 0").waitFor();
  await frames(3);
  const write = async () => {
    for (let part = 0; part < 3; part += 1) {
      gateway.sendAppServerNotification("item/agentMessage/delta", { threadId: listed.id, turnId: "turn-1", itemId: "next", delta: `이어지는 글 ${part}\n\n` });
      await page.waitForTimeout(100);
      await frames(2);
    }
  };
  gateway.sendAppServerNotification("item/started", { threadId: listed.id, turnId: "turn-1", startedAtMs: 1, item: { type: "agentMessage", id: "next", text: "", phase: "commentary" } });
  await write();
  assert.ok(Math.abs(await top() - before) <= 2, `the opened command stays in place: moved ${await top() - before}px`);
  console.log("PASS an opened item stays in place while the turn goes on");

  await line.click();
  await page.getByTestId("conversation").evaluate((element) => { element.scrollTop = element.scrollHeight; });
  await frames(3);
  await write();
  await frames(3);
  const left = await page.getByTestId("conversation").evaluate((element) => element.scrollHeight - element.scrollTop - element.clientHeight);
  assert.ok(left <= 2, `at the bottom the conversation follows the new text again: ${left}px left`);
  console.log("PASS the bottom follows new text again");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
