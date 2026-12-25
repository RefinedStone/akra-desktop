// 화면 시험: 스레드를 열지 못하면 이유와 "다시 시도" 가 있고, 읽는 동안에도 이름이 위에 있다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-open-error-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const thread = { ...listed, id: "broken", name: "열리지 않는 대화", status: { type: "idle" } };
const other = { ...thread, id: "late", name: "늦게 열리는 대화" };
const turn = { id: "turn-1", status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [{ type: "agentMessage", id: "a", phase: "final_answer", text: "돌아온 답" }] };
const reason = "rollout file is damaged at line 3120";
let damaged = true;
const slow = Promise.withResolvers(), late = Promise.withResolvers();
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [thread, other], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") {
      if (params.threadId === other.id) return { replyAfter: late.promise, result: { thread: { ...other, turns: [] } } };
      return damaged ? { error: { code: -32000, message: reason } } : { replyAfter: slow.promise, result: { thread: { ...thread, turns: [] } } };
    }
    if (method === "thread/turns/list") return { result: { data: [turn], nextCursor: null, backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(20_000);
  const title = page.getByTestId("gateway-info").getByText(thread.name, { exact: true });
  const problem = page.getByTestId("thread-open-error"), retry = page.getByTestId("thread-reopen");

  await page.getByTestId("thread-entry").filter({ hasText: thread.name }).click({ timeout: 30_000 });
  await problem.getByText(reason).waitFor();
  await title.waitFor();
  assert.equal(await page.getByTestId("thread-fork").count(), 0, "a thread that is not open cannot be forked");
  await retry.click();
  await retry.and(page.locator(":enabled")).waitFor();
  await problem.getByText(reason).waitFor();
  console.log("PASS a thread that does not open says why and keeps its name");

  damaged = false;
  await retry.click();
  await retry.and(page.locator(":disabled")).waitFor();
  // 응답을 기다리는 동안에도 이름은 있고, 분기는 할 수 없다.
  assert.equal(await title.count(), 1);
  assert.equal(await page.getByTestId("thread-fork").count(), 0);
  slow.resolve();
  await page.getByText("돌아온 답", { exact: true }).waitFor();
  assert.equal(await problem.count(), 0);
  await page.getByTestId("thread-fork").waitFor();
  console.log("PASS the same place opens the thread again");

  const composerBottom = () => page.locator(".composer-area").evaluate((area) => Math.round(area.getBoundingClientRect().bottom));
  const settled = await composerBottom();
  await page.getByTestId("thread-entry").filter({ hasText: other.name }).click();
  await page.getByText("불러오는 중…", { exact: true }).waitFor();
  assert.equal(await composerBottom(), settled, "the composer stays at the bottom while a thread loads");
  late.resolve();
  await page.getByText("돌아온 답", { exact: true }).waitFor();
  assert.equal(await composerBottom(), settled);
  console.log("PASS the composer does not move while a thread loads");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
