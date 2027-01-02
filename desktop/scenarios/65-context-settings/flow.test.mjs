// cd desktop && node --test scenarios/65-context-settings/flow.test.mjs
// 단계별 캡처와 달리, 한 번 연 설정에서 끝까지 조작한다. 실제 저장소나 모델에 연결하지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import { _electron as electron } from "playwright-core";
import { build } from "vite";
import { drawAlways } from "../../test/e2e/fixtures/hiddenWindow.mjs";

test("좁은 설정 창에서 프로젝트를 골라 맥락을 켜고, 잊고, 다시 켠다", async () => {
  const desktop = join(import.meta.dirname, "../..");
  const temp = await mkdtemp(join(tmpdir(), "akra-context-settings-"));
  let app;
  try {
    const outDir = join(temp, "build");
    await build({ configFile: join(desktop, "scenario.vite.config.mts"), build: { outDir }, logLevel: "error" });
    const env = {
      ...process.env, AKRA_SCENARIO_WIDTH: "420", AKRA_SCENARIO_HEIGHT: "720",
      AKRA_SCENARIO_USER_DATA: join(temp, "profile"),
      AKRA_SCENARIO_URL: pathToFileURL(join(outDir, "scenario.html")).href + "?scenario=65-context-settings",
    };
    delete env.ELECTRON_RUN_AS_NODE;
    app = await electron.launch({
      executablePath: createRequire(import.meta.url)("electron"),
      args: [join(desktop, "scripts/scenario-window.mjs"), ...(process.env.CI ? ["--no-sandbox"] : [])], env,
    });
    const page = await app.firstWindow();
    await drawAlways(app);
    await page.waitForFunction(() => window.__akraScenario?.steps.status === "done");
    await page.clock.install();
    const control = id => page.getByTestId("cs-" + id);
    const click = id => control(id).click();
    const search = page.getByRole("searchbox", { name: "프로젝트 찾기" });
    const focused = async locator => assert.ok(await locator.evaluate(element => element === document.activeElement));
    const screen = page.locator(".cs-root");

    await click("begin");
    await search.fill("유리산별자리 지도");
    await click("lock-299");
    await search.fill("달여울");
    await click("lock-all");
    await screen.getByText("잠글 프로젝트 21개").waitFor();
    await click("start");
    await page.clock.runFor(1500);
    await click("pause");
    const paused = await control("count").innerText();
    await page.clock.runFor(2400);
    assert.equal(await control("count").innerText(), paused);
    await click("resume");
    await page.clock.runFor(12000);
    await control("retry").waitFor();
    assert.equal(await control("count").innerText(), "대화 900개 중 897개 읽음");
    await click("retry");
    await page.clock.runFor(1500);
    await screen.getByText("다 읽음").waitFor();
    assert.equal(await control("count").innerText(), "대화 900개 중 900개 읽음");

    await screen.getByRole("button", { name: "잠김 21" }).click();
    await control("lock-0").press("Enter");
    await focused(control("lock-1"));
    await control("forget-1").press("Enter");
    await page.keyboard.press("Escape");
    await focused(control("forget-1"));
    await click("forget-1");
    await click("confirm");
    await focused(control("lock-2"));
    assert.equal(await control("count").innerText(), "대화 895개 중 895개 읽음");
    await click("clear");
    await screen.getByRole("button", { name: "취소" }).click();
    await focused(control("clear"));
    await click("clear");
    await click("confirm");
    await focused(control("rebuild"));
    assert.equal(await control("count").innerText(), "대화 895개 중 0개 읽음");
    await click("off");
    await page.keyboard.press("Escape");
    await focused(control("off"));
    await click("off");
    await click("confirm");
    await focused(control("begin"));
    await click("begin");
    await screen.getByText("잠글 프로젝트 19개").waitFor();
    assert.equal(await control("lock-1").count(), 0);
    assert.ok(await control("lock-299").isChecked());
    await click("start");
    await page.locator(".settings > header button").click();
    await page.getByTestId("settings-open").click();
    await screen.getByText(/^대화 895개 중/).waitFor();
    assert.equal(await control("lock-1").count(), 0);
    assert.ok(await screen.evaluate(element => element.scrollWidth <= element.clientWidth));
    assert.deepEqual(await app.evaluate(() => globalThis.__scenarioCounts),
      { ipc: 0, blockedRequests: [], blockedNavigations: [], deniedWindows: [] });
  } finally {
    await app?.close();
    await rm(temp, { recursive: true, force: true });
  }
});
