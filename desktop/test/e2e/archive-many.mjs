// 화면 시험: 사이드바에서 스레드를 여러 개 골라 한 번에 보관하고 되돌린다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-archive-many-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
// 폴더는 스레드 다섯 개까지 바로 보인다.
const threads = Array.from({ length: 10 }, (_, index) => ({ ...listed, id: `t${index}`, name: `일 ${index}`, cwd: index < 5 ? "/work/shop" : "/work/admin",
  updatedAt: 1_000 - index, status: index === 3 ? { type: "active", activeFlags: [] } : { type: "idle" } }));
/** 보관한 스레드는 목록에서 빠진다. 앱은 60초마다 목록을 다시 읽고, 거기에 있으면 다른 앱이 되돌린 것으로 본다. */
const archived = new Set();
const sent = [];
const opened = [];
let refused = "t5";
/** 되돌리기와 보관의 응답을 늦춘다. */
let slowUndo, slowArchive;
let lists = 0;
const move = (method, id) => method === "thread/archive" ? archived.add(id) : archived.delete(id);
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") lists += 1;
    if (method === "thread/list") return { result: { data: params.archived ? [] : threads.filter(({ id }) => !archived.has(id)), nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") {
      if (method === "thread/resume") opened.push(params.threadId);
      return { result: { thread: { ...threads.find(({ id }) => id === params.threadId), turns: [] } } };
    }
    if (method === "thread/turns/list") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
    if (method !== "thread/archive" && method !== "thread/unarchive") return undefined;
    sent.push(`${method} ${params.threadId}`);
    if (method === "thread/archive" && params.threadId === refused) return { error: { code: -32600, message: `thread ${params.threadId} already has an active writer` } };
    move(method, params.threadId);
    const slow = method === "thread/unarchive" ? slowUndo : slowArchive;
    return { ...(slow ? { replyAfter: slow.promise } : {}), result: method === "thread/unarchive" ? { thread: threads.find(({ id }) => id === params.threadId) } : {} };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

/** 다른 앱이 보관하거나 되돌렸다. */
const elsewhere = (method, threadId) => { move(method, threadId); gateway.sendAppServerNotification(`${method}d`, { threadId }); };

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  const row = (index) => page.getByTestId("thread-entry").filter({ has: page.getByText(`일 ${index}`, { exact: true }) });
  const bar = page.getByTestId("chosen-threads");
  const chosen = () => page.locator(".thread.chosen").evaluateAll((rows) => rows.map((each) => each.dataset.threadId));
  const top = (index) => row(index).evaluate((element) => element.getBoundingClientRect().top);
  await row(9).waitFor({ timeout: 30_000 });

  // 고르는 클릭은 스레드를 열지 않고, 고르는 동안 줄이 움직이지 않는다.
  const before = await top(4);
  await row(0).click({ modifiers: ["ControlOrMeta"] });
  await bar.getByText("1개 고름").waitFor();
  await row(2).click({ modifiers: ["ControlOrMeta"] });
  await bar.getByText("2개 고름").waitFor();
  assert.deepEqual(await chosen(), ["t0", "t2"]);
  assert.equal(await top(4), before, "choosing does not move the rows");
  await page.keyboard.press("Escape");
  await bar.waitFor({ state: "detached" });
  assert.deepEqual(opened, [], "choosing does not open a thread");
  console.log("PASS choosing threads opens nothing and moves nothing");

  // 메뉴로 시작하면 포커스가 본문으로 간다. 아래의 줄에 포커스가 있을 때도 Esc 로 놓는다.
  const chooseByMenu = async () => {
    await row(1).click({ button: "right" });
    await page.getByTestId("thread-menu-choose").click();
    await bar.getByText("1개 고름").waitFor();
  };
  await chooseByMenu();
  await page.keyboard.press("Escape");
  await bar.waitFor({ state: "detached" });
  await chooseByMenu();
  await page.getByTestId("chosen-archive").focus();
  await page.keyboard.press("Escape");
  await bar.waitFor({ state: "detached" });
  console.log("PASS Esc clears the choice after the menu and from the line below");

  // 메뉴에서 시작해 Shift 로 폴더를 넘어 고른다.
  await chooseByMenu();
  await row(8).click({ modifiers: ["Shift"] });
  await bar.getByText("8개 고름 · 1개는 진행 중").waitFor();
  assert.deepEqual(await chosen(), ["t1", "t2", "t3", "t4", "t5", "t6", "t7", "t8"]);
  // 고른 줄의 메뉴는 고른 것 모두에게 하는 일만 보인다. 고르지 않은 줄의 메뉴를 열면 고른 것을 놓는다.
  await row(4).click({ button: "right" });
  assert.equal(await page.getByTestId("thread-menu").innerText(), "고른 스레드 7개 보관");
  await page.keyboard.press("Escape");
  await page.getByTestId("thread-menu").waitFor({ state: "detached" });
  assert.equal((await chosen()).length, 8, "closing the menu keeps the chosen threads");
  await row(4).click({ button: "right" });
  await page.getByTestId("thread-menu-archive").click();
  await bar.getByText("1개 고름").waitFor();
  assert.deepEqual(sent, ["t1", "t2", "t4", "t5", "t6", "t7", "t8"].map((id) => `thread/archive ${id}`), "a running thread is not archived");
  assert.deepEqual(await chosen(), ["t5"], "the thread that failed is still chosen");
  await page.getByText("보관하지 못했습니다: 다른 Codex 앱이 이 대화를 열고 있습니다. 그 앱에서 하거나, 그 앱을 닫은 뒤에 다시 하세요.").waitFor();
  console.log("PASS one action archives the chosen threads and keeps the others");

  await row(9).click({ button: "right" });
  await page.getByTestId("thread-menu-rename").waitFor();
  assert.deepEqual(await chosen(), []);
  await page.keyboard.press("Escape");
  sent.length = 0;
  await page.getByTestId("archived-notice").getByText("6개를 보관했습니다.").waitFor();
  await page.getByTestId("archived-undo").click();
  await row(8).waitFor();
  await page.getByTestId("archived-notice").waitFor({ state: "detached" });
  assert.deepEqual(sent, ["t1", "t2", "t4", "t6", "t7", "t8"].map((id) => `thread/unarchive ${id}`));
  assert.equal(await page.getByTestId("thread-entry").count(), 10);
  console.log("PASS one undo brings all of them back");

  // 고른 것이 모두 진행 중이면 메뉴에 누를 것이 없다. 그래도 Esc 는 메뉴부터 닫는다.
  gateway.sendAppServerNotification("thread/status/changed", { threadId: "t2", status: { type: "active", activeFlags: [] } });
  await row(2).locator(".status-mark-running").waitFor();
  await row(2).click({ modifiers: ["ControlOrMeta"] });
  await row(3).click({ modifiers: ["ControlOrMeta"] });
  await row(3).click({ button: "right" });
  assert.equal(await page.getByTestId("thread-menu").locator("button:enabled").count(), 0);
  await page.keyboard.press("Escape");
  await page.getByTestId("thread-menu").waitFor({ state: "detached" });
  assert.deepEqual(await chosen(), ["t2", "t3"], "Escape closes the menu before it drops the chosen threads");
  await page.keyboard.press("Escape");
  await bar.waitFor({ state: "detached" });
  gateway.sendAppServerNotification("thread/status/changed", { threadId: "t2", status: { type: "idle" } });
  await row(2).locator(".status-mark-running").waitFor({ state: "detached" });
  console.log("PASS Escape closes a menu with nothing to press before the choice");

  // 그냥 누르면 전처럼 연다. 그 줄에서 Shift 로 이어서 고른다.
  refused = null;
  await row(7).click();
  await page.waitForFunction(() => document.querySelector(".thread.selected")?.getAttribute("data-thread-id") === "t7");
  assert.deepEqual(opened, ["t7"]);
  await row(9).click({ modifiers: ["Shift"] });
  assert.deepEqual(await chosen(), ["t7", "t8", "t9"]);
  await page.getByTestId("chosen-archive").click();
  await row(9).waitFor({ state: "detached" });
  await page.getByTestId("archived-notice").getByText("3개를 보관했습니다.").waitFor();
  await page.getByTestId("new-folder-thread").and(page.locator(".selected")).waitFor();
  assert.equal(await page.getByTestId("nav-back").isDisabled(), true, "the archived thread is not a step back");
  console.log("PASS the open thread starts a range, and archiving it leaves the conversation");

  // 되돌리는 동안 다른 스레드를 보관하면, 늦게 끝난 되돌리기가 새 알림을 지우지 않는다.
  slowUndo = Promise.withResolvers();
  await page.getByTestId("archived-undo").click();
  await row(0).click({ button: "right" });
  await page.getByTestId("thread-menu-archive").click();
  const notice = page.getByTestId("archived-notice").getByText("‘일 0’ 을(를) 보관했습니다.");
  await notice.waitFor();
  slowUndo.resolve();
  await row(9).waitFor();
  await page.locator("[data-testid=archived-undo]:enabled").waitFor();
  assert.equal(await notice.count(), 1);
  console.log("PASS a late undo keeps the notice of a newer archive");

  // 보관하면 서버가 구독을 끊으므로, 되돌린 스레드는 처음부터 다시 연다.
  await row(7).click();
  await page.locator('[data-testid="composer-input"]:enabled').waitFor();
  assert.deepEqual(opened, ["t7", "t7"]);
  // 다른 창이 보던 스레드를 보관하면 쓸 수 없는 입력창을 남기지 않는다.
  elsewhere("thread/archive", "t7");
  await page.getByTestId("thread-open-error").getByText("보관했거나 지운 대화입니다", { exact: false }).waitFor();
  assert.equal(await page.getByTestId("composer-send").count() === 0 || await page.getByTestId("composer-send").isDisabled(), true, "nothing can be sent to an archived thread");
  elsewhere("thread/unarchive", "t7");
  await row(7).waitFor();
  await page.getByTestId("thread-reopen").click();
  await page.locator('[data-testid="composer-input"]:enabled').waitFor();
  assert.deepEqual(opened, ["t7", "t7", "t7"]);
  console.log("PASS an archived and restored thread is opened again from the start");

  // 보관하는 동안 다음 것을 고르면, 끝난 보관이 새로 고른 것을 지우지 않는다.
  slowArchive = Promise.withResolvers();
  await row(1).click({ modifiers: ["ControlOrMeta"] });
  await page.getByTestId("chosen-archive").click();
  await page.keyboard.press("Escape");
  await bar.waitFor({ state: "detached" });
  await row(4).click({ modifiers: ["ControlOrMeta"] });
  slowArchive.resolve();
  await row(1).waitFor({ state: "detached" });
  await page.locator("[data-testid=chosen-archive]:enabled").waitFor();
  assert.deepEqual(await chosen(), ["t4"]);
  console.log("PASS a finished archive keeps the threads chosen meanwhile");

  // 키보드로 보관하거나 되돌려도 포커스가 목록에 남는다.
  slowUndo = slowArchive = undefined;
  await page.keyboard.press("Escape");
  const focused = () => page.evaluate(() => document.activeElement?.getAttribute("data-thread-id") ?? document.activeElement?.tagName);
  await row(4).click({ button: "right" });
  await page.getByTestId("thread-menu-archive").press("Enter");
  await row(4).waitFor({ state: "detached" });
  await page.waitForFunction(() => document.activeElement?.hasAttribute("data-thread-id"));
  // 목록을 다시 읽어도 알림이 남는다.
  const readBefore = lists;
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  while (lists === readBefore) await new Promise((resolve) => setTimeout(resolve, 20));
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  await page.getByTestId("archived-undo").press("Enter");
  await row(4).waitFor();
  await page.waitForFunction(() => document.activeElement?.getAttribute("data-thread-id") === "t4");
  assert.equal(await focused(), "t4");
  console.log("PASS the focus stays in the list after an archive and a restore");

  // 다른 곳에서 되돌린 스레드는 알리지 않는다.
  await row(4).click({ button: "right" });
  await page.getByTestId("thread-menu-archive").click();
  await page.getByTestId("archived-notice").waitFor();
  elsewhere("thread/unarchive", "t4");
  await row(4).waitFor();
  await page.getByTestId("archived-notice").waitFor({ state: "detached" });
  console.log("PASS the notice goes away when the thread came back in another way");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
