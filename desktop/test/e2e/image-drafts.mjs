// 화면 시험: 붙인 이미지는 글의 초안처럼 스레드마다 남고, 새 스레드의 첫 메시지에도 붙는다. 실제 codex 와 턴은 쓰지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";
import { pickOption } from "./fixtures/composerBar.mjs";
import { exitAsk } from "./fixtures/exitAsk.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-image-drafts-"));
const recorded = JSON.parse(JSON.parse((await readFile(fake.THREAD_START_RECORDING, "utf8")).split(/\r?\n/)[1]).text).result.thread;
const work = join(await realpath(userData), "work");
await mkdir(work);
await writeFile(join(work, "my notes.txt"), "notes");
await writeFile(join(userData, "outside.log"), "log");
const thread = (id) => ({ ...recorded, id, sessionId: id, name: `스레드 ${id}`, cwd: work, turns: [] });
const starts = [];
let created = 0;
let refuseTurn = false;
let holdTurn = null;
let holdPage = null;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: [thread("a"), thread("b")], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: thread(params.threadId) } };
    if (method === "thread/turns/list") return { ...(holdPage && { replyAfter: holdPage }), result: { data: [], nextCursor: null, backwardsCursor: null } };
    if (method === "config/read") return { result: { origins: {}, layers: null, config: { model: null, model_reasoning_effort: null, approval_policy: "on-request", sandbox_mode: "workspace-write" } } };
    if (method === "thread/start") {
      created += 1;
      return { result: { thread: thread(`new-${created}`), model: "m", modelProvider: "openai", serviceTier: null, disabledPluginIds: [], cwd: work, instructionSources: [], approvalPolicy: "untrusted", approvalsReviewer: "user", sandbox: { type: "readOnly", networkAccess: false }, reasoningEffort: "low" } };
    }
    if (method === "turn/start") {
      if (refuseTurn) return { ...(holdTurn && { replyAfter: holdTurn }), error: { code: -32000, message: holdTurn ? "늦은 거절" : "모의 거절" } };
      starts.push(params);
      return { result: { turn: { id: `turn-${starts.length}`, itemsView: "full", status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1, items: [] } } };
    }
    if (method === "thread/unsubscribe") return { result: { status: "unsubscribed" } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  const composer = page.getByTestId("composer-input");
  const names = () => page.locator('[data-testid="attachments"] img').evaluateAll((images) => images.map((image) => image.alt));
  const shows = (expected) => page.waitForFunction((list) => JSON.stringify([...document.querySelectorAll('[data-testid="attachments"] img')].map((image) => image.alt)) === list, JSON.stringify(expected));
  const open = async (id) => {
    await page.getByTestId("thread-entry").filter({ hasText: `스레드 ${id}` }).click();
    await page.locator(".top-title").filter({ hasText: `스레드 ${id}` }).waitFor();
    await page.locator('[data-testid="composer-input"]:enabled').waitFor();
  };
  const give = (event, name) => page.evaluate(([type, file]) => {
    const png = atob("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=");
    const data = new DataTransfer();
    data.items.add(new File([Uint8Array.from(png, (letter) => letter.charCodeAt(0))], file, { type: "image/png" }));
    if (type === "paste") document.querySelector('[data-testid="composer-input"]').dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
    else document.querySelector("h1").dispatchEvent(new DragEvent("drop", { dataTransfer: data, bubbles: true, cancelable: true }));
  }, [event, name]);

  await open("a");
  await composer.fill("a 의 글");
  // 표 프로그램은 고른 칸의 글과 그 그림을 함께 준다. 글은 브라우저가 입력창에 넣는다.
  assert.equal(await composer.evaluate((input) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", "이름\t금액\r\n가\t100\r\n");
    clipboardData.items.add(new File(["x"], "image.png", { type: "image/png" }));
    return input.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  }), true, "a copied table is pasted as text");
  await give("paste", "a.png");
  await shows(["a.png"]);
  await open("b");
  assert.deepEqual(await names(), [], "the images stay with their thread");
  // 읽기가 끝나기 전에 옮겨도 고른 스레드에 붙는다.
  await page.evaluate(() => {
    const read = FileReader.prototype.readAsDataURL;
    FileReader.prototype.readAsDataURL = function (file) {
      FileReader.prototype.readAsDataURL = read;
      globalThis.finishRead = () => read.call(this, file);
    };
  });
  await give("paste", "b.png");
  await open("a");
  await page.evaluate(() => globalThis.finishRead());
  assert.equal(await composer.inputValue(), "a 의 글");
  await shows(["a.png"]);
  await open("b");
  await shows(["b.png"]);
  assert.deepEqual(starts, []);
  console.log("PASS images wait in the draft of their thread");

  // 긴 대화는 여는 데 몇 초가 걸린다. 누른 뒤 바로 친 글과 붙인 그림을 잃지 않는다. 보내기만 연 뒤에 된다.
  let opened;
  holdPage = new Promise((resolve) => { opened = resolve; });
  await page.getByTestId("thread-entry").filter({ hasText: "스레드 a" }).click();
  await page.waitForFunction(() => document.activeElement?.getAttribute("data-testid") === "composer-input");
  assert.equal(await composer.inputValue(), "a 의 글", "the draft is there before the conversation is read");
  await page.keyboard.press("Control+End");
  await page.keyboard.type(" 에 이어서");
  await give("paste", "early.png");
  await shows(["a.png", "early.png"]);
  await page.getByTestId("composer-add").click();
  await page.getByTestId("add-image").waitFor();
  await page.getByTestId("image-picker").setInputFiles({ name: "chosen.png", mimeType: "image/png", buffer: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=", "base64") });
  await shows(["a.png", "early.png", "chosen.png"]);
  await page.keyboard.press("Escape");
  await composer.focus();
  await page.keyboard.press("Enter");
  const wait = page.locator(".composer-area .error");
  await wait.filter({ hasText: "대화를 여는 중입니다" }).waitFor();
  opened();
  holdPage = null;
  await wait.waitFor({ state: "detached" });
  assert.equal(await composer.inputValue(), "a 의 글 에 이어서");
  assert.equal(await composer.evaluate((input) => document.activeElement === input), true);
  assert.deepEqual(starts, [], "nothing is sent by itself");
  await page.getByTestId("attachment-remove").last().click();
  await shows(["a.png", "early.png"]);
  await page.getByTestId("attachment-remove").last().click();
  // 여는 동안 다른 칸으로 간 사람의 포커스는 가져오지 않는다.
  holdPage = new Promise((resolve) => { opened = resolve; });
  await page.getByTestId("thread-entry").filter({ hasText: "스레드 b" }).click();
  await page.waitForFunction(() => document.activeElement?.getAttribute("data-testid") === "composer-input");
  await page.getByTestId("project-toggle").first().focus();
  opened();
  holdPage = null;
  await page.locator('[data-testid="composer-send"]:enabled').waitFor();
  assert.equal(await page.getByTestId("project-toggle").first().evaluate((toggle) => document.activeElement === toggle), true);
  await shows(["b.png"]);
  console.log("PASS a draft can be written while the conversation opens");

  // 글의 초안은 앱을 다시 켜도 남지만 이미지와 2만 자가 넘는 글은 남지 않는다.
  for (const kind of ["close", "reload"]) assert.match(await exitAsk(app, kind), /보내지 않은 이미지(?!, 이 창에만 있는 초안)/);
  await composer.fill("긴 기록 ".repeat(4_001));
  assert.match(await exitAsk(app, "close"), /보내지 않은 이미지, 이 창에만 있는 초안/);
  await composer.fill("");
  assert.doesNotMatch(await exitAsk(app, "close"), /초안/);
  console.log("PASS the app asks before images and a long draft are lost");

  // 이미지가 아닌 파일은 경로를 글에 넣는다. 작업 폴더 안의 파일은 그 폴더에서 시작하는 경로이다.
  const outside = join(await realpath(userData), "outside.log");
  await page.evaluate(() => document.body.append(Object.assign(document.createElement("input"), { type: "file", id: "real-file", multiple: true, hidden: true })));
  await page.locator("#real-file").setInputFiles([join(work, "my notes.txt"), outside]);
  const drag = (type) => page.evaluate((name) => {
    const dataTransfer = new DataTransfer();
    for (const file of document.getElementById("real-file").files) dataTransfer.items.add(file);
    dataTransfer.items.add(new File(["x"], "memory only.txt", { type: "text/plain" }));
    document.querySelector(".conversation, .main-view").dispatchEvent(new DragEvent(name, { dataTransfer, bubbles: true, cancelable: true }));
  }, type);
  await composer.fill("읽고 요약해 주세요");
  await composer.evaluate((input) => input.setSelectionRange(0, 0));
  await drag("dragover");
  await page.getByTestId("composer-drop").waitFor();
  if (process.env.SHOT) for (let each = 0; each < 3; each += 1) {
    await page.waitForTimeout(150);
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    writeFileSync(`${process.env.SHOT}-drop.png`, Buffer.from(png, "base64"));
  }
  await drag("drop");
  await page.getByTestId("composer-drop").waitFor({ state: "detached" });
  const path = /\s/.test(outside) ? `"${outside}"` : outside;
  await page.waitForFunction((expected) => document.querySelector('[data-testid="composer-input"]').value === expected, `"my notes.txt" ${path} 읽고 요약해 주세요`);
  await page.getByText("PNG, JPEG, WebP, GIF 이미지만 첨부할 수 있습니다: memory only.txt").waitFor();
  await page.keyboard.type("를 ");
  assert.equal(await composer.inputValue(), `"my notes.txt" ${path} 를 읽고 요약해 주세요`, "typing goes on after the paths");
  assert.deepEqual(await names(), ["b.png"]);
  console.log("PASS dropped files put their paths in the draft");

  // 앞에 뜬 창에 놓은 파일은 뒤에 있는 대화의 초안을 바꾸지 않는다.
  await page.getByTestId("settings-open").click();
  const prevented = await page.getByTestId("settings").evaluate((settings) => {
    const dataTransfer = new DataTransfer();
    for (const file of document.getElementById("real-file").files) dataTransfer.items.add(file);
    return !settings.dispatchEvent(new DragEvent("drop", { dataTransfer, bubbles: true, cancelable: true }));
  });
  assert.equal(prevented, false, "the composer does not take a file that was dropped on a dialog");
  await page.getByTestId("settings").getByTitle("닫기").click();
  assert.equal(await composer.inputValue(), `"my notes.txt" ${path} 를 읽고 요약해 주세요`);
  console.log("PASS a file dropped on a dialog does not change the draft behind it");

  await page.getByTestId("new-thread").first().click();
  await page.getByTestId("home").waitFor();
  await give("drop", "home.png");
  await give("paste", "home2.png");
  await shows(["home.png", "home2.png"]);
  if (process.env.SHOT) for (let each = 0; each < 3; each += 1) {
    await page.waitForTimeout(150);
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    writeFileSync(process.env.SHOT, Buffer.from(png, "base64"));
  }
  refuseTurn = true;
  await composer.fill("이 화면을 고쳐 주세요");
  await page.getByTestId("composer-send").click();
  await page.getByText("첫 메시지를 보내지 못했습니다: 모의 거절").waitFor();
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "이 화면을 고쳐 주세요");
  await shows(["home.png", "home2.png"]);
  refuseTurn = false;
  await page.getByTestId("new-thread").first().click();
  await page.getByTestId("home").waitFor();
  assert.deepEqual([await composer.inputValue(), await names()], ["", []], "the draft moved to the new thread");
  console.log("PASS a refused first message keeps its images in the new thread");

  // 거절을 기다리는 동안 새 스레드에 이미지를 붙이면, 두 초안을 섞지 않고 처음 화면의 초안을 남긴다.
  let release;
  holdTurn = new Promise((resolve) => { release = resolve; });
  refuseTurn = true;
  await give("paste", "waits.png");
  await shows(["waits.png"]);
  // 권한 창의 첫 줄이 상단 막대 밑으로 들어가면 여기서 누르지 못한다.
  await pickOption(page, "next-turn-policy", "readOnly");
  await composer.fill("기다리는 글");
  await page.getByTestId("composer-send").click();
  await page.getByTestId("home").waitFor({ state: "detached" });
  await page.locator('[data-testid="composer-input"]:enabled').waitFor();
  await give("paste", "newer.png");
  await shows(["newer.png"]);
  release();
  await page.getByText("첫 메시지를 보내지 못했습니다: 늦은 거절").waitFor();
  await shows(["newer.png"]);
  await page.getByTestId("new-thread").first().click();
  await page.getByTestId("home").waitFor();
  assert.deepEqual([await composer.inputValue(), await names()], ["기다리는 글", ["waits.png"]]);
  // 글과 함께 고른 권한도 남는다. 기본 권한으로 돌아가면 다시 보낸 글이 고른 것보다 넓은 권한으로 돈다.
  const permission = page.getByTestId("next-turn-policy");
  await permission.filter({ hasText: "읽기 전용" }).waitFor();
  await page.getByTestId("attachment-remove").click();
  await shows([]);
  await page.getByTestId("toast-action").click();
  await shows(["waits.png"]);
  await page.getByTestId("attachment-remove").click();
  refuseTurn = false;
  console.log("PASS images added while a refusal is on its way are not mixed");

  await give("paste", "first.png");
  await shows(["first.png"]);
  await composer.fill("새로 시작");
  await page.getByTestId("composer-send").click();
  for (let attempt = 0; attempt < 200 && starts.length === 0; attempt += 1) await page.waitForTimeout(50);
  assert.deepEqual(starts.map(({ threadId, input }) => [threadId, input.map((item) => item.type === "image" ? item.url.slice(0, 22) : item.text)]),
    [["new-3", ["새로 시작", "data:image/png;base64,"]]]);
  assert.deepEqual(starts[0].sandboxPolicy, { type: "readOnly", networkAccess: false }, "the text is sent with the permission that was chosen for it");
  await page.getByTestId("new-thread").first().click();
  await page.getByTestId("home").waitFor();
  assert.deepEqual([await composer.inputValue(), await names()], ["", []]);
  console.log("PASS the first message of a new thread takes images");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}
