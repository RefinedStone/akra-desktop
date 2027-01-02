// Real Electron UI with a synthetic Gateway. No provider or model process is used.
import { closeApp } from "./fixtures/closeApp.mjs";
import { closePop, openPop, option } from "./fixtures/composerBar.mjs";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
import { _electron as electron } from "playwright-core";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);
const directory = mkdtempSync(join(tmpdir(), "akra-e2e-model-"));
const threadId = "01a1abfb-8f0a-7581-a8e4-c2953347f470";
const activeTurnId = "01a1abfb-98d2-7ce1-ae1a-703e023db1e0";
const modelId = "synthetic-next-model";
const turn = { id: "settings-turn-1", status: "completed", items: [], error: null };
const recording = join(directory, "settings.jsonl");
const line = (direction, message) => JSON.stringify({ direction, text: JSON.stringify(message) });
writeFileSync(recording, [
  line("client", { id: 900, method: "turn/start", params: { threadId } }),
  line("gateway", { id: 900, result: { turn } }),
  line("gateway", { method: "turn/completed", params: { threadId, turn } }),
].join("\n") + "\n");

const requests = [];
const catalogRequests = [];
let unavailable = false;
const model = (id, name, efforts, hidden = false) => ({ model: id, displayName: name, hidden,
  defaultReasoningEffort: efforts[0], supportedReasoningEfforts: efforts.map(reasoningEffort => ({ reasoningEffort, description: reasoningEffort === "high" ? "Greater reasoning depth for complex problems" : `${reasoningEffort} 검증 수준` })) });
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [
  recording, fake.APPROVAL_THREAD_LIST_RECORDING, fake.APPROVAL_TURN_RECORDING,
], {
  onRequest(method, params) { if (method.startsWith("turn/")) requests.push({ method, params }); },
  appServer(method, params) {
    if (method === "model/list") {
      catalogRequests.push(params);
      if (unavailable) return { error: { code: -32601, message: "synthetic catalog unavailable" }, replyAfter: delay(500) };
      return { result: params.cursor === "models-page-2"
        ? { data: [model(modelId, "검증 전용 모델", ["medium", "high"])], nextCursor: null }
        : { data: [model("gpt-6-luna", "기존 대화 모델", ["low"]), model("hidden-test-model", "숨긴 모델", ["low"], true)], nextCursor: "models-page-2" } };
    }
    if (method === "turn/steer") return { result: { turnId: activeTurnId } };
    if (method === "turn/start" && requests.filter(request => request.method === "turn/start").length > 1) {
      return { result: { turn: { id: "settings-turn-2", status: "inProgress", items: [], error: null } } };
    }
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(directory, "profile") };
delete env.ELECTRON_RUN_AS_NODE;
const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("approval").waitFor({ timeout: 15_000 });
  const settings = page.getByTestId("next-turn-settings");
  const model = settings.getByTestId("next-turn-model");
  const effort = settings.getByTestId("next-turn-effort");
  const pending = () => page.locator('[data-testid="next-turn-settings"] .chip-pending').count();
  const models = await openPop(page, "next-turn-model");
  assert.equal(await option(models, "hidden-test-model").count(), 0);
  await option(models, modelId).click({ timeout: 15_000 });
  assert.equal(await option(models, modelId).getAttribute("aria-pressed"), "true");
  await closePop(page, "next-turn-model");
  const efforts = await openPop(page, "next-turn-effort");
  assert.deepEqual(await efforts.locator("[data-value]").evaluateAll(rows => rows.map(row => [row.dataset.value, row.getAttribute("aria-pressed")])), [["medium", "true"], ["high", "false"]]);
  assert.match(await option(efforts, "high").innerText(), /복잡한 문제를 더 깊이 생각합니다/);
  await option(efforts, "high").click();
  assert.equal(catalogRequests[0]?.includeHidden, false);
  assert.equal(catalogRequests[1]?.cursor, "models-page-2");
  assert.match(await effort.textContent(), /high/);
  assert.equal(await pending(), 2, "both choices are marked as not applied yet");
  assert.match(await settings.textContent(), /이후 턴에도 이어집니다/);
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "next-turn-settings.png"), animations: "disabled" });

  // 입력창에서 Alt+, 와 Alt+. 로 한 단계씩 바꾼다. 글은 그대로이다.
  await closePop(page, "next-turn-effort");
  await page.getByTestId("composer-input").fill("쓰던 글");
  await page.getByTestId("composer-input").press("Alt+Comma");
  await effort.filter({ hasText: "medium" }).waitFor();
  await page.getByTestId("composer-input").press("Alt+Period");
  await effort.filter({ hasText: "high" }).waitFor();
  assert.equal(await page.getByTestId("composer-input").inputValue(), "쓰던 글");

  await page.getByTestId("composer-input").fill("진행 중인 턴에 추가 설명");
  await page.getByTestId("composer-send").click();
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "");
  assert.equal(requests.length, 1);
  assert.equal(requests[0].method, "turn/steer");
  assert.equal(requests[0].params.expectedTurnId, activeTurnId);
  assert.equal("model" in requests[0].params || "effort" in requests[0].params, false);
  assert.match(await effort.textContent(), /high/);
  assert.equal(await pending(), 2, "a steer keeps the pending choices");

  await page.getByTestId("composer-input").fill("설정을 적용할 예약 입력");
  await page.getByTestId("composer-queue").click();
  await page.getByTestId("queued-inputs").waitFor();
  assert.equal(requests.length, 1);
  const chosen = [await model.innerText(), await effort.innerText()];
  await page.getByTestId("approval-accept").click();
  await page.getByTestId("queued-inputs").waitFor({ state: "detached", timeout: 15_000 });
  await page.waitForFunction(() => document.querySelectorAll('[data-testid="next-turn-settings"] .chip-pending').length === 0);
  // Codex 는 안정 API 의 접속에 설정 알림(`thread/settings/updated`)을 보내지 않는다. 받아들여진 값을 지금 값으로 보인다.
  assert.deepEqual([await model.innerText(), await effort.innerText()], chosen, "the settings of the accepted turn stay in the chips");
  const starts = () => requests.filter(request => request.method === "turn/start");
  assert.equal(starts().length, 1);
  assert.equal(starts()[0].params.model, modelId);
  assert.equal(starts()[0].params.effort, "high");
  assert.equal(starts()[0].params.input[0].text, "설정을 적용할 예약 입력");
  assert.deepEqual(Object.keys(starts()[0].params).sort(), ["effort", "input", "model", "threadId"]);

  await page.getByTestId("composer-input").fill("그다음 턴은 설정 상속");
  await page.getByTestId("composer-send").click();
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "");
  assert.equal(starts().length, 2);
  assert.equal("model" in starts()[1].params || "effort" in starts()[1].params, false);
  const otherModel = await (await openPop(page, "next-turn-model")).locator('[data-value][aria-pressed="false"]').first().getAttribute("data-value");
  await option(models, otherModel).click();
  assert.equal(await pending() > 0, true);
  await models.getByRole("button", { name: "지금 설정으로 되돌리기", exact: true }).click();
  assert.equal(await pending(), 0);
  unavailable = true;
  await models.getByRole("button", { name: "목록 새로 고침", exact: true }).click();
  await models.getByRole("status").filter({ hasText: "목록을 확인하지 못했습니다" }).waitFor();
  assert.equal(await models.locator("[data-value]:enabled").count(), 0);
  // 키보드: Escape 로 닫으면 포커스가 단추로 돌아온다. 읽는 동안 꺼진 새로 고침 단추는 포커스를 잃으므로, 포커스가 창 밖에 있어도 닫힌다.
  assert.equal(await page.evaluate(() => document.activeElement === document.body), true);
  await page.keyboard.press("Escape");
  await models.waitFor({ state: "detached" });
  assert.equal(await page.evaluate(() => document.activeElement?.getAttribute("data-testid")), "next-turn-model");
  assert.equal(starts().length, 2);
  // 설정을 바꿀 수 있을 때만 키를 쓴다. 끊긴 동안에는 글쇠의 원래 동작이 남는다.
  const takesKey = () => page.getByTestId("composer-input").evaluate((input) =>
    !input.dispatchEvent(new KeyboardEvent("keydown", { code: "Comma", key: ",", altKey: true, bubbles: true, cancelable: true })));
  assert.equal(await takesKey(), true);
  await gateway.close();
  await page.getByText("연결이 끊겨 지금은 보낼 수 없습니다").first().waitFor();
  assert.equal(await takesKey(), false);
  console.log("PASS paged supported models/efforts, pending/current separation, unchanged steer, queued start options, inheritance/reset and catalog failure; no model calls");
} finally {
  await closeApp(app);
  await gateway.close();
  rmSync(directory, { recursive: true, force: true, maxRetries: 5 });
}
