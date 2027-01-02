// 화면 시험: 답이 가리키는 마크다운 문서는 문서 패널에 그려진다. 읽으면서 다음 말을 쓸 수 있고, 턴이 끝나면 다시 읽는다.
// 편집기와 파일 관리자는 가짜이다. 가짜 Gateway 가 모든 요청에 답하고, 진짜 모델을 부르지 않는다.
import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-answer-document-"));
const folder = join(userData, "작업 공간").replaceAll("\\", "/");
await mkdir(join(folder, "docs"), { recursive: true });
const report = (result) => `# 주문 화면 점검\n\n결과: ${result}\n\n| 화면 | 상태 |\n| --- | --- |\n| 주문 | 정상 |\n| 결제 | 느림 |\n\n![그림](shot.png)\n\n자세한 내용은 [다음 문서](next.md)를 보세요. [같은 파일](../docs/./next.md) [변경](akra:panel/review) ![대화](akra:panel/graph)\n\n${Array.from({ length: 60 }, (_, index) => `${index + 1}. 점검 항목 ${index + 1}`).join("\n")}\n`;
await writeFile(join(folder, "docs/report.md"), report("처음"));
// 21 번째와 181 번째 줄의 글은 같다. 161 번째 줄부터는 160 번째 줄에 딸린 목록이다.
const LINES = Array.from({ length: 300 }, (_, index) => `${index > 160 ? "  " : ""}- ${index === 20 || index === 180 ? "주의" : `${index} 번째 줄${index % 100 === 50 ? "의 **결제** 화면" : ""}`}`);
const next = (added, inner = []) => writeFile(join(folder, "docs/next.md"), `---\nstatus: draft\n---\n# 다음 문서\n\n<script>alert(1)</script>\n\n![그림](shot.png)\n\n${added}${[...LINES.slice(0, 170), ...inner, ...LINES.slice(170)].join("\n")}\n\n\`\`\`\n${"긴 줄 ".repeat(60)}끝의 결제\n\`\`\`\n`);
await next("");
const chapter = (title) => `## ${title}\n\n${"이 장의 문단입니다.\n\n".repeat(60)}`;
await writeFile(join(folder, "docs/guide.md"), `# 안내\n\n[첫 장으로](#1-첫째-장) [둘째 장으로](guide.md#2-둘째-장) [없는 장으로](#3-셋째-장)\n\n${chapter("1. 첫째 장")}${chapter("2. 둘째 장")}[보고서로](report.md)\n`);
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const turn = (id, status, items) => ({ id, status, error: null, startedAt: 1, completedAt: status === "completed" ? 2 : null, durationMs: null, items });
const turns = [turn("first", "completed", [
  { type: "userMessage", id: "u", clientId: null, content: [{ type: "text", text: "주문 화면을 점검하세요", text_elements: [] }] },
  { type: "agentMessage", id: "a", text: `점검을 마쳤습니다. [보고서](<${folder}/docs/report.md>)를 보세요. [줄](docs/report.md:3) [없는 문서](docs/none.md) [둘째 장](docs/guide.md#2-%EB%91%98%EC%A7%B8-%EC%9E%A5)`, phase: "final_answer", questions: null },
])];
const threads = [{ ...listed, cwd: folder }, { ...listed, id: "other", name: "다른 대화", cwd: folder, updatedAt: listed.updatedAt - 100 }];
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : threads, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...threads.find(({ id }) => id === params.threadId), turns: [] }, cwd: folder } };
    if (method === "thread/turns/list") return { result: { data: params.threadId === "other" ? [] : turns, nextCursor: null, backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(userData, "data") };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const pixels = await app.evaluate(({ app: electronApp, nativeImage, shell }) => {
    globalThis.opened = [];
    electronApp.getApplicationNameForProtocol = () => "editor";
    shell.openExternal = async (url) => { globalThis.opened.push(url); };
    shell.showItemInFolder = (path) => { globalThis.opened.push(`show ${path}`); };
    return [[240, 120], [90, 120], [90, 300]].map(([width, height]) => nativeImage.createFromBitmap(Buffer.alloc(width * height * 4, 160), { width, height }).toPNG().toString("base64"));
  });
  const shoot = (png) => writeFile(join(folder, "docs/shot.png"), Buffer.from(png, "base64"));
  await shoot(pixels[0]);
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  const link = (name) => page.getByTestId("item-agent").getByRole("link", { name, exact: true });
  const doc = page.getByTestId("answer-document");
  const opened = () => app.evaluate(() => globalThis.opened.splice(0));

  await link("없는 문서").click();
  await page.getByText("이 PC 에 없는 파일입니다.").waitFor();
  assert.equal(await doc.count(), 0, "a missing document opens nothing");

  await link("보고서").click();
  await doc.getByRole("heading", { name: "주문 화면 점검" }).waitFor();
  await doc.getByRole("cell", { name: "느림" }).waitFor();
  await page.waitForFunction(() => document.querySelector('[data-testid="answer-document"] [data-testid="answer-image"] img')?.naturalWidth === 240);
  assert.deepEqual(await opened(), [], "no other app opens");
  assert.equal(await doc.getByTestId("akra-reference-link").count(), 0, "a file does not make buttons of the app");
  // 문서를 열면 초점은 문서에 있다. 누르지 않아도 Ctrl+A 는 문서의 글만 고른다.
  await page.keyboard.press("ControlOrMeta+a");
  assert.equal(await page.evaluate(() => getSelection().anchorNode.className), "answer-document-text");
  await page.getByTestId("composer-input").fill("결제 화면을 고치세요");
  if (process.env.AKRA_QA_SCREENSHOT_DIR) {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(join(process.env.AKRA_QA_SCREENSHOT_DIR, "answer-document.png"), Buffer.from(png, "base64"));
  }
  console.log("PASS a report opens beside the conversation, with its table and picture");

  // 모델이 문서나 그림을 고치면 턴이 끝날 때 새것이 보이고, 읽던 자리는 그대로이다. 턴이 시작할 때에도 읽으므로 그 뒤에 고친다.
  const body = doc.locator(".answer-document-text");
  await body.evaluate((element) => { element.scrollTop = 200; });
  await writeFile(join(folder, "docs/report.md"), report("도는 중"));
  gateway.sendAppServerNotification("turn/started", { threadId: listed.id, turn: turn("second", "inProgress", []) });
  await doc.getByText("결과: 도는 중").waitFor();
  await writeFile(join(folder, "docs/report.md"), report("고침"));
  gateway.sendAppServerNotification("turn/completed", { threadId: listed.id, turn: turn("second", "completed", []) });
  await doc.getByText("결과: 고침").waitFor();
  // 사람이 편집기에서 고치고 돌아왔다. 턴은 없다.
  await writeFile(join(folder, "docs/report.md"), report("편집기에서 고침"));
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await doc.getByText("결과: 편집기에서 고침").waitFor();
  // 글은 그대로이고 그림만 새것이다.
  gateway.sendAppServerNotification("turn/started", { threadId: listed.id, turn: turn("third", "inProgress", []) });
  await page.getByTestId("composer-interrupt").waitFor();
  await shoot(pixels[1]);
  gateway.sendAppServerNotification("turn/completed", { threadId: listed.id, turn: turn("third", "completed", []) });
  await page.waitForFunction(() => document.querySelector('[data-testid="answer-document"] [data-testid="answer-image"] img')?.naturalWidth === 90);
  assert.equal(await body.evaluate((element) => element.scrollTop), 200);
  console.log("PASS the document is read again when the turn ends, and the place stays");

  // 찾는 동안 문서를 다시 읽어도 표시와 보던 자리가 남는다.
  const bar = page.getByTestId("document-find"), field = bar.getByRole("textbox"), count = bar.getByRole("status");
  const currentText = () => page.evaluate(() => [...CSS.highlights.get("akra-find-document-current")].map((range) => [range.toString(), range.startContainer.isConnected]).flat());
  await body.press("F3");
  await field.fill("주문");
  assert.equal(await count.innerText(), "1/2");
  await body.press("F3");
  assert.equal(await count.innerText(), "2/2", "F3 steps through the document that has the focus");
  await body.press("Shift+F3");
  assert.equal(await count.innerText(), "1/2");
  await body.evaluate((element) => { element.scrollTop = 120; });
  gateway.sendAppServerNotification("turn/started", { threadId: listed.id, turn: turn("fourth", "inProgress", []) });
  await page.getByTestId("composer-interrupt").waitFor();
  await writeFile(join(folder, "docs/report.md"), report("주문을 고침"));
  gateway.sendAppServerNotification("turn/completed", { threadId: listed.id, turn: turn("fourth", "completed", []) });
  await count.filter({ hasText: "1/3" }).waitFor();
  assert.deepEqual([await currentText(), await body.evaluate((element) => element.scrollTop)], [["주문", true], 120]);
  // 크게 본 그림의 Esc 는 그림만 닫는다.
  await doc.getByTestId("answer-image").click();
  const large = page.locator("dialog:modal");
  await large.waitFor();
  await page.keyboard.press("Escape");
  await large.waitFor({ state: "detached" });
  assert.equal(await field.inputValue(), "주문", "the search stays behind a large picture");
  await field.press("Escape");
  await bar.waitFor({ state: "detached" });

  const place = `vscode://file/${folder.split("/").map((part, index) => (index === 0 ? part : encodeURIComponent(part))).join("/")}/docs`;
  await doc.getByTestId("answer-document-edit").click();
  await link("줄").click();
  await page.waitForTimeout(200);
  assert.deepEqual(await opened(), [`${place}/report.md`, `${place}/report.md:3`], "the editor is one click away, and a link to a line goes there");
  await doc.getByRole("link", { name: "다음 문서" }).click();
  await doc.getByRole("heading", { name: "다음 문서" }).waitFor();
  assert.equal(await doc.locator("script").count(), 0);
  assert.equal(await doc.locator("pre").first().textContent(), "status: draft\n", "the properties of a document are not a heading");

  // 문서를 열면 포커스가 문서에 있어서, 찾기도 문서에서 한다.
  assert.equal(await body.evaluate((element) => element === document.activeElement), true, "a document that opens has the focus");
  await page.keyboard.press("ControlOrMeta+f");
  await field.fill("화면");
  assert.equal(await count.innerText(), "1/3");
  assert.equal(await page.getByTestId("find-bar").count(), 0, "the search of the conversation stays closed");
  const marked = () => page.evaluate(() => {
    const [range] = CSS.highlights.get("akra-find-document-current") ?? [];
    const rect = range?.getBoundingClientRect(), view = document.querySelector(".answer-document-text").getBoundingClientRect();
    return { line: range?.startContainer.parentElement.closest("li, pre")?.innerText.trim().slice(-20), all: CSS.highlights.get("akra-find-document").size,
      seen: !!rect && rect.top >= view.top && rect.bottom <= view.bottom && rect.left >= view.left && rect.right <= view.right };
  });
  assert.deepEqual(await marked(), { line: "50 번째 줄의 결제 화면", all: 3, seen: true });
  await field.press("Enter");
  assert.deepEqual([await count.innerText(), (await marked()).line], ["2/3", "150 번째 줄의 결제 화면"]);
  if (process.env.AKRA_QA_SCREENSHOT_DIR) {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(join(process.env.AKRA_QA_SCREENSHOT_DIR, "document-find.png"), Buffer.from(png, "base64"));
  }
  // 다른 글을 찾으면 보던 자리의 뒤에서 시작한다. 굵은 글을 넘어서도 찾고, 코드의 옆에 숨은 글도 보인다.
  await field.fill("줄의 결제 화면");
  assert.deepEqual([await count.innerText(), (await marked()).line], ["2/3", "150 번째 줄의 결제 화면"]);
  await field.fill("끝의 결제");
  assert.deepEqual([await count.innerText(), (await marked()).seen], ["1/1", true]);
  await field.fill("화면");
  assert.equal(await count.innerText(), "1/3", "nothing is behind the last code, so the search is at the start again");
  await field.press("Shift+Enter");
  assert.equal(await count.innerText(), "3/3");
  await field.press("Enter");
  assert.equal(await count.innerText(), "1/3");
  await field.fill("없는 글");
  assert.equal(await count.innerText(), "없음");
  await field.press("Escape");
  await bar.waitFor({ state: "detached" });
  assert.deepEqual(await page.evaluate(() => [CSS.highlights.has("akra-find-document"), document.activeElement.className]), [false, "answer-document-text"]);
  // 입력창에서는 앞과 같이 대화에서 찾는다.
  await page.getByTestId("composer-input").click();
  await page.keyboard.press("ControlOrMeta+f");
  await page.getByTestId("find-bar").waitFor();
  assert.equal(await bar.count(), 0);
  await page.keyboard.press("Escape");
  await page.getByTestId("find-bar").waitFor({ state: "detached" });
  await doc.getByTestId("answer-document-find").click();
  await field.fill("다음 문서");
  assert.equal(await count.innerText(), "1/1");
  console.log("PASS the search works in the document that the person reads");

  // 읽다가 다른 탭, 앞 문서, 다른 대화에 갔다 와도 읽던 줄이 그대로 있다.
  const line = doc.locator("li").filter({ hasText: /^주의$/ }).nth(1);
  const topOf = async () => (await line.boundingBox()).y - (await body.boundingBox()).y;
  await line.evaluate((element) => element.scrollIntoView({ block: "start" }));
  await body.evaluate((element) => { element.scrollTop += 3; });
  const before = await topOf();
  assert.ok(before > -10 && before < 0, `the line is at the upper edge: ${before}px`);
  const stays = async (when, pictureHeight = 120) => {
    await line.waitFor();
    await page.waitForFunction((height) => document.querySelector('[data-testid="answer-document"] [data-testid="answer-image"] img')?.naturalHeight === height, pictureHeight);
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
    const now = await topOf();
    assert.ok(Math.abs(now - before) <= 1, `${when}: the line was at ${before}px and is at ${now}px`);
  };
  const tab = (name) => page.locator(".panel-tab-items button").filter({ hasText: name }).first().click();
  await tab("변경");
  await doc.waitFor({ state: "detached" });
  await tab("문서");
  await stays("after another tab");
  // 그사이에 위에 글이 늘었고, 위의 그림은 커졌고 글보다 늦게 온다.
  await app.evaluate(({ ipcMain }) => {
    const read = ipcMain._invokeHandlers.get("akra:read-answer-image");
    ipcMain.removeHandler("akra:read-answer-image");
    ipcMain.handle("akra:read-answer-image", async (...request) => { await new Promise((resolve) => setTimeout(resolve, 500)); return read(...request); });
  });
  await tab("변경");
  await doc.waitFor({ state: "detached" });
  await next("새 문단입니다.\n\n".repeat(100), Array.from({ length: 10 }, (_, index) => `  - 새 항목 ${index}`));
  await shoot(pixels[2]);
  await tab("문서");
  await stays("after a change of the document", 300);
  await next("");
  const back = doc.getByTestId("answer-document-close");
  assert.equal(await back.getAttribute("title"), "앞 문서로: report.md");
  await back.click();
  await doc.getByRole("heading", { name: "주문 화면 점검" }).waitFor();
  await doc.getByRole("link", { name: "같은 파일" }).click();
  await stays("after the document before it", 300);
  await page.getByTestId("thread-entry").filter({ hasText: "다른 대화" }).click();
  await page.getByTestId("documents-panel").waitFor();
  const own = page.getByTestId("thread-entry").filter({ hasNotText: "다른 대화" }).first();
  await own.click();
  await stays("after another conversation", 300);
  assert.equal(await page.evaluate(() => document.activeElement.dataset.testid), "composer-input", "a document that comes back does not take the focus");
  console.log("PASS the place in a document stays, and the button goes back to the document before it");

  await back.click();
  await doc.getByRole("heading", { name: "주문 화면 점검" }).waitFor();
  assert.equal(await back.getAttribute("title"), "관련 문서 목록");
  await back.click();
  await page.getByTestId("documents-panel").waitFor();

  // 제목을 가리키는 링크는 그 제목으로 간다. 문서 안의 차례도 같다.
  const atTop = (title) => page.waitForFunction((name) => {
    const heading = [...document.querySelectorAll(".answer-document-text h2")].find((each) => each.textContent === name);
    return heading && Math.abs(heading.getBoundingClientRect().top - document.querySelector(".answer-document-text").getBoundingClientRect().top) < 30;
  }, title);
  await link("둘째 장").click();
  await atTop("2. 둘째 장");
  await body.evaluate((element) => { element.scrollTop += 300; });
  const read = await body.evaluate((element) => element.scrollTop);
  await tab("변경");
  await doc.waitFor({ state: "detached" });
  await tab("문서");
  await doc.getByRole("heading", { name: "2. 둘째 장" }).waitFor();
  assert.ok(Math.abs(await body.evaluate((element) => element.scrollTop) - read) <= 1, "the place that the person read, not the heading again");
  await body.evaluate((element) => { element.scrollTop = 0; });
  await doc.getByRole("link", { name: "첫 장으로" }).click();
  await atTop("1. 첫째 장");
  await doc.getByRole("link", { name: "둘째 장으로" }).evaluate((element) => element.click());
  await atTop("2. 둘째 장");
  const there = await body.evaluate((element) => element.scrollTop);
  await doc.getByRole("link", { name: "없는 장으로" }).evaluate((element) => element.click());
  await page.locator(".toast").filter({ hasText: "이 문서에 '3-셋째-장' 제목이 없습니다." }).waitFor();
  assert.equal(await body.evaluate((element) => element.scrollTop), there, "a heading that is not there does not move the text");
  assert.equal(await back.getAttribute("title"), "관련 문서 목록", "a link in the same document is not another document");
  console.log("PASS a link to a heading goes to that heading");

  await link("보고서").click();
  await doc.waitFor();
  await page.getByRole("button", { name: "현황판", exact: true }).click();
  await doc.waitFor({ state: "detached" });
  console.log("PASS a link in the document opens there, and another view closes it");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
