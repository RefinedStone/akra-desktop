// B7: product entry and renderer, A1 fixtures, fake Gateway only. No preload, real account, or model process.
import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { _electron as electron } from "playwright-core";
import { build } from "vite";
import { observeHiddenWindow } from "./fixtures/hiddenWindow.mjs";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const output = process.env.AKRA_E2E_ARTIFACT_DIR ?? join(desktop, "test-results/akra-sheet");
await mkdir(output, { recursive: true });
await build({ configFile: join(desktop, "scenario.vite.config.mts"), logLevel: "warn" });
const temporary = await mkdtemp(join(tmpdir(), "akra-sheet-"));
const base = pathToFileURL(join(desktop, "scenario-out/build/scenario.html")).href;
const url = (stage, language = "ko") => base + "?scenario=65-akra-sheet&stage=" + stage + "&language=" + language;
const env = { ...process.env, AKRA_SCENARIO_USER_DATA: temporary, AKRA_SCENARIO_URL: url("off") };
delete env.ELECTRON_RUN_AS_NODE;
const app = await electron.launch({
  executablePath: createRequire(import.meta.url)("electron"),
  args: [join(desktop, "scripts/scenario-window.mjs"), "--force-device-scale-factor=1", ...(process.env.CI ? ["--no-sandbox"] : [])], env,
});
const results = [];
const passed = (name) => { results.push(name); console.log("PASS " + name); };
try {
  const page = await app.firstWindow();
  const hidden = await observeHiddenWindow(app, page);
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const ready = async () => {
    await page.waitForFunction(() => window.__akraScenario?.steps.status === "done");
    await page.getByTestId("new-folder-thread").waitFor({ state: "visible" });
  };
  const open = async (stage, language = "ko") => {
    await page.goto(url(stage, language)); await ready();
    if (stage !== "off") await page.getByTestId("akra-workspace").waitFor();
  };
  await ready();
  assert.equal(await page.getByTestId("akra-open").count(), 0);
  assert.equal(await page.getByTestId("akra-workspace").count(), 0);
  assert.ok(await page.getByTestId("new-folder-thread").isVisible());
  passed("default-off leaves existing home and sidebar unchanged");

  for (const stage of ["feature", "research", "bug", "question"]) {
    await open(stage);
    assert.equal(await page.getByTestId("akra-sheet").count(), stage === "question" ? 0 : 1);
    assert.equal(await page.getByTestId("akra-talk").count(), 1);
    assert.ok(await page.getByTestId("akra-input").isEnabled());
    const text = await page.getByTestId("akra-workspace").innerText();
    assert.doesNotMatch(text, /sample-model|sample-account|attemptId|sendsLeft|Codex|Claude|receipt/);
    await hidden.captureViewport({ path: join(output, stage + ".png"), stage });
    passed("shared A1 " + stage + " fixture and capture");
  }

  await open("feature");
  const decisions = page.getByTestId("akra-part-decisions").getByRole("button");
  assert.equal(await decisions.getAttribute("aria-expanded"), "false");
  await decisions.click();
  await page.evaluate(() => {
    const f = window.__akraSheetFixture;
    const snapshot = structuredClone(f.source.getSnapshot());
    snapshot.works[0].work.version += 1;
    snapshot.works[0].work.sheet.find((part) => part.id === "decisions").folded = true;
    f.publish(snapshot);
  });
  assert.equal(await decisions.getAttribute("aria-expanded"), "true");
  await page.getByTestId("fleet-open").click();
  assert.equal(await page.getByTestId("akra-workspace").count(), 0);
  await page.getByTestId("akra-open").click();
  assert.equal(await decisions.getAttribute("aria-expanded"), "true");
  await decisions.click();
  await page.evaluate(() => window.__akraSheetFixture.sample("feature"));
  assert.equal(await decisions.getAttribute("aria-expanded"), "false");
  passed("human expand/collapse survives updates and navigation");

  await page.getByTestId("akra-open-room").click();
  assert.deepEqual(await page.evaluate(() => window.__akraSheetFixture.rooms), [{ dotId: "dot-1", roomId: "room-1" }]);
  assert.deepEqual(await page.evaluate(() => window.__akraSheetFixture.calls), []);
  passed("existing room button only opens supplied room, never creates or sends");

  await page.evaluate(() => {
    const f = window.__akraSheetFixture, snapshot = structuredClone(f.source.getSnapshot());
    snapshot.works[0].work.sheet = [];
    f.publish(snapshot);
  });
  assert.equal(await page.getByTestId("akra-sheet").count(), 1);
  assert.equal(await page.getByTestId("akra-stage").innerText(), "하는 중");
  await page.getByTestId("akra-open-room").click();
  assert.deepEqual(await page.evaluate(() => window.__akraSheetFixture.rooms), [
    { dotId: "dot-1", roomId: "room-1" }, { dotId: "dot-1", roomId: "room-1" },
  ]);
  assert.deepEqual(await page.evaluate(() => window.__akraSheetFixture.calls), []);
  passed("empty work sheet keeps stage and existing-room callback without sending");

  await page.evaluate(() => window.__akraSheetFixture.hold());
  await page.getByTestId("akra-input").fill("첫 메시지");
  await page.getByTestId("akra-send").click();
  await page.getByTestId("fleet-open").click();
  await page.getByTestId("akra-open").click();
  assert.ok(await page.getByTestId("akra-send").isDisabled());
  await page.getByTestId("akra-input").fill("보내는 동안 다음 말");
  assert.ok(await page.getByTestId("akra-input").isEnabled());
  assert.ok(await page.getByTestId("akra-send").isDisabled());
  await page.evaluate(() => window.__akraSheetFixture.release());
  await page.getByTestId("akra-send").waitFor({ state: "visible" });
  await page.waitForFunction(() => !document.querySelector('[data-testid="akra-send"]').disabled);
  assert.equal(await page.getByTestId("akra-input").inputValue(), "보내는 동안 다음 말");
  assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls)).length, 1);
  passed("sending does not disable typing or erase a newer draft");

  await page.evaluate(() => window.__akraSheetFixture.hold());
  await page.getByTestId("akra-input").fill("계속");
  await page.getByTestId("akra-send").click();
  await page.getByTestId("akra-input").fill("");
  await page.getByTestId("akra-input").fill("계속");
  await page.evaluate(() => window.__akraSheetFixture.release());
  await page.waitForFunction(() => !document.querySelector('[data-testid="akra-send"]').disabled);
  assert.equal(await page.getByTestId("akra-input").inputValue(), "계속");
  assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls)).length, 2);
  passed("same-text ABA input survives the earlier acknowledgement");
  await page.getByTestId("akra-input").fill("보내는 동안 다음 말");

  await page.evaluate(() => window.__akraSheetFixture.fail(true));
  await page.getByTestId("akra-send").click();
  await page.getByRole("alert").waitFor();
  assert.equal(await page.getByTestId("akra-input").inputValue(), "보내는 동안 다음 말");
  assert.ok(await page.getByTestId("akra-send").isDisabled());
  await page.getByTestId("fleet-open").click();
  await page.getByTestId("akra-open").click();
  assert.ok(await page.getByTestId("akra-send").isDisabled());
  passed("unknown send retains draft and locks resend across navigation");

  await open("deciding");
  assert.equal(await page.getByTestId("akra-open-room").count(), 0);
  await page.getByTestId("akra-pick-below").click();
  await page.waitForFunction(() => !document.querySelector('[data-testid="akra-choice"]'));
  assert.deepEqual(await page.evaluate(() => window.__akraSheetFixture.calls), [
    { method: "akra/work/answer", params: { workId: "w-1", questionId: "q-place", optionId: "below" } },
  ]);
  passed("question choice sends only A1 identifiers, with no room before a throw");

  await open("deciding");
  await page.evaluate(() => window.__akraSheetFixture.hold());
  await page.getByTestId("akra-pick-below").click();
  await page.evaluate(() => {
    const f = window.__akraSheetFixture, state = f.source.getSnapshot();
    f.publish({ ...state, works: state.works.map((view) => ({ ...view, work: { ...view.work, questions: view.work.questions.map((q) => ({ ...q, text: "Changed wording", options: q.options.map((o) => ({ ...o, label: o.label + "!" })) })) } })) });
  });
  assert.ok(await page.getByTestId("akra-pick-below").isDisabled());
  await page.evaluate(() => { window.__akraSheetFixture.fail(true); window.__akraSheetFixture.release(); });
  await page.getByRole("alert").waitFor();
  await page.evaluate(() => {
    const f = window.__akraSheetFixture, state = f.source.getSnapshot();
    f.publish({ ...state, works: state.works.map((view) => ({ ...view, work: { ...view.work, questions: view.work.questions.map((q) => ({ ...q, text: "Changed again" })) } })) });
  });
  assert.ok(await page.getByTestId("akra-pick-below").isDisabled());
  assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls)).length, 1);
  passed("question wording changes cannot release pending or unknown request identity");

  await open("feature");
  const keyboardToggle = page.getByTestId("akra-part-decisions").getByRole("button");
  await keyboardToggle.focus();
  await page.keyboard.press("Space");
  assert.equal(await keyboardToggle.getAttribute("aria-expanded"), "true");
  await page.getByTestId("akra-input").focus();
  await page.keyboard.press("Tab");
  assert.equal(await page.getByTestId("akra-send").evaluate((node) => node === document.activeElement), false);
  await page.getByTestId("akra-input").fill("keyboard message");
  await page.keyboard.press("Tab");
  assert.equal(await page.getByTestId("akra-send").evaluate((node) => node === document.activeElement), true);
  const composing = await page.getByTestId("akra-input").evaluate((node) => {
    const event = new KeyboardEvent("keydown", { key: "Enter", isComposing: true, bubbles: true, cancelable: true });
    node.dispatchEvent(event); return event.defaultPrevented;
  });
  assert.equal(composing, true);
  assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls)).length, 0);
  await page.getByTestId("akra-input").press("Enter");
  await page.waitForFunction(() => window.__akraSheetFixture.calls.length === 1);
  assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls))[0].params.text, "keyboard message");
  passed("Tab/Space/Enter work, and composing Enter cannot submit");

  await open("feature");
  await page.evaluate(() => {
    const f = window.__akraSheetFixture, state = f.source.getSnapshot();
    f.publish({ ...state, said: Array.from({ length: 35 }, (_, i) => ({ ...state.said[0], number: i + 1, text: "Conversation line " + i })) });
  });
  await page.waitForFunction(() => { const node = document.querySelector('[data-testid="akra-talk"]'); return node.scrollHeight - node.scrollTop - node.clientHeight < 48; });
  await page.evaluate(() => {
    const f = window.__akraSheetFixture, state = f.source.getSnapshot();
    f.publish({ ...state, works: state.works.map((view) => ({ ...view, work: { ...view.work, questions: [{ id: "new-question", decisionId: null, text: "A new question", options: [{ id: "yes", label: "Yes" }] }] } })) });
  });
  await page.waitForFunction(() => { const node = document.querySelector('[data-testid="akra-talk"]'); return node.scrollHeight - node.scrollTop - node.clientHeight < 48; });
  await page.getByTestId("akra-talk").evaluate((node) => { node.scrollTop = 0; node.dispatchEvent(new Event("scroll")); });
  await page.evaluate(() => {
    const f = window.__akraSheetFixture, state = f.source.getSnapshot();
    f.publish({ ...state, works: state.works.map((view) => ({ ...view, work: { ...view.work, questions: [{ ...view.work.questions[0], text: "An updated question" }] } })) });
  });
  await page.getByText("An updated question").waitFor();
  assert.equal(await page.getByTestId("akra-talk").evaluate((node) => node.scrollTop), 0);
  passed("question-only updates follow the bottom but never steal the reader's scroll");

  await open("research", "en");
  assert.equal(await page.getByTestId("akra-input").getAttribute("aria-label"), "Talk to Akra");
  assert.ok(await page.getByText("You can keep talking while work continues.").isVisible());
  await hidden.captureViewport({ path: join(output, "research-en.png"), stage: "English" });
  await page.evaluate(() => {
    const f = window.__akraSheetFixture;
    const snapshot = structuredClone(f.source.getSnapshot());
    snapshot.works[0].work.sheet = [
      { id: "future", title: "Future part", folded: false, body: { kind: "future", text: "<img src=x onerror=alert(1)>", receipt: "hidden-internal" } },
    ];
    f.publish(snapshot);
  });
  assert.ok(await page.getByText("<img src=x onerror=alert(1)>", { exact: true }).isVisible());
  assert.equal(await page.getByTestId("akra-sheet").locator("img").count(), 0);
  assert.doesNotMatch(await page.getByTestId("akra-sheet").innerText(), /hidden-internal/);
  passed("English controls and unsupported parts use safe text without internals");

  await open("research");
  await hidden.window.evaluate((window) => { window.setSize(1000, 800); });
  await page.evaluate(() => window.__akraSheetFixture.zoom(1.5));
  await page.waitForFunction(() => getComputedStyle(document.querySelector(".main-view")).zoom === "1.5");
  assert.equal(await page.locator(".main-view").evaluate((node) => getComputedStyle(node).zoom), "1.5");
  await page.getByTestId("akra-input").fill("좁은 화면");
  await hidden.captureViewport({ path: join(output, "research-150.png"), stage: "150-percent narrow window" });
  const visible = await page.getByTestId("akra-send").evaluate((node) => {
    const r = node.getBoundingClientRect(); return r.width > 0 && r.left >= 0 && r.right <= innerWidth && r.bottom <= innerHeight;
  });
  assert.equal(visible, true);
  passed("150-percent narrow window retains usable composer");
  const table = page.locator(".akra-table-scroll");
  await table.scrollIntoViewIfNeeded();
  const before = await table.evaluate((node) => ({ width: node.clientWidth, content: node.scrollWidth, left: node.scrollLeft }));
  assert.ok(before.content > before.width, "the actual table must overflow at 150 percent");
  await table.focus();
  await page.keyboard.press("End");
  await table.evaluate((node) => { node.scrollLeft = node.scrollWidth; });
  const after = await table.evaluate((node) => {
    const region = node.getBoundingClientRect(), last = node.querySelector("th:last-child").getBoundingClientRect();
    return { left: node.scrollLeft, right: last.right, regionRight: region.right, lastLeft: last.left, regionLeft: region.left };
  });
  assert.ok(after.left > before.left, "horizontal scroll moved");
  assert.ok(after.right <= after.regionRight + 1 && after.lastLeft >= after.regionLeft - 1, "last column is reachable within table viewport");
  passed("150-percent table overflows, scrolls horizontally, and exposes its last column");
  await hidden.assertHidden("complete");
  assert.deepEqual(errors, []);
  assert.deepEqual(await page.evaluate(() => window.__akraScenario.missing), []);
  const counts = await app.evaluate(() => globalThis.__scenarioCounts);
  assert.deepEqual(counts, { ipc: 0, blockedRequests: [], blockedNavigations: [], deniedWindows: [] });
  passed("no renderer errors, real IPC, external requests or visible windows");
  await writeFile(join(output, "report.json"), JSON.stringify({ status: "passed", results }, null, 2));
} finally {
  await app.close();
  await rm(temporary, { recursive: true, force: true, maxRetries: 5 });
}
