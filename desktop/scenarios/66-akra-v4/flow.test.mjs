// cd desktop && npm run scenario:capture -- 66-akra-v4 && node scenarios/66-akra-v4/flow.test.mjs
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";

const desktop = new URL("../../", import.meta.url);
const url = new URL("scenario-out/build/scenario.html?scenario=66-akra-v4&stage=decision&variant=B", desktop);
const profile = await mkdtemp(join(tmpdir(), "akra-v4-"));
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
  page.on("pageerror", (e) => errors.push(e.message));
  page.setDefaultTimeout(12000);
  const id = (key) => page.getByTestId(key);
  const button = (name) => page.getByRole("button", { name, exact: true });
  const ready = async (stage) => {
    await id("scenario-stage").filter({ hasText: stage + " (" }).waitFor();
    await id("v4-talk").waitFor();
  };
  const scene = async (stage) => {
    await page.locator(".v4-demo select").selectOption(stage);
    await ready(stage);
  };
  const checkWidth = async (width) => {
    await win.evaluate((w, size) => w.setContentSize(size, 640), width);
    await page.waitForFunction((size) => window.innerWidth === size, width);
    const overflow = await page.locator(".v4, .v4-columns, .v4-talk, .v4-feed, .v4-sheet, .v4-scroll, .v4-decision")
      .evaluateAll((nodes) => nodes.filter((e) => e.scrollWidth > e.clientWidth + 1).map((e) => e.className));
    assert.deepEqual(overflow, [], "horizontal overflow at " + width + ": " + overflow);
  };
  const jumpToDecision = async () => {
    await button("내가 정할 것 1개").click();
    assert.ok(await id("v4-decide").evaluate((e) => {
      const actions = [...e.querySelectorAll("button")];
      return actions.length === 2 && document.activeElement === actions[0] && actions.every((action) => {
        const { left, top, right, bottom } = action.getBoundingClientRect();
        return action.contains(document.elementFromPoint((left + right) / 2, (top + bottom) / 2));
      });
    }), "both choices must be reachable without scrolling again");
  };
  await ready("decision");
  await checkWidth(800);
  for (const width of [647, 1280]) {
    await checkWidth(width);
    await ready("decision");
    assert.equal(await id("v4-decide").count(), 1);
    assert.equal(await id("v4-sheet").getByTestId("v4-decide").count(), 1);
    await button("V3는 어디까지 됐어?").click();
    assert.match(await id("v4-answer").innerText(), /직접 답하는 과정은 검증하지 못했습니다/);
    assert.equal(await id("v4-decide").count(), 1);
    await jumpToDecision();
    await button("보류").click();
    await ready("later");
    assert.equal(await id("v4-decide").count(), 0);
    await scene("decision");
    await jumpToDecision();
    await page.keyboard.press("Enter");
    await ready("sent");
    await page.getByText("리사2에 수정을 요청했습니다", { exact: true }).waitFor();
    if (width === 647) {
      await scene("decision");
      continue;
    }
    await button("수정 PR 도착").click();
    await ready("review");
    await button("검토와 검사 통과").click();
    await ready("merged");
    assert.equal(await page.getByText("dev에서 복구 확인", { exact: true }).count(), 0);
    await button("재검사 실패").click();
    await ready("failed");
    assert.equal(await id("v4-decide").count(), 0);
    await scene("merged");
    await button("재검사 통과").click();
    await ready("restored");
    await page.getByText("dev에서 복구 확인", { exact: true }).waitFor();
    await id("v4-sheet").getByText(/현재 실행 중인 앱에 반영됐는지는 확인하지 못했습니다/).waitFor();
    await button("V3 판정 보기").click();
    await ready("progress");
    await button("계획 65 · 1월 2일 판정").click();
    await page.getByText(/수동 병합 두 건/).waitFor();
    for (const stage of ["stale", "same", "unknown", "replaced", "locked"]) {
      await scene(stage);
      assert.equal(await id("v4-decide").count(), 0);
    }
    assert.doesNotMatch(await page.locator(".v4").innerText(), /리사2|직접 선택한 모델|10:14|Akra ADE/);
    assert.equal(await page.locator(".v4 input").count(), 0);
    console.log("B · 질문, 결정, 복구, 기록, 잠금과 좁은 창 통과");
  }
  assert.equal(await win.evaluate((w) => w.isVisible()), false);
  assert.deepEqual(errors, []);
  assert.deepEqual(await app.evaluate(() => globalThis.__scenarioCounts), {
    ipc: 0, blockedRequests: [], blockedNavigations: [], deniedWindows: [],
  });
} finally {
  await app?.close();
  await rm(profile, { recursive: true, force: true });
}
