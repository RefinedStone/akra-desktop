// 화면 시험: Codex 앱이 예약한 말이나 켜진 목표가 남은 대화는, 구독하면 Codex 가 스스로 턴을 시작한다. 글자 하나로 시작되지 않도록
// 먼저 보이고 묻는다. 가짜 Gateway 가 모든 요청에 답하고, 진짜 모델을 부르지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";
import { closeApp } from "./fixtures/closeApp.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-leftover-work-"));
const listed = { ...fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0], status: { type: "notLoaded" } };
const turn = { id: "old", status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [
  { type: "userMessage", id: "ask", clientId: null, content: [{ type: "text", text: "배포를 준비하세요", text_elements: [] }] },
  { type: "agentMessage", id: "answer", text: "준비했습니다.", phase: "final_answer", memoryCitation: null }] };
const listing = ["queued", "goal", "clean", "held"].map((id, index) => ({ ...listed, id, name: `${id} thread`, updatedAt: 100 - index }));
const message = (id, text) => ({ id, input: [{ type: "text", text, text_elements: [] }], clientUserMessageId: id });
const queues = { queued: [message("q1", "이제 운영 서버에 배포하세요"), message("q2", "그리고 태그를 만드세요")], goal: [message("q3", "목표와 함께 남은 말")] };
const goals = { goal: { threadId: "goal", objective: "모든 시험이 통과할 때까지 고치기", status: "active", tokenBudget: null, tokensUsed: 0, timeUsedSeconds: 0, createdAt: 1, updatedAt: 1 } };
const resumed = [], changes = [], sent = [];
/** 참이면 다른 앱이 "held" 의 쓰기 잠금을 가지고 있다. */
let locked = true;
/** 참이면 서버가 예약한 말을 읽지 못한다. */
let broken = false;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    const thread = listing.find(({ id }) => id === params?.threadId);
    if (method === "thread/list") return { result: { data: params.archived ? [] : listing, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/read") return { result: { thread: { ...thread, turns: [] } } };
    if (method === "thread/resume" && params.threadId === "held" && locked) return { error: { code: -32603, message: "thread held already has an active writer" } };
    if (method === "thread/resume") {
      resumed.push(params.threadId);
      return { result: { thread: { ...thread, status: { type: "idle" }, turns: [] }, approvalPolicy: "never", sandbox: { type: "dangerFullAccess" } } };
    }
    if (method === "thread/turns/list") return { result: { data: [turn], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/queue/list" && broken) return { error: { code: -32603, message: "database is locked" } };
    if (method === "thread/queue/list") return { result: { data: queues[params.threadId] ?? [], nextCursor: null } };
    if (method === "thread/queue/delete") {
      changes.push(params.queuedSubmissionId);
      queues[params.threadId] = queues[params.threadId].filter(({ id }) => id !== params.queuedSubmissionId);
      return { result: { deleted: true } };
    }
    if (method === "thread/goal/get") return { result: { goal: goals[params.threadId] ?? null } };
    if (method === "thread/goal/set") {
      changes.push(params.status);
      goals[params.threadId] = { ...goals[params.threadId], status: params.status };
      return { result: { goal: goals[params.threadId] } };
    }
    if (method === "turn/start") { sent.push(params.threadId); return { result: { turn: { ...turn, id: "new", status: "inProgress", completedAt: null, items: [] } } }; }
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  const open = async (name) => {
    await page.getByTestId("thread-entry").filter({ hasText: `${name} thread` }).click({ timeout: 30_000 });
    await page.getByText("준비했습니다.").first().waitFor();
  };
  const card = page.getByTestId("leftover-card");
  const box = page.getByTestId("composer-input");

  // 여는 것으로는 시작하지 않는다. 남은 말을 보이고, 글을 쓰거나 보내도 정하기 전에는 구독하지 않는다.
  await open("queued");
  await card.waitFor();
  assert.match(await card.innerText(), /이제 운영 서버에 배포하세요[\s\S]*그리고 태그를 만드세요/);
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "leftover-queued.png") });
  await box.fill("다른 것을 물어봅니다");
  await box.press("Enter");
  await page.getByText("Codex 가 남겨 둔 일이 있습니다. 입력창 위에서 먼저 정하세요.").first().waitFor();
  assert.equal(await box.inputValue(), "다른 것을 물어봅니다", "a refused message stays in the box");
  assert.deepEqual([resumed, sent], [[], []], "nothing starts before the person decides");
  // 다시 읽지 못했다고 남은 일이 없어진 것이 아니다.
  broken = true;
  await box.press("Enter");
  await page.waitForTimeout(500);
  assert.deepEqual([await card.count(), resumed, sent], [1, [], []], "a failed read does not count as nothing left");
  broken = false;
  console.log("PASS writing in a conversation with queued messages does not start them");

  // 지우면 카드가 없어지고, 쓴 글만 보낸다.
  await card.getByRole("button", { name: "예약한 말 2개 지우기" }).click();
  await card.waitFor({ state: "detached" });
  assert.deepEqual(changes, ["q1", "q2"]);
  await box.press("Enter");
  for (let wait = 0; sent.length === 0; wait += 1) {
    assert.ok(wait < 200, "the message was not sent");
    await page.waitForTimeout(50);
  }
  assert.deepEqual([resumed, sent], [["queued"], ["queued"]]);
  console.log("PASS deleted messages do not hold the conversation back");

  // 지운 말의 글은 보낸 글처럼 다시 부른다. 방금 보낸 글이 먼저 나온다.
  await page.getByText("예약한 말 2개를 지웠습니다.").waitFor();
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]').value === "");
  for (let press = 0; press < 2; press += 1) await box.press("ArrowUp");
  assert.equal(await box.inputValue(), "이제 운영 서버에 배포하세요\n\n그리고 태그를 만드세요");
  await box.fill("");
  console.log("PASS the text of deleted messages can be recalled");

  // 켜진 목표도 스스로 시작한다. 하나를 정해도 다른 하나는 남는다.
  await open("goal");
  await card.getByText("모든 시험이 통과할 때까지 고치기").waitFor();
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "leftover-goal.png") });
  await card.getByRole("button", { name: "목표 멈추기" }).click();
  await card.getByText("모든 시험이 통과할 때까지 고치기").waitFor({ state: "detached" });
  assert.equal(changes.at(-1), "paused");
  assert.deepEqual(resumed, ["queued"]);
  await card.getByRole("button", { name: "남은 일 시작하기" }).click();
  await card.waitFor({ state: "detached" });
  assert.deepEqual(resumed, ["queued", "goal"], "the person started it");
  console.log("PASS a goal is paused and the rest starts only by the button");

  await open("clean");
  await box.fill("바로 씁니다");
  while (!resumed.includes("clean")) await page.waitForTimeout(50);
  assert.equal(await card.count(), 0);
  console.log("PASS a conversation without leftover work connects as before");

  // 잠긴 동안 그 앱에서 말을 예약했다. "다시 시도" 는 잠금 대신 남은 말을 보인다.
  await open("held");
  await box.fill("이어서 씁니다");
  const lock = page.getByTestId("writer-elsewhere-card");
  await lock.waitFor();
  locked = false;
  queues.held = [message("q4", "잠긴 동안 예약한 말")];
  await page.getByTestId("writer-elsewhere-reconnect").click();
  await card.getByText("잠긴 동안 예약한 말").waitFor();
  assert.equal(await lock.count(), 0, "the lock is not the reason any more");
  assert.equal(resumed.includes("held"), false);
  console.log("PASS retrying a locked conversation asks about what was queued meanwhile");
} finally {
  if (app) await closeApp(app);
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }).catch(() => undefined);
}
