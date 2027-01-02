// cd desktop && npm run scenario:capture -- 65-context && node scenarios/65-context/check-many.mjs
// 캡처한 같은 빌드에서 한 번도 다시 불러오지 않고 이어서 누른다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";

const desktop = new URL("../../", import.meta.url);
const url = new URL("scenario-out/build/scenario.html?scenario=65-context&stage=running&variant=C", desktop);
const profile = await mkdtemp(join(tmpdir(), "akra-65-many-"));
let app;
try {
  app = await electron.launch({
    executablePath: createRequire(import.meta.url)("electron"),
    args: ["--force-device-scale-factor=1", fileURLToPath(new URL("scripts/scenario-window.mjs", desktop))],
    env: { ...process.env, AKRA_SCENARIO_URL: url.href, AKRA_SCENARIO_USER_DATA: profile },
  });
  const page = await app.firstWindow();
  const win = await app.browserWindow(page);
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const id = (name) => page.getByTestId(name);
  const button = (name) => page.getByRole("button", { name, exact: true });
  const input = id("context-input");
  await button("물음 두 개 받기").click();
  for (const width of [1280, 800, 768, 647, 640, 800]) {
    await win.evaluate((w, width) => w.setContentSize(width, width === 640 ? 480 : 600), width);
    await page.waitForFunction((width) => window.innerWidth === width, width);
    assert.ok(await id("context-talk").evaluate((e) =>
      getComputedStyle(e).display === "grid" && e.clientWidth >= e.scrollWidth && e.clientHeight >= e.scrollHeight));
  }
  await button("대화에만 두기").click();
  await button("위에도 모아 보기").click();
  await id("decisions").getByText("키캡").click();
  assert.equal(await button("함께 환불").evaluate((e) => document.activeElement === e), true);
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.activeElement?.textContent === "한 달");
  await page.keyboard.press("Enter");
  await button("프로젝트를 모르는 부탁 두 개").waitFor();
  assert.ok(await input.evaluate((e) => document.activeElement === e));
  await button("프로젝트를 모르는 부탁 두 개").click();
  await page.locator("#part-2").getByRole("button", { name: "키캡" }).click();
  assert.equal(await page.locator("#part-1 button").count(), 2);
  await input.focus();
  // 다른 창이 보내는 동안 이 창의 초점은 그대로 둔다.
  await button("다른 창에서 답하기").evaluate((e) => e.click());
  await button("글 고치기").waitFor();
  assert.ok(await input.evaluate((e) => document.activeElement === e));
  await button("글 고치기").click();
  await id("project-0").click();
  await page.getByRole("combobox").selectOption("2");
  await page.getByText("어울리는 색을 추천한다").waitFor();
  await id("project-1").click();
  await page.locator(".cx-context summary").click();
  await input.fill("예약한 날짜를 바꾸면");
  await input.evaluate((e) => {
    e.setSelectionRange(2, 5);
    e.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true, data: "ㅎ" }));
  });
  const view = () => input.evaluate((e) => [
    document.activeElement === e, e.selectionStart, e.selectionEnd, e.value,
    document.querySelector(".cx-context").open, document.querySelector(".cx-sheet").scrollTop,
    document.querySelector('[role="tab"][aria-selected="true"]').textContent,
  ]);
  const before = await view();
  await page.getByText("별빛 서점에서 절판 표시를 확인했습니다.").waitFor();
  assert.deepEqual(await view(), before);
  await input.evaluate((e) => e.dispatchEvent(new CompositionEvent("compositionend", { bubbles: true })));
  await button("프로젝트 12개 보기").click();
  await id("project-1").focus();
  for (const key of ["End", "Home", "ArrowLeft"]) {
    await page.keyboard.press(key);
    await page.waitForFunction((id) => document.activeElement?.id === id &&
      document.activeElement.getAttribute("aria-selected") === "true", key === "Home" ? "tab-0" : "tab-11");
  }
  assert.equal(await page.locator(".cx-goal").innerText(), "달력을 인쇄한다");
  assert.equal(await win.evaluate((w) => w.isVisible()), false);
  assert.deepEqual(errors, []);
  assert.deepEqual(await app.evaluate(() => globalThis.__scenarioCounts), {
    ipc: 0, blockedRequests: [], blockedNavigations: [], deniedWindows: [],
  });
  console.log("65-context C · 두 물음, 다른 창, 조합 중 완료, 12개 탭 통과");
} finally {
  await app?.close();
  await rm(profile, { recursive: true, force: true });
}
