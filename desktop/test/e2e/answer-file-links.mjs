// 화면 시험: 답의 파일 링크는 그 파일을 편집기에서 그 줄로 연다. 폴더와 프로그램은 파일 관리자에서 보이기만 하고, 없는 파일은
// 이유를 알린다. 답이 참고한 기억도 그 줄로 연다. 이 PC 의 그림은 답 안에 그리고, 누르면 크게 본다. 턴을 보내지 않는다 (가짜 Gateway). 편집기와 파일 관리자는 열지 않고 부른 것만 적는다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(await realpath(tmpdir()), "akra-answer-files-"));
const folder = join(userData, "my app");
await mkdir(join(folder, "src"), { recursive: true });
await mkdir(join(folder, "notes.md"));
for (const name of ["src/app.ts", "setup.exe"]) await writeFile(join(folder, name), "");
const target = join(folder, "src", "app.ts").replaceAll("\\", "/");
execFileSync("git", ["init", "-q"], { cwd: folder });
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const text = `[절대](<${target}:12>) [상대](src/app.ts#L7) [폴더](src/) [프로그램](setup.exe) [없음](src/none.ts) [주소](https://example.com/a)`;
// Claude 는 파일을 코드로 적는다.
const written = "`src/app.ts:12` 와 `app.ts` 를 고쳤습니다. `none.ts` 는 없고 `npm run test` 는 명령입니다. 폴더는 `" + folder + "` 이고 `" + folder + " 2` 는 없습니다. `" + join(folder, "notes.md") + "` 도 폴더입니다.\n\n```\nsrc/app.ts\n```";
const picture = join(folder, "결과.png");
// 만든 그림은 아이템 안에 있다. 앱을 켠 뒤에 넣는다.
const made = ["m1", "m2"].map((id) => ({ type: "imageGeneration", id, status: "completed", revisedPrompt: null, failure: null, generationId: null, result: "", savedPath: picture }));
const turn = { id: "files", status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [
  { type: "userMessage", id: "u", content: [{ type: "text", text: "고쳐 줘", text_elements: [] }] }, { type: "imageView", id: "v", path: picture }, ...made, { type: "agentMessage", id: "w", text: written, phase: null }, { type: "agentMessage", id: "a", text, phase: null },
  { type: "agentMessage", id: "b", text: `만든 그림입니다.\n\n![결과](<${picture}>)\n\n![없는 그림](none.png) ![영상](setup.exe)`, phase: null,
    memoryCitation: { threadIds: [], entries: [{ path: "MEMORY.md", lineStart: 12, lineEnd: 14, note: "uses pnpm" }, { path: "rollout_summaries/gone.md", lineStart: 3, lineEnd: 3, note: "" }] } }] };
const codexHome = join(userData, "codex");
await mkdir(join(codexHome, "memories"), { recursive: true });
await writeFile(join(codexHome, "memories/MEMORY.md"), "");
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method) {
    if (method === "initialize") return { result: { userAgent: "codex_cli_rs/0.171.0", codexHome, platformFamily: "windows", platformOs: "windows" } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, cwd: folder, turns: [] }, cwd: folder } };
    if (method === "thread/turns/list") return { result: { data: [turn], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(userData, "data") };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  await app.evaluate(({ app: electronApp, ipcMain, shell }) => {
    // 그림은 대화가 맨 아래로 가고 처음의 갱신이 모두 끝난 뒤에 온다.
    const read = ipcMain._invokeHandlers.get("akra:read-answer-image");
    ipcMain.removeHandler("akra:read-answer-image");
    ipcMain.handle("akra:read-answer-image", async (...request) => { await new Promise((resolve) => setTimeout(resolve, globalThis.imageDelay)); return read(...request); });
    globalThis.imageDelay = 4_000;
    globalThis.opened = [];
    electronApp.getApplicationNameForProtocol = () => "editor";
    shell.openExternal = async (url) => { globalThis.opened.push(url); };
    shell.showItemInFolder = (path) => { globalThis.opened.push(`show ${path}`); };
  });
  const paint = async (width, height) => writeFile(picture, Buffer.from(await app.evaluate(({ nativeImage }, size) =>
    nativeImage.createFromBitmap(Buffer.alloc(size.width * size.height * 4, 128), size).toPNG().toString("base64"), { width, height }), "base64"));
  await paint(400, 400);
  for (const item of made) item.result = (await readFile(picture)).toString("base64");
  await paint(1600, 900);
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  const image = page.getByTestId("answer-image").locator("img");
  const box = (target) => target.evaluate((element) => { const { width, height } = element.getBoundingClientRect(); return [Math.round(width), Math.round(height)]; });
  const atEnd = (height) => page.waitForFunction((least) => { const view = document.querySelector('[data-testid="conversation"]'); return view.scrollTop > 0 && view.scrollHeight > least && view.scrollHeight - view.scrollTop - view.clientHeight <= 10; }, height, { polling: 100 });
  await atEnd(0);
  const before = await page.getByTestId("conversation").evaluate((view) => view.scrollHeight);
  assert.equal(await image.count(), 0);
  await image.waitFor();
  assert.deepEqual(await box(image), [569, 320]);
  await atEnd(before + 250);
  await app.evaluate(() => { globalThis.imageDelay = 0; });
  assert.equal(await page.getByTestId("item-agent").getByRole("link", { name: "없는 그림" }).count(), 1);
  assert.equal(await page.getByTestId("item-agent").getByRole("link", { name: "영상" }).count(), 1);
  console.log("PASS an image of this computer is drawn, and an unreadable one is a link");

  const generated = page.getByTestId("item-pictures").getByTestId("generated-image");
  assert.deepEqual(await generated.evaluateAll((all) => all.map((element) => [element.firstChild.naturalWidth, Math.round(element.getBoundingClientRect().top)])
    .map(([width, top], _, list) => [width, top === list[0][1]])), [[400, true], [400, true]], "generated images are drawn side by side");
  const activity = page.getByTestId("item-activity");
  assert.equal(await activity.locator(".activity-summary").innerText(), "그림 1개 봄");
  await activity.locator(".activity-summary").click();
  await activity.getByRole("button", { name: "그림 결과.png" }).click();
  await activity.getByTestId("answer-image").waitFor();
  await activity.getByRole("button", { name: "그림 1개 봄" }).click();
  assert.equal(await page.getByTestId("conversation").getByText(/imageView|imageGeneration/).count(), 0);
  console.log("PASS generated images are drawn, and a viewed image is a step");

  // 크게 본 것만 Esc 로 닫힌다. 뒤에 열린 찾기 막대는 남는다.
  await page.getByTestId("composer-input").press("ControlOrMeta+f");
  await page.getByTestId("find-input").waitFor();
  await image.click();
  const view = page.getByTestId("picture-view");
  assert.ok((await box(view.locator("img")))[1] > 450);
  // 줄인 그림을 누르면 누른 자리를 실제 크기로 보인다. 그림의 오른쪽 아래를 누른다.
  const area = view.locator(".picture-area"), scrolled = () => area.evaluate(({ scrollLeft, scrollTop, scrollWidth, scrollHeight, clientWidth, clientHeight }) => [scrollLeft / (scrollWidth - clientWidth), scrollTop / (scrollHeight - clientHeight)]);
  await view.getByTestId("picture-size").filter({ hasText: "실제 크기" }).waitFor();
  const [wide, high] = await box(view.locator("img"));
  assert.ok(wide < 1600);
  await view.locator("img").click({ position: { x: wide - 4, y: high - 4 } });
  assert.deepEqual(await box(view.locator("img")), [1600, 900]);
  assert.ok((await scrolled()).every((part) => part > 0.95), "the pressed place is in view");
  assert.ok(await view.getByTestId("picture-close").evaluate((button) => button.getBoundingClientRect().bottom <= innerHeight), "the buttons stay in view");
  // 실제 크기에서 화살표 키는 앞뒤 그림으로 가지 않고 스크롤한다. 단추로 간 그림은 창에 맞춘다.
  await page.keyboard.press("ArrowLeft");
  await page.waitForFunction(() => { const { scrollLeft, scrollWidth, clientWidth } = document.querySelector(".picture-area"); return scrollLeft < scrollWidth - clientWidth - 10; });
  assert.equal(await view.locator("output").innerText(), "3 / 3");
  await view.getByTitle("이전 그림 (←)").click();
  await view.locator("output").filter({ hasText: "2 / 3" }).waitFor();
  await page.keyboard.press("ArrowRight");
  await view.locator("output").filter({ hasText: "3 / 3" }).waitFor();
  assert.deepEqual(await box(view.locator("img")), [wide, high]);
  await view.locator("img").click();
  await page.keyboard.press("Home");
  await page.waitForFunction(() => document.querySelector(".picture-area").scrollTop === 0);
  await view.locator("img").click();
  assert.deepEqual(await box(view.locator("img")), [wide, high]);
  await view.getByTestId("picture-size").click();
  assert.deepEqual([await box(view.locator("img")), await scrolled()], [[1600, 900], [0, 0]]);
  await view.getByTestId("picture-size").filter({ hasText: "창에 맞추기" }).click();
  await view.getByTestId("picture-reveal").click();
  await page.keyboard.press("Escape");
  await view.waitFor({ state: "detached" });
  assert.equal(await page.getByTestId("find-input").count(), 1);
  assert.equal(await page.evaluate(() => document.activeElement?.dataset.testid), "answer-image");
  assert.deepEqual(await app.evaluate(() => globalThis.opened.splice(0)), [`show ${picture}`]);
  await page.keyboard.press("Escape");
  await image.click();
  await page.mouse.click(3, 300);
  await view.waitFor({ state: "detached" });
  console.log("PASS a click shows the image large, a second one in its actual size, and Escape returns to it");

  // 같은 이름으로 다시 만든 그림은 대화를 다시 열 때 새것이다.
  await paint(300, 200);
  await page.getByRole("button", { name: "현황판", exact: true }).click();
  await page.getByTestId("thread-entry").first().click();
  await page.waitForFunction(() => document.querySelector('[data-testid="answer-image"] img')?.naturalWidth === 300);
  assert.deepEqual(await box(image), [300, 200]);
  console.log("PASS an image that was made again is read again");

  const link = (name) => page.getByTestId("item-agent").getByRole("link", { name, exact: true });
  const opens = async (name, expected) => {
    await link(name).click();
    for (let i = 0; i < 50 && await app.evaluate(() => globalThis.opened.length) === 0; i += 1) await page.waitForTimeout(50);
    assert.deepEqual(await app.evaluate(() => globalThis.opened.splice(0)), [expected], name);
  };
  const editor = `vscode://file/${target.split("/").map((part, index) => (index === 0 ? part : encodeURIComponent(part))).join("/")}`;
  await opens("절대", `${editor}:12`);
  await opens("상대", `${editor}:7`);
  await opens("주소", "https://example.com/a");
  await opens("src/app.ts:12", `${editor}:12`);
  await opens("app.ts", editor);
  const codes = page.getByTestId("item-agent").locator("code");
  assert.deepEqual(await codes.evaluateAll((all) => all.map((code) => [code.textContent.trim(), code.closest("a") !== null])),
    [["src/app.ts:12", true], ["app.ts", true], ["none.ts", false], ["npm run test", false], [folder, true], [`${folder} 2`, false], [join(folder, "notes.md"), true], ["src/app.ts", false]], "only a file or a folder that exists is a link");
  // 모델은 만들 파일의 이름을 먼저 적는다. 턴이 끝나면 다시 찾는다.
  await writeFile(join(folder, "src/none.ts"), "");
  const next = (status) => ({ threadId: listed.id, turn: { id: "made", status, error: null, startedAt: 3, completedAt: null, durationMs: null, items: [] } });
  gateway.sendAppServerNotification("turn/started", next("inProgress"));
  gateway.sendAppServerNotification("turn/completed", next("completed"));
  await page.getByTestId("item-agent").getByRole("link", { name: "none.ts", exact: true }).waitFor();
  await rm(join(folder, "src/none.ts"));
  console.log("PASS a file link opens the file at its line");
  await opens("폴더", `show ${join(folder, "src")}`);
  await opens(folder, `show ${folder}`);
  await opens(join(folder, "notes.md"), `show ${join(folder, "notes.md")}`);
  await opens("프로그램", `show ${join(folder, "setup.exe")}`);
  console.log("PASS folders and programs are only shown");

  const choose = async (id) => {
    await page.getByTestId("settings-open").click();
    const editors = page.getByTestId("settings-editor");
    await editors.selectOption(id);
    await page.locator("dialog.settings-modal[open]").getByRole("button", { name: "닫기" }).click();
  };
  await choose("cursor");
  await opens("절대", `${editor}:12`.replace("vscode:", "cursor:"));
  await choose("folder");
  await opens("절대", `show ${normalize(target)}`);
  await choose("auto");
  await opens("절대", `${editor}:12`);
  console.log("PASS a file opens in the chosen editor");
  await link("없음").click();
  await page.getByText("이 PC 에 없는 파일입니다.").waitFor();
  assert.deepEqual(await app.evaluate(() => globalThis.opened), []);
  console.log("PASS a missing file gives the reason");

  const memories = page.getByTestId("answer-memory");
  assert.equal(await memories.count(), 0);
  await page.getByTestId("answer-memory-toggle").filter({ hasText: "참고한 기억 2" }).click();
  assert.deepEqual(await memories.locator("li").evaluateAll((rows) => rows.map((row) => [...row.children].map((part) => part.textContent))), [["uses pnpm", "MEMORY.md 12–14줄"], ["gone.md 3줄"]]);
  if (process.env.AKRA_QA_SCREENSHOT_DIR) {
    await memories.scrollIntoViewIfNeeded();
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const shot = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(join(process.env.AKRA_QA_SCREENSHOT_DIR, "answer-memory.png"), Buffer.from(shot, "base64"));
  }
  await memories.getByRole("link", { name: "MEMORY.md" }).click();
  for (let i = 0; i < 50 && await app.evaluate(() => globalThis.opened.length) === 0; i += 1) await page.waitForTimeout(50);
  assert.match((await app.evaluate(() => globalThis.opened.splice(0))).join(), /^vscode:.*\/codex\/memories\/MEMORY\.md:12$/);
  await page.getByTestId("answer-memory-toggle").click();
  await memories.waitFor({ state: "detached" });
  console.log("PASS the cited memory opens at its line");

  // 사용자의 클립보드를 바꾸지 않는다.
  await page.evaluate(() => { navigator.clipboard.writeText = async (text) => { globalThis.copied = text; }; });
  await link("절대").click({ button: "right" });
  assert.equal(await page.getByTestId("conversation-menu-copy-link").count(), 0);
  await page.getByTestId("conversation-menu-copy-file").click();
  assert.equal(await page.evaluate(() => globalThis.copied), target);
  console.log("PASS the menu copies the file path");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
