// 화면 시험: 좁은 창에서 오른쪽 칸을 열면 사이드바가 자리를 내주고, 바꾼 칸의 폭이 남는다. 모델은 부르지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdir, mkdtemp, readFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";
import { closePop, openPop } from "./fixtures/composerBar.mjs";
import { clickTool } from "./fixtures/toolMenu.mjs";

const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const root = await mkdtemp(join(tmpdir(), "akra-side-columns-"));
const cwd = join(root, "alpha");
await mkdir(cwd);
const template = (await readFile(new URL("../fake-gateway/fixtures/thread-start.jsonl", import.meta.url), "utf8"))
  .trim().split(/\r?\n/).map((line) => JSON.parse(JSON.parse(line).text)).find((frame) => frame.result?.thread).result.thread;
const thread = { ...template, id: "in-alpha", name: "in-alpha", cwd, turns: [] };
const other = { ...thread, id: "other", name: "other" };
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [thread, other], nextCursor: null } };
    if (method === "thread/resume") return { result: { thread } };
    if (method === "thread/turns/list") return { result: { data: [], nextCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "user-data") };
delete env.ELECTRON_RUN_AS_NODE;

let app;
async function open() {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").filter({ hasText: "in-alpha" }).click();
  await page.getByTestId("gateway-info").getByText("in-alpha", { exact: true }).waitFor();
  const window = await app.browserWindow(page);
  return {
    page, sidebar: page.getByTestId("folders"), panel: page.getByTestId("right-panel"),
    async resize(width) {
      await window.evaluate((target, next) => target.setContentSize(next, 760), width);
      await page.waitForFunction((next) => innerWidth === next, width);
    },
    /** 칸의 폭이 그 값이 될 때까지 기다린다. */
    widthIs: (selector, width) => page.waitForFunction(([target, next]) => Math.round(document.querySelector(target).getBoundingClientRect().width) === next, [selector, width]),
  };
}
try {
  let { page, sidebar, panel, resize, widthIs } = await open();
  await resize(1000);
  await sidebar.waitFor();
  await clickTool(page, "issues-toggle");
  await sidebar.waitFor({ state: "hidden" });
  await widthIs(".main", 480);
  console.log("PASS the sidebar gives its place to a panel in a narrow window");

  // 숨긴 목록에 볼 일이 생기면 단추에 점이 있다. 보이는 대화의 일은 말하지 않는다.
  const mark = page.getByTestId("sidebar-waiting"), toggle = page.getByTestId("sidebar-toggle"), back = page.getByTestId("nav-back");
  const status = (threadId, type) => gateway.sendAppServerNotification("thread/status/changed", { threadId, status: type === "active" ? { type, activeFlags: [] } : { type } });
  const approval = (threadId, id) => gateway.sendServerRequest("local", { id, method: "item/commandExecution/requestApproval",
    params: { threadId, turnId: "turn", itemId: "command", startedAtMs: Date.now(), command: "npm test", cwd, reason: null } });
  approval("in-alpha", "seen");
  await page.getByTestId("approval").waitFor();
  assert.equal(await mark.count(), 0, "the open conversation shows its own request");
  gateway.resolveServerRequest("seen");
  const place = await back.boundingBox();
  status("other", "active");
  status("other", "idle");
  await page.locator('[data-testid="sidebar-waiting"].status-mark-unread').waitFor();
  assert.match(await toggle.getAttribute("title"), /확인할 스레드 1개 \(/);
  approval("other", "waits");
  await page.locator('[data-testid="sidebar-waiting"].status-mark-approval').waitFor();
  assert.deepEqual(await back.boundingBox(), place, "the buttons beside it do not move");
  gateway.resolveServerRequest("waits");
  await panel.getByTitle("패널 닫기").click();
  await sidebar.waitFor();
  assert.equal(await mark.count(), 0);
  await clickTool(page, "issues-toggle");
  await sidebar.waitFor({ state: "hidden" });
  assert.equal(await mark.count(), 0, "what the person saw in the list is not new");
  assert.doesNotMatch(await toggle.getAttribute("title"), /확인할/);
  status("other", "active");
  await page.locator('[data-thread-id="other"] .status-mark-running').waitFor({ state: "attached" });
  status("other", "idle");
  await page.locator('[data-testid="sidebar-waiting"].status-mark-unread').waitFor();
  console.log("PASS the button of a hidden sidebar says when another conversation needs a look");

  // 변경 패널은 좁은 창에서 대화를 덮는다. 그동안 끝난 답을 "대화로 돌아가기"가 말한다.
  await clickTool(page, "review-toggle");
  const reviewBack = page.getByTestId("review-back");
  await reviewBack.waitFor();
  assert.equal(await reviewBack.locator(".status-mark").count(), 0);
  status("in-alpha", "active");
  status("in-alpha", "idle");
  await reviewBack.locator(".status-mark-unread").waitFor();
  await reviewBack.click();
  await page.getByTestId("composer-input").waitFor();
  await clickTool(page, "issues-toggle");
  await sidebar.waitFor({ state: "hidden" });
  assert.equal(await mark.count(), 0, "the person came back and saw the answer and the list");
  // "다음 할 일이나 새 답"도 덮인 대화를 다시 보인다: 패널이 옆으로 비킨다. 읽지 않은 다른 대화보다 늦게 끝났다.
  await clickTool(page, "review-toggle");
  await reviewBack.waitFor();
  await page.waitForTimeout(1_100);
  status("in-alpha", "active");
  status("in-alpha", "idle");
  await reviewBack.locator(".status-mark-unread").waitFor();
  await page.keyboard.press("ControlOrMeta+y");
  await page.locator('[data-testid="right-panel"][data-maximized="false"]').waitFor();
  await page.getByTestId("composer-input").waitFor();
  assert.equal(await reviewBack.locator(".status-mark").count(), 0);
  assert.equal(await page.locator(".top-title strong").innerText(), "in-alpha");
  await clickTool(page, "issues-toggle");
  await sidebar.waitFor({ state: "hidden" });
  console.log("PASS a panel that covers the conversation says when it needs a look");

  await page.getByTestId("sidebar-toggle").click();
  await sidebar.waitFor();
  await clickTool(page, "git-graph-toggle");
  await sidebar.waitFor();
  console.log("PASS a person can bring the sidebar back, and it stays for the next panel");

  await panel.getByTitle("패널 닫기").click();
  await clickTool(page, "issues-toggle");
  await sidebar.waitFor({ state: "hidden" });
  await panel.getByTitle("패널 닫기").click();
  await sidebar.waitFor();
  console.log("PASS the sidebar comes back when the panel closes");

  await clickTool(page, "issues-toggle");
  await sidebar.waitFor({ state: "hidden" });
  for (const zoom of [0.9, 2]) {
    // 배율은 한 번에 한 단계씩 바뀐다.
    for (let at = await page.evaluate(() => document.querySelector(".composer").currentCSSZoom); Math.abs(at - zoom) > 0.01;) {
      await page.evaluate((direction) => window.akra.zoom.step("thread", direction), at < zoom ? "in" : "out");
      at = await page.waitForFunction((before) => { const now = document.querySelector(".composer").currentCSSZoom; return now !== before && now; }, at).then((next) => next.jsonValue());
    }
    for (const testId of ["next-turn-effort", "thread-compaction"]) {
      const pop = await openPop(page, testId);
      const [left, right] = await pop.evaluate((box) => { const shown = box.getBoundingClientRect(), bounds = box.closest(".composer").getBoundingClientRect(); return [shown.left - bounds.left, bounds.right - shown.right]; });
      assert.ok(left >= 0 && right >= 0, `${testId} leaves the composer at ${zoom}: ${left}, ${right}`);
      await closePop(page, testId);
    }
  }
  await page.evaluate(() => window.akra.zoom.step("thread", "reset"));
  console.log("PASS the popups of the composer stay inside it at a small and a large text size");

  await resize(1440);
  await sidebar.waitFor();
  await widthIs(".right-panel", 520);
  console.log("PASS a wide window holds the sidebar, the conversation, and the panel");

  const handle = panel.getByRole("separator", { name: "칸의 폭" });
  await handle.focus();
  await page.keyboard.press("ArrowLeft");
  await widthIs(".right-panel", 544);
  const box = await handle.boundingBox();
  await page.mouse.move(box.x + 3, box.y + 300);
  await page.mouse.down();
  await page.mouse.move(box.x + 3 - 56, box.y + 300, { steps: 3 });
  await page.mouse.up();
  await widthIs(".right-panel", 600);
  await panel.getByTitle("패널 닫기").click();
  await clickTool(page, "issues-toggle");
  await widthIs(".right-panel", 600);
  await page.waitForTimeout(500);
  await app.close();
  ({ page, sidebar, panel, resize, widthIs } = await open());
  await resize(1440);
  await clickTool(page, "issues-toggle");
  await widthIs(".right-panel", 600);
  console.log("PASS a changed width stays after the panel closes and after a restart");

  // 좁은 창에서는 정한 폭보다 좁게 보인다. 손잡이는 보이는 폭에서 움직인다.
  await resize(1184);
  await widthIs(".right-panel", 472);
  await page.waitForFunction(() => document.querySelector(".right-panel > [role=separator]").getAttribute("aria-valuenow") === "472");
  await panel.getByRole("separator").focus();
  await page.keyboard.press("ArrowRight");
  await widthIs(".right-panel", 448);
  await panel.getByRole("separator").dblclick();
  await resize(1440);
  await widthIs(".right-panel", 520);
  await page.waitForFunction(() => document.querySelector(".right-panel > [role=separator]").getAttribute("aria-valuenow") === "520");
  console.log("PASS the handle moves from the shown width, and a double click restores the first width");

  // 좁은 창에서 변경 패널은 대화를 덮는다. 나란히 보기를 고르면 다음에 열 때와 다시 켠 뒤에도 나란히 연다.
  await panel.getByTitle("패널 닫기").click();
  await resize(1100);
  const composer = page.getByTestId("composer-input"), reopen = async () => { await panel.getByTitle("패널 닫기").click(); await clickTool(page, "review-toggle"); };
  await clickTool(page, "review-toggle");
  await composer.waitFor({ state: "hidden" });
  await panel.getByRole("button", { name: "나란히 보기" }).click();
  await composer.waitFor();
  await reopen();
  await composer.waitFor();
  await page.reload();
  await page.getByTestId("thread-entry").filter({ hasText: "in-alpha" }).click();
  await composer.waitFor();
  await clickTool(page, "review-toggle");
  await panel.getByRole("button", { name: "넓게 보기" }).waitFor();
  await composer.waitFor();
  await panel.getByRole("button", { name: "넓게 보기" }).click();
  await composer.waitFor({ state: "hidden" });
  await reopen();
  await composer.waitFor({ state: "hidden" });
  console.log("PASS the changes panel opens beside the conversation or over it, as the person chose last");
} finally {
  await app?.close();
  await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
