// 화면 시험: 붙여넣은 긴 글은 내 메시지에서 접혀 있고, 펴고 접어도 보던 메시지를 잃지 않는다. 찾는 동안에는 편다.
// 코드 블록의 긴 줄은 줄을 바꿔 읽고, 넓은 표는 자기 칸 안에서 스크롤한다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-long-text-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const log = Array.from({ length: 300 }, (_, index) => `ERROR payment.retry attempt=${index} order=${1000 + index}`).join("\n");
const code = `\`\`\`ts\n${"const answer = await client.request(payload); ".repeat(8)}\n\`\`\``;
const path = "`crates/services/src/application/service/delegation/coordinator_with_a_long_name.rs`";
const table = ["| 파일 | 하는 일 | 전 | 후 | 시험 |", "| --- | --- | --- | --- | --- |",
  `| ${path} | 위임한 작업의 임대를 갱신한다 | 30초마다 갱신한다 | 남은 시간의 절반에서 갱신한다 | \`delegation::lease_renewal_tests\` |`].join("\n");
const months = [Array.from({ length: 12 }, (_, index) => `2026-${index + 1}`), Array(12).fill("---"), Array(12).fill("12,345,678")].map((cells) => `| ${cells.join(" | ")} |`).join("\n");
const message = (id, text) => ({ type: "userMessage", id, content: [{ type: "text", text, text_elements: [] }] });
const turn = (id, items) => ({ id, status: "completed", items, error: null, startedAt: 1, completedAt: 2, durationMs: 1_000 });
const pasted = `\n\n<pasted_content id="a1">\n${Array.from({ length: 30 }, (_, line) => `기록 ${line + 1}`).join("\n")}\n</pasted_content id="a1">\n\n이 오류를 고쳐 주세요`;
const turns = [
  turn("pasted", [message("p1", pasted), { type: "agentMessage", id: "p2", text: "고쳤습니다.", phase: null }]),
  // 20줄과 2,000자는 아직 접지 않는다. 한 줄이어도 2,000자를 넘으면 접는다.
  turn("limits", [message("l1", Array.from({ length: 20 }, () => "줄").join("\n")), message("l2", "가".repeat(2_000)), message("l3", "나".repeat(2_001))]),
  turn("first", [message("u1", "짧은 부탁"), { type: "agentMessage", id: "a1", text: "답\n\n".repeat(30), phase: null }]),
  turn("second", [message("u2", `이 기록을 봐 줘\n${log}`), { type: "agentMessage", id: "a2", text: `고칠 줄입니다.\n\n${code}\n\n${path} 를 봅니다.\n\n${table}\n\n달마다입니다.\n\n${months}`, phase: null }]),
];
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method) {
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: [...turns].reverse(), nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  const asked = page.getByTestId("item-user").filter({ hasText: "이 오류를 고쳐 주세요" });
  await page.getByText("고칠 줄입니다.").waitFor();
  await page.getByTestId("conversation").evaluate((element) => { element.scrollTop = 0; });
  await page.waitForTimeout(500);
  const quote = asked.getByTestId("sent-paste");
  assert.ok(!(await asked.innerText()).includes("pasted_content"), "the tags of the pasted text are not shown");
  assert.ok(await quote.locator("p").evaluate((element) => element.offsetHeight) < 100, "a long pasted text shows its first lines");
  await quote.getByTestId("message-more").filter({ hasText: "모두 보기 · 30줄" }).waitFor();
  if (process.env.AKRA_QA_SCREENSHOT_DIR) {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    writeFileSync(join(process.env.AKRA_QA_SCREENSHOT_DIR, "pasted.png"), Buffer.from(png, "base64"));
  }
  await quote.getByTestId("message-more").click();
  assert.ok(await quote.locator("p").evaluate((element) => element.offsetHeight) > 300);
  await quote.getByTestId("message-more").click();
  console.log("PASS a pasted text is a folded quote above the question");

  const long = page.getByTestId("item-user").filter({ hasText: "이 기록을 봐 줘" });
  const more = long.getByTestId("message-more");
  await more.filter({ hasText: "모두 보기 · 301줄" }).waitFor();
  const height = () => long.evaluate((element) => element.offsetHeight);
  assert.ok(await height() < 500, `the folded message is short: ${await height()}`);
  await page.getByText("고칠 줄입니다.").waitFor();
  if (process.env.SHOT) for (let shot = 0; shot < 3; shot += 1) {
    await page.waitForTimeout(150);
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    writeFileSync(process.env.SHOT, Buffer.from(png, "base64"));
  }

  await more.click();
  assert.equal(await more.getAttribute("aria-expanded"), "true");
  assert.ok(await height() > 5_000);
  await more.scrollIntoViewIfNeeded();
  await more.click();
  await page.waitForTimeout(300);
  assert.ok(await height() < 500);
  const seen = await long.evaluate((element) => {
    const view = document.querySelector("[data-testid=conversation]").getBoundingClientRect(), box = element.getBoundingClientRect();
    return box.top < view.bottom && box.bottom > view.top;
  });
  assert.equal(seen, true, "folding keeps the message on the screen");
  console.log("PASS a long sent message folds and unfolds in place");

  await page.getByTestId("conversation").focus();
  await page.keyboard.press("ControlOrMeta+f");
  const shown = (wanted) => page.waitForFunction((text) => {
    const [range] = CSS.highlights.get("akra-find-current") ?? [];
    if (range?.toString() !== text) return false;
    const view = document.querySelector("[data-testid=conversation]").getBoundingClientRect(), box = range.getBoundingClientRect();
    return box.height > 0 && box.top >= view.top && box.bottom <= view.bottom;
  }, wanted, { timeout: 5_000 });
  await page.getByTestId("find-input").fill("attempt=250");
  await shown("attempt=250");
  // 본문을 확대하거나 줄여도 찾은 곳이 보인다.
  for (const [zoom, wanted] of [[1.5, "attempt=40"], [0.5, "attempt=299"], [2, "attempt=120"], [1, "attempt=200"]]) {
    await page.locator('[data-zoom-scope="thread"]').evaluate((element, value) => { element.style.zoom = String(value); }, zoom);
    await page.getByTestId("find-input").fill(wanted);
    await shown(wanted);
  }
  await page.keyboard.press("Escape");
  await more.filter({ hasText: "모두 보기" }).waitFor();
  assert.ok(await height() < 500, "the message folds again after the search");
  console.log("PASS a search shows a match inside a folded message");

  const wrap = page.getByTestId("code-wrap");
  const pre = page.locator(".code-block pre");
  const overflows = () => pre.evaluate((element) => element.scrollWidth > element.clientWidth);
  assert.equal(await overflows(), true);
  await wrap.click();
  assert.equal(await wrap.getAttribute("aria-pressed"), "true");
  assert.equal(await overflows(), false, "a long line is read without a side scroll");
  await wrap.click();
  assert.equal(await overflows(), true);
  console.log("PASS a wide code line wraps on request");

  // 긴 경로가 있어도 한글 열이 한 글자 폭이 되지 않고, 넓은 표는 대화가 아니라 자기 칸에서 스크롤한다.
  const tables = page.locator(".table-scroll");
  assert.ok(await tables.first().locator("tr").last().evaluate((row) => row.offsetHeight) < 120, "a table row stays readable");
  assert.equal(await tables.last().evaluate((element) => element.scrollWidth > element.clientWidth), true);
  const sideways = () => page.getByTestId("conversation").evaluate((element) => element.scrollWidth - element.clientWidth);
  assert.equal(await sideways(), 0);
  const frame = await app.browserWindow(page);
  const wide = await frame.evaluate((target) => target.getContentSize());
  await frame.evaluate((target, height) => target.setContentSize(800, height), wide[1]);
  await page.waitForFunction(() => innerWidth === 800);
  await page.waitForTimeout(300);
  assert.equal(await sideways(), 0, "a long path in a paragraph wraps");
  await frame.evaluate((target, before) => target.setContentSize(...before), wide);
  await page.waitForFunction((width) => innerWidth === width, wide[0]);
  console.log("PASS a wide table scrolls in its own box and stays readable");

  await page.getByTestId("conversation").evaluate((element) => { element.scrollTop = 0; });
  await page.getByTestId("message-more").filter({ hasText: "모두 보기 · 2,001자" }).waitFor();
  const limits = page.locator('.turn-row[data-index="1"]');
  assert.equal(await limits.getByTestId("item-user").count(), 3);
  assert.equal(await limits.getByTestId("message-more").count(), 1, "a message at the limit has nothing to unfold");
  console.log("PASS only a message over a limit folds");

  // 입력창에 붙여넣은 긴 글이다. 크게 펼쳐도 대화와 보내기 단추가 화면에 남는다.
  const input = page.getByTestId("composer-input");
  const expand = page.getByTestId("composer-expand");
  const tall = () => input.evaluate((element) => element.offsetHeight);
  await input.fill("한 줄\n두 줄");
  assert.equal(await expand.count(), 0, "a short prompt has nothing to enlarge");
  await input.fill(`이 기록을 봐 줘\n${log}`);
  await page.getByText(`301줄 · ${(log.length + 10).toLocaleString()}자`).waitFor();
  const small = await tall();
  assert.ok(small <= 220);
  await expand.click();
  await page.waitForFunction((before) => document.querySelector("[data-testid=composer-input]").offsetHeight > before * 1.8, small);
  assert.equal(await expand.getAttribute("aria-expanded"), "true");
  assert.equal(await input.evaluate((element) => document.activeElement === element), true, "typing goes on in the prompt");
  assert.equal(await page.evaluate(() => {
    const send = document.querySelector("[data-testid=composer-send]").getBoundingClientRect(), view = document.querySelector("[data-testid=conversation]").getBoundingClientRect();
    return send.bottom <= innerHeight && view.height > 60;
  }), true, "the conversation and the send button stay on the screen");
  if (process.env.SHOT_EXPANDED) await page.screenshot({ path: process.env.SHOT_EXPANDED, animations: "disabled" });
  await expand.click();
  await page.waitForFunction((before) => document.querySelector("[data-testid=composer-input]").offsetHeight === before, small);
  await expand.click();
  await input.fill("");
  await expand.waitFor({ state: "detached" });
  await input.fill(log);
  assert.equal(await tall(), small, "the next long prompt starts small");
  await input.fill("");
  console.log("PASS a long prompt can be enlarged, and an empty prompt is small again");

  // 글을 고치지 않아도 폭이 줄면 줄이 늘어난다.
  await input.fill(Array.from({ length: 6 }, (_, index) => `${index} ${"좁아지면 두 줄이 되는 글 ".repeat(4)}`).join("\n"));
  assert.equal(await expand.count(), 0);
  const window = await app.browserWindow(page);
  const size = await window.evaluate((target) => target.getContentSize());
  await window.evaluate((target, height) => target.setContentSize(800, height), size[1]);
  await expand.waitFor();
  await window.evaluate((target, before) => target.setContentSize(...before), size);
  await expand.waitFor({ state: "detached" });
  await input.fill("");
  console.log("PASS a narrower window measures the prompt again");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
