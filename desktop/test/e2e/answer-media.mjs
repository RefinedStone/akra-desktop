// 화면 시험: 답의 영상, 소리, 그림 링크는 앱의 큰 화면에 열린다. 재생할 수 없는 파일은 파일 관리자에서 볼 수 있다.
// 편집기와 파일 관리자는 가짜이다. 가짜 Gateway 가 모든 요청에 답하고, 진짜 모델을 부르지 않는다. 소리는 끈다.
import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-answer-media-"));
const folder = join(userData, "작업 공간").replaceAll("\\", "/");
await mkdir(folder);
// 320x180, 4초, 소리 없는 H.264 영상이다 (ffmpeg 의 단색 화면).
const MP4 = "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";
await writeFile(join(folder, "결과 영상.mp4"), Buffer.from(MP4, "base64"));
for (const name of ["broken.mp4", "report.html", "run.cmd"]) await writeFile(join(folder, name), "not a video");
// 60초의 조용한 소리이다. 재생기가 전부 읽지 않아도 끝으로 갈 수 있어야 한다.
const samples = 8_000 * 60;
const wav = Buffer.alloc(44 + samples, 128);
wav.write("RIFF", 0); wav.writeUInt32LE(36 + samples, 4); wav.write("WAVEfmt ", 8); wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22);
wav.writeUInt32LE(8_000, 24); wav.writeUInt32LE(8_000, 28); wav.writeUInt16LE(1, 32); wav.writeUInt16LE(8, 34); wav.write("data", 36); wav.writeUInt32LE(samples, 40);
await writeFile(join(folder, "voice.wav"), wav);
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const turns = [{ id: "first", status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [
  { type: "userMessage", id: "u", clientId: null, content: [{ type: "text", text: "영상을 만드세요", text_elements: [] }] },
  { type: "agentMessage", id: "a", text: `[영상](<${folder}/결과 영상.mp4>) [소리](voice.wav) [그림](shot.png) [망가진 영상](broken.mp4) [없는 영상](none.mp4) [페이지](report.html) [실행](run.cmd)`, phase: "final_answer", questions: null },
] }];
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
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, "--mute-audio", ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const pixels = await app.evaluate(({ nativeImage, shell }) => {
    globalThis.opened = [];
    shell.openExternal = async (url) => { globalThis.opened.push(url); };
    shell.showItemInFolder = (path) => { globalThis.opened.push(`show ${path.split(/[\\/]/).at(-1)}`); };
    return nativeImage.createFromBitmap(Buffer.alloc(240 * 120 * 4, 160), { width: 240, height: 120 }).toPNG().toString("base64");
  });
  await writeFile(join(folder, "shot.png"), Buffer.from(pixels, "base64"));
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  const link = (name) => page.getByTestId("item-agent").getByRole("link", { name, exact: true });
  const view = page.getByTestId("picture-view");
  const video = page.getByTestId("answer-video");
  const opened = () => app.evaluate(() => globalThis.opened.splice(0));
  const close = async () => { await page.keyboard.press("Escape"); await view.waitFor({ state: "detached" }); };

  await link("영상").click();
  await page.waitForFunction(() => { const { videoWidth, duration } = document.querySelector('[data-testid="answer-video"]') ?? {}; return videoWidth === 320 && Math.round(duration) === 4; });
  await page.waitForFunction(() => document.querySelector('[data-testid="answer-video"]').currentTime > 0);
  assert.equal(await view.getByText("결과 영상.mp4", { exact: true }).count(), 1);
  assert.deepEqual(await opened(), [], "no other app opens");
  if (process.env.AKRA_QA_SCREENSHOT_DIR) {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(join(process.env.AKRA_QA_SCREENSHOT_DIR, "answer-media.png"), Buffer.from(png, "base64"));
  }
  await video.click();
  assert.equal(await view.count(), 1, "a click on the video does not close it");
  await close();
  console.log("PASS a video link plays in the app");

  await link("소리").click();
  await page.waitForFunction(() => Math.round(document.querySelector('[data-testid="answer-video"]')?.duration ?? 0) === 60);
  await video.evaluate((element) => { element.pause(); element.currentTime = 50; });
  await page.waitForFunction(() => { const element = document.querySelector('[data-testid="answer-video"]'); return !element.seeking && Math.round(element.currentTime) === 50; });
  await close();
  console.log("PASS a sound can start from any place");

  await link("그림").click();
  await page.waitForFunction(() => document.querySelector('[data-testid="picture-view"] img')?.naturalWidth === 240);
  await view.locator("img").click();
  await view.waitFor({ state: "detached" });
  await link("망가진 영상").click();
  await view.getByRole("alert").waitFor();
  await page.getByTestId("picture-reveal").click();
  await page.waitForTimeout(200);
  assert.deepEqual(await opened(), ["show broken.mp4"]);
  await close();
  await link("없는 영상").click();
  await page.getByText("이 PC 에 없는 파일입니다.").waitFor();
  assert.equal(await view.count(), 0);
  console.log("PASS a picture link opens large, and a file that cannot play says so");

  await link("페이지").click();
  await link("실행").click();
  await page.waitForTimeout(200);
  assert.deepEqual(await opened(), [`file:///${encodeURI(folder.replace(/^\//, ""))}/report.html`, "show run.cmd"]);
  console.log("PASS a page opens in the browser, and a script is only shown");

  // 주소를 모르면 읽지 못한다. 화면도 다른 파일을 읽지 못한다.
  const guess = (src) => page.evaluate((address) => new Promise((done) => {
    const element = document.createElement("video"); element.onerror = () => done("refused"); element.onloadedmetadata = () => done("read"); element.src = address;
  }), src);
  assert.equal(await guess("akra-media://00000000-0000-4000-8000-000000000000/"), "refused");
  assert.equal(await guess(`file:///${folder}/voice.wav`), "refused");
  console.log("PASS only a file that main has checked is served");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
