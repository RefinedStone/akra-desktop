// 화면 시험: 스레드가 많아도 사이드바의 아래 폴더에 닿는다. 폴더마다 최근 것만 보이고, 볼 일이 있는 것은 오래되어도 보인다.
// 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { everyFolderExists } from "./fixtures/folders.mjs";
import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-many-threads-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const now = Math.floor(Date.now() / 1000);
// 짝수는 shop, 홀수는 billing 이다. 번호가 클수록 오래됐다. shop 의 30번은 일하는 중이다. 1번과 2번만 다른 브랜치이다.
const data = Array.from({ length: 40 }, (_, index) => ({ ...listed, id: `thread-${index}`, name: `작업 ${index}번`, cwd: index % 2 ? "/work/billing" : "/work/shop",
  updatedAt: now - index * 3_600, gitInfo: { branch: index === 1 || index === 2 ? `feat/work-${index}` : "main", sha: null, originUrl: null }, status: index === 30 ? { type: "active", activeFlags: [] } : { type: "idle" } }));
// Codex 앱은 프로젝트를 고르지 않은 대화마다 폴더를 만든다.
data.push(...["fix-it", "what-is"].map((name, index) => ({ ...listed, id: name, name, cwd: `/home/u/Documents/Codex/2026-12-2${index}/${name}`, updatedAt: now - 200 * 3_600, gitInfo: null, status: { type: "idle" } })));
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : data, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...data.find(({ id }) => id === params.threadId), turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  await everyFolderExists(app, page);
  const folder = (name) => page.locator("section.project").filter({ has: page.getByTestId("project-toggle").filter({ hasText: name }) });
  const rows = (name) => folder(name).locator(".thread-title").allInnerTexts();
  await folder("shop").getByTestId("threads-show-all").waitFor({ timeout: 30_000 });
  assert.deepEqual(await rows("shop"), ["작업 0번", "작업 2번", "작업 4번", "작업 6번", "작업 8번", "작업 10번", "작업 30번"], "the running thread stays in the short list");
  assert.deepEqual(await rows("billing"), ["작업 1번", "작업 3번", "작업 5번", "작업 7번", "작업 9번", "작업 11번"]);

  // 글자 크기를 바꿔도 점과 시간이 제목 줄의 가운데에 있고, 아이콘이 글자를 따라 커진다.
  const line = folder("shop").getByTestId("thread-entry").filter({ hasText: "작업 30번" });
  const middle = async (part) => { const box = await line.locator(part).boundingBox(); return box.y + box.height / 2; };
  const sized = async (ui) => {
    await page.evaluate((size) => window.akra.settings.set({ fonts: { ui: size } }), ui);
    await page.waitForFunction((size) => getComputedStyle(document.documentElement).getPropertyValue("--text-m") === `${size}px`, ui);
    const title = await middle(".thread-title");
    for (const part of [".status-mark", ".thread-age"]) assert.ok(Math.abs(await middle(part) - title) <= 1.5, `${ui}px: ${part} is beside the title: ${await middle(part)} ${title}`);
    return (await folder("shop").locator(".project-name .icon").nth(1).boundingBox()).width;
  };
  assert.deepEqual([await sized(10), await sized(24), await sized(13)].map(Math.round), [14, 20, 14]);
  console.log("PASS marks, times and icons follow the text size");

  assert.deepEqual(await page.getByTestId("project-toggle").allInnerTexts(), ["shop", "billing", "프로젝트 없음"], "chats without a project are one group");
  assert.deepEqual(await rows("프로젝트 없음"), ["fix-it", "what-is"]);
  assert.equal(await folder("프로젝트 없음").getByTestId("new-thread").count(), 0);
  await page.getByTestId("home").locator(".home-pickers .picker > button").first().click();
  assert.deepEqual(await page.getByTestId("home").locator(".home-pickers .menu .picker-path").allInnerTexts(), ["/work/shop", "/work/billing"], "their folders are not places to start in");
  await page.keyboard.press("Escape");

  const lines = (section) => section.getByTestId("thread-entry").evaluateAll((entries) => entries.map((entry) => entry.querySelector(".thread-sub")?.innerText.replace(/\s+/g, " ") ?? ""));
  assert.deepEqual(await lines(folder("shop")), ["", "feat/work-2", "", "", "", "", ""], "a row shows its branch only when the folder uses another one");
  assert.match(await folder("shop").getByTestId("thread-entry").first().getAttribute("title"), /브랜치 main/);

  const all = folder("billing").getByTestId("threads-show-all");
  assert.equal(await all.innerText(), "모두 보기 (20)");
  await all.click();
  assert.equal((await rows("billing")).length, 20);
  await folder("billing").getByTestId("thread-entry").filter({ hasText: "작업 25번" }).click();
  await all.click();
  assert.deepEqual((await rows("billing")).slice(-1), ["작업 25번"], "the open thread stays in the short list");
  console.log("PASS a folder shows its recent threads and those that matter");

  // 오래된 스레드가 일을 끝내면 방금 일한 스레드로 맨 앞에 온다. 다른 스레드로 가도 남는다. 포인터가 목록 위에 있는 동안은 줄이 움직이지 않는다.
  const status = (threadId, type) => gateway.sendAppServerNotification("thread/status/changed", { threadId, status: type === "active" ? { type, activeFlags: [] } : { type } });
  const before = await rows("billing");
  status("thread-25", "active");
  await folder("billing").locator(".thread.selected .status-mark-running").waitFor();
  assert.deepEqual(await rows("billing"), before, "rows do not move under the pointer");
  status("thread-25", "idle");
  await page.mouse.move(900, 400);
  await page.waitForFunction(() => document.querySelector("section.project .thread-title")?.textContent === "작업 25번");
  await folder("shop").getByTestId("thread-entry").first().click();
  await page.mouse.move(900, 400);
  assert.deepEqual(await rows("billing"), ["작업 25번", "작업 1번", "작업 3번", "작업 5번", "작업 7번", "작업 9번"], "a thread that just finished stays in the short list");
  console.log("PASS a thread that just worked is a recent thread");

  // 위의 줄에 둘째 줄이 생겨도 포인터 밑의 줄은 제자리에 있다. 포인터가 떠나면 둘째 줄이 보인다.
  const target = folder("shop").getByTestId("thread-entry").nth(1), done = folder("billing").getByTestId("thread-entry").filter({ hasText: "작업 3번" });
  status("thread-3", "active");
  await done.locator(".status-mark-running").waitFor();
  await target.hover();
  const place = await target.boundingBox();
  assert.ok(place.y > (await done.boundingBox()).y, "the thread that finishes is above the pointer");
  status("thread-3", "idle");
  await done.locator(".status-mark-unread").waitFor();
  assert.deepEqual(await target.boundingBox(), place, "a row does not move under the pointer when a row above it changes");
  await page.mouse.move(900, 400);
  await done.getByText("읽지 않음", { exact: true }).waitFor();
  console.log("PASS rows keep their height while the pointer is over the list");

  // 오래된 열린 스레드의 줄은 다른 스레드를 눌러도 포인터가 떠날 때 빠진다. 일이 끝난 줄도 같다.
  await folder("billing").getByTestId("threads-show-all").click();
  await folder("billing").getByTestId("thread-entry").filter({ hasText: "작업 39번" }).click();
  await folder("billing").getByTestId("threads-show-all").click();
  await page.mouse.move(900, 400);
  const below = folder("shop").getByTestId("thread-entry").nth(1);
  await below.hover();
  const still = await below.boundingBox();
  assert.ok(still.y > (await folder("billing").getByTestId("thread-entry").filter({ hasText: "작업 39번" }).boundingBox()).y, "the old open thread is above the pointer");
  await below.click();
  await folder("shop").locator(".thread.selected").waitFor();
  assert.deepEqual(await below.boundingBox(), still, "the row that was clicked does not move");
  // 포인터가 있는 동안 새로 보인 줄도 같다.
  const asked = folder("billing").getByTestId("thread-entry").filter({ hasText: "작업 37번" });
  gateway.sendServerRequest("local", { id: "approval-0", method: "item/commandExecution/requestApproval",
    params: { threadId: "thread-37", turnId: "turn", itemId: "command", startedAtMs: Date.now(), command: "npm test", cwd: "/work/billing", reason: null } });
  await asked.locator(".status-mark-approval").waitFor();
  const pushed = await below.boundingBox();
  gateway.sendAppServerNotification("serverRequest/resolved", { threadId: "thread-37", requestId: "approval-0" });
  await asked.locator(".status-mark-approval").waitFor({ state: "detached" });
  assert.deepEqual(await below.boundingBox(), pushed, "a row that came while the pointer is there stays too");
  await page.mouse.move(900, 400);
  await asked.waitFor({ state: "detached" });
  await folder("billing").getByTestId("thread-entry").filter({ hasText: "작업 39번" }).waitFor({ state: "detached" });
  console.log("PASS a row that goes away waits until the pointer leaves the list");

  // 접으면 연 스레드와 일하는 스레드(30번)만 남는다. 접은 폴더의 스레드에 볼 일이 생기면 그 줄이 보이고, 볼 일이 끝나면 사라진다.
  const opened = await folder("shop").locator(".thread.selected .thread-title").innerText();
  const only = (...names) => page.waitForFunction(([wanted]) => {
    const section = [...document.querySelectorAll("section.project")].find((each) => each.querySelector(".project-name")?.textContent.startsWith("shop"));
    return JSON.stringify([...section.querySelectorAll(".thread-title")].map((title) => title.textContent).sort()) === wanted;
  }, [JSON.stringify([...names, "작업 30번"].sort())]);
  await folder("shop").getByTestId("project-toggle").click();
  await only(opened);
  assert.equal(await folder("shop").getByTestId("threads-show-all").count(), 0);
  await page.mouse.move(900, 400);
  gateway.sendServerRequest("local", { id: "approval-1", method: "item/commandExecution/requestApproval",
    params: { threadId: "thread-38", turnId: "turn", itemId: "command", startedAtMs: Date.now(), command: "npm test", cwd: "/work/shop", reason: null } });
  await only(opened, "작업 38번");
  gateway.sendAppServerNotification("serverRequest/resolved", { threadId: "thread-38", requestId: "approval-1" });
  await only(opened);
  status("thread-36", "active");
  await only(opened, "작업 36번");
  status("thread-36", "idle");
  await folder("shop").locator(".status-mark-unread").waitFor();
  await folder("shop").getByTestId("thread-entry").filter({ hasText: "작업 36번" }).click();
  await page.mouse.move(900, 400);
  await only("작업 36번");
  await page.reload();
  await folder("billing").getByTestId("threads-show-all").waitFor({ timeout: 30_000 });
  assert.equal(await folder("shop").getByTestId("project-toggle").getAttribute("aria-expanded"), "false");
  await only();
  await folder("shop").getByTestId("project-toggle").click();
  assert.equal((await rows("shop")).length, 7);
  console.log("PASS a folded folder stays folded");

  // 프로젝트가 많으면 30일 넘게 쓰지 않은 것을 한 줄로 모은다. 볼 일이 있거나 연 것은 남는다. 모두 오래되어도 10개는 보인다.
  const own = data.length;
  const ages = data.map(({ updatedAt }) => updatedAt);
  data.forEach((thread) => { thread.updatedAt -= 90 * 86_400; });
  data.push(...Array.from({ length: 9 }, (_, index) => ({ ...listed, id: `quiet-${index}`, name: `쉰 작업 ${index}번`, cwd: `/work/quiet-${index}`,
    updatedAt: now - 120 * 86_400 - index * 3_600, gitInfo: null, status: { type: "idle" } })));
  await page.reload();
  await page.getByTestId("projects-show-all").waitFor({ timeout: 30_000 });
  assert.equal(await page.getByTestId("project-toggle").count(), 10, "ten projects stay when all of them are old");
  assert.equal(await page.getByTestId("projects-show-all").innerText(), "오래된 프로젝트 보기 (2)");
  // 포인터가 있는 동안 나타난 프로젝트는 포인터가 떠날 때 빠진다.
  await page.getByTestId("projects-show-all").hover();
  gateway.sendServerRequest("local", { id: "approval-2", method: "item/commandExecution/requestApproval",
    params: { threadId: "quiet-8", turnId: "turn", itemId: "command", startedAtMs: Date.now(), command: "npm test", cwd: "/work/quiet-8", reason: null } });
  await folder("quiet-8").locator(".status-mark-approval").waitFor();
  gateway.sendAppServerNotification("serverRequest/resolved", { threadId: "quiet-8", requestId: "approval-2" });
  await folder("quiet-8").locator(".status-mark-approval").waitFor({ state: "detached" });
  assert.equal(await folder("quiet-8").count(), 1, "a project does not go away under the pointer");
  await page.mouse.move(900, 400);
  await folder("quiet-8").waitFor({ state: "detached" });
  data.length = own;
  data.forEach((thread, index) => { thread.updatedAt = ages[index]; });
  data.push(...Array.from({ length: 14 }, (_, index) => ({ ...listed, id: `old-${index}`, name: `옛 작업 ${index}번`, cwd: `/work/old-${index}`,
    updatedAt: now - (index < 8 ? 20 : 60) * 86_400 - index * 3_600, gitInfo: null, status: index === 12 ? { type: "active", activeFlags: [] } : { type: "idle" } })));
  await page.reload();
  const quiet = page.getByTestId("projects-show-all"), projects = page.getByTestId("project-toggle");
  await quiet.waitFor({ timeout: 30_000 });
  assert.deepEqual((await projects.allInnerTexts()).slice(3), [0, 1, 2, 3, 4, 5, 6, 7, 12].map((index) => `old-${index}`), "used in 30 days, or working");
  assert.equal(await quiet.innerText(), "오래된 프로젝트 보기 (5)");
  await quiet.click();
  assert.equal(await projects.count(), 17);
  await folder("old-13").getByTestId("thread-entry").click();
  await folder("old-13").locator(".thread.selected").waitFor();
  await quiet.click();
  await page.mouse.move(900, 400);
  assert.deepEqual((await projects.allInnerTexts()).slice(-2), ["old-12", "old-13"], "the project of the open thread stays");
  assert.equal(await quiet.innerText(), "오래된 프로젝트 보기 (4)");
  // 최근에 쓴 것이 고정한 스레드뿐인 프로젝트도 최근에 쓴 프로젝트이다. 앞의 10개에 들지 않을 만큼 오래된 것으로 한다.
  data.push({ ...data.at(-2), id: "old-12-new", name: "고정한 작업", updatedAt: now - 25 * 86_400, status: { type: "idle" } });
  data.at(-3).status = { type: "idle" };
  await page.reload();
  await folder("old-12").waitFor({ timeout: 30_000 });
  await folder("old-12").getByTestId("thread-entry").filter({ hasText: "고정한 작업" }).click({ button: "right" });
  await page.getByTestId("thread-menu-pin").click();
  await page.getByTestId("pinned-threads").getByText("고정한 작업").waitFor();
  await page.mouse.move(900, 400);
  assert.deepEqual(await rows("old-12"), ["옛 작업 12번"], "a pinned thread keeps its project in the list");
  data.length = own;
  await page.reload();
  await folder("billing").getByTestId("threads-show-all").waitFor({ timeout: 30_000 });
  assert.equal(await quiet.count(), 0);
  console.log("PASS projects that were not used for 30 days are one row");

  await page.getByRole("button", { name: "상태", exact: true }).click();
  const rest = page.locator('[data-attention-group="rest"]');
  // 아래로 밀릴 폴더가 없으므로 더 많이 보인다.
  assert.equal(await rest.getByTestId("thread-entry").count(), 20);
  // 읽지 않은 대화는 창을 다시 열어도 자기 묶음에 남는다.
  assert.equal(await page.locator('[data-attention-group]:not([data-attention-group="rest"]) .status-mark-unread').count(), 1);
  assert.equal(await rest.getByTestId("threads-show-all").innerText(), "모두 보기 (40)");
  const named = await lines(rest);
  assert.ok(named.includes("shop") && named.includes("billing") && named.includes("billing feat/work-1"), `rows outside a folder name their folder: ${named}`);
  // 뒤에 아무것도 없으면 폴더 이름이 줄의 끝까지 쓴다.
  await rest.getByTestId("threads-show-all").click();
  await page.evaluate(() => window.akra.settings.set({ fonts: { ui: 24 } }));
  await page.waitForFunction(() => getComputedStyle(document.documentElement).getPropertyValue("--text-m") === "24px");
  const alone = rest.locator(".thread-folder:only-child").filter({ hasText: "프로젝트 없음" }).first();
  // 글꼴마다 이름의 폭이 다르다. 긴 이름으로 바꾸어 줄의 끝까지 쓰는지 본다.
  assert.deepEqual(await alone.evaluate((element) => {
    const whole = element.scrollWidth <= element.clientWidth;
    element.firstChild.data = "긴 이름 ".repeat(20);
    return [whole, element.parentElement.clientWidth * 0.7 < element.clientWidth];
  }), [true, true], "the folder name is not cut beside empty space");
  await page.evaluate(() => window.akra.settings.set({ fonts: { ui: 13 } }));
  console.log("PASS the state list shows more rows, with whole folder names");
  await page.reload();
  await rest.getByTestId("thread-entry").first().waitFor({ timeout: 20_000 });
  assert.equal(await page.getByRole("button", { name: "상태", exact: true }).getAttribute("aria-pressed"), "true", "the chosen list stays after a restart of the window");
  console.log("PASS the chosen list stays");

  // 드라이브에 남은 공간이 적을 때만 한 줄로 말한다. 진짜 드라이브는 보지 않는다.
  const freeSpace = async (gigabytes) => {
    await app.evaluate(({ ipcMain }, free) => {
      ipcMain.removeHandler("akra:free-space");
      ipcMain.handle("akra:free-space", () => ({ drive: "C:", free }));
    }, gigabytes * 1024 ** 3);
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  };
  const lowDisk = page.getByTestId("low-disk");
  await freeSpace(1.9);
  await lowDisk.filter({ hasText: "C: 에 남은 공간 1.9 GB" }).waitFor({ timeout: 10_000 });
  await freeSpace(50);
  await lowDisk.waitFor({ state: "detached", timeout: 10_000 });
  console.log("PASS a nearly full drive is one line in the sidebar");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
