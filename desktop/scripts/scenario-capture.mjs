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
const outDir = resolve(option("--out") ?? join(desktopDir, "out", "scenario-captures", `${name}${dev ? "-dev" : ""}`));
const WAIT_MS = 15_000;
const SETTLE_MS = 400;

async function openTarget() {
  if (!dev) {
    await build({ configFile, logLevel: "warn" });
    const page = pathToFileURL(join(desktopDir, "out", "scenario", "scenario.html")).href;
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

async function expectStage(page, stage) {
  for (const id of stage.expect.testIds ?? []) {
    await page.locator(`[data-testid="${id}"]`).first().waitFor({ state: "visible", timeout: WAIT_MS });
  }
  for (const text of stage.expect.text ?? []) {
    await page.getByText(text).first().waitFor({ state: "visible", timeout: WAIT_MS });
  }
  await page.locator('[data-testid="scenario-band"]').waitFor({ state: "visible", timeout: WAIT_MS });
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
  const stages = await page.evaluate(() => window.__akraScenario.stages.map(({ name, expect }) => ({ name, expect })));
  const report = { scenario: name, mode: dev ? "dev" : "build", stages: [], consoleErrors, counts: null };
  for (const [index, stage] of stages.entries()) {
    assert.ok((stage.expect.testIds?.length ?? 0) + (stage.expect.text?.length ?? 0) > 0, `${stage.name}: the stage must expect something`);
    if (index > 0) {
      await hidden.window.evaluate((window, url) => window.loadURL(url), stageUrl(target.page, stage.name));
      await page.waitForFunction((current) => window.__akraScenario?.stage.name === current, stage.name, { timeout: WAIT_MS });
    }
    await expectStage(page, stage);
    await page.waitForTimeout(SETTLE_MS);
    const png = join(outDir, `${stage.name}.png`);
    await hidden.captureViewport({ path: png, stage: stage.name });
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
