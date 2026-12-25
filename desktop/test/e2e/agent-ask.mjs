// #3171 (plan 36 §5.7): the model's ui_ask is drawn from the conversation history as its own card, outside the
// approval prompt and not as an alertdialog. Submitting sends exactly one turn/start whose text is the
// {"akra_answer":{"ask_id",...}} message. After the thread is reopened, the answer in the history closes the card.
// Fake Gateway, hidden window, no model turn.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import * as fake from "../fake-gateway/fakeGateway.ts";
import { isolatedGitEnvironment } from "./fixtures/isolatedGit.ts";

const root = await mkdtemp(join(tmpdir(), "akra-agent-ask-"));
const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const cwd = "/work/example-app";
const threadA = "01a1abfb-8f0a-7581-a8e4-c2953347f470", threadB = "01a1abfb-8f0a-7581-a8e4-c2953347f471";
const askId = "0f8e2a4c-1111-4222-8333-944455556666";
const schema = { type: "object", properties: {
  target: { type: "string", title: "대상", enum: ["dev", "main"] },
  confirm: { type: "boolean", title: "확인" },
  note: { type: "string", title: "메모", maxLength: 40 },
}, required: ["target"] };
const askItem = {
  type: "mcpToolCall", id: "ask-call", server: "akra_desktop", environmentId: null, tool: "ui_ask", status: "completed",
  arguments: { message: "어느 브랜치에 올릴까요?", schema }, appContext: null, mcpAppUi: null, pluginId: null, readOnlyHint: null,
  result: { content: [{ type: "text", text: JSON.stringify({ status: "done", result: `ask_id=${askId}. The user answers later.` }) }], structuredContent: null, _meta: null },
  error: null, durationMs: 3,
};
const uncertainAskId = "1f8e2a4c-1111-4222-8333-944455556666";
const uncertainAsk = { ...askItem, id: "ask-uncertain-call",
  result: { ...askItem.result, content: [{ type: "text", text: JSON.stringify({ status: "done", result: 'ask_id=' + uncertainAskId + '. The user answers later.' }) }] },
};
const turn = (id, items) => ({ id, status: "completed", itemsView: "full", startedAt: 1, completedAt: 2, durationMs: 1, error: null, items });
const user = (id, text) => ({ type: "userMessage", id, clientId: null, content: [{ type: "text", text, text_elements: [] }] });

try {
  const recordings = [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING];
  const resumeA = structuredClone(fake.loadReplayTable(recordings[1]).get("thread/resume").result);
  resumeA.thread.turns = [turn("ask-turn", [user("ask-user", "배포해 줘"), askItem, uncertainAsk])];
  const resumeB = JSON.parse(JSON.stringify(resumeA).replaceAll(threadA, threadB));
  resumeB.thread.turns = [];
  const starts = [];
  const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), recordings, {
    readThread: (params) => structuredClone(params.threadId === threadB ? resumeB : resumeA),
    appServer(method, params) {
      if (method === "thread/list") return { result: { data: [
        { id: threadA, name: "Ask A", preview: "Ask A", cwd, updatedAt: 1762350899 },
        { id: threadB, name: "Ask B", preview: "Ask B", cwd, updatedAt: 1762350898 },
      ], nextCursor: null, backwardsCursor: null } };
      if (method === "akra/context/manifest") return { result: { manifest: { id: "a".repeat(64), entries: [] }, changed: false, unverifiedCount: 0 } };
      if (method !== "turn/start" && method !== "turn/steer") return undefined;
      starts.push({ method, params });
      // 두 번째 답은 접수 결과가 불명이다. 같은 답을 다시 보내면 안 된다.
      if (starts.length === 2) return { result: {} };
      // 기록이 답을 가진다. 다시 열면 이 답이 카드를 닫는다.
      const text = params.input?.find((input) => input.type === "text")?.text ?? "";
      resumeA.thread.turns.push(turn("answer-turn", [user("answer-user", text)]));
      return { result: { turn: { id: "answer-turn", status: "completed", items: [], error: null } } };
    },
  });
  const env = { ...isolatedGitEnvironment(), AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile") };
  delete env.ELECTRON_RUN_AS_NODE;
  const app = await electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
    args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  try {
    const page = await app.firstWindow();
    await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
    const open = (name) => page.getByTestId("thread-entry").filter({ hasText: name }).click();
    await open("Ask A");
    const card = page.locator('[data-testid="agent-ask"][data-ask-id="' + askId + '"]');
    await card.waitFor({ timeout: 15_000 });
    assert.equal(await card.getAttribute("data-ask-id"), askId);
    assert.equal(await card.getAttribute("role"), "group", "the ask card is not an alertdialog");
    assert.equal(await page.locator('[data-testid="approval"] [data-testid="agent-ask"]').count(), 0, "the ask card is outside the approval prompt");
    // 빈칸이 없는 긴 글이 카드의 열을 넓히지 않는다.
    const overflow = await page.getByTestId("agent-ask").first().evaluate((card) => {
      const message = card.querySelector(".agent-ask-message"), before = message.textContent;
      message.textContent = "가".repeat(200);
      const wide = card.scrollWidth - card.clientWidth;
      message.textContent = before;
      return wide;
    });
    assert.equal(overflow, 0, "a long word stays inside the card");
    assert.equal(await page.locator('[role="alertdialog"]').count(), 0);
    assert.match(await card.innerText(), /에이전트가 물음/);
    assert.match(await card.innerText(), /답은 대화 기록에 남습니다\. 비밀 값을 넣지 마세요/);
    assert.equal(await card.locator('input[type="password"]').count(), 0);

    // 필수 칸을 비우면 보내지 않는다.
    await card.getByTestId("agent-ask-submit").click();
    await card.getByTestId("agent-ask-error").waitFor();
    assert.equal(starts.length, 0);

    await card.getByLabel("대상 *").selectOption({ label: "main" });
    await card.getByLabel("확인").check();
    await card.getByLabel("메모").fill("오늘 배포");
    // 카드가 내려갔다 다시 그려져도(스레드 이동, 가상 스크롤) 쓰던 값이 남는다.
    await open("Ask B");
    await page.waitForFunction(() => !document.querySelector('[data-testid="agent-ask"]'), null, { timeout: 10_000 });
    await open("Ask A");
    await card.waitFor({ timeout: 15_000 });
    assert.equal(await card.getByLabel("메모").inputValue(), "오늘 배포", "the unsent draft survives a remount");
    assert.equal(await card.getByLabel("확인").isChecked(), true);
    const submit = card.getByTestId("agent-ask-submit");
    // Open a second real Electron window. Both renderers share the main-process claim.
    const nextWindow = app.waitForEvent("window");
    await app.evaluate(({ Menu }) => Menu.getApplicationMenu()?.getMenuItemById("new-window")?.click());
    const second = await nextWindow;
    await second.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
    await second.getByTestId("thread-entry").filter({ hasText: "Ask A" }).click();
    const secondCard = second.locator('[data-testid="agent-ask"][data-ask-id="' + askId + '"]');
    await secondCard.waitFor({ timeout: 15_000 });
    const duplicate = await second.evaluate(async ({ threadId, id }) => {
      const token = await window.akra.agentUi.claimReply(threadId, { kind: "ask", id });
      if (!token) throw Error("expected to acquire the first claim");
      return token;
    }, { threadId: threadA, id: askId });
    await submit.click();
    await card.getByTestId("agent-ask-error").filter({ hasText: "다른 창" }).waitFor({ timeout: 10_000 });
    assert.equal(starts.length, 0, "another window's in-flight claim prevents dispatch");
    await second.evaluate(token => window.akra.agentUi.finishReply(token, false), duplicate);
    await second.close();
    await submit.click();
    await card.getByTestId("agent-ask-answered").waitFor({ timeout: 10_000 });
    assert.equal(await card.getByTestId("agent-ask-submit").count(), 0, "the answered card cannot send again");
    assert.equal(starts.length, 1, "one accepted turn/start after the other window releases its unsent claim");
    const sent = starts[0].params.input.find((input) => input.type === "text").text;
    assert.deepEqual(JSON.parse(sent), { akra_answer: { ask_id: askId, values: { target: "main", confirm: true, note: "오늘 배포" } } });

    await open("Ask B");
    await page.waitForFunction(() => !document.querySelector('[data-testid="agent-ask"]'), null, { timeout: 10_000 });
    await open("Ask A");
    await card.waitFor({ timeout: 15_000 });
    assert.equal(await card.getAttribute("data-state"), "answered", "after reopening, the history closes the card");
    assert.equal(await card.getByTestId("agent-ask-submit").count(), 0);
    assert.equal(starts.length, 1);
    const uncertain = page.locator('[data-testid="agent-ask"][data-ask-id="' + uncertainAskId + '"]');
    await uncertain.getByLabel("대상 *").selectOption({ label: "dev" });
    await uncertain.getByTestId("agent-ask-submit").click();
    await uncertain.getByTestId("agent-ask-error").filter({ hasText: "접수를 확인하지 못했습니다" }).waitFor({ timeout: 10_000 });
    assert.equal(await uncertain.getAttribute("data-state"), "open", "unknown is not falsely marked answered");
    await uncertain.getByTestId("agent-ask-submit").click();
    await uncertain.getByTestId("agent-ask-error").filter({ hasText: "다른 창" }).waitFor({ timeout: 10_000 });
    assert.equal(starts.length, 2, "an uncertain dispatch is not replayed");
    console.log("PASS Electron ui_ask: shared window claim, one accepted answer, history restoration and no uncertain replay");
  } finally {
    await app.close();
    await gateway.close();
  }
} finally {
  await rm(root, { recursive: true, force: true });
}
