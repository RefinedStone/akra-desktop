// 화면 시험: 작업하며 본 그림을 한자리에 펼치고, 큰 화면에서 화살표 키로 넘긴다. 없는 파일은 수만 말하고, 읽지 못한 파일은 이름이 남는다.
// 가짜 Gateway 가 모든 요청에 답하고, 진짜 모델을 부르지 않는다.
import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-seen-pictures-"));
const folder = join(userData, "work");
await mkdir(folder);
const PICTURES = 26;
const names = Array.from({ length: PICTURES }, (_, index) => `shot-${index + 1}.png`);
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const view = (name, id = name) => ({ type: "imageView", id, path: join(folder, name) });
const turn = (id, items) => ({ id, status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [
  { type: "userMessage", id: `${id}-u`, clientId: null, content: [{ type: "text", text: "화면을 확인하세요", text_elements: [] }] },
  ...items,
  { type: "agentMessage", id: `${id}-a`, text: "확인했습니다. ![첫 화면](shot-1.png) ![둘째 화면](shot-2.png)", phase: "final_answer", memoryCitation: null },
] });
const turns = [
  turn("first", [{ type: "agentMessage", id: "c", text: "화면을 봅니다.", phase: "commentary", memoryCitation: null }, ...names.map((name) => view(name)), view("shot-1.png", "again"), view("gone.png"), view("broken.png")]),
  turn("second", [{ type: "commandExecution", id: "cmd", command: "npm test", cwd: folder, processId: null, source: "agent", status: "completed", commandActions: [], aggregatedOutput: "ok", exitCode: 0, durationMs: 5 }]),
];
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method) {
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, cwd: folder, turns: [] }, cwd: folder } };
    if (method === "thread/turns/list") return { result: { data: [...turns].reverse(), nextCursor: null, backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(userData, "data") };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  // 너비가 서로 달라서 어느 그림이 열렸는지 안다.
  const pixels = await app.evaluate(({ nativeImage }, count) => Array.from({ length: count }, (_, index) => {
    const size = { width: 300 + index, height: 200 };
    return nativeImage.createFromBitmap(Buffer.alloc(size.width * size.height * 4, 90 + index * 5), size).toPNG().toString("base64");
  }), PICTURES);
  await writeFile(join(folder, "broken.png"), "not a picture");
  await Promise.all(names.map((name, index) => writeFile(join(folder, name), Buffer.from(pixels[index], "base64"))));
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();

  const toggle = page.getByTestId("seen-pictures-toggle");
  await toggle.waitFor();
  assert.equal(await toggle.count(), 1, "본 그림이 없는 턴에는 단추가 없다");
  // 첫 그림만 먼저 온다. 그것을 크게 보는 동안 다른 그림이 온다.
  await app.evaluate(({ ipcMain }) => {
    const { readFile } = process.getBuiltinModule("node:fs/promises");
    const released = new Promise((resolve) => { globalThis.sendPictures = resolve; });
    ipcMain.removeHandler("akra:read-answer-image");
    ipcMain.handle("akra:read-answer-image", async (_event, _folder, path) => {
      if (path.endsWith("broken.png")) throw new Error("그림이 아닙니다.");
      if (!path.endsWith("shot-1.png")) await released;
      return `data:image/png;base64,${(await readFile(path)).toString("base64")}`;
    });
  });
  await toggle.click();
  const gallery = page.getByTestId("seen-pictures");
  const pictures = gallery.locator("button.picture");
  const large = page.getByTestId("picture-view");
  const shows = (width, place) => page.waitForFunction(([wide, text]) => {
    const dialog = document.querySelector('[data-testid="picture-view"]');
    return dialog?.querySelector("img")?.naturalWidth === wide && dialog.querySelector("output")?.textContent === text;
  }, [width, place]);
  await pictures.first().click();
  await large.waitFor();
  assert.equal(await large.locator("output").count(), 0, "하나뿐이면 자리를 말하지 않는다");
  await app.evaluate(() => globalThis.sendPictures());
  await shows(300, "1 / 24");
  await page.keyboard.press("Escape");
  await large.waitFor({ state: "detached" });
  await gallery.getByText("그림 1개는 파일이 이제 없습니다.").waitFor();
  await pictures.nth(23).waitFor();
  assert.equal(await pictures.count(), 24, "한 번에 24개까지 그린다");
  await gallery.getByRole("button", { name: "나머지 3개 중 더 보기" }).click();
  await pictures.nth(25).waitFor();
  assert.equal(await pictures.count(), PICTURES, "여러 번 본 파일은 한 번만 그린다");
  await gallery.getByRole("link", { name: "broken.png" }).waitFor();
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "seen-pictures.png") });

  await pictures.first().click();
  await shows(300, `1 / ${PICTURES}`);
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("ArrowRight");
  await shows(301, `2 / ${PICTURES}`);
  await large.getByTitle("다음 그림 (→)").click();
  await shows(302, `3 / ${PICTURES}`);
  await page.keyboard.press("ArrowLeft");
  await shows(301, `2 / ${PICTURES}`);
  await large.getByTitle("이전 그림 (←)").click();
  await shows(300, `1 / ${PICTURES}`);
  assert.ok(await large.getByTitle("이전 그림 (←)").isDisabled());
  await page.keyboard.press("Escape");
  await large.waitFor({ state: "detached" });
  await pictures.last().click();
  await shows(299 + PICTURES, `${PICTURES} / ${PICTURES}`);
  assert.ok(await large.getByTitle("다음 그림 (→)").isDisabled());
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowLeft");
  await shows(298 + PICTURES, `${PICTURES - 1} / ${PICTURES}`);
  await page.keyboard.press("Escape");
  await large.waitFor({ state: "detached" });
  assert.equal(await page.evaluate(() => document.activeElement?.getAttribute("data-file")?.split(/[\\/]/).at(-1)), `shot-${PICTURES - 1}.png`, "닫으면 마지막에 본 그림에 포커스가 있다");

  // 답의 그림은 펼친 모음과 섞이지 않는다.
  await page.locator('[data-turn-id="first"]').getByTestId("item-agent").last().locator("button.picture").first().click();
  await shows(300, "1 / 2");
  await page.keyboard.press("Escape");
  await toggle.click();
  await gallery.waitFor({ state: "detached" });
  console.log("seen-pictures: ok");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
