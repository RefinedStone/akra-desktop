// `npm run scenario:capture -- <이름> [--variant <시안>] [--out <폴더>] [--dev]`: 화면 시나리오(plan 44)를 단계마다 찍는다.
// 빌드한 `scenario.html` 을 preload 없는 숨긴 Electron 창에서 연다 (`scenario-window.mjs`). `--dev` 는 Vite 개발 서버를 연다
// (React StrictMode 가 효과를 두 번 돌린다). 단계마다 기대 화면을 확인한 뒤 찍고, 실패하면 0 이 아닌 값으로 끝난다.
// 시안이 있으면 시안마다 단계마다 찍고 (`<폴더>/<시안>/<단계>.png`), 같은 단계에서 시안 자리 밖의 화면이 같은지 본다.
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
const only = option("--variant");
const values = new Set([option("--out"), only]);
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

const stageUrl = (page, stage, variant) =>
  `${page}?scenario=${encodeURIComponent(name)}${stage ? `&stage=${encodeURIComponent(stage)}` : ""}${variant ? `&variant=${encodeURIComponent(variant)}` : ""}`;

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
  // 모달 창은 맨 위 층에 그려지므로 그 바깥의 스크롤 영역에 잘리지 않는다.
  for (let parent = element.matches(":modal") ? null : element.parentElement; parent; parent = parent.matches(":modal") ? null : parent.parentElement) {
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

/**
 * 시안 자리마다 기존 화면의 영역이다 (`src/renderer/slots.ts` 의 `SLOT_NAMES`). 어느 시안이 그 자리를 쓰면 모든 시안에서
 * 그 영역을 비교에서 뺀다. 시안이 기존 화면 옆에 더한 것은 `data-slot` 칸 안에 있으므로 같이 빠진다.
 */
const SLOT_REGIONS = {
  sidebar: ".sidebar", "top-bar": ".top-bar", main: ".main-view", "right-panel": ".right-panel",
  // 대화 끝의 자리는 제품에서 빈 자리이다. 시안이 든 칸만 뺀다.
  "conversation-end": '[data-slot="conversation-end"]',
  // 대화 위의 줄과 입력창도 시안이 든 칸만 뺀다 (plan 45).
  "conversation-top": '[data-slot="conversation-top"]', composer: '[data-slot="composer"]',
  // 위 막대와 패널 머리의 일부이다 (plan 48).
  "top-tools": '[data-slot="top-tools"]', "panel-tabs": '[data-slot="panel-tabs"]',
  // 변경 패널의 내용이다 (plan 49).
  "review-panel": '[data-slot="review-panel"]',
  // ChatGPT 대화 위의 목표 한 줄이다 (plan 51).
  "goal-panel": '[data-slot="goal-panel"]',
  // 설정 창이다 (plan 52). 시안이 창의 크기도 바꾼다.
  settings: ".settings-modal",
  // 작업 편집 창 (plan 54) 과 새 이슈 화면 (plan 55) 이다.
  "task-editor": '[data-slot="task-editor"]', "issue-create": '[data-slot="issue-create"]', "issue-panel": '[data-slot="issue-panel"]',
  // 새 스레드 화면의 제목 아래이다 (plan 57).
  "home-start": '[data-slot="home-start"]',
  // 끝난 턴의 과정이다 (plan 58). 높이가 바뀌면 대화의 스크롤도 바뀌므로 대화 전체를 뺀다.
  "turn-work": '[data-testid="conversation"]',
  // 긴 대화의 질문 한 줄이다 (plan 59).
  "question-nav": '[data-slot="question-nav"]',
  // Akra 패널의 내용이다 (plan 61).
  "kernel-panel": '[data-slot="kernel-panel"]',
  // 그래프 패널의 내용이다 (plan 62).
  "git-graph": '[data-slot="git-graph"]',
  "skills-panel": '[data-slot="skills-panel"]',
  // 저장 공간 패널의 내용이다 (plan 64).
  "storage-panel": '[data-slot="storage-panel"]',
};

/**
 * 시안 자리(`data-slot`), 뺄 영역, 띠 밖에 보이는 글자이다. 시안은 자리에만 들어가므로 같은 단계에서는 시안마다 같아야 한다.
 * CSS 로 숨긴 글자(`visibility`, `opacity`)와 그림 범위 밖의 글자는 보이지 않으므로 넣지 않는다. 페이지 안에서 돈다.
 */
function outsideSlots(regions, inArea) {
  const skip = `[data-slot], [data-testid="scenario-band"]${regions ? `, ${regions}` : ""}`;
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const parts = [];
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const parent = node.parentElement;
    if (!parent || parent.closest(skip)) continue;
    if (!parent.checkVisibility({ visibilityProperty: true, opacityProperty: true }) || !inArea(parent)) continue;
    const text = node.textContent?.trim();
    if (text) parts.push(text);
  }
  return parts;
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
      // `--variant` 이면 처음부터 그 시안을 연다. 다른 시안을 띄우면 그 오류와 요청이 이 캡처의 집계에 섞인다.
      AKRA_SCENARIO_URL: stageUrl(target.page, null, only),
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
  const { label, stageNames, variants, usedSlots } = await page.evaluate(() => ({
    label: window.__akraScenario.label,
    stageNames: window.__akraScenario.stages.map((stage) => stage.name),
    variants: window.__akraScenario.variants.map((variant) => variant.id),
    usedSlots: [...new Set(window.__akraScenario.variants.flatMap((variant) => variant.slots))],
  }));
  for (const slot of usedSlots) assert.ok(Object.hasOwn(SLOT_REGIONS, slot), `no region for the slot ${slot}: add it to SLOT_REGIONS`);
  const regions = usedSlots.map((slot) => SLOT_REGIONS[slot]).join(", ");
  if (only) assert.ok(variants.includes(only), `no variant ${only}: the scenario has ${variants.join(", ") || "no variants"}`);
  const runs = only ? [only] : variants.length ? variants : [null];
  const outsideByStage = new Map();
  const report = { scenario: name, mode: dev ? "dev" : "build", stages: [], consoleErrors, counts: null, outsideSlots: [] };
  for (const variant of runs) {
    const dir = variant ? join(outDir, variant) : outDir;
    await mkdir(dir, { recursive: true });
    for (const stageName of stageNames) {
      const where = variant ? `${variant}/${stageName}` : stageName;
      const opened = await page.evaluate(() => ({ stage: window.__akraScenario.stage.name, variant: window.__akraScenario.variant?.id ?? null }));
      if (opened.stage !== stageName || opened.variant !== variant) {
        await hidden.window.evaluate((window, url) => window.loadURL(url), stageUrl(target.page, stageName, variant));
        await page.waitForFunction(
          ([wantStage, wantVariant]) => window.__akraScenario?.stage.name === wantStage && (window.__akraScenario.variant?.id ?? null) === wantVariant,
          [stageName, variant],
          { timeout: WAIT_MS },
        );
      }
      // 시안이 단계의 `steps` 와 기대 화면을 바꿀 수 있으므로, 연 페이지의 것을 읽는다.
      const stage = await page.evaluate(() => ({ name: window.__akraScenario.stage.name, expect: window.__akraScenario.stage.expect }));
      assert.ok((stage.expect.testIds?.length ?? 0) + (stage.expect.text?.length ?? 0) > 0, `${where}: the stage must expect something`);
      await page.waitForFunction(() => window.__akraScenario?.steps.status !== "running", null, { timeout: WAIT_MS });
      const steps = await page.evaluate(() => window.__akraScenario.steps);
      assert.equal(steps.status, "done", `${where}: ${steps.detail ?? "steps failed"}`);
      await expectStage(page, stage);
      await assertBandExcluded(page, label);
      await page.waitForTimeout(SETTLE_MS);
      // 기다린 사이에 기대 화면이 사라지지 않았는지 찍기 바로 전과 뒤에 다시 본다.
      const before = await missingNow(page, stage);
      assert.deepEqual(before, [], `${where}: not shown before the capture: ${before.join(", ")}`);
      const png = join(dir, `${stageName}.png`);
      // 숨긴 창의 첫 캡처는 지난 프레임일 수 있다. 한 번 찍어 새 프레임을 그리게 한 뒤 다시 찍는다.
      await hidden.captureViewport({ path: png, stage: where });
      await page.waitForTimeout(SETTLE_MS);
      await hidden.captureViewport({ path: png, stage: where });
      const after = await missingNow(page, stage);
      assert.deepEqual(after, [], `${where}: not shown after the capture: ${after.join(", ")}`);
      const outside = await page.evaluate(`(${outsideSlots})(${JSON.stringify(regions)}, ${inCapturedArea})`);
      const seen = outsideByStage.get(stageName);
      if (!seen) outsideByStage.set(stageName, { variant, outside });
      else if (JSON.stringify(seen.outside) !== JSON.stringify(outside)) {
        const added = outside.filter((text) => !seen.outside.includes(text));
        const removed = seen.outside.filter((text) => !outside.includes(text));
        report.outsideSlots.push({ stage: stageName, variants: [seen.variant, variant], added, removed });
      }
      const runtime = await page.evaluate(() => ({
        missing: [...window.__akraScenario.missing],
        subscriptions: window.__akraScenario.activeSubscriptions(),
      }));
      report.stages.push({ name: where, png, bytes: (await stat(png)).size, ...runtime });
    }
  }
  report.counts = await application.evaluate(() => globalThis.__scenarioCounts);
  await writeFile(join(outDir, "report.json"), `${JSON.stringify(report, null, 2)}\n`);

  const problems = [];
  if (report.counts.ipc !== 0) problems.push(`IPC from the scenario window: ${report.counts.ipc}`);
  if (report.counts.blockedRequests.length) problems.push(`blocked requests: ${report.counts.blockedRequests.join(", ")}`);
  if (report.counts.blockedNavigations.length) problems.push(`blocked navigations: ${report.counts.blockedNavigations.join(", ")}`);
  if (report.counts.deniedWindows.length) problems.push(`denied windows: ${report.counts.deniedWindows.join(", ")}`);
  if (consoleErrors.length) problems.push(`console errors:\n  ${consoleErrors.join("\n  ")}`);
  for (const diff of report.outsideSlots) {
    problems.push(`${diff.stage}: the screen outside the slots differs between ${diff.variants.join(" and ")} (added: ${diff.added.join(" | ") || "-"}; removed: ${diff.removed.join(" | ") || "-"})`);
  }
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
