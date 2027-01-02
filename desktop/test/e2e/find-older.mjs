// 화면 시험: 대화 안 찾기는 읽은 턴에 없는 글을 "없음"이라고 하지 않고, 이전 턴을 읽으며 찾는다. 턴을 보내지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { writeFileSync } from "node:fs";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-find-older-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
// 최신순 40턴이다. 한 페이지는 10턴이다. "rollback"은 3번과 17번 턴에만 있다.
const turns = Array.from({ length: 40 }, (_, index) => 40 - index).map((number) => ({
  id: `turn-${number}`, status: "completed", error: null, startedAt: null, completedAt: null, durationMs: null,
  items: [{ type: "agentMessage", id: `a-${number}`, phase: null,
    text: `${"앞의 글\n\n".repeat(25)}${number === 3 || number === 17 ? `rollback plan ${number}` : `answer ${number}`}` }],
}));
const reads = [];
let fail = false;
let held;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [listed, { ...listed, id: "other", name: "다른 대화" }], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, id: params.threadId, turns: [] } } };
    if (method !== "thread/turns/list") return undefined;
    if (params.threadId === "other") return { result: { data: [{ ...turns[0], id: "other-turn", items: [{ type: "agentMessage", id: "o", phase: null, text: "other answer" }] }], nextCursor: null, backwardsCursor: null } };
    const from = Number(params.cursor ?? 0);
    reads.push(from);
    if (fail) return { error: { code: -32000, message: "읽기 실패" } };
    return { replyAfter: held?.promise, result: { data: turns.slice(from, from + 10), nextCursor: from + 10 < turns.length ? String(from + 10) : null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByText("answer 40", { exact: true }).waitFor();
  const input = page.getByTestId("find-input"), count = page.getByTestId("find-count"), older = page.getByTestId("find-older");
  const seen = (text) => page.waitForFunction((wanted) => {
    const [range] = CSS.highlights.get("akra-find-current") ?? [];
    if (!range?.startContainer.textContent.includes(wanted)) return false;
    const view = document.querySelector("[data-testid=conversation]").getBoundingClientRect(), box = range.getBoundingClientRect();
    return box.height > 0 && box.top >= view.top && box.bottom <= view.bottom;
  }, text);

  await page.getByTestId("conversation").focus();
  await page.keyboard.press("ControlOrMeta+f");
  await input.fill("rollback");
  await count.filter({ hasText: "최근 10턴에 없음" }).waitFor();
  assert.deepEqual(reads, [0], "typing alone reads nothing");
  if (process.env.SHOT) for (let shot = 0; shot < 3; shot += 1) {
    await page.waitForTimeout(150);
    writeFileSync(process.env.SHOT, Buffer.from(await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64")), "base64"));
  }
  await input.press("Enter");
  await count.filter({ hasText: "턴 1/1" }).waitFor();
  await seen("rollback plan 17");
  assert.deepEqual(reads, [0, 10, 20], "it stops at the page with the match");
  console.log("PASS Enter reads older turns until the text is found");

  fail = true;
  await older.click();
  await older.filter({ hasText: "다시 시도" }).waitFor();
  assert.equal(await input.evaluate((element) => element === document.activeElement), true);
  fail = false;
  await older.click();
  await count.filter({ hasText: "턴 1/2" }).waitFor();
  await seen("rollback plan 3");
  assert.deepEqual(reads, [0, 10, 20, 30, 30, 30], "a refused read is asked once more for whole turns, and the repeat reads once");
  assert.equal(await older.count(), 0, "nothing older is left");
  await input.fill("no such text");
  await count.filter({ hasText: /^없음$/ }).waitFor();
  console.log("PASS a failed read can be repeated, and 없음 is said only when every turn was read");

  // 첫 이전 쪽의 답을 붙잡아 두고 찾기를 시작한다.
  const searchHeld = async (text) => {
    await page.reload();
    await page.getByTestId("thread-entry").first().click();
    await page.getByText("answer 40", { exact: true }).waitFor();
    reads.length = 0;
    held = Promise.withResolvers();
    await page.getByTestId("conversation").focus();
    await page.keyboard.press("ControlOrMeta+f");
    await input.fill(text);
    await input.press("Enter");
    await older.filter({ hasText: "찾는 중" }).waitFor();
  };

  // 읽는 동안 온 새 답에 같은 글이 있어도 이전 턴을 계속 찾는다.
  await searchHeld("rollback");
  gateway.sendAppServerNotification("turn/started", { threadId: listed.id, turn: { id: "live", status: "inProgress", items: [], error: null, startedAt: null, completedAt: null, durationMs: null } });
  gateway.sendAppServerNotification("item/completed", { threadId: listed.id, turnId: "live", item: { type: "agentMessage", id: "live-answer", phase: null, text: "rollback now" } });
  await count.filter({ hasText: "턴 1/1" }).waitFor();
  held.resolve();
  await count.filter({ hasText: "턴 1/2" }).waitFor();
  await seen("rollback plan 17");
  assert.deepEqual(reads, [10, 20]);
  console.log("PASS a new answer is not taken for an older match");

  // 찾는 중에 화면을 떠나면 읽던 한 쪽에서 멈춘다.
  await searchHeld("no such text");
  await page.getByTestId("fleet-open").click();
  await page.getByTestId("conversation").waitFor({ state: "detached" });
  held.resolve();
  await page.waitForTimeout(1_000);
  assert.deepEqual(reads, [10], "leaving the conversation stops the search");
  console.log("PASS leaving the conversation stops the search");

  // 대화 전체 복사는 읽지 않은 이전 턴까지 읽는다. 다 읽지 못하면 일부만 복사하지 않는다. 사용자의 클립보드는 쓰지 않는다.
  held = undefined;
  await page.reload();
  await page.getByTestId("thread-entry").first().click();
  await page.getByText("answer 40", { exact: true }).waitFor();
  await page.evaluate(() => {
    window.copies = [];
    window.refuse = true;
    navigator.clipboard.writeText = async (text) => { if (window.refuse) throw new DOMException("Document is not focused.", "NotAllowedError"); window.copies.push(text); };
  });
  const copyAll = async () => {
    await page.getByTestId("conversation").click({ button: "right", position: { x: 5, y: 200 } });
    await page.getByTestId("conversation-menu-copy-all").click();
  };
  const notice = (text) => page.locator(".toast").filter({ hasText: text });
  fail = true;
  await copyAll();
  await notice("대화를 끝까지 읽지 못해서 복사하지 않았습니다").waitFor();
  fail = false;
  held = Promise.withResolvers();
  await copyAll();
  await notice("이전 턴을 읽는 중입니다").waitFor();
  held.resolve();
  await notice("복사하지 못했습니다").getByTestId("toast-action").waitFor();
  assert.equal(await notice("이전 턴을 읽는 중입니다").count(), 0);
  await page.evaluate(() => { window.refuse = false; });
  await notice("복사하지 못했습니다").getByTestId("toast-action").click();
  await notice("질문과 답을 복사했습니다 (턴 40개)").waitFor();
  const [copied, ...more] = await page.evaluate(() => window.copies);
  assert.equal(more.length, 0);
  assert.deepEqual([...copied.matchAll(/^(?:answer|rollback plan) (\d+)$/gm)].map(([, number]) => Number(number)), Array.from({ length: 40 }, (_, index) => index + 1), "every turn, the first one first");
  console.log("PASS the whole conversation is copied, also the turns that were not read yet");

  // 읽는 동안 다른 대화로 옮기면 그 대화를 대신 복사하지 않는다.
  await page.reload();
  await page.getByTestId("thread-entry").filter({ hasNotText: "다른 대화" }).click();
  await page.getByText("answer 40", { exact: true }).waitFor();
  await page.evaluate(() => { window.copies = []; navigator.clipboard.writeText = async (text) => { window.copies.push(text); }; });
  held = Promise.withResolvers();
  await copyAll();
  await notice("이전 턴을 읽는 중입니다").waitFor();
  await page.getByTestId("thread-entry").filter({ hasText: "다른 대화" }).click();
  await page.getByText("other answer", { exact: true }).waitFor();
  held.resolve();
  await notice("대화를 끝까지 읽지 못해서 복사하지 않았습니다").waitFor();
  assert.deepEqual(await page.evaluate(() => window.copies), []);
  console.log("PASS another conversation is never copied instead");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
