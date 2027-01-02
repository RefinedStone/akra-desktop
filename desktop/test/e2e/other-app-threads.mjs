// 화면 시험: Codex 앱은 다른 app-server 를 쓰므로 그쪽 대화의 알림은 오지 않는다. Akra 로 돌아오면 목록에 보여야 한다.
// 실제 codex 와 턴은 쓰지 않는다 (가짜 Gateway). userData 는 임시 폴더를 쓴다.
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const fake = await import(new URL("../fake-gateway/fakeGateway.ts", import.meta.url).href);
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-other-app-"));
// 이 접속의 app-server 가 열지 않은 대화는 `notLoaded` 이다.
const listed = { ...fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0], status: { type: "notLoaded" } };
const thread = (id, updatedAt) => ({ ...listed, id, name: id, updatedAt });
let listing = [thread("first", 200), thread("second", 100)];
/** Codex 가 저장한 읽음 기록이다. */
let readStates = { first: { firstUnread: null, revision: "f1" }, second: { firstUnread: { type: "turn", turnId: "s" }, revision: "s1" } };
let live = null;
/** 턴이 돈 때이다: 시작한 때(초)와 걸린 시간(초). */
let ran = [1, 1];
const answered = (id) => ({ id: `${id}-turn`, status: "completed", error: null, startedAt: ran[0], completedAt: ran[0] + ran[1], durationMs: ran[1] * 1_000, items: [{ type: "agentMessage", id: `${id}-answer`, text: `${id} 의 답`, phase: "final_answer" }] });
/** 여기서 읽었다고 Codex 에 적은 것이다. */
const told = [];
/** 서버가 이것이 끝난 뒤에야 읽음 기록을 바꾼다. */
let held;
/** 목록의 답이 이것이 끝난 뒤에 온다. 내용은 물은 때의 것이다. */
let listHeld;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { replyAfter: listHeld?.promise, result: { data: params.archived ? [] : listing, readStates, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...thread(params.threadId, 100), turns: [] }, readState: readStates[params.threadId] ?? null } };
    if (method === "thread/readState/update") {
      told.push(params);
      if (params.expectedRevision !== readStates[params.threadId]?.revision) return { error: { code: -32600, message: "read state changed" } };
      const readState = { firstUnread: params.operation.type === "read" ? null : { type: "manual" }, revision: `${params.expectedRevision}-${params.operation.type}` };
      const store = () => { readStates = { ...readStates, [params.threadId]: readState }; };
      return { result: { readState }, replyAfter: held ? held.promise.then(store) : store() };
    }
    if (method === "thread/turns/list") return { result: { data: [params.threadId === live ? { ...answered(live), status: "interrupted", completedAt: null, durationMs: null, items: [] } : answered(params.threadId)], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  const entries = page.getByTestId("thread-entry");
  await entries.filter({ hasText: "second" }).waitFor({ timeout: 30_000 });
  const unread = (name) => entries.filter({ hasText: name }).getByLabel("읽지 않음");
  const comeBack = () => page.evaluate(() => window.dispatchEvent(new Event("focus")));
  const names = async () => (await entries.allInnerTexts()).map((text) => text.split("\n")[0]);
  assert.deepEqual(await names(), ["first", "second"]);

  // Codex 앱에서 새 대화를 만들고 옛 대화를 이어 갔다.
  listing = [thread("made elsewhere", 400), thread("second", 300), thread("first", 200)];
  await comeBack();
  await entries.filter({ hasText: "made elsewhere" }).waitFor();
  assert.deepEqual(await names(), ["made elsewhere", "second", "first"]);
  console.log("PASS a conversation of the Codex app shows when the person comes back");

  // 어느 앱에서든 읽지 않은 대화를 표시한다. 여기서 읽은 것은 다시 켜도 읽은 것이다.
  await unread("second").waitFor();
  assert.equal(await unread("first").count(), 0);
  await entries.filter({ hasText: "second" }).click();
  await page.getByText("second 의 답").waitFor();
  await unread("second").waitFor({ state: "detached" });
  await page.waitForFunction(() => localStorage.getItem("akra.desktop.readRevisions")?.includes("s1"));
  for (let waited = 0; told.length === 0 && waited < 5_000; waited += 50) await page.waitForTimeout(50);
  assert.deepEqual(told, [{ threadId: "second", operation: { type: "read" }, expectedRevision: "s1" }], "a conversation that the person read here is read in the Codex app too");
  await entries.filter({ hasText: "first" }).click();
  await page.getByText("first 의 답").waitFor();
  const markUnread = async (name) => {
    await entries.filter({ hasText: name }).click({ button: "right" });
    await page.getByTestId("thread-menu-unread").click();
    await unread(name).waitFor();
  };
  // 읽음 기록이 없는 대화의 표시는 이 PC 에만 있다. 있는 대화의 표시는 Codex 앱에도 있고, 그쪽에서 읽으면 여기서도 지운다.
  await markUnread("made elsewhere");
  await markUnread("second");
  for (let waited = 0; told.length < 2 && waited < 5_000; waited += 50) await page.waitForTimeout(50);
  assert.deepEqual(told.splice(1), [{ threadId: "second", operation: { type: "unread" }, expectedRevision: "s1-read" }], "a mark that the person made here is in the Codex app too");
  await page.waitForTimeout(300);
  readStates = { ...readStates, second: { firstUnread: null, revision: "s1-again" } };
  await comeBack();
  await unread("second").waitFor({ state: "detached" });
  console.log("PASS a mark that the person made here is the mark of the Codex app");

  // 표시를 적기 전에 물은 목록이 늦게 온다.
  listHeld = Promise.withResolvers();
  await comeBack();
  await page.waitForTimeout(300);
  const before = told.length;
  await markUnread("second");
  for (let waited = 0; told.length === before && waited < 5_000; waited += 50) await page.waitForTimeout(50);
  await page.waitForTimeout(300);
  listHeld.resolve();
  listHeld = undefined;
  await page.waitForTimeout(500);
  assert.equal(await unread("second").count(), 1, "a list that was asked before the mark does not clear it");
  readStates = { ...readStates, second: { firstUnread: null, revision: "s1-more" } };
  await comeBack();
  await unread("second").waitFor({ state: "detached" });

  // 표시를 적는 답이 오기 전에 그 대화를 열어 보았다. 나중에 한 일이 남는다.
  held = Promise.withResolvers();
  await markUnread("second");
  await entries.filter({ hasText: "second" }).click();
  await page.getByText("second 의 답").waitFor();
  await page.waitForTimeout(500);
  await entries.filter({ hasText: "first" }).click();
  await page.getByText("first 의 답").waitFor();
  held.resolve();
  await page.waitForTimeout(300);
  for (let waited = 0; readStates.second.firstUnread !== null && waited < 5_000; waited += 50) await page.waitForTimeout(50);
  assert.deepEqual(told.slice(-2).map(({ operation }) => operation.type), ["unread", "read"], "opening a conversation after the mark is what stays");
  assert.equal(await unread("second").count(), 0, "a late answer does not bring back a mark that the person cleared");
  held = undefined;
  console.log("PASS the last thing that the person did with a conversation stays");
  await page.reload();
  await entries.filter({ hasText: "second" }).waitFor({ timeout: 30_000 });
  await page.waitForTimeout(500);
  assert.equal(await unread("made elsewhere").count(), 1, "a mark that the person made stays after a restart");
  assert.equal(await unread("second").count(), 0, "a conversation that the person read here stays read after a restart");
  readStates = { ...readStates, second: { firstUnread: { type: "turn", turnId: "s2" }, revision: "s2" } };
  await comeBack();
  await unread("second").waitFor();
  await markUnread("second"); // Codex 에 이미 있는 표시이다. 다시 붙여도 그쪽에서 읽으면 지운다.
  await page.waitForTimeout(500);
  readStates = { ...readStates, second: { firstUnread: null, revision: "s3" } };
  await comeBack();
  await unread("second").waitFor({ state: "detached" });
  console.log("PASS read marks follow the receipts of Codex and what the person read here");

  // 열지 않은 대화의 턴이 Codex 앱에서 돈다. 목록이 말하고, 보관을 막고, 끝나면 읽을 것이 된다.
  // "일할 때만 잠자기 방지"는 그 앱의 일도 센다.
  await app.evaluate(({ powerSaveBlocker }) => {
    globalThis.awake = 0;
    powerSaveBlocker.start = () => ++globalThis.awake;
    powerSaveBlocker.stop = () => { globalThis.awake -= 1; };
  });
  await page.evaluate(() => window.akra.settings.set({ keepAwake: "working" }));
  const awake = async (expected) => {
    for (let waited = 0; await app.evaluate(() => globalThis.awake) !== expected && waited < 5_000; waited += 50) await page.waitForTimeout(50);
    assert.equal(await app.evaluate(() => globalThis.awake), expected);
  };
  await awake(0);
  live = "second";
  const startedAt = Math.floor(Date.now() / 1000) - 46 * 60;
  listing = [{ ...thread("second", startedAt + 46 * 60), recencyAt: startedAt }, thread("first", startedAt + 10 * 60), ...listing.filter(({ id }) => id !== "second" && id !== "first")];
  await comeBack();
  const second = entries.filter({ hasText: "second" });
  const order = async () => (await entries.allInnerTexts()).map((text) => /first|second/.exec(text)?.[0]).filter(Boolean);
  await second.getByLabel("진행 중").waitFor();
  await awake(1);
  await second.click({ button: "right" });
  assert.ok(await page.getByTestId("thread-menu-archive").isDisabled());
  await page.keyboard.press("Escape");
  await page.mouse.move(900, 400);
  await second.locator(".thread-age").filter({ hasText: "46분" }).waitFor();
  assert.deepEqual(await order(), ["first", "second"], "a turn that started later is above while the long one runs");
  live = null;
  ran = [startedAt, 46 * 60];
  readStates = { ...readStates, second: { firstUnread: { type: "turn", turnId: "s4" }, revision: "s4" } };
  await comeBack();
  await unread("second").waitFor();
  await second.locator(".thread-age").filter({ hasText: "방금" }).waitFor();
  await awake(0);
  assert.deepEqual(await order(), ["second", "first"], "the turn that ended last is on top");
  console.log("PASS a turn that runs in the Codex app marks its conversation until it ends");

  // 창이 뒤에 있는 동안에는 화면에 있어도 본 것이 아니다. Codex 앱의 표시를 지우지 않는다.
  readStates = { ...readStates, first: { firstUnread: { type: "turn", turnId: "f" }, revision: "f2" } };
  await page.evaluate(() => { document.hasFocus = () => false; });
  await entries.filter({ hasText: "first" }).click();
  await page.getByText("first 의 답").waitFor();
  await page.waitForTimeout(1_000);
  assert.ok(told.every(({ expectedRevision }) => expectedRevision !== "f2"));
  await comeBack();
  for (let waited = 0; told.at(-1).expectedRevision !== "f2" && waited < 5_000; waited += 50) await page.waitForTimeout(50);
  assert.equal(told.at(-1).expectedRevision, "f2");
  console.log("PASS an answer counts as read when the person comes back to the window");

  // 턴이 도는 동안 창을 최소화했다. 끝나면 컴퓨터가 다시 잠들 수 있다.
  await page.clock.install();
  await page.reload();
  await second.waitFor({ timeout: 30_000 });
  live = "second";
  const again = Math.floor(Date.now() / 1000);
  listing = [{ ...thread("second", again), recencyAt: again }, ...listing.filter(({ id }) => id !== "second")];
  await comeBack();
  await awake(1);
  await page.evaluate(() => Object.defineProperty(document, "hidden", { get: () => true, configurable: true }));
  await page.clock.fastForward(61_000);
  await page.waitForTimeout(500);
  await awake(1);
  live = null;
  await page.clock.fastForward(61_000);
  await awake(0);
  console.log("PASS a window that nobody sees knows when the turn of the Codex app ended");
} finally {
  await app?.close().catch(() => undefined);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 3 });
}
