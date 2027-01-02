// 화면 시험: 기록이 너무 커서 읽는 순간 접속이 끊기는 대화를 열어도 앱은 다시 붙어서 요약을 보인다. 끊기고 붙기를 되풀이하지 않는다.
// 가짜 Gateway 가 256MB 를 넘는 응답 대신 접속을 끊는다. 턴을 보내지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";
import { openPop } from "./fixtures/composerBar.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-huge-thread-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const listing = ["큰 대화", "작은 대화"].map((id, index) => ({ ...listed, id, name: id, updatedAt: 100 - index, ...(index === 1 && { status: { type: "notLoaded" } }) }));
const turn = (id) => ({ id, status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [
  { type: "userMessage", id: `${id}-u`, content: [{ type: "text", text: `${id} 부탁`, text_elements: [] }] }, { type: "agentMessage", id: `${id}-a`, text: `${id} 답`, phase: "final_answer" }] });
const compacted = { ...turn("압축"), items: [] };
let compacting = false;
let heldResume = null;
/** 큰 대화에 청한 보기이다. */
const asked = [];
let breaks = (view) => view === "notLoaded";
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : listing, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { ...(method === "thread/resume" && heldResume && { replyAfter: heldResume.promise }), result: { thread: { ...listing.find(({ id }) => id === params.threadId), turns: [] } } };
    if (method === "thread/compact/start") { compacting = true; return { result: {} }; }
    if (method === "thread/items/list") return { result: { data: params.turnId === "압축" ? [{ turnId: "압축", item: { type: "contextCompaction", id: "c" } }] : [], nextCursor: null, backwardsCursor: null } };
    if (method !== "thread/turns/list") return undefined;
    if (params.threadId === "큰 대화") {
      asked.push(params.itemsView);
      if (breaks(params.itemsView)) {
        // 요약이 아닌 기록은 둘째 접속으로 읽는다. 그 접속만 끊긴다.
        setTimeout(() => gateway.disconnectClients(params.itemsView === "summary" ? undefined : "experimental"), 500);
        return { result: {}, replyAfter: new Promise(() => {}) };
      }
    }
    return { result: { data: [...(compacting ? [compacted] : []), turn(params.threadId)], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  const connected = page.getByTestId("connection-phase").filter({ hasText: "연결됨" });
  await connected.waitFor({ timeout: 30_000 });
  const open = (name) => page.getByTestId("thread-entry").filter({ hasText: name }).click();
  const notice = page.getByTestId("summary-only");

  await open("큰 대화");
  await page.getByText("큰 대화 답", { exact: true }).waitFor();
  await notice.waitFor();
  await page.waitForTimeout(3_000);
  assert.deepEqual(asked, ["notLoaded", "summary"], "the app does not ask for the same page again");
  assert.equal(await connected.count(), 1);
  console.log("PASS a thread that is too large opens as a summary");

  // 요약에는 턴 중간에 보낸 글이 없다. 전체를 복사했다고 말하지 않는다. 사용자의 클립보드는 쓰지 않는다.
  await page.evaluate(() => { navigator.clipboard.writeText = async (text) => { window.copied = text; }; });
  await page.getByTestId("conversation").click({ button: "right", position: { x: 5, y: 100 } });
  await page.getByTestId("conversation-menu-copy-all").click();
  await page.locator(".toast").filter({ hasText: "턴 중간에 보낸 글은 빠졌습니다" }).waitFor();
  assert.match(await page.evaluate(() => window.copied), /큰 대화 부탁[^]*큰 대화 답/);
  assert.deepEqual(asked, ["notLoaded", "summary"], "copying does not drop the connection again");
  console.log("PASS a summary is not called the whole conversation");

  // 다시 끊겨도 앞에서 읽은 요약은 화면에 남는다.
  // 압축하는 동안 끊겨서 결과를 모르면, 요약과 그 턴의 항목으로 확인하고 입력을 푼다.
  await openPop(page, "thread-compaction");
  await page.getByTestId("compact-start").click();
  await page.locator('[data-testid="compact-status"][data-phase="running"]').waitFor();
  gateway.disconnectClients();
  await page.locator('[data-testid="compact-status"][data-phase="unknown"]').waitFor();
  await connected.waitFor();
  await notice.waitFor();
  asked.length = 0;
  await page.getByTestId("compact-refresh").click();
  await page.locator('[data-testid="compact-status"][data-phase="completed"]').waitFor();
  assert.deepEqual([...new Set(asked.splice(0))], ["summary"]);
  asked.push("notLoaded", "summary");
  compacting = false;
  console.log("PASS the result of a compaction is found without the whole thread");

  await notice.getByRole("button", { name: "모두 읽기" }).click();
  await notice.getByRole("button", { name: "읽는 중…" }).waitFor();
  await page.waitForFunction(() => document.querySelector("[data-testid=summary-only] button:not(:disabled)"));
  assert.equal(await page.getByText("큰 대화 답", { exact: true }).count(), 1);
  const until = Date.now() + 15_000;
  while (asked.length < 4 && Date.now() < until) await page.waitForTimeout(100);
  assert.deepEqual(asked.splice(0), ["notLoaded", "summary", "notLoaded", "summary"]);
  await connected.waitFor();
  breaks = () => false;
  await notice.getByRole("button", { name: "모두 읽기" }).click();
  await notice.waitFor({ state: "detached" });
  await page.getByText("큰 대화 답", { exact: true }).waitFor();
  assert.deepEqual(asked.splice(0), ["notLoaded"]);
  console.log("PASS the whole thread can be read again");

  // 요약도 읽지 못하면 멈추고 까닭을 말한다. 접속은 남고 다른 대화는 열린다.
  breaks = () => true;
  await open("작은 대화");
  await page.getByText("작은 대화 답", { exact: true }).waitFor();
  assert.equal(await notice.count(), 0);
  await open("큰 대화");
  await page.getByTestId("thread-open-error").filter({ hasText: "기록이 너무 큰 대화" }).waitFor({ timeout: 40_000 });
  assert.deepEqual(asked, ["notLoaded", "summary", "summary", "summary"]);
  await connected.waitFor();
  await open("작은 대화");
  await page.getByText("작은 대화 답", { exact: true }).waitFor();
  console.log("PASS the app stops after repeated drops and stays usable");

  // 보기만 하던 대화는 압축하기 전에 연결한다. 그동안 버튼이 진행을 보인다.
  heldResume = Promise.withResolvers();
  await openPop(page, "thread-compaction");
  await page.getByTestId("compact-start").click();
  await page.locator('[data-testid="compact-start"]:disabled', { hasText: "대화 연결 중…" }).waitFor();
  assert.equal(compacting, false);
  heldResume.resolve();
  await page.locator('[data-testid="compact-status"][data-phase="running"]').waitFor();
  console.log("PASS a compaction shows that it connects the thread first");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
