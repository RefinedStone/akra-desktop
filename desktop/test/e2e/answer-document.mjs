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
const report = (result) => `# 주문 화면 점검\n\n결과: ${result}\n\n| 화면 | 상태 |\n| --- | --- |\n| 주문 | 정상 |\n| 결제 | 느림 |\n\n![그림](shot.png)\n\n자세한 내용은 [다음 문서](next.md)를 보세요. [변경](akra:panel/review) ![대화](akra:panel/graph)\n\n${Array.from({ length: 60 }, (_, index) => `${index + 1}. 점검 항목 ${index + 1}`).join("\n")}\n`;
await writeFile(join(folder, "docs/report.md"), report("처음"));
await writeFile(join(folder, "docs/next.md"), "---\nstatus: draft\n---\n# 다음 문서\n\n<script>alert(1)</script>\n");
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const turn = (id, status, items) => ({ id, status, error: null, startedAt: 1, completedAt: status === "completed" ? 2 : null, durationMs: null, items });
const turns = [turn("first", "completed", [
  { type: "userMessage", id: "u", clientId: null, content: [{ type: "text", text: "주문 화면을 점검하세요", text_elements: [] }] },
  { type: "agentMessage", id: "a", text: `점검을 마쳤습니다. [보고서](<${folder}/docs/report.md>)를 보세요. [줄](docs/report.md:3) [없는 문서](docs/none.md)`, phase: "final_answer", questions: null },
])];
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method) {
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, cwd: folder, turns: [] }, cwd: folder } };
    if (method === "thread/turns/list") return { result: { data: turns, nextCursor: null, backwardsCursor: null } };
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
    return [240, 90].map((width) => nativeImage.createFromBitmap(Buffer.alloc(width * 120 * 4, 160), { width, height: 120 }).toPNG().toString("base64"));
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
  // 글은 그대로이고 그림만 새것이다.
  gateway.sendAppServerNotification("turn/started", { threadId: listed.id, turn: turn("third", "inProgress", []) });
  await page.getByTestId("composer-interrupt").waitFor();
  await shoot(pixels[1]);
  gateway.sendAppServerNotification("turn/completed", { threadId: listed.id, turn: turn("third", "completed", []) });
  await page.waitForFunction(() => document.querySelector('[data-testid="answer-document"] [data-testid="answer-image"] img')?.naturalWidth === 90);
  assert.equal(await body.evaluate((element) => element.scrollTop), 200);
  console.log("PASS the document is read again when the turn ends, and the place stays");

  const place = `vscode://file/${folder.split("/").map((part, index) => (index === 0 ? part : encodeURIComponent(part))).join("/")}/docs`;
  await doc.getByTestId("answer-document-edit").click();
  await link("줄").click();
  await page.waitForTimeout(200);
  assert.deepEqual(await opened(), [`${place}/report.md`, `${place}/report.md:3`], "the editor is one click away, and a link to a line goes there");
  await doc.getByRole("link", { name: "다음 문서" }).click();
  await doc.getByRole("heading", { name: "다음 문서" }).waitFor();
  assert.equal(await doc.locator("script").count(), 0);
  assert.equal(await doc.locator("pre").textContent(), "status: draft\n", "the properties of a document are not a heading");
  await doc.getByTestId("answer-document-close").click();
  await page.getByTestId("documents-panel").waitFor();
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
