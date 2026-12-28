import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdir, mkdtemp, readFile, writeFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { _electron as electron } from "playwright-core";
import { observeHiddenWindow } from "./fixtures/hiddenWindow.mjs";
import { APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";
import { compare, openDiffTools, pickView } from "./fixtures/reviewMenu.mjs";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const evidence = resolve(process.env.AKRA_TOPBAR_EVIDENCE ?? join(desktop, "test-results", "top-bar-layout"));
await mkdir(evidence, { recursive: true });
const root = await mkdtemp(join(tmpdir(), "akra-topbar-"));
const run = promisify(execFile);
const gitEnv = { ...Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_"))), GIT_MASTER: "1" };
const git = async (...args) => (await run("git", ["-c", "user.name=Tester", "-c", "user.email=fixture@localhost.invalid",
  "-c", "commit.gpgsign=false", ...args], { cwd: root, env: gitEnv, windowsHide: true })).stdout;
await git("init", "-q", "-b", "main");
await git("config", "core.autocrlf", "false");
await writeFile(join(root, ".git/info/exclude"), "recording-*.jsonl\nprofile/\n");
const original = Array.from({ length: 30 }, (_, index) => `const original_${index + 1} = ${index + 1};`);
original[4] = "\tconst OLD_ONLY  = true;  ";
await writeFile(join(root, "selection.ts"), original.join("\n") + "\n");
await git("add", "."); await git("commit", "-qm", "Disposable top-bar fixture");
await writeFile(join(root, "selection.ts"), original.join("\n").replace("OLD_ONLY", "NEW_ONLY") + "\n");
const indexBefore = await git("write-tree"), diffBefore = await git("diff", "--binary");
const recordings = [];
for (const [index, source] of [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING].entries()) {
  const path = join(root, `recording-${index}.jsonl`);
  await writeFile(path, (await readFile(source, "utf8")).replaceAll("/work/example-app", root.replaceAll("\\", "/")));
  recordings.push(path);
}
const gateway = await startFakeGateway(uniqueTestEndpoint(), recordings, { appServer(method) {
  assert.ok(method !== "turn/start" && method !== "turn/steer", "No model turns");
  if (method === "akra/context/manifest") return { result: { manifest: { id: "a".repeat(64), entries: [] }, changed: false, unverifiedCount: 0 } };
} });
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_USER_DATA: join(root, "profile"), AKRA_DESKTOP_HIDDEN: "1" };
delete env.ELECTRON_RUN_AS_NODE;
const app = await electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
  args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
const receipt = { cases: [], display: null, modelTurns: null };
try {
  const page = await app.firstWindow();
  const { window: targetWindow, assertHidden, captureViewport } = await observeHiddenWindow(app, page);
  page.setDefaultTimeout(20_000);
  receipt.display = await app.evaluate(({ screen }) => screen.getAllDisplays().map(({ size, scaleFactor }) => ({ size, scaleFactor })));
  await targetWindow.evaluate(window => window.setSize(1600, 1000));
  await assertHidden("initial 1600x1000 resize");
  await page.getByTestId("connection-phase").filter({ hasText: "\uC5F0\uACB0\uB428" }).waitFor();
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("review-toggle").click();
  await compare(page, "index_worktree");
  const file = page.getByTestId("git-file").filter({ has: page.locator('summary > code[title="selection.ts"]') });
  await file.locator("summary").first().click();
  const view = file.getByTestId("snapshot-diff");
  await view.locator("[data-deletions]").waitFor();
  await openDiffTools(page, file);
  await view.getByLabel("고를 쪽").selectOption("old");
  await view.getByLabel("고를 첫 줄").fill("5");
  await view.getByLabel("고를 끝 줄").fill("6");
  await view.getByRole("button", { name: "이 줄 보기" }).press("Enter");
  const context = view.getByTestId("snapshot-context");
  await context.locator('[data-context-line="6"][data-selected="true"]').waitFor();
  const identity = await context.getAttribute("data-snapshot");
  assert.match(identity ?? "", /^[a-f0-9]{64}$/);
  const header = page.getByTestId("gateway-info");
  const more = page.getByTestId("tools-more");
  const menu = page.getByRole("dialog", { name: "도구", exact: true });
  assert.equal(await header.getByTestId("work-toggle").count(), 0);
  await more.click();
  await menu.getByRole("textbox").fill("깃허브");
  await menu.getByRole("button", { name: "업무 고정", exact: true }).waitFor();
  assert.deepEqual(await menu.locator(".tool-row .tool-launch").allTextContents(), ["업무"], "a tool is found by its other words");
  await menu.getByRole("textbox").fill("이슈");
  await menu.getByRole("button", { name: "업무 고정", exact: true }).waitFor({ state: "detached" });
  assert.deepEqual(await menu.locator(".tool-row .tool-launch").allTextContents(), ["이슈"], "a tool with the typed name comes alone");
  await menu.getByRole("textbox").fill("업무");
  await menu.getByRole("button", { name: "업무 고정", exact: true }).click();
  await page.keyboard.press("Escape");
  await header.getByTestId("work-toggle").waitFor();
  await more.click();
  await menu.getByRole("button", { name: "업무 고정 해제" }).click();
  await page.keyboard.press("Escape");
  assert.equal(await header.getByTestId("work-toggle").count(), 0);
  const buttons = header.locator("button:not(:disabled)");
  const labels = await buttons.evaluateAll(items => items.map(item => item.getAttribute("data-testid") ?? item.title ?? item.textContent));
  // 패널을 연 1200px 창에서는 입력창의 단추들이 두 줄이 된다. 보내기는 그때도 오른쪽 끝에 있다.
  await targetWindow.evaluate(window => window.setSize(1200, 800));
  await assertHidden("wrapped composer resize");
  await page.waitForFunction(() => innerWidth <= 1200);
  const send = await page.getByTestId("composer-send").evaluate(element => {
    const bar = element.closest(".composer-bar"), box = element.getBoundingClientRect();
    return { visible: element.checkVisibility(), wrapped: box.top >= bar.firstElementChild.getBoundingClientRect().bottom,
      gap: bar.getBoundingClientRect().right - parseFloat(getComputedStyle(bar).paddingRight) - box.right };
  });
  assert.ok(send.visible && send.wrapped && Math.abs(send.gap) <= 1, `the send button stays at the right end of the second line: ${JSON.stringify(send)}`);
  for (const [name, width, height, mode] of [
    ["narrow-split", 1000, 800, "split"], ["wide-split", 1600, 1000, "split"],
    ["wide-unified", 1600, 1000, "unified"], ["narrow-unified", 1000, 800, "unified"],
  ]) {
    await targetWindow.evaluate((window, size) => window.setSize(...size), [width, height]);
    await assertHidden(`${name} resize`);
    // 숨긴 창은 새 크기를 늦게 받는다. 패널이 좁은 창의 모양으로 바뀐 뒤에 잰다.
    await page.waitForFunction(narrow => document.querySelector("[data-testid=right-panel]").dataset.maximized === String(narrow), width === 1000);
    if (await view.locator(`[data-diff-style="${mode}"]`).count() === 0) await pickView(page, "diff-style-toggle");
    await view.locator(`[data-diff-style="${mode}"]`).waitFor();
    await page.evaluate(() => new Promise(resolveFrame => requestAnimationFrame(() => requestAnimationFrame(resolveFrame))));
    const bounds = await header.evaluate(element => {
      const rect = item => { const { x, y, width, height, right, bottom } = item.getBoundingClientRect(); return { x, y, width, height, right, bottom }; };
      const name = item => item.getAttribute("data-testid") ?? item.getAttribute("title") ?? item.textContent;
      const items = [...element.querySelectorAll(":scope > button, .top-title > *")]
        .map(item => ({ name: name(item), ...rect(item) })).filter(item => item.width > 0 && item.height > 0);
      const overlaps = [];
      for (let i = 0; i < items.length; i++) for (let j = i + 1; j < items.length; j++) {
        const a = items[i], b = items[j], width = Math.min(a.right, b.right) - Math.max(a.x, b.x), height = Math.min(a.bottom, b.bottom) - Math.max(a.y, b.y);
        if (width > 0.5 && height > 0.5) overlaps.push({ first: a.name, second: b.name, width, height });
      }
      const header = rect(element);
      const hiddenButtons = [...element.querySelectorAll("button")].filter(button => {
        const box = rect(button), hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
        return box.width < 1 || box.height < 1 || box.x < header.x || box.right > header.right + 0.5 ||
          box.y < header.y || box.bottom > header.bottom + 0.5 || !hit || !button.contains(hit);
      }).map(name);
      const title = element.querySelector(".top-title"), style = getComputedStyle(title);
      return { header, title: rect(title), titleScrollWidth: title.scrollWidth, titleFlexWrap: style.flexWrap, items, overlaps, hiddenButtons };
    });
    assert.deepEqual(await buttons.evaluateAll(items => items.map(item => item.getAttribute("data-testid") ?? item.title ?? item.textContent)), labels);
    await buttons.first().focus();
    for (let index = 0; index < labels.length; index++) {
      assert.equal(await buttons.nth(index).evaluate(button => button === document.activeElement), true, `${name}: focus order at ${labels[index]}`);
      if (index + 1 < labels.length) await page.keyboard.press("Tab");
    }
    assert.equal(await context.getAttribute("data-snapshot"), identity);
    assert.equal(await view.getByLabel("고를 쪽").inputValue(), "old");
    assert.deepEqual(await context.locator('[data-selected="true"]').evaluateAll(rows => rows.map(row => Number(row.dataset.contextLine))), [5, 6]);
    await view.getByRole("button", { name: "AI\uC5D0\uAC8C \uD53C\uB4DC\uBC31" }).press("Enter");
    // 폼은 고른 줄 밑에 있다. 패널이 줄지 않는다.
    await view.getByLabel("AI에게 보낼 의견").waitFor();
    assert.equal(await page.getByTestId("right-panel").getAttribute("data-maximized"), String(width === 1000));
    const [line, form] = await view.evaluate(root => [root.querySelector("diffs-container").shadowRoot.querySelector('[data-selected-line][data-column-number="6"]'), root.querySelector(".diff-feedback-editor")]
      .map(item => item.getBoundingClientRect().toJSON()));
    assert.ok(form.top >= line.bottom - 1 && form.top - line.bottom < 40 && form.right <= width, `${name}: the form is right under the line ${JSON.stringify([line, form])}`);
    await page.getByRole("button", { name: "취소", exact: true }).press("Enter");
    await page.getByLabel("AI에게 보낼 의견").waitFor({ state: "detached" });
    await page.evaluate(() => new Promise(resolveFrame => requestAnimationFrame(() => requestAnimationFrame(resolveFrame))));
    if (name === "narrow-split") {
      const panel = page.getByTestId("right-panel");
      assert.equal(await panel.getAttribute("data-maximized"), "true");
      await page.getByTestId("terminal-toggle").click();
      await page.getByTestId("terminal-dock").waitFor();
      assert.equal(await panel.getAttribute("data-maximized"), "false");
      await page.getByTestId("terminal-toggle").click();
      await page.getByTestId("terminal-dock").waitFor({ state: "hidden" });
      assert.equal(await panel.getAttribute("data-maximized"), "true");
    }
    const capture = await captureViewport({ path: join(evidence, `${name}.png`), caret: "initial", stage: `${name} capture` });
    receipt.cases.push({ name, mode, ...capture, ...bounds, focusOrder: labels, exactSelection: true });
  }
  // 1200×800 에서 위 막대는 한 줄이다. 어느 패널을 골라도 그 이름의 탭이 잘리지 않고 보인다 (plan 48).
  await targetWindow.evaluate(window => window.setSize(1200, 800));
  await assertHidden("panel tabs resize");
  const tabs = page.getByRole("navigation", { name: "오른쪽 패널" });
  const morePanels = page.getByRole("dialog", { name: "다른 패널" });
  const names = ["그래프", "스킬", "Tunnel", "업무", "이슈", "브라우저", "변경"];
  for (const name of names) {
    const tab = tabs.getByRole("button", { name, exact: true });
    if (await tab.count() === 0) {
      // 키보드만으로 고른다: 메뉴를 열면 검색 칸에 포커스가 있고, Enter 는 첫 항목을 연다.
      await page.getByTestId("panel-more").press("Enter");
      await morePanels.getByRole("textbox").fill(name);
      await page.keyboard.press("Enter");
    } else await tab.click();
    await page.waitForFunction(name => document.querySelector(".panel-tab-items > button.selected")?.textContent === name, name);
    const fit = await tabs.evaluate(nav => {
      const clip = nav.getBoundingClientRect();
      return { cut: [...nav.querySelectorAll(":scope > button")].filter(button => button.getBoundingClientRect().right > clip.right + 0.5).length,
        header: document.querySelector(".top-bar").getBoundingClientRect().height };
    });
    assert.equal(fit.cut, 0, `${name}: every shown tab fits`);
    assert.ok(fit.header < 60, `${name}: the top bar is one line, ${fit.header}px`);
  }
  // 넓은 창에서는 검토가 저절로 넓어지지 않는다. 그래서 폭을 바꾸는 단추도 없다. 좁은 창에는 있다.
  const split = page.getByRole("button", { name: /^(나란히|넓게) 보기$/ });
  assert.equal(await page.getByTestId("review-back").count(), 1, "the review panel is open");
  assert.equal(await split.count(), 0, "a wide window has no review width button");
  // 가장 좁은 패널에 검토 단추와 "AI 가 열었음" 이 함께 있어도 고른 탭과 "+N" 이 잘리지 않는다. 자리가 없으면 머리가 두 줄이 된다.
  await targetWindow.evaluate(window => window.setSize(800, 600));
  await assertHidden("narrow panel resize");
  await split.waitFor();
  if (await split.textContent() === "나란히 보기") await split.click();
  for (const badge of [false, true]) {
    const narrow = await page.evaluate(async (badge) => {
      const panel = document.querySelector(".right-panel"), header = panel.querySelector(".panel-tabs"), mark = document.createElement("span");
      panel.style.width = "360px";
      mark.className = "agent-ui-opened";
      mark.textContent = "AI 가 열었음";
      if (badge) header.querySelector(":scope > .icon-button").before(mark);
      await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
      const hidden = [...header.querySelectorAll("button")].filter(button => {
        const box = button.getBoundingClientRect(), y = box.y + box.height / 2;
        return [box.x + 2, box.right - 2].some(x => !button.contains(document.elementFromPoint(x, y)));
      }).map(button => button.textContent || button.title);
      const result = { hidden, width: panel.getBoundingClientRect().width, height: header.getBoundingClientRect().height, buttons: [...header.querySelectorAll("button")].map(button => button.textContent || button.title) };
      mark.remove();
      panel.style.width = "";
      return result;
    }, badge);
    assert.ok(narrow.buttons.some(text => text.startsWith("+")) && narrow.buttons.includes("대화로 돌아가기"), JSON.stringify(narrow));
    assert.deepEqual(narrow.hidden, [], `narrow panel header, badge ${badge}: ${JSON.stringify(narrow)}`);
  }
  // 알림은 위 막대가 두 줄이거나 확대되어도 막대와 입력창의 보내기 단추를 가리지 않는다. 가장 작은 창에서 본다.
  await targetWindow.evaluate(window => window.setSize(800, 600));
  await assertHidden("toast resize");
  for (const zoom of [1, 2]) {
    const toast = await page.evaluate(async (zoom) => {
      const header = document.querySelector(".top-bar"), item = document.createElement("div");
      header.style.zoom = String(zoom);
      item.className = "toast";
      item.textContent = "스레드를 보관했습니다.";
      document.querySelector(".toasts").append(item);
      await Promise.all(item.getAnimations().map(animation => animation.finished));
      const box = item.getBoundingClientRect(), hit = document.elementFromPoint(box.x + 1, box.y + 1);
      const result = { headerBottom: header.getBoundingClientRect().bottom, top: box.top, bottom: box.bottom, right: box.right, passes: !item.contains(hit) };
      item.remove();
      header.style.zoom = "";
      return result;
    }, zoom);
    assert.ok(toast.top >= toast.headerBottom && toast.bottom < 400 && toast.right <= 800 && toast.passes, `toast at top-bar zoom ${zoom}: ${JSON.stringify(toast)}`);
  }
  assert.equal(await git("write-tree"), indexBefore);
  assert.equal(await git("diff", "--binary"), diffBefore);
  receipt.modelTurns = gateway.receivedMethods.filter(method => method === "turn/start" || method === "turn/steer").length;
  assert.equal(receipt.modelTurns, 0);
  await writeFile(join(evidence, "bounds.json"), JSON.stringify(receipt, null, 2));
  for (const item of receipt.cases) {
    assert.deepEqual(item.overlaps, [], `${item.name}: top-bar elements overlap`);
    assert.deepEqual(item.hiddenButtons, [], `${item.name}: top-bar controls must remain visible and hittable`);
  }
  await assertHidden("top-bar layout complete");
  console.log("PASS top-bar narrow/wide split/unified bounds, focus order, controls, exact selection; no model turns");
} catch (error) {
  await writeFile(join(evidence, "bounds.json"), JSON.stringify({ ...receipt, error: String(error) }, null, 2));
  throw error;
} finally {
  // Hiding the terminal dock deliberately left its synthetic PTY open.
  await app.evaluate(({ dialog }) => {
    dialog.showMessageBoxSync = (...args) => {
      const { detail, buttons } = args.at(-1);
      if (detail.includes("내장 터미널")) return buttons.length - 1;
      throw new Error("Unexpected dialog in top-bar teardown");
    };
  });
  await app.close(); await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 250 });
}
