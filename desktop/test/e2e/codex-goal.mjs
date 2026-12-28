// 화면 시험: 켜진 Codex 목표는 턴이 끝날 때마다 스스로 다음 턴을 시작한다. 입력창 위에 알리고, 멈추고, 이어 가고, 지운다. 턴을 멈추면
// 목표도 멈춘다. 가짜 Gateway 가 모든 요청에 답하고, 진짜 모델을 부르지 않는다.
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
const userData = await mkdtemp(join(tmpdir(), "akra-codex-goal-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const ask = { type: "userMessage", id: "ask", clientId: null, content: [{ type: "text", text: "시험을 고치세요", text_elements: [] }] };
const live = { id: "turn", status: "inProgress", error: null, startedAt: 1, completedAt: null, durationMs: null, items: [ask] };
const done = { ...live, id: "done", status: "completed", completedAt: 2, durationMs: 1_000, items: [ask, { type: "agentMessage", id: "answer", text: "고쳤습니다.", phase: "final_answer", memoryCitation: null }] };
const turns = { working: [live], plain: [done], stalled: [done], both: [done] };
const listing = Object.keys(turns).map((id, index) => ({ ...listed, id, name: `${id} thread`, updatedAt: 100 - index, status: { type: id === "stalled" || id === "both" ? "notLoaded" : "idle" } }));
const goal = (threadId, status, objective) => ({ threadId, objective, status, tokenBudget: null, tokensUsed: 12_345, timeUsedSeconds: 3_720, createdAt: 1, updatedAt: 1 });
const goals = { stalled: goal("stalled", "blocked", "오래전에 막힌 목표"), both: goal("both", "paused", "멈춘 목표") };
let queued = [{ id: "q", input: [{ type: "text", text: "예약한 말", text_elements: [] }], clientUserMessageId: "q" }];
const calls = [];
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    const thread = listing.find(({ id }) => id === params?.threadId);
    if (method === "thread/list") return { result: { data: params.archived ? [] : listing, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/read") return { result: { thread: { ...thread, turns: [] } } };
    if (method === "thread/resume") { calls.push(`resume ${params.threadId}`); return { result: { thread: { ...thread, status: { type: "idle" }, turns: [] }, approvalPolicy: "never", sandbox: { type: "dangerFullAccess" } } }; }
    if (method === "thread/turns/list") return { result: { data: turns[params.threadId], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/queue/list") return { result: { data: params.threadId === "both" ? queued : [], nextCursor: null } };
    if (method === "thread/queue/delete") { queued = []; return { result: { deleted: true } }; }
    if (method === "thread/goal/get") return { result: { goal: goals[params.threadId] ?? null } };
    if (method === "thread/goal/set") { calls.push(`goal ${params.status}`); return { result: { goal: goals[params.threadId] = { ...goal(params.threadId, params.status, params.objective), ...goals[params.threadId], status: params.status } } }; }
    if (method === "thread/goal/clear") { calls.push("goal clear"); delete goals[params.threadId]; return { result: { cleared: true } }; }
    if (method === "turn/interrupt") { calls.push("interrupt"); return { result: {} }; }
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
    await page.getByText("시험을 고치세요").first().waitFor();
  };
  const line = page.getByTestId("codex-goal");
  const button = page.getByTestId("codex-goal-open");
  const pop = page.getByTestId("codex-goal-open-pop");
  const until = async (call) => {
    for (let wait = 0; !calls.includes(call); wait += 1) {
      assert.ok(wait < 200, `no "${call}" after ${calls.join(", ")}`);
      await page.waitForTimeout(50);
    }
  };

  // 도는 턴에서 모델이 목표를 켰다. 알림으로 안다.
  await open("working");
  assert.equal(await line.count(), 0);
  goals.working = goal("working", "active", "모든 시험이 통과할 때까지 고치기. 시험을 지우거나 건너뛰지 않기.");
  gateway.sendAppServerNotification("thread/goal/updated", { threadId: "plain", turnId: null, goal: goal("plain", "active", "다른 대화의 목표") });
  gateway.sendAppServerNotification("thread/goal/updated", { threadId: "working", turnId: "turn", goal: goals.working });
  await line.waitFor();
  assert.match(await button.innerText(), /Codex 목표 · 이어 가는 중\s*모든 시험이 통과할 때까지 고치기/);
  await button.click();
  assert.match(await pop.innerText(), /토큰 12,345개/);
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "codex-goal.png") });
  await page.keyboard.press("Escape");

  // 턴을 멈추면 목표도 멈춘다. 그러지 않으면 다음 턴 뒤에 Codex 가 다시 이어 간다.
  await page.getByRole("button", { name: "중단", exact: true }).click();
  await until("goal paused");
  assert.deepEqual(calls.slice(-2), ["interrupt", "goal paused"]);
  await button.getByText("Codex 목표 · 멈춤").waitFor();
  console.log("PASS stopping the turn also pauses the goal");

  await button.click();
  await pop.getByRole("button", { name: "이어 가기" }).click();
  await until("goal active");
  await pop.getByRole("button", { name: "목표 지우기" }).click();
  await line.waitFor({ state: "detached" });
  assert.equal(calls.at(-1), "goal clear");
  console.log("PASS the goal continues and is deleted from the line");

  // 잘못 지웠으면 되돌린다. 켜서 되살리면 부탁하지 않은 턴을 시작하므로 멈춘 채로 되살린다.
  await page.getByText("Codex 목표를 지웠습니다.").waitFor();
  await page.getByRole("button", { name: "되돌리기" }).click();
  await until("goal paused");
  await button.getByText("Codex 목표 · 멈춤").waitFor();
  assert.equal(goals.working.objective, "모든 시험이 통과할 때까지 고치기. 시험을 지우거나 건너뛰지 않기.");
  console.log("PASS a deleted goal comes back paused");

  // 지운 뒤에 모델이나 다른 창이 새 목표를 만들었으면 덮지 않는다.
  await button.click();
  await pop.getByRole("button", { name: "목표 지우기" }).click();
  await line.waitFor({ state: "detached" });
  goals.working = goal("working", "active", "새 목표");
  await page.getByRole("button", { name: "되돌리기" }).last().click();
  await page.getByText("그사이에 새 목표가 생겨서").waitFor();
  assert.deepEqual([calls.at(-1), goals.working.objective], ["goal clear", "새 목표"]);
  console.log("PASS undo does not replace a newer goal");

  await open("plain");
  assert.equal(await line.count(), 0, "a goal belongs to its conversation");

  // 보기만 한 대화의 막힌 목표는 스스로 시작하지 않는다. 이어 가면 그때 구독한다.
  await open("stalled");
  await button.getByText("Codex 목표 · 막힘").waitFor();
  assert.equal(calls.includes("resume stalled"), false);
  await button.click();
  await pop.getByRole("button", { name: "이어 가기" }).click();
  await until("resume stalled");
  assert.deepEqual(calls.slice(-2), ["goal active", "resume stalled"]);
  await button.getByText("Codex 목표 · 이어 가는 중").waitFor();
  assert.equal(await page.getByTestId("leftover-card").count(), 0, "the person already decided");
  console.log("PASS a stalled goal starts only when the person continues it");

  // 목표를 이어 가면 예약한 말도 함께 시작된다. 그래서 예약한 말을 먼저 정한다.
  await open("both");
  const card = page.getByTestId("leftover-card");
  await card.getByText("예약한 말", { exact: true }).last().waitFor();
  assert.equal(await line.count(), 0, "the queued message comes first");
  await card.getByRole("button", { name: "예약한 말 1개 지우기" }).click();
  await button.getByText("Codex 목표 · 멈춤").waitFor();
  assert.equal(calls.includes("resume both"), false);
  console.log("PASS a queued message is decided before the goal continues");
} finally {
  if (app) await closeApp(app);
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }).catch(() => undefined);
}
