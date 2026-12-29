// 화면 시험: 보내거나 예약한 뒤 다른 대화로 가도 글이 간다. 못 보내면 어느 화면에서든 알린다. 모델은 부르지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const fake = await import(new URL("../fake-gateway/fakeGateway.ts", import.meta.url).href);
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-send-leave-"));
const listed = { ...fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0], status: { type: "notLoaded" } };
const thread = (id) => ({ ...listed, id, name: id });
const sent = [];
/** 긴 대화의 연결은 몇 초 걸린다. */
let connected = Promise.resolve();
let refusal = null;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [thread("slow"), thread("other")], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/read") return { result: { thread: { ...thread(params.threadId), turns: [] } } };
    if (method === "thread/resume") return { replyAfter: connected, result: { thread: { ...thread(params.threadId), status: { type: "idle" }, turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: [{ id: `${params.threadId}-turn`, status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000,
      items: [{ type: "agentMessage", id: `${params.threadId}-a`, text: `${params.threadId} 의 답` }] }], nextCursor: null, backwardsCursor: null } };
    if (method === "turn/start") {
      sent.push([params.threadId, params.input[0].text]);
      return refusal ? { error: { code: -32600, message: refusal } } : { result: { turn: { id: `turn-${sent.length}`, status: "inProgress", items: [], error: null } } };
    }
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  const input = page.getByTestId("composer-input");
  const open = async (name) => {
    await page.getByTestId("thread-entry").filter({ hasText: name }).click();
    await page.getByText(`${name} 의 답`).waitFor();
  };
  await page.getByTestId("thread-entry").first().waitFor({ timeout: 30_000 });
  /** 연결이 끝나기 전에 보내고 떠난다. */
  const sendAndLeave = async (text) => {
    let connect;
    connected = new Promise((resolve) => { connect = resolve; });
    await open("slow");
    await input.fill(text);
    await page.getByTestId("composer-send").click();
    await page.waitForTimeout(200);
    const before = sent.length;
    await open("other");
    connect();
    for (let waited = 0; sent.length === before && waited < 5_000; waited += 20) await page.waitForTimeout(20);
    return sent.slice(before);
  };

  assert.deepEqual(await sendAndLeave("Send this"), [["slow", "Send this"]], "the message goes to the conversation where it was written");
  assert.equal(await page.locator(".top-title strong").innerText(), "other");
  assert.equal(await page.locator(".toast").count(), 0);
  await open("slow");
  assert.equal(await input.inputValue(), "", "a sent message leaves the draft");
  console.log("PASS a message goes when the person leaves before the connection");

  const end = (id, status) => gateway.sendAppServerNotification("turn/completed", { threadId: "slow", turn: { id, status, items: [], error: null } });
  const reachesCount = async (count) => {
    for (let waited = 0; sent.length < count && waited < 5_000; waited += 20) await page.waitForTimeout(20);
    await page.waitForTimeout(200);
    return sent.slice(1).map(([threadId, text]) => `${threadId}: ${text}`);
  };
  end("turn-1", "completed");
  await input.fill("Work");
  await page.getByTestId("composer-send").click();
  await reachesCount(2);
  gateway.sendAppServerNotification("turn/started", { threadId: "slow", turn: { id: "turn-2", status: "inProgress", items: [], error: null, startedAt: 3 } });
  for (const text of ["Then this", "And this", "Not this"]) {
    await input.fill(text);
    await page.getByTestId("composer-queue").click();
  }
  await page.getByText("다음 턴 예약 3").waitFor();
  await open("other");
  end("turn-2", "completed");
  assert.deepEqual(await reachesCount(3), ["slow: Work", "slow: Then this"], "a reservation goes when its turn ends, one at a time");
  end("turn-3", "completed");
  assert.deepEqual(await reachesCount(4), ["slow: Work", "slow: Then this", "slow: And this"]);
  assert.equal(await page.locator(".top-title strong").innerText(), "other");
  assert.equal(await page.locator(".toast").count(), 0);
  end("turn-4", "failed");
  await page.locator(".toast").filter({ hasText: "'slow' 대화의 예약이 기다립니다. 턴이 중단되거나 실패해" }).waitFor();
  assert.equal(sent.length, 4, "nothing goes after a failed turn");
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "queue-and-leave.png") });
  await open("slow");
  await page.getByTestId("queued-inputs").filter({ hasText: "Not this" }).getByRole("button", { name: "삭제", exact: true }).click();
  await page.getByTestId("queued-inputs").waitFor({ state: "detached" });
  console.log("PASS reservations go on while the person reads another conversation, and a stop is told");

  gateway.sendAppServerNotification("thread/status/changed", { threadId: "slow", status: { type: "notLoaded" } });
  await open("other");
  refusal = "Synthetic refusal";
  await sendAndLeave("Keep this");
  await page.locator(".toast").filter({ hasText: "'slow' 대화의 요청이 실패했습니다. Synthetic refusal" }).waitFor();
  assert.equal(await page.locator(".top-title strong").innerText(), "other");
  await open("slow");
  assert.equal(await input.inputValue(), "Keep this");
  console.log("PASS a failure is told after the person left, and the text stays");
} finally {
  await app?.close();
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
