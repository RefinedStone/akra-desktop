// A real Electron composer with synthetic Gateway responses only. No external model is called.
import assert from "node:assert/strict";
import { commitComposition } from "./fixtures/imeCommit.mjs";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint, loadReplayTable } from "../fake-gateway/fakeGateway.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-next-prompt-"));
const listed = loadReplayTable(APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const sourceThread = { ...listed, id: "prediction-fixture", name: null, preview: "", turns: [], status: { type: "idle" } };
const historyThread = { ...listed, name: "Historical completion fixture", turns: [], status: { type: "idle" } };
function completedTurn(id, user, assistant) {
  return {
    id, status: "completed", error: null, itemsView: "full",
    items: [
      { type: "userMessage", id: id + "-user", clientId: null, content: [{ type: "text", text: user, text_elements: [] }] },
      { type: "agentMessage", id: id + "-assistant", text: assistant, phase: "final_answer", moderation: null, memoryCitation: null, delivery: null, questions: null },
    ],
  };
}
const historicalTurn = completedTurn("historical-turn", "Historical request", "Historical answer");
const contextToken = "a".repeat(32);
const turns = [], generated = [], checked = [];
let held, heldUsage;
const gateway = await startFakeGateway(uniqueTestEndpoint(), [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "akra/gateway/info") return { result: {
      gatewayVersion: "fixture", codexVersion: "codex-cli 0.171.0", startedAt: "", upstreamRestarts: 0,
      hosts: [{id:"local"}], conversationAuxiliary: { title: false, nextPrompt: true, backend: "codex", checkTaskEvidence: true },
    } };
    if (method === "thread/list") return { result: { data: [historyThread], nextCursor: null } };
    if (params?.threadId === historyThread.id) {
      if (method === "thread/resume") return { result: { thread: historyThread } };
      if (method === "thread/turns/list") return { result: { data: [historicalTurn], nextCursor: null, backwardsCursor: null } };
    }
    if (method === "thread/start") return {result:{thread:sourceThread}};
    if (method === "turn/start") {
      const turn = {id:"turn-" + (turns.length + 1), status:"inProgress", error:null, items:[], user:params.input[0].text};
      turns.push(turn);
      return {result:{turn}};
    }
    if (method === "turn/steer") throw new Error("a prediction must not send a steer");
    if (method === "akra/auxiliary/usage") {
      const unknown = { knownTotal:null, knownCalls:0 };
      const empty = { requests:0, providerEntries:0, settledProviderEntries:0, outcomes:{},
        inputTokens:unknown, outputTokens:unknown, cachedTokens:unknown, latencyMs:{p50:null,p95:null} };
      const result = {schemaVersion:1,scope:"gatewayProcess",title:empty,nextPrompt:{
        requests:6,providerEntries:3,settledProviderEntries:2,outcomes:{candidate:1,refused:1,busy:1,budgetExhausted:1},
        inputTokens:{knownTotal:40,knownCalls:2,partialCalls:1},outputTokens:{knownTotal:0,knownCalls:1},
        cachedTokens:unknown,latencyMs:{p50:14,p95:28}
      }};
      return heldUsage ? {result,replyAfter:heldUsage.promise} : {result};
    }
    if (method === "akra/auxiliary/generate") {
      generated.push(params);
      const result = {status:"completed", candidate:"회귀 테스트도 작성해 줘",
        ...(params.turnId === "turn-1" ? {contextToken} : {})};
      return held ? {result, replyAfter:held.promise} : {result};
    }
    if (method === "akra/auxiliary/checkContext") {
      checked.push(params);
      return {result:true};
    }
  },
});
const env = {...process.env, AKRA_GATEWAY_ENDPOINT:gateway.endpoint, AKRA_DESKTOP_HIDDEN:"1", AKRA_DESKTOP_USER_DATA:userData};
delete env.ELECTRON_RUN_AS_NODE;
let app;
try {
  app = await electron.launch({executablePath:process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
    args:[desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env});
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({hasText:"연결됨"}).waitFor({timeout:30_000});
  await page.getByTestId("new-thread").first().click();
  const input = page.getByTestId("composer-input");
  const waitFor = async condition => {
    const deadline = Date.now()+10_000;
    while (!condition()) {
      if (Date.now()>deadline) throw new Error("fixture condition timeout");
      await new Promise(resolve=>setTimeout(resolve,25));
    }
  };
  const markStarted = async (number) => {
    await waitFor(() => turns.length === number);
    const { id } = turns.at(-1);
    gateway.sendAppServerNotification("turn/started", { threadId: sourceThread.id, turn: { id, status: "inProgress", error: null, items: [] } });
    await page.getByTestId("composer-interrupt").waitFor();
    return id;
  };
  const start = async (text, number) => {
    await input.fill(text);
    await page.getByTestId("composer-send").click();
    await page.getByTestId("conversation").waitFor();
    await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "");
    return markStarted(number);
  };
  const complete = (turn) => gateway.sendAppServerNotification("turn/completed", { threadId: sourceThread.id, turn });
  const send = async (text, number) => {
    const id = await start(text, number);
    assert.equal(generated.length, number - 1, "an active turn does not request a suggestion");
    const turn = completedTurn(id, text, "수정 완료");
    complete(turn);
    await waitFor(() => generated.length === number);
    assert.deepEqual(generated.at(-1), { kind: "nextPrompt", threadId: sourceThread.id, turnId: id,
      user: text, assistant: "수정 완료", checkTaskEvidence: true });
    return turn;
  };
  const firstTurn = await send("Kafka 수정", 1);
  await page.getByTestId("next-prompt-accept").waitFor({timeout:10_000});
  assert.equal(await input.inputValue(),"");
  await input.press("Enter");
  assert.equal(await input.inputValue(),"");
  assert.equal(turns.length,1,"Enter on empty draft does not accept or send");
  await input.press("Shift+Tab");
  assert.equal(await input.inputValue(),"");
  assert.equal(checked.length,0);
  await input.focus();
  await input.press("Tab");
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "회귀 테스트도 작성해 줘");
  assert.deepEqual(checked,[{contextToken}]);
  assert.equal(turns.length,1,"Tab only changes the draft");
  assert.equal(await page.getByTestId("next-prompt-accept").count(),0);
  console.log("PASS Tab verifies task evidence before draft-only acceptance");
  complete(firstTurn);
  await page.waitForTimeout(200);
  assert.equal(generated.length, 1, "repeated completion does not generate twice");
  assert.equal(await page.getByTestId("next-prompt-accept").count(), 0);
  console.log("PASS duplicate live completion makes no new prediction");
  held = Promise.withResolvers();
  await send("다음 오류 수정",2);
  await input.fill("새 초안");
  await input.fill("");
  held.resolve();
  held=undefined;
  await page.waitForTimeout(200);
  assert.equal(await input.inputValue(),"");
  assert.equal(await page.getByTestId("next-prompt-accept").count(),0);
  assert.equal(turns.length,2);
  console.log("PASS typed-and-erased revision invalidates late suggestion");

  await input.fill("가");
  for (const key of ["Enter", "Tab"]) {
    const result = await commitComposition(input, key);
    assert.deepEqual(result, { composingDown: true, trailingDown: false }, `${key} should commit only the IME input`);
    assert.equal(await input.inputValue(), "가");
    assert.equal(turns.length, 2);
  }
  console.log("PASS IME commit preserves the draft and suppresses the trailing Enter or Tab");
  const kept = { composingDown: true, trailingDown: true };
  assert.deepEqual(await commitComposition(input, "Enter", { shiftKey: true }), kept, "Shift+Enter keeps its new line");

  // 보내는 키를 Ctrl(⌘)+Enter 로 바꾸면 Enter 는 줄을 바꾼다. 조합을 끝낸 Enter 도 그렇다.
  await page.getByTestId("settings-open").click();
  await page.getByTestId("settings-send-key").getByRole("button").last().click();
  await page.getByTestId("settings-row-send-key").getByText("Enter 는 줄을 바꿉니다.").waitFor();
  await page.keyboard.press("Escape");
  await page.locator("dialog.settings-modal[open]").waitFor({ state: "detached" });
  await input.fill("Active");
  await input.press("End");
  await input.press("Enter");
  assert.equal(await input.inputValue(), "Active\n");
  assert.deepEqual(await commitComposition(input), kept, "Enter keeps its new line");
  assert.equal(turns.length, 2);
  await input.press("ControlOrMeta+Enter");
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "");
  const active = await markStarted(3);
  await input.fill("Reserved follow-up");
  await input.press("ControlOrMeta+Shift+Enter");
  await page.getByTestId("queued-inputs").getByText("Reserved follow-up", { exact: true }).waitFor();
  console.log("PASS the other send key sends, reserves, and leaves Enter to new lines");
  complete(completedTurn(active, "Active", "Active answer"));
  const reserved = await markStarted(4);
  assert.equal(turns.at(-1).user, "Reserved follow-up");
  complete(completedTurn(reserved, "Reserved follow-up", "Reserved answer"));
  await page.getByText("Reserved answer", { exact: true }).waitFor();
  assert.equal(generated.length, 2, "a reserved follow-up suppresses predictions for both turns");
  assert.equal(await page.getByTestId("next-prompt-accept").count(), 0);
  console.log("PASS queued follow-up runs without prediction");

  await page.getByTestId("thread-entry").filter({ hasText: historyThread.name }).click();
  await page.getByText("Historical answer", { exact: true }).waitFor();
  assert.equal(turns.length, 4, "loading history does not start a turn");
  assert.equal(generated.length, 2, "loading a finished turn does not request a prediction");
  assert.equal(await page.getByTestId("next-prompt-accept").count(), 0);
  console.log("PASS loading a completed turn from history makes no prediction");

  await app.evaluate(({Menu})=>Menu.getApplicationMenu()?.getMenuItemById("open-settings")?.click());
  await page.getByTestId("settings-search").fill("다음 입력 예측");
  await page.getByTestId("settings-row-next-prompt").getByText("Codex 인증 경로 설정됨 (실험적)", {exact:true}).waitFor();
  await page.getByTestId("settings-search").fill("AI 대화 제목");
  await page.getByTestId("settings-row-auto-title").getByText("미지원 / 설정 안 됨", {exact:true}).waitFor();
  console.log("PASS configured Codex next-only route keeps title disabled");
  await page.getByTestId("settings-search").fill("보조 AI 사용량");
  const usage = page.getByTestId("settings-row-auxiliary-usage");
  await usage.getByRole("button",{name:"사용량 조회"}).click();
  await usage.getByText("Gateway 시작 이후 관측값 · 실제 청구액 아님",{exact:true}).waitFor();
  const next = usage.getByTestId("auxiliary-usage-다음 입력");
  assert.match(await next.innerText(), /요청 6건/);
  assert.match(await next.innerText(), /종료 2건/);
  assert.match(await next.innerText(), /생략 2/);
  assert.match(await next.innerText(), /사용 중 1/);
  assert.match(await next.innerText(), /예산 초과 1/);
  assert.match(await next.innerText(), /거절 1/);
  assert.match(await next.innerText(), /진입 전 대기 1 · 추론 진행 중 1/);
  assert.match(await next.innerText(), /입력 최소 40 \(2\/2건 확인 · 부분 관측 1건\)/);
  assert.match(await next.innerText(), /출력 0 \(1\/2건 확인\)/);
  assert.match(await next.innerText(), /캐시 입력\(입력에 포함\) 미확인/);
  assert.match(await next.innerText(), /14 \/ 28 ms/);
  assert.equal(turns.length,4);
  assert.equal(generated.length,2);
  console.log("PASS read-only settings usage distinguishes observed zero from unknown, no extra inference");

  heldUsage = Promise.withResolvers();
  await usage.getByRole("button",{name:"사용량 조회"}).click();
  await usage.getByText("조회 불가 (0원으로 간주하지 않음)",{exact:true}).waitFor({timeout:10_000});
  const stale = heldUsage;
  heldUsage = Promise.withResolvers();
  await usage.getByRole("button",{name:"사용량 조회"}).click();
  stale.resolve();
  await page.waitForTimeout(200);
  assert.equal(await next.count(),0);
  await usage.getByText("조회 중…",{exact:true}).waitFor();
  // Search unmounts the control and cancels its pending read.
  await page.getByTestId("settings-search").fill("다음 입력 예측");
  const unmounted = heldUsage;
  heldUsage = undefined;
  await page.getByTestId("settings-search").fill("보조 AI 사용량");
  unmounted.resolve();
  await page.waitForTimeout(100);
  assert.equal(await next.count(),0);
  await usage.getByRole("button",{name:"사용량 조회"}).click();
  await usage.getByText("Gateway 시작 이후 관측값 · 실제 청구액 아님",{exact:true}).waitFor();
  assert.match(await next.innerText(),/요청 6건/);
  assert.equal(turns.length,4);
  assert.equal(generated.length,2);
  console.log("PASS timeout, late reply and unmount cleanup allow retry without model calls");
} finally {
  held?.resolve();
  heldUsage?.resolve();
  if(app) await app.close();
  await gateway.close();
  await rm(userData,{recursive:true,force:true,maxRetries:5});
}
