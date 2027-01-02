// 화면 시험: 대화가 작업 폴더가 아닌 작업 트리를 바꾸면, 변경 카드와 변경 패널에서 그 작업 트리를 볼 수 있다. 진짜 git 저장소를 임시
// 폴더에 만든다. 가짜 Gateway 가 모든 요청에 답하고, 진짜 모델을 부르지 않는다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { exitAsk } from "./fixtures/exitAsk.mjs";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(await realpath(tmpdir()), "akra-review-folder-"));
const slashed = (path) => path.replaceAll("\\", "/");
const shop = join(userData, "shop"), fix = join(userData, "fix-total");
const gitEnv = { ...Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_"))), GIT_MASTER: "1" };
const git = (cwd, ...args) => execFileSync("git", ["-c", "user.name=Tester", "-c", "user.email=fixture@localhost.invalid", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false", ...args], { cwd, windowsHide: true, env: gitEnv, stdio: "pipe" });
await mkdir(join(shop, "src"), { recursive: true });
await writeFile(join(shop, "src/total.ts"), "old\n");
await writeFile(join(shop, "README.md"), "old\n");
git(shop, "init", "-q", "-b", "main");
// 앱이 이 저장소에서 커밋한다. 이 PC 의 전역 hook 과 서명은 쓰지 않는다.
for (const [key, value] of [["user.name", "Tester"], ["user.email", "fixture@localhost.invalid"], ["commit.gpgsign", "false"], ["core.autocrlf", "false"], ["core.hooksPath", join(shop, ".git/hooks")]]) git(shop, "config", key, value);
git(shop, "add", ".");
git(shop, "commit", "-qm", "first");
git(shop, "worktree", "add", "-q", "-b", "fix-total", fix);
// push 한 브랜치이다. git 은 이때 이름 뒤에 upstream 을 붙인다.
git(shop, "remote", "add", "origin", shop);
git(shop, "update-ref", "refs/remotes/origin/fix-total", "HEAD");
git(shop, "branch", "-q", "--set-upstream-to=origin/fix-total", "fix-total");
await writeFile(join(shop, "README.md"), "new\n");
await writeFile(join(shop, "src/total.ts"), "shop\n");
await writeFile(join(fix, "src/total.ts"), "new\nmore\n");
const threads = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const listed = (id, name) => ({ ...threads, id, name, cwd: shop, turns: [] });
const update = (path) => ({ path: slashed(path), kind: { type: "update", move_path: null }, diff: "@@ -1 +1 @@\n-old\n+new\n" });
const turn = (id, ...paths) => ({ id, status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [
  { type: "userMessage", id: `${id}-u`, clientId: null, content: [{ type: "text", text: "고쳐 주세요", text_elements: [] }] },
  { type: "fileChange", id: `${id}-f`, status: "completed", changes: paths.map(update) },
  { type: "agentMessage", id: `${id}-a`, text: "고쳤습니다.", phase: "final_answer", questions: null },
] });
const turns = { both: [turn("both-1", join(shop, "README.md"), join(fix, "src/total.ts"), join(userData, "note.txt"))], own: [turn("own-1", join(shop, "README.md"))] };
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [listed("both", "두 폴더"), listed("own", "한 폴더")], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: listed(params.threadId, params.threadId), cwd: shop } };
    if (method === "thread/turns/list") return { result: { data: turns[params.threadId], nextCursor: null, backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(userData, "data") };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  // 진짜 터미널을 열지 않는다.
  await app.evaluate(({ ipcMain }) => {
    globalThis.terminals = [];
    ipcMain.removeHandler("akra:terminal-open");
    ipcMain.handle("akra:terminal-open", (_event, { cwd }) => { globalThis.terminals.push(cwd); return { ok: true, id: globalThis.terminals.length, cwd, shell: "fixture" }; });
    for (const channel of ["akra:terminal-write", "akra:terminal-resize", "akra:terminal-close"]) ipcMain.removeAllListeners(channel);
  });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").filter({ hasText: "두 폴더" }).click();
  const panel = page.getByTestId("working-tree");
  const file = (path) => panel.locator(`[data-git-path="${path}"]`);
  const branch = (name) => panel.getByTestId("review-location").getByText(name, { exact: true }).waitFor();
  const folders = () => panel.getByTestId("review-folder").evaluateAll((all) => all.map((one) => `${one.textContent}${one.getAttribute("aria-pressed") === "true" ? "*" : ""}`));

  const card = page.getByTestId("turn-changes");
  assert.equal(await card.getByTestId("turn-changes-outside").textContent(), `작업 폴더 밖 · ${slashed(userData)}`);
  await card.getByTestId("turn-changes-outside-review").click();
  await branch("fix-total");
  await file("src/total.ts").waitFor();
  assert.equal(await file("README.md").count(), 0);
  assert.equal(await panel.locator(".review-branch").innerText(), "fix-total", "the upstream is not a part of the name");
  assert.deepEqual(await folders(), ["shop", "fix-total*"]);
  assert.match(await page.getByTestId("review-toggle").innerText(), /fix-total\s*\+2 −1/);
  console.log("PASS the change card opens the worktree that the conversation changed");

  // 고른 저장소에만 스테이지한다. 두 저장소에 같은 이름의 바뀐 파일이 있다.
  const staged = (cwd) => git(cwd, "diff", "--cached", "--name-only").toString().trim();
  // 줄을 오른쪽 클릭해도 그 파일의 메뉴이다. 사용자의 클립보드를 바꾸지 않는다.
  await page.evaluate(() => { navigator.clipboard.writeText = async (text) => { globalThis.copied = text; }; });
  await file("src/total.ts").locator("summary").first().click({ button: "right", position: { x: 40, y: 8 } });
  await page.getByTestId("git-copy-path").click();
  // macOS 는 단추를 떼기 전에 메뉴 사건을 준다. 떼는 일이 새 메뉴를 닫지 않게 뗀 뒤에 연다.
  await file("src/total.ts").locator("summary").first().evaluate((row) => row.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, buttons: 2 })));
  await page.waitForTimeout(100);
  assert.equal(await page.getByTestId("git-copy-path").count(), 0);
  await page.evaluate(() => window.dispatchEvent(new PointerEvent("pointerup")));
  await page.getByTestId("git-copy-path").click();
  assert.equal(await page.evaluate(() => globalThis.copied), "src/total.ts");
  await file("src/total.ts").getByTestId("git-file-menu").click();
  await page.getByTestId("git-stage").click();
  for (let i = 0; i < 100 && staged(fix) === ""; i += 1) await page.waitForTimeout(50);
  assert.deepEqual([staged(fix), staged(shop)], ["src/total.ts", ""]);
  console.log("PASS a file is staged only in the chosen repository");

  // 이 폴더의 파일을 연다. 대화의 폴더로 돌아가지 않는다.
  await panel.getByRole("button", { name: "안 본 파일 열기" }).click();
  await file("src/total.ts").locator("details[open]").waitFor();
  await file("src/total.ts").getByText("more").first().waitFor();
  await file("src/total.ts").getByTestId("git-file-reviewed").click();
  await panel.getByText("검토 1/1", { exact: true }).waitFor();
  if (process.env.AKRA_QA_SCREENSHOT_DIR) {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const shot = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(join(process.env.AKRA_QA_SCREENSHOT_DIR, "review-folder.png"), Buffer.from(shot, "base64"));
  }
  // 본 파일을 스테이지해도 본 것이다. 다시 읽는 동안에도 검토로 돌아가지 않는다.
  await panel.evaluate((element) => {
    globalThis.lostReview = 0;
    new MutationObserver(() => { if (!element.textContent.includes("검토 1/1")) globalThis.lostReview += 1; }).observe(element, { childList: true, characterData: true, subtree: true });
  });
  await file("src/total.ts").getByTestId("git-file-menu").click();
  await page.getByTestId("git-unstage").click();
  for (let i = 0; i < 100 && staged(fix) !== ""; i += 1) await page.waitForTimeout(50);
  await panel.getByTestId("git-stage-all").filter({ hasText: "모두 스테이지 1개" }).click();
  await panel.getByTestId("git-stage-all").filter({ hasText: "모두 스테이지 취소" }).click({ trial: true });
  await page.waitForTimeout(1_000);
  assert.equal(await page.evaluate(() => globalThis.lostReview), 0, "staging does not change what was read");
  console.log("PASS a file of that worktree is opened and marked there, and staging keeps the mark");

  // 앱에서 커밋할 수 있으면 메시지 칸으로 간다. 합치다가 충돌했으면 터미널에서 정리한다.
  const refresh = async () => { await panel.getByTestId("review-view-menu").click(); await page.getByTestId("review-refresh").click(); };
  const form = panel.getByTestId("commit-form"), message = form.getByLabel("커밋 메시지");
  await message.waitFor();
  assert.deepEqual(await message.evaluate((field) => [field.spellcheck, document.querySelector("[data-testid=composer-input]")?.spellcheck]), [true, false], "only the text for other people is checked");
  await panel.getByRole("button", { name: "커밋 메시지로 이동" }).click();
  assert.equal(await message.evaluate((field) => document.activeElement === field), true);
  git(fix, "checkout", "-q", "--detach");
  await refresh();
  await panel.getByTestId("new-branch").waitFor();
  assert.equal(await form.count(), 0, "a commit without a branch is easily lost");
  git(fix, "checkout", "-q", "fix-total");
  const blob = git(fix, "rev-parse", "HEAD:src/total.ts").toString().trim();
  execFileSync("git", ["update-index", "--index-info"], { cwd: fix, windowsHide: true,
    input: [`0 ${"0".repeat(40)}\tsrc/total.ts`, ...[1, 2, 3].map((stage) => `100644 ${blob} ${stage}\tsrc/total.ts`), ""].join("\n") });
  await refresh();
  await panel.getByTestId("delivery-progress").locator('[aria-current="step"]').getByText("충돌", { exact: true }).waitFor();
  assert.equal(await form.count() + await panel.getByTestId("new-branch").count(), 0, "a conflict is solved first");

  // 대화의 폴더에서 연 터미널이 있어도, 이 폴더의 터미널에서 커밋한다.
  const tab = () => page.locator(".terminal-tab.selected").innerText();
  await page.getByTestId("terminal-toggle").click();
  await page.getByTestId("terminal-tab").filter({ hasText: "1: shop" }).waitFor();
  await panel.getByRole("button", { name: "충돌을 정리할 터미널 열기" }).click();
  await page.getByTestId("terminal-tab").filter({ hasText: "2: fix-total" }).waitFor();
  assert.match(await tab(), /fix-total/);
  await page.getByTestId("terminal-tab").first().click();
  await page.waitForFunction(() => document.querySelector(".terminal-tab.selected")?.textContent.includes("shop"));
  await panel.getByRole("button", { name: "충돌을 정리할 터미널 열기" }).click();
  await page.waitForFunction(() => document.querySelector(".terminal-tab.selected")?.textContent.includes("fix-total"));
  assert.deepEqual(await app.evaluate(() => globalThis.terminals), [shop, fix], "an unused terminal of this folder is shown again");
  // 입력한 터미널은 다른 폴더로 옮겼을 수 있다.
  await page.waitForFunction(() => document.activeElement?.closest("[data-testid=terminal-view]"));
  await page.keyboard.type("cd ..");
  await panel.getByRole("button", { name: "충돌을 정리할 터미널 열기" }).click();
  await page.getByTestId("terminal-tab").filter({ hasText: "3: fix-total" }).waitFor();
  assert.deepEqual(await app.evaluate(() => globalThis.terminals), [shop, fix, fix], "a used terminal is not trusted");
  await page.getByTestId("terminal-toggle").click();
  await page.getByTestId("terminal-dock").waitFor({ state: "hidden" });
  git(fix, "add", "src/total.ts");
  await refresh();
  await panel.getByRole("button", { name: "충돌을 정리할 터미널 열기" }).waitFor({ state: "detached" });
  await branch("fix-total");
  // 충돌한 동안에는 본 내용을 확인할 수 없어서 표시가 지워졌다.
  await panel.getByText("검토 0/1", { exact: true }).waitFor();
  await file("src/total.ts").getByTestId("git-file-reviewed").click();
  await panel.getByText("검토 1/1", { exact: true }).waitFor();
  console.log("PASS a conflict comes first and opens a terminal in the folder of the panel");

  // 답의 파일은 대화의 작업 폴더에서 열린다.
  await card.getByRole("button", { name: "변경 패널에서 README.md 열기" }).click();
  await branch("main");
  await file("README.md").locator("details[open]").waitFor();
  await panel.getByText("검토 0/2", { exact: true }).waitFor();
  assert.deepEqual(await folders(), ["shop*", "fix-total"]);
  await panel.getByTestId("review-folder").filter({ hasText: "fix-total" }).click();
  await branch("fix-total");
  await panel.getByText("검토 1/1", { exact: true }).waitFor();
  await card.getByRole("button", { name: "변경 검토" }).first().click();
  await branch("main");
  console.log("PASS each folder keeps its own place and marks");

  await panel.getByTestId("review-folder").filter({ hasText: "fix-total" }).click();
  await branch("fix-total");
  await page.getByTestId("thread-entry").filter({ hasText: "한 폴더" }).click();
  await branch("main");
  assert.equal(await panel.getByTestId("review-folders").count(), 0);
  console.log("PASS another conversation shows its own folder, with no folder row");

  // 새 폴더의 파일도 하나씩 읽고 표시한다. 폴더째 스테이지할 수도 있다.
  await mkdir(join(shop, "src/cart/ui"), { recursive: true });
  await writeFile(join(shop, "src/cart/cart.ts"), "one\ntwo\nthree\n");
  await writeFile(join(shop, "src/cart/ui/row.ts"), "row\n");
  await refresh();
  await panel.getByText("검토 0/4", { exact: true }).waitFor();
  const cart = file("src/cart/cart.ts");
  assert.match(await cart.locator("summary").innerText(), /새 파일\s*\+3/);
  await cart.locator("summary").click();
  await cart.getByText("three").first().waitFor();
  await cart.getByTestId("git-file-reviewed").click();
  await panel.getByText("검토 1/4", { exact: true }).waitFor();
  if (process.env.SHOT) {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const shot = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(process.env.SHOT, Buffer.from(shot, "base64"));
  }
  await cart.getByTestId("git-file-menu").click();
  await page.getByTestId("git-stage-folder").click();
  await cart.getByText("스테이지", { exact: true }).waitFor();
  assert.equal(staged(shop), "src/cart/cart.ts\nsrc/cart/ui/row.ts");
  console.log("PASS each file of a new folder is read, marked, and staged");

  // 턴이 끝나 목록을 다시 읽어도 쓰던 메시지와 자리가 남는다.
  const commit = (name) => form.getByRole("button", { name, exact: true });
  assert.equal(await commit("스테이지한 2개 커밋").isDisabled(), true, "a commit needs a message");
  await message.click();
  await page.keyboard.type("feat: 장바구니");
  // 펼친 파일도 그대로 두고, 그 파일의 새 내용을 보인다.
  const readme = file("README.md");
  // 앞에서 펼친 파일은 다른 폴더를 보고 와도 펼쳐져 있다.
  if (!await readme.locator("details").first().evaluate((details) => details.open)) await readme.locator("summary").click();
  await readme.getByTestId("snapshot-diff").waitFor();
  await message.click();
  await writeFile(join(shop, "README.md"), (await readFile(join(shop, "README.md"), "utf8")).replace(/\n$/, " by the turn\n"));
  gateway.sendAppServerNotification("turn/started", { threadId: "own", turn: { ...turns.own[0], id: "own-2", items: [], status: "inProgress", completedAt: null, durationMs: null } });
  await page.locator(".working").waitFor();
  gateway.sendAppServerNotification("turn/completed", { threadId: "own", turn: { ...turns.own[0], id: "own-2", items: [] } });
  await readme.getByText("by the turn").first().waitFor();
  assert.equal(await message.evaluate((field) => document.activeElement === field), true, "reading the list again keeps the place");
  await page.keyboard.type(" 화면");
  await readme.locator("summary").click();

  // hook 이 거절하면 그 말을 보이고 메시지를 남긴다.
  const hook = join(shop, ".git/hooks/pre-commit");
  await mkdir(dirname(hook), { recursive: true });
  await writeFile(hook, "#!/bin/sh\nwhile [ ! -f .git/go ]; do sleep 0.1; done\necho 'lint: cart.ts:1 is wrong'\nexit 1\n", { mode: 0o755 });
  await message.press("Control+Enter");
  await commit("실행하는 중…").waitFor();
  // hook 이 도는 동안 패널을 닫았다 열어도 두 번 커밋하지 않고, 메시지가 남는다.
  await page.getByTestId("review-toggle").click();
  await form.waitFor({ state: "detached" });
  await page.getByTestId("review-toggle").click();
  await commit("실행하는 중…").waitFor();
  assert.equal(await commit("실행하는 중…").isDisabled(), true);
  assert.equal(await message.getAttribute("readonly"), "");
  await file("README.md").getByTestId("git-file-menu").click();
  assert.equal(await page.getByTestId("git-stage").isDisabled(), true, "the hook must not see another index");
  await page.keyboard.press("Escape");
  await writeFile(join(shop, ".git/go"), "");
  await form.getByRole("alert").getByText("lint: cart.ts:1 is wrong", { exact: true }).waitFor();
  assert.equal(await message.inputValue(), "feat: 장바구니 화면");
  assert.match(await exitAsk(app, "close"), /쓰던 커밋 메시지/);
  if (process.env.COMMIT_SHOT) {
    await commit("스테이지한 2개 커밋").scrollIntoViewIfNeeded();
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const shot = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(process.env.COMMIT_SHOT, Buffer.from(shot, "base64"));
  }
  await rm(hook);
  await commit("스테이지한 2개 커밋").click();
  await page.getByText("커밋했습니다 ·").waitFor();
  const log = () => git(shop, "log", "-1", "--format=%s", "--name-only").toString().trim().split(/\n+/);
  assert.deepEqual(log(), ["feat: 장바구니 화면", "src/cart/cart.ts", "src/cart/ui/row.ts"]);
  console.log("PASS the staged files are committed with the message, and a hook can refuse");

  // 남은 파일을 모두 스테이지했다가 취소할 수 있다.
  await panel.getByTestId("git-stage-all").filter({ hasText: "모두 스테이지 2개" }).click();
  await panel.getByTestId("git-stage-all").filter({ hasText: "모두 스테이지 취소" }).click();
  await form.getByText("커밋할 파일을 먼저 스테이지하세요.").waitFor();
  assert.equal(staged(shop), "");
  await panel.getByTestId("git-stage-all").filter({ hasText: "모두 스테이지 2개" }).click();
  await message.fill("fix: 합계");
  await commit("스테이지한 2개 커밋").click();
  await panel.getByTestId("working-tree-empty").waitFor();
  assert.deepEqual(log(), ["fix: 합계", "README.md", "src/total.ts"]);
  assert.equal(await form.count(), 0);
  console.log("PASS all files are staged, taken back, and committed");

  // hook 이 거절한 커밋을 터미널이나 에이전트가 끝냈다. 그 뒤의 변경에는 옛 까닭이 보이지 않는다. 쓰던 메시지는 남는다.
  await writeFile(hook, "#!/bin/sh\necho 'lint: total.ts:1 is wrong'\nexit 1\n", { mode: 0o755 });
  const again = () => page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await writeFile(join(shop, "src/total.ts"), "export const total = 7;\n");
  git(shop, "add", ".");
  await again();
  await message.fill("fix: 다시");
  await commit("스테이지한 1개 커밋").click();
  await form.getByTestId("git-failure").waitFor();
  git(shop, "commit", "--no-verify", "-qm", "fix: 터미널에서");
  await writeFile(join(shop, "README.md"), "다음 일\n");
  await again();
  await file("README.md").waitFor();
  assert.equal(await form.getByTestId("git-failure").count(), 0, "the failure of a commit that is done is gone");
  assert.equal(await message.inputValue(), "fix: 다시");
  // 목록을 다시 읽기 전에 다른 곳에서 커밋이 끝났으면, 거절한 까닭은 새 HEAD 의 것이라 보인다.
  await rm(hook);
  await panel.getByTestId("git-stage-all").filter({ hasText: "모두 스테이지 1개" }).click();
  await commit("스테이지한 1개 커밋").waitFor();
  git(shop, "commit", "-qm", "fix: 그 사이");
  await writeFile(join(shop, "README.md"), "또 다음 일\n");
  await commit("스테이지한 1개 커밋").click();
  // 목록을 다시 읽은 뒤이다. 그때 화면의 HEAD 도 새것이다.
  await form.getByText("커밋할 파일을 먼저 스테이지하세요.").waitFor();
  assert.equal(await form.getByTestId("git-failure").locator("pre").innerText(), "스테이지한 변경이 없습니다.");
  // "모두 스테이지" 의 실패도 같다. 다른 git 이 index 를 잠그고 있다.
  git(shop, "add", ".");
  git(shop, "commit", "-qm", "fix: 또 그 사이");
  await writeFile(join(shop, "README.md"), "세 번째 일\n");
  await writeFile(join(shop, ".git/index.lock"), "");
  await panel.getByTestId("git-stage-all").filter({ hasText: "모두 스테이지 1개" }).click();
  await form.getByTestId("git-failure").getByText("index.lock").waitFor();
  await page.waitForFunction(() => !document.querySelector('[data-testid="git-stage-all"]').disabled);
  await page.waitForTimeout(500);
  assert.equal(await form.getByTestId("git-failure").count(), 1, "the reason stays after the list is read again");
  await rm(join(shop, ".git/index.lock"));
  console.log("PASS a failure belongs to the commit that it refused");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
