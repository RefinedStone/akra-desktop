// 화면 시험: 계획 모드의 답은 계획이다. 마크다운으로 보이고, 대화에서 찾을 수 있다. 계획 모드는 대화에 남으므로 입력창에 보이고, 다음
// 턴 앞에서 켜고 끈다. 바꾸지 못하면 턴도 시작하지 않는다.
// 가짜 Gateway 가 모든 요청에 답하고, 진짜 모델을 부르지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";
import { closeApp } from "./fixtures/closeApp.mjs";
import { closePop, openPop, option } from "./fixtures/composerBar.mjs";
import { everyFolderExists } from "./fixtures/folders.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-plan-mode-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const thread = { ...listed, id: "plan", name: "plan thread", status: { type: "idle" } };
const PLAN = "# 주문 요약 옮기기\n\n먼저 시험을 씁니다.\n\n- `orders.ts` 를 나눈다\n- 새 함수를 쓴다\n\n| 단계 | 확인 |\n| --- | --- |\n| 하나 | 단위 시험 |";
const turn = { id: "turn", status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [
  { type: "userMessage", id: "ask", clientId: null, content: [{ type: "text", text: "계획부터 세워 주세요", text_elements: [] }] },
  { type: "agentMessage", id: "note", text: "코드를 먼저 읽습니다.", phase: "commentary", memoryCitation: null },
  { type: "plan", id: "turn-plan", text: PLAN },
] };
const settingsOf = (id) => ({ approvalPolicy: "never", sandbox: { type: "dangerFullAccess" }, model: "model-a", reasoningEffort: "low",
  collaborationMode: { mode: modes[id], settings: { model: "model-a", reasoning_effort: "low", developer_instructions: null } } });
/** 대화마다 서버가 가진 방식이다. 다른 앱이 이 대화를 계획 모드로 두었다. */
const modes = { plan: "plan" };
const calls = [];
let refuse = true;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [thread], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/read" || method === "thread/resume") return { result: { thread: { ...thread, turns: [] }, ...(method === "thread/resume" && settingsOf("plan")) } };
    if (method === "thread/start") {
      modes.fresh = "default";
      return { result: { thread: { ...thread, id: "fresh", name: null, cwd: params.cwd, turns: [] }, ...settingsOf("fresh"), collaborationMode: undefined } };
    }
    if (method === "model/list") return { result: { data: [{ model: "model-a", displayName: "model-a", hidden: false, isDefault: true, defaultReasoningEffort: "low", supportedReasoningEfforts: [{ reasoningEffort: "low", description: "low" }] }], nextCursor: null } };
    if (method === "thread/settings/update") {
      calls.push(`${params.threadId} ${params.collaborationMode.mode} ${JSON.stringify(params.collaborationMode.settings)}`);
      if (refuse) return { error: { code: -32603, message: "the mode is unknown" } };
      modes[params.threadId] = params.collaborationMode.mode;
      return { result: {} };
    }
    if (method === "turn/start") {
      calls.push(`${params.threadId} turn ${params.input[0].text}`);
      const started = { ...turn, id: `turn-${calls.length}`, status: "inProgress", completedAt: null, durationMs: null, items: [] };
      setTimeout(() => gateway.sendAppServerNotification("turn/started", { threadId: params.threadId, turn: started }), 50);
      return { result: { turn: started } };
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
  page.setDefaultTimeout(15_000);
  await page.getByTestId("thread-entry").filter({ hasText: "plan thread" }).click({ timeout: 30_000 });

  const plan = page.getByTestId("item-plan");
  await plan.getByRole("heading", { name: "주문 요약 옮기기" }).waitFor();
  assert.equal(await plan.locator("li").count(), 2);
  assert.equal(await plan.locator("table").count(), 1);
  assert.equal(await plan.getByText("계획", { exact: true }).count(), 1);
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "proposed-plan.png") });
  await page.keyboard.press("Control+f");
  await page.getByTestId("find-input").fill("새 함수를");
  await page.getByTestId("find-count").filter({ hasText: "1/1" }).waitFor();
  await page.keyboard.press("Escape");
  console.log("PASS a proposed plan is the answer of its turn");

  // 이 대화는 계획 모드이다. 구현을 부탁하면 먼저 끄고 보낸다.
  const input = page.getByTestId("composer-input"), policy = page.getByTestId("next-turn-policy"), send = page.getByTestId("composer-send");
  await policy.filter({ hasText: "계획 모드 · 전체 접근" }).waitFor();
  await page.getByTestId("implement-plan").click();
  assert.equal(await input.inputValue(), "이 계획대로 구현해 주세요.");
  await policy.filter({ hasNotText: "계획 모드" }).waitFor();
  assert.deepEqual(calls, [], "the button sends nothing");
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "implement-plan.png") });
  await send.click();
  await page.getByText("일하는 방식을 바꾸지 못해서 보내지 않았습니다: the mode is unknown", { exact: false }).waitFor();
  const off = 'plan default {"model":"model-a","reasoning_effort":"low","developer_instructions":null}';
  assert.deepEqual(calls, [off], "no turn starts when the mode did not change");
  assert.equal(await input.inputValue(), "이 계획대로 구현해 주세요.");
  refuse = false;
  await send.click();
  await page.getByTestId("composer-interrupt").waitFor();
  assert.deepEqual(calls.splice(0), [off, off, "plan turn 이 계획대로 구현해 주세요."]);
  assert.equal(await policy.filter({ hasText: "계획 모드" }).count(), 0);
  console.log("PASS a plan is implemented outside plan mode");

  // 새 스레드를 계획부터 세우게 한다. 첫 턴 앞에서 켠다.
  await page.getByTestId("new-folder-thread").first().click();
  await everyFolderExists(app, page);
  const folder = page.getByTestId("home").locator(".home-pickers .picker").first();
  await folder.locator(":scope > button").click();
  await folder.getByRole("option").filter({ hasText: thread.cwd }).click();
  const choices = await openPop(page, "next-turn-policy");
  await option(choices, "plan").click();
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "plan-choice.png") });
  await closePop(page, "next-turn-policy");
  await policy.filter({ hasText: "계획 모드" }).waitFor();
  await input.fill("주문 요약을 옮길 계획을 세워 주세요");
  await send.click();
  await page.getByTestId("composer-interrupt").waitFor();
  assert.deepEqual(calls, ['fresh plan {"model":"model-a","reasoning_effort":"low","developer_instructions":null}', "fresh turn 주문 요약을 옮길 계획을 세워 주세요"]);
  await policy.filter({ hasText: "계획 모드" }).waitFor();
  console.log("PASS a new thread plans first");
} finally {
  if (app) await closeApp(app);
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
}
