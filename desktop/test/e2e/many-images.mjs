// 화면 시험: 한 턴에 그림이 300장인 대화를 그림 없이 열고, 보는 자리의 그림만 읽는다. 크게 보면 다음 그림으로 넘어간다.
// 가짜 Gateway 가 모든 요청에 답하고, 진짜 모델을 부르지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { crc32, deflateSync } from "node:zlib";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-many-images-"));
const PICTURES = 300, GONE = 298;
/** 그림마다 너비가 달라서 어느 그림이 열렸는지 안다. */
const png = (width) => {
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]), size = Buffer.alloc(4), check = Buffer.alloc(4);
    size.writeUInt32BE(data.length); check.writeUInt32BE(crc32(body));
    return Buffer.concat([size, body, check]);
  };
  const head = Buffer.alloc(13); head.writeUInt32BE(width); head.writeUInt32BE(200, 4); head[8] = 8; head[9] = 2;
  const row = Buffer.concat([Buffer.from([0]), Buffer.alloc(width * 3, 160)]);
  return Buffer.concat([Buffer.from("89504e470d0a1a0a", "hex"), chunk("IHDR", head), chunk("IDAT", deflateSync(Buffer.concat(Array(200).fill(row)))), chunk("IEND", Buffer.alloc(0))]).toString("base64");
};
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const ref = (turnId, itemId, index, width) => ({ turnId, itemId, index, width, height: 200, sourceKey: null });
const step = (index) => ({ type: "commandExecution", id: `c${index}`, command: `node draw.mjs ${index}`, cwd: listed.cwd, processId: null, status: "completed", commandActions: [], aggregatedOutput: "ok", exitCode: 0, durationMs: 100 });
const say = (id, text) => ({ type: "agentMessage", id, text, phase: "final_answer", memoryCitation: null });
const items = {
  sent: [{ type: "userMessage", id: "u1", clientId: null, content: [{ type: "text", text: "이 그림처럼 그리세요", text_elements: [] }, { type: "image", imageRef: ref("sent", "u1", 1, 77), detail: null }] }, say("a1", "알겠습니다.")],
  drawn: [{ type: "userMessage", id: "u2", clientId: null, content: [{ type: "text", text: "300장 그리세요", text_elements: [] }] },
    ...Array.from({ length: PICTURES }, (_, index) => [...(index % 3 ? [] : [step(index)]), { type: "imageGeneration", id: `p${index}`, status: "completed", revisedPrompt: null, failure: null, generationId: null, imageRef: ref("drawn", `p${index}`, 0, 100 + index) }]).flat(),
    say("a2", "모두 그렸습니다.")],
};
const shell = (id) => ({ id, status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, itemsView: "notLoaded", items: [] });
const views = [], reads = [];
/** 채워지면 그림 요청에 답하지 않고 번호만 적는다. */
let unanswered = null;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, turns: [] }, cwd: listed.cwd } };
    if (method === "thread/turns/list") {
      views.push(params.itemsView);
      return { result: { data: [shell("drawn"), shell("sent")], nextCursor: null, backwardsCursor: null } };
    }
    if (method === "thread/items/list") {
      const from = Number(params.cursor ?? 0), to = from + params.limit, all = items[params.turnId];
      return { result: { data: all.slice(from, to).map((item) => ({ turnId: params.turnId, item, startedAtMs: 1, completedAtMs: 2 })), nextCursor: to < all.length ? String(to) : null, backwardsCursor: null } };
    }
    if (method !== "thread/images/read") return undefined;
    if (unanswered) { unanswered.push(params.itemId); return null; }
    reads.push(params.itemId);
    if (params.itemId === "u1") return { result: { url: `data:image/png;base64,${png(77)}` } };
    const index = Number(params.itemId.slice(1));
    return index === GONE ? { error: { code: -32600, message: "image is unavailable" } } : { result: { result: png(100 + index) } };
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
  await page.getByTestId("thread-entry").first().click();
  await page.getByText("모두 그렸습니다.").waitFor();
  // 답과 마지막 그림이 먼저 보인다. 그림 사이의 과정은 한 줄이고, 앞의 그림은 누르면 보인다.
  const pictures = page.getByTestId("generated-image");
  await page.getByText("그림을 만들었지만 기록에 그림이 없습니다.").waitFor();
  const drawnTurn = page.locator('[data-turn-id="drawn"]');
  assert.deepEqual([await drawnTurn.getByTestId("turn-work").count(), await pictures.count()], [1, 23], "one line of work, then the last pictures");
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "last-images.png") });
  const earlier = page.getByRole("button", { name: "앞의 그림 276장 보기" });
  // 확대한 대화에서도 보던 그림은 제자리에 있다.
  const zoom = () => page.getByTestId("conversation").evaluate((element) => element.currentCSSZoom);
  await page.evaluate(() => { for (let step = 0; step < 3; step += 1) window.akra.zoom.step("thread", "in"); });
  while (await zoom() < 1.2) await page.waitForTimeout(50);
  await earlier.scrollIntoViewIfNeeded();
  const p276 = page.locator('[data-testid="generated-image"] img[style*="376 / 200"]'), top = async () => Math.round((await p276.boundingBox()).y);
  const before = await top();
  await earlier.click();
  await earlier.waitFor({ state: "detached" });
  await page.waitForTimeout(500);
  assert.ok(Math.abs(await top() - before) < 4, `the pictures stay in their place (${before} -> ${await top()})`);
  await page.evaluate(() => window.akra.zoom.step("thread", "reset"));
  while (await zoom() !== 1) await page.waitForTimeout(50);
  await page.getByTestId("conversation").evaluate((element) => element.scrollTo({ top: element.scrollHeight }));
  const drawn = page.locator('[data-testid="generated-image"] img[src^="data:image/png"]');
  await drawn.last().waitFor();
  await page.getByText("그림을 만들었지만 기록에 그림이 없습니다.").waitFor();
  assert.equal(await pictures.count(), PICTURES - 1, "every picture keeps its place");
  assert.ok(reads.length < 120, `only the pictures near the answer are read (${reads.length})`);
  assert.ok(!reads.includes("p0"));
  assert.ok(!views.includes("full"), "Desktop never asks for turns with the images");

  // 맨 위로 가면 처음 그림을 읽고, 멀어진 그림은 놓는다. 보낸 그림은 그대로 보인다.
  await page.getByTestId("conversation").evaluate((element) => element.scrollTo({ top: 0 }));
  await page.locator('[data-testid="generated-image"] img[style*="100 / 200"][src^="data:image/png"]').waitFor();
  await page.locator('.user-message img[src^="data:image/png"], .sent-attachments img[src^="data:image/png"]').first().waitFor();
  assert.equal(await page.locator('[data-testid="generated-image"] img[style*="399 / 200"][src^="data:image/png"]').count(), 0, "a far picture is released");
  assert.ok(await drawn.count() < 120);
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "many-images.png") });

  // 크게 보기는 아직 읽지 않은 그림도 센다.
  await pictures.first().click();
  const large = page.getByTestId("picture-view");
  await large.locator("output").filter({ hasText: `1 / ${PICTURES - 1}` }).waitFor();
  const opened = (width) => page.waitForFunction((wanted) => document.querySelector('[data-testid="picture-view"] > img')?.naturalWidth === wanted, width);
  await page.keyboard.press("ArrowRight");
  await opened(101);
  // 아직 읽지 않은 먼 그림으로 가면 그때 읽는다.
  assert.ok(!reads.includes("p90"));
  for (let at = 1; at < 90; at += 1) await page.keyboard.press("ArrowRight");
  await large.locator("output").filter({ hasText: `91 / ${PICTURES - 1}` }).waitFor();
  await opened(190);
  await large.getByTestId("picture-close").click();
  // 닫으면 포커스가 마지막에 본 그림으로 가면서 대화를 그 자리로 옮긴다.
  await large.waitFor({ state: "detached" });

  // 읽는 동안 접속이 끊겨도 "그림이 없다"고 하지 않는다. 다시 이어지면 읽는다.
  const lost = unanswered = [];
  await page.locator('[data-testid="generated-image"] img[style*="350 / 200"]').evaluate((element) => { element.scrollIntoView(); });
  for (let waited = 0; !lost.includes("p250"); waited += 50) {
    assert.ok(waited < 30_000, `the picture in view is asked for: ${lost.join()}`);
    await page.waitForTimeout(50);
  }
  gateway.disconnectClients("experimental");
  unanswered = null;
  await page.waitForFunction(() => document.querySelector('[data-testid="generated-image"] img[src^="data:image/png"][style*="350 / 200"]'), undefined, { timeout: 30_000 });
  assert.equal(await page.getByText("기록에 그림이 없습니다.").count(), 1, "only the picture that the server refused is missing");
  console.log("PASS a conversation with 300 pictures opens without them and reads the ones in view");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
