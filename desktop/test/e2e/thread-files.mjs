// 화면 시험: 답이 가리킨 이 PC 의 파일이 문서 패널에 모인다. 앞의 대화를 더 읽으면 그 파일도 보인다. 누르면 답의 링크처럼 열린다.
// 편집기와 파일 관리자는 가짜이다. 가짜 Gateway 가 모든 요청에 답하고, 진짜 모델을 부르지 않는다.
import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";
import { clickTool } from "./fixtures/toolMenu.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-thread-files-"));
const folder = join(userData, "작업 공간").replaceAll("\\", "/");
await mkdir(join(folder, "7월"), { recursive: true });
await mkdir(join(folder, "8월"));
await writeFile(join(folder, "8월/report.md"), "# 8월 보고서\n");
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const turn = (id, question, answer, status = "completed") => ({ id, status, error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [
  { type: "userMessage", id: `${id}-u`, clientId: null, content: [{ type: "text", text: question, text_elements: [] }] },
  { type: "agentMessage", id: `${id}-a`, text: answer, phase: "final_answer", questions: null },
] });
// 최근 답이 길어서, 대화가 앞의 턴을 저절로 읽지 않는다.
const recent = [
  turn("t3", "그림도 주세요", `[주문 화면](<${folder}/8월/order.png>)입니다. 고친 곳은 [app.ts](<${folder}/app.ts:12>)입니다.`),
  turn("t2", "8월 보고서를 쓰세요", `[8월 보고서](<${folder}/8월/report.md>)와 [시연 영상](8월/demo.mp4)입니다.\n\n${Array.from({ length: 80 }, (_, line) => `줄 ${line}`).join("\n\n")}`),
];
const older = [turn("t1", "7월 보고서를 쓰세요", `[7월 보고서](<${folder}/7월/report.md>)입니다. [초안](<${folder}/8월/report.md>)도 있습니다.`)];
let failOlder = true;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, cwd: folder, turns: [] }, cwd: folder } };
    if (method === "thread/turns/list" && params.cursor && failOlder) return { error: { code: -32000, message: "기록을 읽지 못했습니다" } };
    if (method === "thread/turns/list") return { result: params.cursor ? { data: older, nextCursor: null, backwardsCursor: null } : { data: recent, nextCursor: "older", backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(userData, "data") };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const png = await app.evaluate(({ nativeImage, shell }) => {
    shell.openExternal = async () => { throw new Error("opened another app"); };
    shell.showItemInFolder = () => undefined;
    return nativeImage.createFromBitmap(Buffer.alloc(240 * 120 * 4, 160), { width: 240, height: 120 }).toPNG().toString("base64");
  });
  await writeFile(join(folder, "8월/order.png"), Buffer.from(png, "base64"));
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("item-agent").getByText("주문 화면").waitFor();

  await clickTool(page, "documents-toggle");
  const groups = () => page.getByTestId("thread-files").evaluateAll((sections) => sections.map((section) => [section.querySelector("h3").textContent, ...[...section.querySelectorAll("li")].map((row) => [...row.children].map((part) => part.textContent).join(" | "))]));
  const more = page.getByTestId("thread-files-older");
  await page.getByTestId("thread-files").first().waitFor();
  assert.deepEqual((await groups())[0], ["문서 (1)", "8월 보고서 | 8월/report.md"]);
  await more.click();
  await page.getByTestId("documents-panel").getByRole("alert").filter({ hasText: "기록을 읽지 못했습니다" }).waitFor();
  failOlder = false;
  await more.filter({ hasText: "다시 시도" }).click();
  await more.waitFor({ state: "detached" });
  assert.deepEqual(await groups(), [
    ["문서 (2)", "8월 보고서 | 8월/report.md", "7월 보고서 | 7월/report.md"],
    ["영상과 소리 (1)", "시연 영상 | 8월/demo.mp4"],
    ["그림 (1)", "주문 화면 | 8월/order.png"],
  ]);
  assert.equal((await page.getByTestId("documents-toggle").innerText()).trim(), "문서 4");
  if (process.env.AKRA_QA_SCREENSHOT_DIR) {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const shot = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(join(process.env.AKRA_QA_SCREENSHOT_DIR, "thread-files.png"), Buffer.from(shot, "base64"));
  }
  console.log("PASS the panel lists the files of the answers, with the older conversation");

  const row = (name) => page.getByTestId("thread-file").getByRole("link", { name, exact: true });
  await row("주문 화면").click();
  await page.waitForFunction(() => document.querySelector('[data-testid="picture-view"] img')?.naturalWidth === 240);
  await page.keyboard.press("Escape");
  await page.getByTestId("picture-view").waitFor({ state: "detached" });
  await row("8월 보고서").click();
  await page.getByTestId("answer-document").getByRole("heading", { name: "8월 보고서" }).waitFor();
  await page.getByTestId("answer-document-close").click();
  await row("7월 보고서").click();
  await page.getByText("이 PC 에 없는 파일입니다.").waitFor();
  console.log("PASS a file opens like a link in an answer, and the reader goes back to the list");

  gateway.sendAppServerNotification("turn/started", { threadId: listed.id, turn: { ...turn("t4", "", ""), status: "inProgress", items: [] } });
  await page.getByTestId("composer-interrupt").waitFor();
  const last = turn("t4", "9월 보고서를 쓰세요", "[9월 보고서](9월/report.md)입니다.");
  gateway.sendAppServerNotification("turn/completed", { threadId: listed.id, turn: last });
  await row("9월 보고서").waitFor();
  assert.deepEqual((await groups())[0].slice(0, 2), ["문서 (3)", "9월 보고서 | 9월/report.md"]);
  console.log("PASS a file of a new answer comes first");

  // Claude 는 만든 문서를 링크가 아니라 코드로 적는다.
  await mkdir(join(folder, "9월"));
  await writeFile(join(folder, "9월/summary.md"), "# 9월 요약\n");
  gateway.sendAppServerNotification("turn/started", { threadId: listed.id, turn: { ...turn("t5", "", ""), status: "inProgress", items: [] } });
  await page.getByTestId("composer-interrupt").waitFor();
  gateway.sendAppServerNotification("turn/completed", { threadId: listed.id, turn: turn("t5", "요약도 쓰세요", "`9월/summary.md` 를 썼습니다. `9월/none.md` 는 쓰지 않았습니다.") });
  await row("summary.md").waitFor();
  assert.deepEqual((await groups())[0].slice(0, 3), ["문서 (4)", "summary.md | 9월/summary.md", "9월 보고서 | 9월/report.md"]);
  // 답이 끝난 뒤에 생긴 파일은 "새로 고침" 이 찾는다.
  await writeFile(join(folder, "9월/none.md"), "# 나중에\n");
  await page.getByTestId("documents-refresh").click();
  await row("none.md").waitFor();
  await row("summary.md").click();
  await page.getByTestId("answer-document").getByRole("heading", { name: "9월 요약" }).waitFor();
  console.log("PASS a document that an answer names as code is in the list, when it is on this PC");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
