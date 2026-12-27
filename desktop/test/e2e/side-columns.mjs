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
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [thread], nextCursor: null } };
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
  await page.getByTestId("thread-entry").click();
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
  for (const zoom of [0.9, 1.5]) {
    // 배율은 한 번에 한 단계씩 바뀐다.
    for (let at = await page.evaluate(() => document.querySelector(".composer").currentCSSZoom); Math.abs(at - zoom) > 0.01;) {
      await page.evaluate((direction) => window.akra.zoom.step("thread", direction), at < zoom ? "in" : "out");
      at = await page.waitForFunction((before) => { const now = document.querySelector(".composer").currentCSSZoom; return now !== before && now; }, at).then((next) => next.jsonValue());
    }
    for (const testId of ["composer-add", "next-turn-model", "next-turn-effort", "next-turn-policy", "thread-compaction"]) {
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
  await page.getByTestId("thread-entry").click();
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
