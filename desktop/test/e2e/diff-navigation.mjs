import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { once } from "node:events";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { cpus, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { promisify } from "node:util";
import { _electron as electron } from "playwright-core";
import { observeHiddenWindow } from "./fixtures/hiddenWindow.mjs";
import { compare, openDiffTools, pickView, refreshReview } from "./fixtures/reviewMenu.mjs";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const fake = await import(pathToFileURL(join(desktop, "test/fake-gateway/fakeGateway.ts")).href);
const root = await mkdtemp(join(tmpdir(), "akra-diff-navigation-"));
const evidence = resolve(process.env.AKRA_DIFF_EVIDENCE ?? join(desktop, "test-results", "diff-navigation"));
await mkdir(evidence, { recursive: true });
const run = promisify(execFile);
const gitEnv = { ...Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_"))), GIT_MASTER: "1" };
const git = async (...args) => (await run("git", ["-c", "user.name=Tester", "-c", "user.email=fixture@localhost.invalid",
  "-c", "commit.gpgsign=false", ...args], { cwd: root, windowsHide: true, env: gitEnv })).stdout;
await git("init", "-q", "-b", "main"); await git("config", "core.autocrlf", "false");
await writeFile(join(root, ".git", "info", "exclude"), "recording-*.jsonl\nprofile*/\n");
const files = Array.from({ length: 98 }, (_, index) => ({ path: `small-${String(index).padStart(3, "0")}.ts`, count: 40 }));
files.push({ path: "large.ts", count: 1000 }, { path: "context.ts", count: 400 });
const content = (file, changed) => Array.from({ length: file.count }, (_, index) =>
  file.path === "context.ts" ? (changed && index % 5 === 4 ? `const WORKTREE_${index + 1} = true;` : `const unchanged_${index + 1} = ${index + 1};`)
    : `const ${changed ? "updated" : "original"}_${index + 1} = ${index + 1};`).join("\n") + "\n";
for (const file of files) await writeFile(join(root, file.path), content(file, false));
await git("add", "."); await git("commit", "-qm", "100 file fixture");
const context = files.find(file => file.path === "context.ts");
assert.ok(context);
await writeFile(join(root, context.path), content(context, false).replace("const unchanged_40 = 40;", "const INDEX_ONLY = true;"));
await git("add", "context.ts");
for (const file of files) await writeFile(join(root, file.path), content(file, true));
const counts = (await git("diff", "--numstat")).trim().split("\n").map(line => line.split("\t"));
assert.equal(counts.length, 100);
assert.equal(counts.reduce((sum, row) => sum + Number(row[0]) + Number(row[1]), 0), 10000);
const indexBefore = await git("diff", "--cached");
const recordings = [];
for (const [index, source] of [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING].entries()) {
  const recording = join(root, `recording-${index}.jsonl`);
  await writeFile(recording, (await readFile(source, "utf8")).replaceAll("/work/example-app", root.replaceAll("\\", "/")));
  recordings.push(recording);
}
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, recordings);
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile") };
delete env.ELECTRON_RUN_AS_NODE;
const launch = (args = [], userData = "profile") => electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
  args: [desktop, ...args], env: { ...env, AKRA_DESKTOP_USER_DATA: join(root, userData) } });
// macOS 는 마지막 창을 닫아도 앱이 남는다. 기다린 뒤에도 남으면 끝낸다.
async function closeApp(application) {
  const child = application.process();
  const exited = once(child, "exit");
  for (const window of application.windows()) await window.close();
  await Promise.race([exited, new Promise(resolveWait => setTimeout(resolveWait, 10_000))]);
  if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
}
// 상단 막대 단추, 패널 탭, 사이드바·상단 막대·오른쪽 패널이 서로 겹치지 않고 창 안에 있다.
// 탭 목록에는 폭에 들어가는 탭만 있다. 고른 탭은 늘 있고, 나머지는 "+N" 메뉴에 있다 (plan 48).
async function assertLayout(target, stage, width, zoom) {
  await target.waitForFunction(expected => Math.abs(window.innerWidth - expected) <= 1, width / zoom);
  await target.evaluate(() => new Promise(resolveFrame => requestAnimationFrame(() => requestAnimationFrame(resolveFrame))));
  const problems = await target.evaluate(() => {
    const nav = document.querySelector(".panel-tab-items"), clip = nav.getBoundingClientRect();
    const boxes = (selector, within = null) => [...document.querySelectorAll(selector)].map(element => {
      const r = element.getBoundingClientRect();
      const x = Math.max(r.x, within?.x ?? -Infinity), y = Math.max(r.y, within?.y ?? -Infinity);
      const right = Math.min(r.right, within?.right ?? Infinity), bottom = Math.min(r.bottom, within?.bottom ?? Infinity);
      return { name: element.getAttribute("data-testid") ?? element.getAttribute("title") ?? element.textContent.trim().slice(0, 20),
        x, y, right, bottom, width: right - x, height: bottom - y };
    }).filter(box => box.width > 0 && box.height > 0);
    const tabs = boxes(".panel-tab-items > button", clip);
    const groups = [
      boxes('[data-testid="gateway-info"] > button, [data-testid="gateway-info"] .top-title > *'),
      boxes(".panel-tabs > *"),
      tabs,
      boxes('[data-testid="gateway-info"], [data-testid="folders"], [data-testid="right-panel"]'),
    ];
    const found = [];
    for (const items of groups) for (let i = 0; i < items.length; i += 1) for (let j = i + 1; j < items.length; j += 1) {
      const a = items[i], b = items[j];
      if (Math.min(a.right, b.right) - Math.max(a.x, b.x) > 0.5 && Math.min(a.bottom, b.bottom) - Math.max(a.y, b.y) > 0.5) found.push(`overlap ${a.name} / ${b.name}`);
    }
    for (const box of groups.flat()) {
      if (box.x < -0.5 || box.y < -0.5 || box.right > window.innerWidth + 0.5 || box.bottom > window.innerHeight + 0.5) found.push(`outside ${box.name}`);
    }
    if (nav.scrollWidth > nav.clientWidth) found.push("tabs are cut off");
    if (!nav.querySelector("button.selected")) found.push("the selected tab is not shown");
    return { found, counts: groups.map(items => items.length) };
  });
  assert.deepEqual(problems.found, [], stage);
  assert.ok(problems.counts.every(count => count > 0), `${stage}: ${problems.counts}`);
}
const app = await launch();
let hidden;
try {
  const page = await app.firstWindow();
  hidden = await observeHiddenWindow(app, page);
  const { window: targetWindow, assertHidden, captureViewport } = hidden;
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  console.log("STEP connected");
  await page.getByTestId("thread-entry").first().click();
  const draft = page.getByTestId("composer-input");
  await draft.fill("검토 중 초안");
  await page.getByTestId("review-toggle").click();
  console.log("STEP review");
  await compare(page, "index_worktree");
  const fileEntry = path => page.getByTestId("git-file").filter({ has: page.locator(`summary > code[title="${path}"]`) });
  const other = fileEntry("small-000.ts");
  await other.locator("summary").first().click();
  await other.getByTestId("snapshot-diff").waitFor();
  await other.locator("summary").first().click();
  const entry = fileEntry("context.ts");
  await entry.locator("summary").first().click();
  const view = entry.getByTestId("snapshot-diff");
  // The controls leave the panel to the diff (plan 49): head, delivery, search, one folded file, and this file's head.
  await view.locator("[data-line]").first().waitFor();
  assert.match(await view.locator("[data-line]").first().evaluate((line) => getComputedStyle(line).fontFamily), /"Malgun Gothic", monospace$/, "the diff draws Hangul with the code font of the app");
  const diffTop = await view.locator(".diff-lines").evaluate(diff => {
    const panel = diff.closest('[data-zoom-scope="panel:review"]');
    return diff.getBoundingClientRect().top - panel.getBoundingClientRect().top + panel.scrollTop - diff.closest("[data-git-path]").offsetTop + panel.querySelector(".working-tree-files").offsetTop;
  });
  assert.ok(diffTop < 240, `the first diff starts ${diffTop}px below the panel top`);
  await view.locator('[data-deletions] [data-column-number="40"]').click();
  await view.locator('[data-deletions] [data-column-number="41"]').click({ modifiers: ["Shift"] });
  assert.equal(await view.getByLabel("고를 첫 줄").inputValue(), "40");
  assert.equal(await view.getByLabel("고를 끝 줄").inputValue(), "41");
  await view.locator('[data-deletions] [data-column-number="41"]').hover();
  await page.mouse.down();
  await view.locator('[data-deletions] [data-column-number="43"]').hover();
  await page.evaluate(() => new Promise(resolveFrame => requestAnimationFrame(resolveFrame)));
  await page.mouse.up();
  await page.waitForFunction(() => document.querySelector('input[aria-label="고를 끝 줄"]')?.value === "43");
  assert.equal(await view.getByLabel("고를 쪽").inputValue(), "old");
  assert.equal(await view.getByLabel("고를 끝 줄").inputValue(), "43");
  await openDiffTools(page, entry);
  await view.getByLabel("고를 쪽").selectOption("old");
  await view.getByLabel("이 파일의 변경에서 찾기").fill("INDEX_ONLY");
  await view.getByRole("button", { name: "다음 결과", exact: true }).click();
  const snippet = view.getByTestId("snapshot-context");
  await snippet.locator('[data-context-line="40"] code').filter({ hasText: "INDEX_ONLY" }).waitFor();
  console.log("STEP old-context");
  await snippet.getByRole("button", { name: "앞뒤 10줄 더 보기" }).click();
  await snippet.locator('[data-context-line="20"] code').filter({ hasText: "const unchanged_20 = 20;" }).waitFor();
  await pickView(page, "diff-style-toggle");
  await view.locator('[data-diff-style="unified"]').waitFor();
  assert.equal(await snippet.locator('[data-context-line="40"]').getAttribute("data-selected"), "true");
  await pickView(page, "diff-wrap-toggle");
  await view.getByLabel("공백 표시").check();
  assert.ok((await snippet.locator('[data-context-line="40"] code').textContent()).includes("INDEX_ONLY"));
  await view.getByLabel("공백 표시").uncheck();
  assert.equal(await entry.getByRole("button", { name: "다음 변경" }).count(), 0, "one change needs no stepper");
  await view.getByLabel("고를 첫 줄").fill("40");
  await view.getByLabel("고를 끝 줄").fill("40");
  await view.getByRole("button", { name: "이 줄 보기" }).press("Enter");
  await snippet.locator('[data-context-line="40"] code').filter({ hasText: "INDEX_ONLY" }).waitFor();
  const panel = page.getByTestId("right-panel");
  const returnToThread = async () => {
    await snippet.locator('[data-context-line="40"]').scrollIntoViewIfNeeded();
    const before = await snippet.evaluate(el => el.getBoundingClientRect().top);
    await page.getByTestId("review-back").click();
    await panel.waitFor({ state: "hidden" });
    assert.equal(await draft.inputValue(), "검토 중 초안");
    await page.getByRole("button", { name: "검토 계속" }).click();
    await snippet.locator('[data-context-line="40"][data-selected="true"]').waitFor();
    const after = await snippet.evaluate(el => el.getBoundingClientRect().top);
    assert.ok(Math.abs(before - after) < 3, "reading position restored " + before + " -> " + after);
  };
  await returnToThread();
  await targetWindow.evaluate(window => window.setContentSize(3840, 2160));
  await assertHidden("3840x2160 resize");
  await assertLayout(page, "3840x2160 zoom 1", 3840, 1);
  await captureViewport({ path: join(evidence, "context-4k.png"), animations: "disabled", stage: "large context capture" });
  await targetWindow.evaluate(window => window.webContents.setZoomFactor(1.5));
  await assertHidden("150% page zoom");
  await page.waitForFunction(() => document.querySelector('[data-testid="right-panel"]').getBoundingClientRect().right <= window.innerWidth + 1);
  await assertLayout(page, "3840x2160 zoom 1.5", 3840, 1.5);
  await snippet.locator('[data-context-line="40"]').scrollIntoViewIfNeeded();
  await captureViewport({ path: join(evidence, "context-4k-150.png"), caret: "initial", stage: "150% context capture" });
  await targetWindow.evaluate(window => { window.webContents.setZoomFactor(1); window.setContentSize(1000, 800); });
  await assertHidden("1000x800 resize");
  await assertLayout(page, "1000x800 zoom 1", 1000, 1);
  await captureViewport({ path: join(evidence, "context-narrow.png"), animations: "disabled", stage: "context-narrow capture" });
  assert.ok((await panel.boundingBox()).width > 650);
  await returnToThread();
  // 좁은 창에서는 사이드바가 패널에 자리를 내준다. 다시 열어서 패널의 확대가 사이드바를 바꾸지 않는지 본다.
  await page.getByTestId("sidebar-toggle").click();
  const sidebarWidth = (await page.getByTestId("folders").boundingBox()).width;
  const tabsHeight = (await page.locator(".right-panel > header").boundingBox()).height;
  await page.evaluate(() => { window.akra.zoom.step("panel:review", "in"); window.akra.zoom.step("panel:review", "in"); window.akra.zoom.step("panel:review", "in"); });
  await page.waitForFunction(() => getComputedStyle(document.querySelector('[data-zoom-scope="panel:review"]')).zoom === "1.5");
  assert.equal((await page.getByTestId("folders").boundingBox()).width, sidebarWidth);
  assert.equal((await page.locator(".right-panel > header").boundingBox()).height, tabsHeight);
  await assertLayout(page, "1000x800 review panel zoom 1.5", 1000, 1);
  await snippet.locator('[data-context-line="40"]').scrollIntoViewIfNeeded();
  await captureViewport({ path: join(evidence, "context-panel-150.png"), animations: "disabled", stage: "context-panel-150 capture" });
  await page.evaluate(() => window.akra.zoom.step("panel:review", "reset"));
  console.log("STEP screenshots");
  await writeFile(join(root, "context.ts"), content(context, true).replace("WORKTREE_40", "LATER_FILE"));
  await snippet.getByRole("button", { name: "앞뒤 10줄 더 보기" }).click();
  await snippet.getByRole("status").filter({ hasText: "고른 뒤에 파일이나 비교하는 커밋이 바뀌었습니다" }).waitFor();
  assert.ok((await snippet.locator('[data-context-line="40"] code').textContent()).includes("INDEX_ONLY"));
  await page.getByRole("button", { name: "나란히 보기", exact: true }).click();
  // Switching comparison removes the old selection and its in-flight context.
  await compare(page, "head_index");
  await entry.locator('[data-testid="snapshot-diff"][data-source="head_index"]').waitFor();
  assert.equal(await entry.getByTestId("snapshot-context").count(), 0);
  await compare(page, "index_worktree");
  const large = fileEntry("large.ts");
  const started = performance.now();
  await large.locator("summary").first().click();
  const firstDisplay = large.getByText("const updated_1000 = 1000;", { exact: true }).waitFor().then(() => performance.now() - started);
  const composer = page.getByTestId("composer-input");
  const responseMs = [];
  for (let index = 0; index < 20; index += 1) {
    const tick = performance.now();
    await composer.fill(`typing while diff loads ${index}`);
    responseMs.push(performance.now() - tick);
  }
  await large.getByTestId("snapshot-diff").locator('[data-diff-style]').waitFor();
  const warm2000Ms = await firstDisplay;
  assert.equal(await composer.inputValue(), "typing while diff loads 19");
  assert.equal(await git("diff", "--cached"), indexBefore);
  await large.locator("summary").first().scrollIntoViewIfNeeded();
  await captureViewport({ path: join(evidence, "large-diff.png"), animations: "disabled", stage: "large-diff capture" });
  const switchMs = [];
  const switchCallMs = [];
  for (let index = 0; index < 20; index += 1) {
    // 찾기 칸의 Enter 가 다음 파일을 연다.
    const next = page.getByLabel("변경 파일과 바뀐 줄 찾기");
    await next.evaluate(button => {
      button.dataset.measureNext = "true";
      delete button.dataset.frameMs;
      button.addEventListener("keydown", () => {
        const started = performance.now();
        requestAnimationFrame(() => requestAnimationFrame(() => {
          button.dataset.openCount = String(document.querySelectorAll('[data-testid="git-file"][open]').length);
          button.dataset.frameMs = String(performance.now() - started);
        }));
      }, { once: true });
    });
    const tick = performance.now();
    await next.press("Enter");
    switchCallMs.push(performance.now() - tick);
    await page.waitForFunction(() => document.querySelector('[data-measure-next]')?.hasAttribute("data-frame-ms"));
    const sample = await next.evaluate(button => ({ ms: Number(button.dataset.frameMs), open: Number(button.dataset.openCount) }));
    assert.equal(sample.open, 1, "File navigation must keep only the target file expanded.");
    switchMs.push(sample.ms);
  }
  await assertHidden("navigation measurements complete");
  const report = { platform: process.platform, cpu: cpus()[0]?.model, electron: await app.evaluate(() => process.versions.electron),
    files: 100, changedLines: 10000, largeChangedLines: 2000, warm2000Ms,
    inputP95Ms: responseMs.toSorted((a, b) => a - b)[18], fileSwitchP95Ms: switchMs.toSorted((a, b) => a - b)[18],
    fileSwitchAutomationP95Ms: switchCallMs.toSorted((a, b) => a - b)[18], responseMs, switchMs, switchCallMs,
    note: "Warm syntax engine; file capture is fresh. Input timings include Playwright IPC. File switch measures Enter in the file search through two animation frames. 150% uses Electron zoom, not an OS DPI change." };
  await writeFile(join(evidence, "timings.json"), JSON.stringify(report, null, 2));
  await writeFile(join(root, "fallback.txt"), Array.from({ length: 6000 }, (_, index) => `fallback ${index + 1}`).join("\n"));
  await writeFile(join(root, "oversized.txt"), "x".repeat((1 << 20) + 1));
  await writeFile(join(root, "binary.bin"), "binary\0bytes");
  await refreshReview(page);
  const fallback = fileEntry("fallback.txt");
  await fallback.locator("summary").first().click();
  await fallback.getByRole("status").filter({ hasText: "줄 번호를 적어서 고르세요" }).waitFor();
  await fallback.getByRole("button", { name: "뒤의 1,000줄", exact: true }).waitFor();
  assert.equal(await fallback.locator(".diff-line").count(), 1000);
  await fallback.getByRole("button", { name: "뒤의 1,000줄", exact: true }).click();
  assert.equal(await fallback.locator(".diff-line").count(), 1000);
  // 줄을 직접 고를 수 없는 표시에서는 줄 범위의 칸이 처음부터 보인다.
  assert.ok(await fallback.getByLabel("고를 첫 줄").isVisible());
  await fallback.getByLabel("고를 첫 줄").fill("");
  assert.equal(await fallback.getByRole("button", { name: "이 줄 보기" }).isEnabled(), false);
  await fallback.getByLabel("고를 첫 줄").fill("6000");
  await fallback.getByLabel("고를 끝 줄").fill("6000");
  await fallback.getByRole("button", { name: "이 줄 보기" }).click();
  await fallback.locator('[data-context-line="6000"] code').filter({ hasText: "fallback 6000" }).waitFor();
  await fallback.locator('[data-context-line="6000"]').scrollIntoViewIfNeeded();
  await captureViewport({ path: join(evidence, "bounded-fallback.png"), animations: "disabled", stage: "bounded-fallback capture" });
  const oversized = fileEntry("oversized.txt");
  await oversized.locator("summary").first().click();
  await oversized.getByRole("status").filter({ hasText: "파일이 1 MiB 보다 큽니다" }).waitFor();
  assert.ok(await page.locator('[data-zoom-scope="panel:review"]').evaluate(element =>
    element.scrollWidth <= element.clientWidth + 1), "Oversized source must scroll inside its code view, not the whole panel.");
  const binary = fileEntry("binary.bin");
  await binary.locator("summary").first().click();
  await binary.getByText("바이너리 파일입니다.", { exact: true }).waitFor();
  assert.equal(await binary.getByTestId("snapshot-diff").count(), 0);
  await page.getByTitle("밝은 화면 / 어두운 화면", { exact: true }).click();
  await fallback.locator('[data-context-line="6000"]').scrollIntoViewIfNeeded();
  assert.equal(await fallback.locator('[data-context-line="6000"]').getAttribute("data-selected"), "true");
  await captureViewport({ path: join(evidence, "bounded-fallback-dark.png"), animations: "disabled", stage: "bounded-fallback-dark capture" });
  const location = page.getByTestId("review-location");
  assert.equal(await location.getAttribute("title"), `이 PC · ${root.replaceAll("\\", "/")}`);
  assert.match(await location.innerText(), /main/);
  await page.getByTestId("new-folder-thread").click();
  // 새 스레드 화면도 같은 폴더를 고른다. 패널은 그 폴더의 변경을 계속 보인다.
  await page.getByTestId("home-folder-state").getByText(/^main · /).waitFor();
  await page.getByTestId("git-file").first().waitFor();
  assert.match(await location.innerText(), /main/);
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("git-file").first().waitFor();
  assert.match(await location.innerText(), /main/);
  await page.getByTestId("review-back").click();
  await page.getByTestId("new-folder-thread").click();
  await panel.waitFor({ state: "detached" });
  await page.getByTestId("thread-entry").first().click();
  await draft.waitFor({ state: "visible" });
  assert.equal(await panel.count(), 0);
  // Chromium 의 장치 배율 강제(1.5)로 다시 띄운다. OS 디스플레이 설정은 바꾸지 않는다.
  const scaled = await launch(["--force-device-scale-factor=1.5"], "profile-scaled");
  try {
    const scaledPage = await scaled.firstWindow();
    const scaledHidden = await observeHiddenWindow(scaled, scaledPage);
    await scaledPage.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
    await scaledPage.getByTestId("thread-entry").first().click();
    await scaledPage.getByTestId("review-toggle").click();
    await scaledPage.getByTestId("git-file").first().waitFor();
    assert.equal(await scaledPage.evaluate(() => window.devicePixelRatio), 1.5);
    for (const zoom of [1, 1.5]) {
      await scaledHidden.window.evaluate((window, factor) => { window.setContentSize(3840, 2160); window.webContents.setZoomFactor(factor); }, zoom);
      await assertLayout(scaledPage, `device scale 1.5, 3840x2160 zoom ${zoom}`, 3840, zoom);
    }
    await scaledHidden.assertHidden("device scale 1.5 layout");
  } finally { await closeApp(scaled); }
  console.log("PASS exact old-side context, expansion, selection across mode/wrap, stale retention, keyboard search, input during 100-file diff, 4K/zoom/device-scale layout without overlap");
  console.log(JSON.stringify(report));
} catch (error) {
  console.error(error);
  const page = await app.firstWindow();
  await writeFile(join(evidence, "failure.txt"), await page.locator("body").innerText());
  if (hidden) await hidden.captureViewport({ path: join(evidence, "failure.png"), animations: "disabled", timeout: 10_000, stage: "failure capture" }).catch((failure) => console.error(failure));
  throw error;
} finally {
  await closeApp(app); await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 250 });
}
