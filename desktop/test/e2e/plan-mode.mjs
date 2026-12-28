// 화면 시험: 계획 모드의 답은 계획이다. 마크다운으로 보이고, 대화에서 찾을 수 있다.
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
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [thread], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/read" || method === "thread/resume") return { result: { thread: { ...thread, turns: [] } } };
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
  console.log("PASS a proposed plan is the answer of its turn");
} finally {
  if (app) await closeApp(app);
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
}
