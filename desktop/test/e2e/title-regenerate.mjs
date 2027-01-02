// Synthetic Gateway only. The title path stays active while next-prompt prediction is disabled.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint, loadReplayTable } from "../fake-gateway/fakeGateway.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-title-regenerate-"));
const listed = loadReplayTable(APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const sourceThread = { ...listed, id: "title-fixture", name: null, preview: "", turns: [], status: { type: "idle" } };
const historyThread = { ...listed, name: "Listed fixture", turns: [], status: { type: "idle" } };
/** 제목을 다시 만들 대화보다 새로운 대화이다. 다섯 개가 넘으면 그 대화는 열려 있을 때만 목록에 보인다. */
const newerThreads = Array.from({ length: 20 }, (_, index) => ({ ...historyThread, id: "newer-" + index, name: "새 대화 " + index, updatedAt: Math.floor(Date.now() / 1000) + 3_600 + index }));
let heldTitle = null;
const turns = [], generated = [], renamed = [];
const gateway = await startFakeGateway(uniqueTestEndpoint(), [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "akra/gateway/info") return { result: {
      gatewayVersion: "fixture", codexVersion: "codex-cli 0.171.0", startedAt: "", upstreamRestarts: 0,
      hosts: [{ id: "local" }], conversationAuxiliary: { title: true, nextPrompt: false, backend: "codex" },
    } };
    // One listed thread gives the sidebar its working folder, so "new thread" is available.
    if (method === "thread/list") return { result: { data: params.archived ? [] : [historyThread, ...newerThreads], nextCursor: null } };
    if (method === "thread/resume" && params.threadId.startsWith("newer-")) return { result: { thread: newerThreads.find(({ id }) => id === params.threadId) } };
    if (method === "thread/start") return { result: { thread: sourceThread } };
    if (method === "turn/start") {
      const turn = { id: "turn-" + (turns.length + 1), status: "inProgress", error: null, items: [] };
      turns.push(turn);
      return { result: { turn } };
    }
    if (method === "thread/name/set") {
      renamed.push(params.name);
      return { result: {} };
    }
    if (method === "akra/auxiliary/generate") {
      generated.push(params);
      return { ...(heldTitle ? { replyAfter: heldTitle.promise } : {}), result: { status: "completed", candidate: params.assistant ? "Kafka 중복 처리 멱등 키 적용" : "Kafka 중복 처리" } };
    }
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
let app;
try {
  app = await electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
    args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("new-thread").first().click();
  const text = "Kafka 가 같은 메시지를 두 번 처리해. 고쳐 줘";
  await page.getByTestId("composer-input").fill(text);
  await page.getByTestId("composer-send").click();
  const entry = page.getByTestId("thread-entry").filter({ hasText: /^.*Kafka/ });
  await entry.waitFor({ timeout: 10_000 });
  assert.deepEqual(generated.map(request => request.assistant ?? null), [null], "only the first title runs on send");

  const menuItem = async () => {
    await entry.click({ button: "right" });
    const item = page.getByTestId("thread-menu-suggest-title");
    await item.waitFor();
    return item;
  };
  assert.equal(await (await menuItem()).isDisabled(), true, "no completed turn yet");
  await page.keyboard.press("Escape");

  gateway.sendAppServerNotification("turn/started", { threadId: sourceThread.id, turn: { ...turns[0], items: [] } });
  gateway.sendAppServerNotification("turn/completed", { threadId: sourceThread.id, turn: {
    id: turns[0].id, status: "completed", error: null, itemsView: "full", items: [
      { type: "userMessage", id: "u1", clientId: null, content: [{ type: "text", text, text_elements: [] }] },
      { type: "agentMessage", id: "a1", text: "멱등 키로 고쳤습니다.", phase: "final_answer", moderation: null, memoryCitation: null, delivery: null, questions: null },
    ] } });
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-interrupt"]') === null, null, { timeout: 10_000 });
  await page.getByText("멱등 키로 고쳤습니다.", { exact: true }).waitFor();

  heldTitle = Promise.withResolvers();
  await (await menuItem()).click();
  // 기다리는 동안 다른 대화를 열면 이 대화는 포인터가 떠날 때 짧은 목록에서 빠진다. 후보가 오면 그 줄이 돌아온다.
  await page.getByTestId("thread-entry").filter({ hasText: "새 대화 19" }).click();
  await page.mouse.move(900, 400);
  await entry.waitFor({ state: "detached", timeout: 10_000 });
  const input = page.getByTestId("thread-rename-input");
  heldTitle.resolve();
  await input.waitFor({ timeout: 10_000 });
  assert.deepEqual(generated.at(-1), { kind: "title", threadId: sourceThread.id, turnId: turns[0].id, user: text, assistant: "멱등 키로 고쳤습니다." });
  assert.equal(await input.inputValue(), "Kafka 중복 처리 멱등 키 적용", "the suggestion is only the starting text");
  assert.deepEqual(renamed, [], "nothing is saved before the person confirms");
  await input.fill("Kafka 멱등 처리");
  await input.press("Enter");
  await page.waitForFunction(() => !document.querySelector('[data-testid="thread-rename-input"]'));
  const deadline = Date.now() + 5_000;
  while (renamed.length === 0 && Date.now() < deadline) await new Promise(resolve => setTimeout(resolve, 25));
  assert.deepEqual(renamed, ["Kafka 멱등 처리"], "the person's edited name is saved");
  await page.getByTestId("threads-show-all").click();
  assert.equal(await (await menuItem()).isDisabled(), true, "once per completed turn");
  await page.keyboard.press("Escape");
  assert.deepEqual(generated.map(request => request.kind), ["title", "title"], "only the initial and requested title can generate after the live turn");
  assert.equal(await page.getByTestId("next-prompt-accept").count(), 0);
  console.log("PASS a completed live turn with prediction disabled makes no next-prompt request");
  console.log("PASS AI title regeneration from the completed turn: disabled before completion, editable suggestion, saved only on confirm, once per turn");
} finally {
  if (app) await app.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
