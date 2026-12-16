// `npm run scenario:capture -- <이름> [--out <폴더>] [--dev]`: 화면 시나리오(plan 44)를 단계마다 찍는다.
// 빌드한 `scenario.html` 을 preload 없는 숨긴 Electron 창에서 연다 (`scenario-window.mjs`). `--dev` 는 Vite 개발 서버를 연다
// (React StrictMode 가 효과를 두 번 돌린다). 단계마다 기대 화면을 확인한 뒤 찍고, 실패하면 0 이 아닌 값으로 끝난다.
import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, stat, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";
import { build, createServer } from "vite";

import { observeHiddenWindow } from "../test/e2e/fixtures/hiddenWindow.mjs";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const configFile = join(desktopDir, "scenario.vite.config.mts");
const args = process.argv.slice(2);
const option = (flag) => {
  const index = args.indexOf(flag);
  return index >= 0 ? args[index + 1] : undefined;
};
const values = new Set([option("--out")]);
const name = args.find((arg) => !arg.startsWith("--") && !values.has(arg)) ?? "empty";
const dev = args.includes("--dev");
const outDir = resolve(option("--out") ?? join(desktopDir, "scenario-out", "captures", `${name}${dev ? "-dev" : ""}`));
const WAIT_MS = 15_000;
const SETTLE_MS = 400;

async function openTarget() {
  if (!dev) {
    await build({ configFile, logLevel: "warn" });
    const page = pathToFileURL(join(desktopDir, "scenario-out", "build", "scenario.html")).href;
    return { page, origin: null, close: async () => undefined };
  }
  const server = await createServer({ configFile, logLevel: "warn", server: { open: false } });
  await server.listen();
  const origin = server.resolvedUrls?.local[0]?.replace(/\/$/, "");
  assert.ok(origin, "the Vite dev server must report a local address");
  return { page: `${origin}/scenario.html`, origin, close: () => server.close() };
}

const stageUrl = (page, stage) =>
  `${page}?scenario=${encodeURIComponent(name)}${stage ? `&stage=${encodeURIComponent(stage)}` : ""}`;

const BAND = '[data-testid="scenario-band"]';

/** 기대 화면을 띠 밖의 앱 화면에서만 찾는다. 띠에도 시나리오와 단계의 이름이 있다. */
function expectations(page, expect) {
  const outsideBand = page.locator(`:not(${BAND}, ${BAND} *)`);
  return [
    ...(expect.testIds ?? []).map((id) => [`data-testid ${id}`, page.getByTestId(id).and(outsideBand).first()]),
    ...(expect.text ?? []).map((text) => [`text ${text}`, page.getByText(text).and(outsideBand).first()]),
  ];
}

async function expectStage(page, stage) {
  for (const [, locator] of expectations(page, stage.expect)) await locator.waitFor({ state: "visible", timeout: WAIT_MS });
  await page.locator(BAND).waitFor({ state: "visible", timeout: WAIT_MS });
}

/**
 * 요소가 그림에 찍히는 범위(창과 스크롤 영역)와 겹치는가. Playwright 의 `visible` 은 스크롤 밖의 요소도 보인다고 센다.
 * 이 함수는 페이지 안에서 돈다.
 */
function inCapturedArea(element) {
  const rect = element.getBoundingClientRect();
  let box = { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom };
  const clip = (area) => {
    box = { left: Math.max(box.left, area.left), top: Math.max(box.top, area.top), right: Math.min(box.right, area.right), bottom: Math.min(box.bottom, area.bottom) };
  };
  clip({ left: 0, top: 0, right: window.innerWidth, bottom: window.innerHeight });
  for (let parent = element.parentElement; parent; parent = parent.parentElement) {
    const style = window.getComputedStyle(parent);
    if (style.overflowX !== "visible" || style.overflowY !== "visible") clip(parent.getBoundingClientRect());
  }
  return box.right > box.left && box.bottom > box.top;
}

/** 지금 그림 범위에 보이지 않는 기대 화면의 목록이다. 기다리지 않는다. */
async function missingNow(page, stage) {
  const missing = [];
  for (const [name, locator] of expectations(page, stage.expect)) {
    if (!(await locator.isVisible())) missing.push(name);
    else if (!(await locator.evaluate(inCapturedArea))) missing.push(`${name} (outside the captured area)`);
  }
  return missing;
}

/** 검사가 띠의 글자를 세지 않는지 확인한다: 띠에만 있는 시나리오 이름은 찾지 못해야 한다. */
async function assertBandExcluded(page, label) {
  const bandOnly = { text: [label] };
  assert.equal(await page.locator(BAND).getByText(label).count(), 1, "the band must show the scenario label");
  assert.deepEqual(await missingNow(page, { expect: bandOnly }), [`text ${label}`], "the stage check must not count text that is only in the band");
}

const target = await openTarget();
const userData = await mkdtemp(join(tmpdir(), "akra-scenario-"));
const electronPath = createRequire(import.meta.url)("electron");
let application;
let failed = false;
try {
  await mkdir(outDir, { recursive: true });
  application = await electron.launch({
    executablePath: electronPath,
    args: ["--force-device-scale-factor=1", join(desktopDir, "scripts", "scenario-window.mjs"), ...(process.env.CI ? ["--no-sandbox"] : [])],
    env: {
      ...process.env,
      AKRA_SCENARIO_URL: stageUrl(target.page, null),
      AKRA_SCENARIO_USER_DATA: userData,
      ...(target.origin ? { AKRA_SCENARIO_ORIGIN: target.origin } : {}),
    },
  });
  const page = await application.firstWindow();
  const consoleErrors = [];
  page.on("console", (message) => {
    if (message.type() === "error") consoleErrors.push(message.text());
  });
  page.on("pageerror", (error) => consoleErrors.push(String(error)));
  const hidden = await observeHiddenWindow(application, page);
  const preload = await hidden.window.evaluate((window) => window.webContents.getLastWebPreferences()?.preload ?? null);
  assert.equal(preload, null, "the scenario window must not have a preload");

  await page.waitForFunction(() => window.__akraScenario !== undefined, null, { timeout: WAIT_MS });
  const { label, stages } = await page.evaluate(() => ({
    label: window.__akraScenario.label,
    stages: window.__akraScenario.stages.map(({ name, expect }) => ({ name, expect })),
  }));
  const report = { scenario: name, mode: dev ? "dev" : "build", stages: [], consoleErrors, counts: null };
  for (const [index, stage] of stages.entries()) {
    assert.ok((stage.expect.testIds?.length ?? 0) + (stage.expect.text?.length ?? 0) > 0, `${stage.name}: the stage must expect something`);
    if (index > 0) {
      await hidden.window.evaluate((window, url) => window.loadURL(url), stageUrl(target.page, stage.name));
      await page.waitForFunction((current) => window.__akraScenario?.stage.name === current, stage.name, { timeout: WAIT_MS });
    }
    await page.waitForFunction(() => window.__akraScenario?.steps.status !== "running", null, { timeout: WAIT_MS });
    const steps = await page.evaluate(() => window.__akraScenario.steps);
    assert.equal(steps.status, "done", `${stage.name}: ${steps.detail ?? "steps failed"}`);
    await expectStage(page, stage);
    await assertBandExcluded(page, label);
    await page.waitForTimeout(SETTLE_MS);
    // 기다린 사이에 기대 화면이 사라지지 않았는지 찍기 바로 전과 뒤에 다시 본다.
    const before = await missingNow(page, stage);
    assert.deepEqual(before, [], `${stage.name}: not shown before the capture: ${before.join(", ")}`);
    const png = join(outDir, `${stage.name}.png`);
    await hidden.captureViewport({ path: png, stage: stage.name });
    const after = await missingNow(page, stage);
    assert.deepEqual(after, [], `${stage.name}: not shown after the capture: ${after.join(", ")}`);
    const runtime = await page.evaluate(() => ({
      missing: [...window.__akraScenario.missing],
      subscriptions: window.__akraScenario.activeSubscriptions(),
    }));
    report.stages.push({ name: stage.name, png, bytes: (await stat(png)).size, ...runtime });
  }
  report.counts = await application.evaluate(() => globalThis.__scenarioCounts);
  await writeFile(join(outDir, "report.json"), `${JSON.stringify(report, null, 2)}\n`);

  const problems = [];
  if (report.counts.ipc !== 0) problems.push(`IPC from the scenario window: ${report.counts.ipc}`);
  if (report.counts.blockedRequests.length) problems.push(`blocked requests: ${report.counts.blockedRequests.join(", ")}`);
  if (report.counts.blockedNavigations.length) problems.push(`blocked navigations: ${report.counts.blockedNavigations.join(", ")}`);
  if (report.counts.deniedWindows.length) problems.push(`denied windows: ${report.counts.deniedWindows.join(", ")}`);
  if (consoleErrors.length) problems.push(`console errors:\n  ${consoleErrors.join("\n  ")}`);
  for (const stage of report.stages) {
    console.log(`${stage.name}: ${stage.png} (${stage.bytes} bytes)${stage.missing.length ? `, no answer: ${[...new Set(stage.missing)].join(", ")}` : ""}`);
  }
  console.log(`report: ${join(outDir, "report.json")}`);
  if (problems.length) {
    failed = true;
    console.error(`scenario ${name} failed:\n- ${problems.join("\n- ")}`);
  }
} catch (error) {
  failed = true;
  console.error(error);
} finally {
  await application?.close().catch(() => undefined);
  await target.close();
  await rm(userData, { recursive: true, force: true });
}
process.exit(failed ? 1 : 0);
