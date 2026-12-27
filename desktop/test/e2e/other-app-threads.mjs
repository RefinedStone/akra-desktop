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
const answered = (id) => ({ id: `${id}-turn`, status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [{ type: "agentMessage", id: `${id}-answer`, text: `${id} 의 답`, phase: "final_answer" }] });
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : listing, readStates, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...thread(params.threadId, 100), turns: [] }, readState: readStates[params.threadId] ?? null } };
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
  await entries.filter({ hasText: "first" }).click();
  await page.getByText("first 의 답").waitFor();
  await entries.filter({ hasText: "made elsewhere" }).click({ button: "right" });
  await page.getByTestId("thread-menu-unread").click();
  await unread("made elsewhere").waitFor();
  await page.reload();
  await entries.filter({ hasText: "second" }).waitFor({ timeout: 30_000 });
  await page.waitForTimeout(500);
  assert.equal(await unread("made elsewhere").count(), 1, "a mark that the person made stays after a restart");
  assert.equal(await unread("second").count(), 0, "a conversation that the person read here stays read after a restart");
  readStates = { ...readStates, second: { firstUnread: { type: "turn", turnId: "s2" }, revision: "s2" } };
  await comeBack();
  await unread("second").waitFor();
  readStates = { ...readStates, second: { firstUnread: null, revision: "s3" } };
  await comeBack();
  await unread("second").waitFor({ state: "detached" });
  console.log("PASS read marks follow the receipts of Codex and what the person read here");

  // 열지 않은 대화의 턴이 Codex 앱에서 돈다. 목록이 말하고, 보관을 막고, 끝나면 읽을 것이 된다.
  live = "second";
  listing = [thread("second", Math.floor(Date.now() / 1000)), ...listing.filter(({ id }) => id !== "second")];
  await comeBack();
  const second = entries.filter({ hasText: "second" });
  await second.getByLabel("진행 중").waitFor();
  await second.click({ button: "right" });
  assert.ok(await page.getByTestId("thread-menu-archive").isDisabled());
  await page.keyboard.press("Escape");
  live = null;
  readStates = { ...readStates, second: { firstUnread: { type: "turn", turnId: "s4" }, revision: "s4" } };
  await comeBack();
  await unread("second").waitFor();
  console.log("PASS a turn that runs in the Codex app marks its conversation until it ends");
} finally {
  await app?.close().catch(() => undefined);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 3 });
}
