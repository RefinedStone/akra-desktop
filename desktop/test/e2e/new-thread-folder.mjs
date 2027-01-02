// 화면 시험: "새 스레드" 가 보던 대화의 폴더를 고르고, 앱을 다시 열면 마지막에 고른 폴더를 고른다. 모델은 부르지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { clickTool } from "./fixtures/toolMenu.mjs";
import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const root = await mkdtemp(join(tmpdir(), "akra-new-thread-folder-"));
const [app1, app2, gone] = ["alpha", "beta", "gone"].map((name) => join(root, name));
await mkdir(app1);
await mkdir(app2);
const template = (await readFile(new URL("../fake-gateway/fixtures/thread-start.jsonl", import.meta.url), "utf8"))
  .trim().split(/\r?\n/).map((line) => JSON.parse(JSON.parse(line).text)).find((frame) => frame.result?.thread).result.thread;
const git = { branch: null, sha: null, originUrl: "https://host.test/alpha.git" };
const thread = (id, cwd, gitInfo = null) => ({ ...template, id, name: id, cwd, gitInfo, turns: [] });
const listed = [thread("in-alpha", app1, git), thread("in-beta", app2), thread("in-gone", gone),
  thread("in-space", join(root, "projects", "alpha-0123456789ab", "runtime", "conversation-workspaces", "b".repeat(64)), git)];
const starts = [];
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : listed, nextCursor: null } };
    if (method === "thread/resume") return { result: { thread: listed.find(({ id }) => id === params.threadId) } };
    if (method === "thread/turns/list") return { result: { data: [], nextCursor: null } };
    if (method === "thread/archive") return { result: {} };
    if (method === "thread/start") {
      starts.push(params.cwd);
      return { result: { thread: thread("started", params.cwd) } };
    }
    if (method === "turn/start") return { result: { turn: { id: "turn-1", status: "inProgress", items: [], error: null } } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "user-data") };
delete env.ELECTRON_RUN_AS_NODE;

let app;
async function open() {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").nth(3).waitFor();
  const picker = page.getByTestId("home").locator(".home-pickers .picker").first();
  return {
    page, input: page.getByTestId("composer-input"),
    picked: (text) => picker.locator(":scope > button").filter({ hasText: text }).waitFor(),
    async newThreadAfter(id) {
      await page.getByTestId("thread-entry").filter({ hasText: id }).click();
      await page.getByTestId("gateway-info").getByText(id, { exact: true }).waitFor();
      await page.getByTestId("new-folder-thread").click();
    },
  };
}
/** 글이 칸보다 넓은 만큼이다. 1px 보다 조금 넓어도 줄임표가 두 글자를 가린다. */
const cutBy = (element) => {
  const text = document.createRange();
  text.selectNodeContents(element);
  return text.getBoundingClientRect().width - element.getBoundingClientRect().width;
};
try {
  let { page, input, picked, newThreadAfter } = await open();
  await picked("폴더 고르기");
  await newThreadAfter("in-alpha");
  await picked(app1);
  await newThreadAfter("in-beta");
  await picked(app2);
  console.log("PASS a new thread starts in the folder of the open thread");

  // 쓰다 만 글이 있는 대화는 목록에서 알 수 있다. 보고 있는 대화와 다 지운 대화에는 표시가 없다.
  const unsent = page.getByTestId("thread-entry").filter({ has: page.getByTestId("unsent-mark") });
  const openRow = async (id) => {
    await page.getByTestId("thread-entry").filter({ hasText: id }).click();
    await page.getByTestId("gateway-info").getByText(id, { exact: true }).waitFor();
  };
  await openRow("in-alpha");
  await input.fill("쓰다 만 질문");
  assert.equal(await unsent.count(), 0);
  await openRow("in-beta");
  await unsent.waitFor();
  assert.ok((await unsent.innerText()).includes("in-alpha"));
  await openRow("in-alpha");
  await unsent.waitFor({ state: "detached" });
  assert.equal(await input.inputValue(), "쓰다 만 질문");
  await input.fill("");
  await openRow("in-beta");
  assert.equal(await unsent.count(), 0);
  await page.getByTestId("new-folder-thread").click();
  console.log("PASS the list shows which conversation holds an unsent message");

  // 제목이 길면 제목만 줄인다. 단추는 다음 줄로 가지 않는다.
  await page.getByTestId("thread-entry").filter({ hasText: "in-beta" }).click();
  const title = page.locator(".top-title");
  await title.getByText("in-beta", { exact: true }).evaluate((element) => { element.textContent = "긴 제목 ".repeat(40); });
  assert.ok(await title.locator("strong").evaluate(cutBy) > 100, "the title is longer than its place");
  assert.equal(Math.max(0, await title.locator(".muted").evaluate(cutBy)), 0, "a long title does not cut the folder name");
  assert.ok((await page.locator(".top-bar").boundingBox()).height < 50, "a long title does not push the buttons to a second line");
  await title.locator("strong").evaluate((element) => { element.textContent = "in-beta"; });
  await newThreadAfter("in-beta");
  await picked(app2);

  // 가장 작은 창이다. 긴 경로가 화면을 옆으로 밀지 않고, 이름은 늘 보인다.
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setSize(800, 600));
  await page.waitForFunction(() => window.innerWidth <= 800);
  const row = page.getByTestId("home").locator(".home-pickers > .picker");
  const sideways = () => page.getByTestId("home").evaluate((home) => home.scrollWidth - home.clientWidth);
  assert.equal(await sideways(), 0);
  const chip = row.locator(":scope > button");
  await chip.click();
  await row.getByRole("option").first().waitFor();
  assert.equal(await sideways(), 0, "the menu stays inside the screen");
  for (const name of ["alpha", "beta"]) {
    const label = row.getByRole("option").getByText(name, { exact: true });
    assert.equal(Math.max(0, await label.evaluate(cutBy)), 0, "the name is not cut");
  }
  const wideName = await row.evaluate((picker) => {
    const home = picker.closest('[data-testid="home"]'), names = [...picker.querySelectorAll(".picker-name")], before = names.map((name) => name.textContent);
    for (const name of names) name.textContent = "long-folder-name-".repeat(12);
    const result = { names: names.length, wide: home.scrollWidth - home.clientWidth };
    names.forEach((name, index) => { name.textContent = before[index]; });
    return result;
  });
  assert.ok(wideName.names > 2, "the button and the list show names");
  assert.equal(wideName.wide, 0, "a long folder name stays inside the screen");
  if (process.env.AKRA_QA_SCREENSHOT_DIR) {
    await page.evaluate(async () => { for (let i = 0; i < 3; i += 1) await new Promise(requestAnimationFrame); });
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(join(process.env.AKRA_QA_SCREENSHOT_DIR, "folder-picker.png"), Buffer.from(png, "base64"));
  }
  await row.getByRole("option").first().focus();
  await page.keyboard.press("Escape");
  await row.getByRole("option").first().waitFor({ state: "detached" });
  assert.equal(await chip.evaluate((element) => element === document.activeElement), true, "Escape gives the focus back");
  await picked(app2);
  console.log("PASS a long path keeps the screen in place, and Escape closes the folder list");

  // 열어 본 대화의 폴더가 아니라 고른 폴더에서 터미널을 연다. 진짜 셸은 열지 않는다.
  await app.evaluate(({ ipcMain }) => {
    globalThis.terminals = [];
    ipcMain.removeHandler("akra:terminal-open");
    ipcMain.handle("akra:terminal-open", (_event, { cwd }) => { globalThis.terminals.push(cwd); return { ok: true, id: 1, cwd, shell: "fixture" }; });
    for (const channel of ["akra:terminal-write", "akra:terminal-resize", "akra:terminal-close"]) ipcMain.removeAllListeners(channel);
  });
  await chip.click();
  await row.getByRole("option").filter({ hasText: app1 }).click();
  await picked(app1);
  await page.getByTestId("terminal-toggle").click();
  for (let tries = 0; (await app.evaluate(() => globalThis.terminals.length)) === 0 && tries < 50; tries += 1) await page.waitForTimeout(100);
  assert.deepEqual(await app.evaluate(() => globalThis.terminals), [app1]);
  await page.getByTestId("terminal-toggle").click();
  await chip.click();
  await row.getByRole("option").filter({ hasText: app2 }).click();
  await picked(app2);
  console.log("PASS a terminal opens in the chosen folder of the new thread");

  // PR 은 그 브랜치를 꺼내 둔 폴더로 넘긴다. 그 폴더가 다른 스레드의 격리 공간이면 그 스레드로 간다.
  await app.evaluate(({ BrowserWindow, ipcMain }, folders) => {
    BrowserWindow.getAllWindows()[0].setSize(1200, 800);
    for (const channel of ["akra:github-repository", "akra:github-summary", "akra:github-review-prompt"]) ipcMain.removeHandler(channel);
    ipcMain.handle("akra:github-repository", (_event, cwd) => cwd === folders[0] ? "sample/alpha" : null);
    ipcMain.handle("akra:github-summary", () => ({ login: "fixture", reviewRequests: [], myPullRequests: [1, 2].map((number) => ({ number, title: `PR ${number}`, url: `https://github.com/sample/alpha/pull/${number}`,
      repository: "sample/alpha", isDraft: false, updatedAt: "", author: null, checks: "FAILURE", reviewDecision: null, unresolvedThreads: 0, newComments: 0, conflict: false })) }));
    ipcMain.handle("akra:github-review-prompt", (_event, url, cwd) => {
      if (cwd !== folders[0]) throw new Error("Unexpected repository folder " + cwd);
      return { text: "Prompt for " + url, folder: folders[Number(url.at(-1))] };
    });
  }, [app1, app2, listed[3].cwd]);
  await page.getByTestId("thread-entry").filter({ hasText: "in-alpha" }).click();
  await clickTool(page, "work-toggle");
  const handOff = page.getByTestId("github-hand-off");
  await handOff.first().click();
  await picked(app2);
  assert.equal(await input.inputValue(), "Prompt for https://github.com/sample/alpha/pull/1");
  await input.fill("");
  await handOff.nth(1).click();
  await page.getByTestId("gateway-info").getByText("in-space", { exact: true }).waitFor();
  await page.getByTestId("working-tree").waitFor();
  assert.equal(await input.inputValue(), "", "the changes panel of that thread offers the hand-off");
  await page.getByTestId("review-toggle").click();
  console.log("PASS a PR is handed to the folder of its branch, or to the thread whose isolated space has it");

  // 저장소가 없는 폴더와 지운 폴더의 변경 패널은 이유를 한 번만 말한다.
  await page.getByTestId("thread-entry").filter({ hasText: "in-alpha" }).click();
  await page.getByTestId("review-toggle").click();
  await page.getByTestId("working-tree-outside").filter({ hasText: "Git 저장소가 아니어서" }).waitFor();
  assert.equal(await page.getByTestId("working-tree-error").count() + await page.getByTestId("branch-error").count(), 0);
  await page.getByTestId("thread-entry").filter({ hasText: "in-gone" }).click();
  await page.getByTestId("working-tree-error").filter({ hasText: "작업 폴더가 없습니다." }).waitFor();
  assert.equal(await page.getByTestId("branch-error").count(), 0);
  await page.getByTestId("review-toggle").click();
  console.log("PASS the changes panel says once why a folder has no changes");

  await newThreadAfter("in-beta");
  await newThreadAfter("in-gone");
  await page.waitForTimeout(300);
  await picked(app2);
  const missing = page.getByTestId("home-folder-missing");
  assert.equal(await missing.count(), 0);
  await chip.click();
  assert.equal(await row.getByRole("textbox").count(), 0, "a short list has no search field");
  const offered = row.getByRole("option").filter({ hasText: gone });
  await row.getByRole("option").filter({ hasText: app1 }).waitFor();
  await offered.waitFor({ state: "detached" });
  // 다른 앱에서 폴더를 되돌리고 오면 다시 고를 수 있다. 고른 폴더를 지우면 그렇다고 말한다.
  await mkdir(gone);
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await offered.click();
  await picked(gone);
  assert.equal(await missing.count(), 0);
  await rm(gone, { recursive: true, maxRetries: 20, retryDelay: 250 }); // Windows 에서는 Git 이 이 폴더를 읽는 동안 지우지 못한다.
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await missing.waitFor();
  await chip.click();
  await offered.waitFor();
  await row.getByRole("option").filter({ hasText: app2 }).click();
  await missing.waitFor({ state: "detached" });
  await chip.click();
  await offered.waitFor({ state: "detached" });
  await page.keyboard.press("Escape");
  console.log("PASS a deleted folder is not offered, and a chosen folder that is deleted says so");

  // 폴더가 많으면 찾는다. 다른 폴더를 고르는 줄은 찾아도 남는다.
  const few = listed.length;
  listed.push(...Array.from({ length: 12 }, (_, index) => thread(`many-${index}`, join(root, `many-${index}`))));
  for (let index = 0; index < 12; index += 1) await mkdir(join(root, `many-${index}`));
  await page.reload();
  await page.getByTestId("thread-entry").nth(8).waitFor({ timeout: 30_000 });
  await newThreadAfter("in-beta");
  await picked(app2);
  await chip.click();
  const width = async () => (await row.locator(".menu").boundingBox()).width;
  const wide = await width();
  await page.keyboard.type("MANY-1");
  assert.deepEqual(await row.locator(".menu .picker-name").allInnerTexts(), ["many-1", "many-10", "many-11"]);
  assert.equal(await width(), wide, "the menu keeps its width while the user types");
  await page.keyboard.type("zz");
  await row.getByText("찾은 것이 없습니다.").waitFor();
  await row.locator(".menu").getByRole("button", { name: "폴더 고르기…" }).waitFor();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("Backspace");
  await page.keyboard.press("Backspace");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await picked(join(root, "many-10"));
  await chip.click();
  await page.keyboard.type(app2);
  await page.keyboard.press("Enter");
  await picked(app2);
  const button = await chip.boundingBox();
  await chip.click();
  const menu = await row.locator(".menu").boundingBox();
  assert.ok(menu.x < button.x + button.width && button.x < menu.x + menu.width, "the menu opens under its button");
  await page.keyboard.press("Escape");
  listed.length = few;
  await page.reload();
  await page.getByTestId("thread-entry").nth(3).waitFor({ timeout: 30_000 });
  console.log("PASS a long folder list has a search field");

  await newThreadAfter("in-space");
  await picked(app1);
  await page.getByTestId("thread-entry").filter({ hasText: "in-beta" }).click();
  await page.getByTestId("gateway-info").getByText("in-beta", { exact: true }).waitFor();
  await page.getByTestId("new-folder-thread").click();
  await picked(app2);
  await page.getByTestId("thread-entry").filter({ hasText: "in-space" }).click();
  await page.getByTestId("gateway-info").getByText("in-space", { exact: true }).waitFor();
  await page.getByTestId("thread-entry").filter({ hasText: "in-space" }).click({ button: "right" });
  await page.getByTestId("thread-menu-archive").click();
  await picked(app1);
  console.log("PASS an isolated space gives the folder of its repository, also when its thread is archived");

  // 폴더를 확인하는 동안 글을 쓰기 시작했다. 늦은 답이 그 글의 폴더를 바꾸지 않는다.
  await app.evaluate(({ ipcMain }) => {
    ipcMain.removeHandler("akra:folder-exists");
    ipcMain.handle("akra:folder-exists", () => new Promise((resolve) => setTimeout(() => resolve(true), 1_000)));
  });
  await newThreadAfter("in-beta");
  await input.fill("늦은 답 앞에 쓴 글");
  await page.waitForTimeout(1_500);
  await picked(app1);
  await input.fill("");
  console.log("PASS a late folder check does not move a new prompt");

  // 답이 오지 않는 폴더가 있어도 먼저 안 폴더는 바로 빠진다. 창으로 여러 번 돌아와도 같은 폴더를 겹쳐 묻지 않는다.
  await app.evaluate(({ ipcMain }, [deleted, silent]) => {
    globalThis.waiting = [];
    ipcMain.removeHandler("akra:folder-exists");
    let told = false; // 앞의 답을 기다리던 검사가 이 답을 섞어 읽지 않게 한다.
    ipcMain.handle("akra:folder-exists", (_event, path) => {
      told ||= path === deleted;
      return told && path === silent ? new Promise((resolve) => globalThis.waiting.push(resolve)) : path !== deleted;
    });
  }, [app2, gone]);
  for (let times = 0; times < 4; times += 1) {
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
    await page.waitForTimeout(400);
  }
  await chip.click();
  await row.getByRole("option").filter({ hasText: gone }).waitFor();
  await row.getByRole("option").filter({ hasText: app2 }).waitFor({ state: "detached" });
  assert.equal(await app.evaluate(() => globalThis.waiting.length), 1);
  await app.evaluate(({ ipcMain }) => {
    ipcMain.removeHandler("akra:folder-exists");
    ipcMain.handle("akra:folder-exists", () => true);
    globalThis.waiting[0](true);
  });
  await row.getByRole("option").filter({ hasText: app2 }).waitFor();
  await page.keyboard.press("Escape");
  console.log("PASS a folder that does not answer holds back no other folder");

  // 격리 공간을 고른 채 Git 이 아닌 폴더로 가면 그 폴더에서 시작한다. Git 폴더로 돌아오면 고른 대로이다.
  const place = page.getByLabel("작업 위치"), base = page.getByLabel("기준 브랜치");
  const choose = async (folder) => { await chip.click(); await row.getByRole("option").filter({ hasText: folder }).click(); await picked(folder); };
  await choose(app2);
  execFileSync("git", ["init", "-q", app1], { windowsHide: true });
  await choose(app1);
  await place.selectOption("isolated");
  await base.waitFor();
  await choose(app2);
  await base.waitFor({ state: "detached" });
  assert.equal(await place.inputValue(), "existing");
  assert.equal(await place.locator("option[value=isolated]").evaluate((option) => option.disabled && option.text), "격리 공간 (Git 저장소에서만)");
  const skipped = page.getByTestId("home-space-skipped");
  await skipped.filter({ hasText: "이 폴더에서 바로 작업합니다." }).waitFor();
  await input.fill("베타에서 할 일");
  await page.getByTestId("composer-send").click();
  await page.getByTestId("gateway-info").getByText("started", { exact: true }).waitFor();
  assert.deepEqual(starts.splice(0), [app2], "the thread starts in the folder itself");
  await page.getByTestId("new-folder-thread").click();
  await choose(app1);
  await base.waitFor();
  assert.equal(await place.inputValue(), "isolated");
  assert.equal(await skipped.count(), 0);
  await place.selectOption("existing");
  console.log("PASS a folder without Git starts in the folder, and keeps the choice for a Git folder");

  await input.fill("알파에서 할 일");
  await newThreadAfter("in-beta");
  await page.waitForTimeout(300);
  await picked(app1);
  assert.equal(await input.inputValue(), "알파에서 할 일");
  console.log("PASS a written prompt keeps its folder");

  await page.getByTestId("composer-send").click();
  await page.getByTestId("gateway-info").getByText("started", { exact: true }).waitFor();
  assert.deepEqual(starts, [app1]);
  await page.getByTestId("thread-entry").filter({ hasText: "in-beta" }).click();
  await page.getByTestId("gateway-info").getByText("in-beta", { exact: true }).waitFor();
  await input.fill("   ");
  await page.getByTestId("thread-entry").filter({ hasText: "in-alpha" }).click();
  await page.getByTestId("gateway-info").getByText("in-alpha", { exact: true }).waitFor();
  await input.fill("다시 켜도 남는 질문");
  await page.getByTestId("new-folder-thread").click();
  await input.fill("보내지 않은 글");
  // 예전 앱은 대화의 ID 만으로 초안을 적었다. 그 대화를 열 때 옮긴다.
  await page.evaluate(() => localStorage.setItem("akra.drafts", JSON.stringify({ "in-gone": "예전 초안" })));
  await page.waitForTimeout(500);
  await app.close();
  ({ page, input, picked } = await open());
  await picked(app1);
  assert.equal(await input.inputValue(), "보내지 않은 글");
  const marked = page.getByTestId("thread-entry").filter({ has: page.getByTestId("unsent-mark") });
  await marked.nth(1).waitFor();
  assert.deepEqual((await marked.allInnerTexts()).map((text) => /in-\w+/.exec(text)[0]).sort(), ["in-alpha", "in-gone"]);
  console.log("PASS an unsent prompt comes back with its folder after a restart");

  await app.close();
  await rm(app1, { recursive: true });
  ({ page, picked } = await open());
  await page.waitForTimeout(300);
  await picked("폴더 고르기");
  console.log("PASS a folder that was deleted meanwhile is not chosen after a restart");
} finally {
  await app?.close();
  await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
