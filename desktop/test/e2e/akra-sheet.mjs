// B7: product entry and renderer, A1 fixtures, fake Gateway only. No preload, real account, or model process.
import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { _electron as electron } from "playwright-core";
import { build } from "vite";
import { drawAlways, observeHiddenWindow } from "./fixtures/hiddenWindow.mjs";
import { commitComposition } from "./fixtures/imeCommit.mjs";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const output = process.env.AKRA_E2E_ARTIFACT_DIR ?? join(desktop, "test-results/akra-sheet");
await mkdir(output, { recursive: true });
await build({ configFile: join(desktop, "scenario.vite.config.mts"), logLevel: "warn" });
const temporary = await mkdtemp(join(tmpdir(), "akra-sheet-"));
const base = pathToFileURL(join(desktop, "scenario-out/build/scenario.html")).href;
const url = (stage, language = "ko", platform = "native") => base + "?scenario=65-akra-sheet&stage=" + stage + "&language=" + language + "&testPlatform=" + platform;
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
  await page.addInitScript(() => {
    // Exercise the existing user-agent based modifier label, not a native macOS keyboard.
    const platform = new URL(location.href).searchParams.get("testPlatform");
    if (["Mac", "Windows", "Linux"].includes(platform)) {
      Object.defineProperty(navigator, "userAgent", { value: platform, configurable: true });
    }
  });
  await drawAlways(app);
  const hidden = await observeHiddenWindow(app, page);
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const ready = async () => {
    await page.waitForFunction(() => window.__akraScenario?.steps.status === "done");
    await page.getByTestId("new-folder-thread").waitFor({ state: "visible" });
  };
  const open = async (stage, language = "ko", platform = "native") => {
    await page.goto(url(stage, language, platform)); await ready();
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

  for (const [language, labels] of Object.entries({
    ko: { latest: "최근 대화", deciding: "정하는 중", doing: "하는 중", checking: "확인 중", done: "완료", stopped: "멈춤", pending: "아직 시작하지 않음" },
    en: { latest: "Latest conversation", deciding: "Deciding", doing: "Doing", checking: "Checking", done: "Done", stopped: "Stopped", pending: "Not started yet" },
  })) {
    await open("feature", language);
    assert.equal(await page.getByTestId("akra-work-select").count(), 0, "one latest work still needs no picker");
    const latest = await page.evaluate(() => {
      const f = window.__akraSheetFixture, state = structuredClone(f.source.getSnapshot());
      const base = state.works[0];
      const other = (id, stage, notStarted = false) => ({
        ...structuredClone(base), notStarted,
        work: { ...structuredClone(base.work), id, project: "Project", goal: id, stage },
      });
      state.works.push(other("picker", "deciding"), other("pending", "checking", true),
        other("old-done", "done"), other("old-stopped", "stopped"));
      f.publish(state);
      return { id: base.work.id, title: base.work.project + " · " + base.work.goal };
    });
    const picker = page.getByTestId("akra-work-select");
    await picker.waitFor();
    assert.deepEqual(await picker.locator("option").allTextContents(), [
      labels.latest, latest.title + " · " + labels.doing,
      "Project · picker · " + labels.deciding, "Project · pending · " + labels.pending,
    ]);
    await picker.selectOption("pending");
    assert.equal(await page.getByTestId("akra-stage").innerText(), labels.pending);
    assert.equal(await page.getByTestId("akra-sheet").locator(".akra-goal").innerText(), "pending");
    await hidden.captureViewport({ path: join(output, "work-picker-" + language + ".png"), stage: "work picker " + language });
    await picker.selectOption("picker");
    // A new latest conversation must not displace the person's explicit selection.
    await page.evaluate(() => {
      const f = window.__akraSheetFixture, state = structuredClone(f.source.getSnapshot());
      state.said.push({ ...state.said.at(-1), number: Math.max(...state.said.map(line => line.number)) + 1, workId: "pending" });
      f.publish(state);
    });
    for (const stage of ["deciding", "doing", "checking", "done", "stopped"]) {
      await page.evaluate(stage => {
        const f = window.__akraSheetFixture, state = structuredClone(f.source.getSnapshot());
        state.works.find(view => view.work.id === "picker").work.stage = stage;
        f.publish(state);
      }, stage);
      await page.waitForFunction(label => document.querySelector('[data-testid="akra-stage"]').textContent === label, labels[stage]);
      assert.equal(await picker.inputValue(), "picker", "even a finished/stopped selection stays selected");
      assert.equal(await picker.locator('option[value="picker"]').textContent(), "Project · picker · " + labels[stage]);
      assert.equal(await page.getByTestId("akra-sheet").locator(".akra-goal").innerText(), "picker");
      assert.deepEqual(await picker.locator("option").evaluateAll(nodes => nodes.map(node => node.value)), ["", latest.id, "picker", "pending"]);
    }
    await picker.selectOption("");
    assert.equal(await page.getByTestId("akra-stage").innerText(), labels.pending);
    assert.equal(await page.getByTestId("akra-sheet").locator(".akra-goal").innerText(), "pending");
    assert.deepEqual(await picker.locator("option").evaluateAll(nodes => nodes.map(node => node.value)), ["", latest.id, "pending"]);
    await page.evaluate(() => {
      const f = window.__akraSheetFixture, state = structuredClone(f.source.getSnapshot());
      state.said.push({ ...state.said.at(-1), number: Math.max(...state.said.map(line => line.number)) + 1, workId: null });
      f.publish(state);
    });
    await page.getByTestId("akra-sheet").waitFor({ state: "detached" });
    assert.equal(await picker.inputValue(), "");
    assert.deepEqual(await page.evaluate(() => ({ calls: window.__akraSheetFixture.calls, rooms: window.__akraSheetFixture.rooms })), { calls: [], rooms: [] });
    passed(language + " picker matches sheet stages, prioritizes not-started, preserves selection/filtering and latest conversation without writes");
  }

  await open("feature");
  const chunkStates = page.getByTestId("akra-sheet").locator(".akra-list .akra-state");
  assert.deepEqual(await chunkStates.allTextContents(), ["합침 · PR #41", "고치는 중 · PR #42", "기다림", "뺌"]);
  const requests = [];
  const collectRequest = (request) => requests.push(request.url());
  page.on("request", collectRequest);
  const beforePull = await page.evaluate(() => ({
    calls: window.__akraSheetFixture.calls, rooms: window.__akraSheetFixture.rooms,
  }));
  await page.evaluate(() => {
    const f = window.__akraSheetFixture, snapshot = structuredClone(f.source.getSnapshot());
    const [linked, candidate] = snapshot.works[0].work.chunks;
    linked.pull.number = 123;
    candidate.candidates = [{ pull: { ...candidate.pull, number: 999 } }];
    candidate.pull = null;
    f.publish(snapshot);
  });
  await chunkStates.filter({ hasText: "PR #123" }).waitFor();
  assert.deepEqual(await chunkStates.allTextContents(), ["합침 · PR #123", "고치는 중", "기다림", "뺌"]);
  const linkedState = chunkStates.filter({ hasText: "PR #123" });
  assert.equal(await linkedState.evaluate(node => node.tagName), "SPAN");
  assert.equal(await linkedState.evaluate(node => node.closest("a, button, [role=link], [tabindex]") === null), true);
  assert.equal(await page.getByTestId("akra-sheet").locator("a, [role=link]").count(), 0);
  await linkedState.click();
  await page.evaluate(() => {
    const f = window.__akraSheetFixture, snapshot = structuredClone(f.source.getSnapshot());
    const chunk = snapshot.works[0].work.chunks[0];
    chunk.attemptId = "replacement-attempt";
    chunk.pull = null;
    f.publish(snapshot);
  });
  await page.waitForFunction(() => !document.querySelector('[data-testid="akra-sheet"]').textContent.includes("PR #"));
  assert.deepEqual(await chunkStates.allTextContents(), ["합침", "고치는 중", "기다림", "뺌"]);
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  assert.deepEqual(await page.evaluate(() => ({
    calls: window.__akraSheetFixture.calls, rooms: window.__akraSheetFixture.rooms,
  })), beforePull);
  page.off("request", collectRequest);
  assert.deepEqual(requests, [], "rendering and clicking the PR text adds no requests");
  assert.deepEqual(await app.evaluate(() => globalThis.__scenarioCounts),
    { ipc: 0, blockedRequests: [], blockedNavigations: [], deniedWindows: [] });
  passed("linked PR is plain text beside the state; candidates and cleared links stay absent with no requests");
  await open("feature", "en");
  assert.deepEqual(await chunkStates.allTextContents(), ["Merged · PR #41", "Fixing · PR #42", "Waiting", "Removed"]);
  passed("linked PR labels preserve English chunk states");

  await open("feature");
  const input = page.getByTestId("akra-input");
  assert.equal(await page.getByTestId("akra-send").getAttribute("title"), "말하기 (Enter)");
  assert.ok(await page.getByTestId("akra-send").isDisabled());
  const raw = "\n\n  첫 줄  \n\n\t들여쓴 둘째 줄\n마지막 줄  \n\n";
  await input.focus();
  // Chromium's paste-like text insertion, without changing the person's OS clipboard.
  await page.keyboard.insertText(raw);
  assert.equal(await input.inputValue(), raw, "multiline paste preserves blank lines, tabs and edge spaces");
  await input.press("Enter");
  await page.waitForFunction(() => window.__akraSheetFixture.calls.length === 1);
  assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls))[0].params.text, raw);
  await page.waitForFunction(() => document.querySelector('[data-testid="akra-input"]').value === "");
  assert.equal(await page.getByTestId("akra-talk").locator(".akra-me").last().textContent(), raw);
  passed("multiline insertion and Enter send preserve the complete raw text exactly once");

  const blank = " \t\n \n\t  ";
  await input.fill(blank);
  assert.equal(await page.getByTestId("akra-send").isDisabled(), true);
  await input.press("Enter");
  assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls)).length, 1);
  assert.equal(await input.inputValue(), blank);
  passed("whitespace-only Enter neither sends nor changes the draft");

  await input.fill("앞뒤");
  await input.evaluate(node => node.setSelectionRange(1, 1));
  await input.press("Shift+Enter");
  assert.equal(await input.inputValue(), "앞\n뒤");
  assert.equal(await input.evaluate(node => node.selectionStart), 2);
  assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls)).length, 1);
  passed("Shift+Enter inserts a native newline at the cursor without sending");

  await page.getByTestId("settings-open").click();
  // Deliberately leave the save unanswered: both the hint and the input must follow the optimistic setting.
  await page.evaluate(() => { window.akra.settings.set = () => new Promise(() => {}); });
  await page.getByTestId("settings-send-key").getByRole("button").last().click();
  await page.waitForFunction(expected => document.querySelector('[data-testid="akra-send"]').title === expected,
    process.platform === "darwin" ? "말하기 (⌘+Enter)" : "말하기 (Ctrl+Enter)");
  await page.getByTestId("settings-row-send-key").getByText("Enter 는 줄을 바꿉니다.").waitFor();
  await page.keyboard.press("Escape");
  await page.locator("dialog.settings-modal[open]").waitFor({ state: "detached" });
  await input.fill("설정을 따른다");
  await input.press("End");
  await input.press("Enter");
  assert.equal(await input.inputValue(), "설정을 따른다\n");
  // The Enter after the syllable still makes the new line here, so nothing cancels it.
  assert.deepEqual(await commitComposition(input, "Enter", {}, 3), { composingDown: true, trailingDown: true });
  assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls)).length, 1);
  await input.press("ControlOrMeta+Enter");
  await page.waitForFunction(() => window.__akraSheetFixture.calls.length === 2);
  assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls))[1].params.text, "설정을 따른다\n");
  await page.getByTestId("settings-open").click();
  await page.getByTestId("settings-send-key").getByRole("button").first().click();
  await page.waitForFunction(() => document.querySelector('[data-testid="akra-send"]').title === "말하기 (Enter)");
  await page.keyboard.press("Escape");
  await page.locator("dialog.settings-modal[open]").waitFor({ state: "detached" });
  passed("Akra follows the global send key: with Control/Command+Enter, a plain Enter is a new line");

  await hidden.window.evaluate(window => window.setSize(1600, 900));
  await input.fill("너비에 따라 줄이 바뀌는 글 ".repeat(10));
  await page.waitForTimeout(100);
  const wideHeight = await input.evaluate(node => node.clientHeight);
  await hidden.window.evaluate(window => window.setSize(1000, 900));
  await page.waitForFunction(wide => document.querySelector('[data-testid="akra-input"]').clientHeight > wide, wideHeight);
  assert.ok(await input.evaluate(node => node.offsetHeight <= 220));
  await input.fill("짧은 글");
  await page.waitForFunction(() => document.querySelector('[data-testid="akra-input"]').offsetHeight <= 40);
  await hidden.window.evaluate(window => window.setSize(1280, 800));
  passed("content and width resize the textarea; a shorter draft shrinks it");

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

  // 지난 답 (#4569): 접힌 자리는 결정을 가리킨다. 답을 고치면 장부는 결정을 바꾸고, 앞의 답을 옮겨 적은 부분을 통째로 뺀다.
  const borrowed = "체험 사흘 전까지 전액 환불한다.", corrected = "체험 이레 전까지 전액 환불한다.";
  const showPast = (answer, by, counts) => page.evaluate(([answer, by, counts]) => {
    const f = window.__akraSheetFixture, snapshot = structuredClone(f.source.getSnapshot()), work = snapshot.works[0].work;
    const row = (name, value, source = "") => ({ kind: "value", name, value, source, mark: null });
    work.decisions = [{ ...work.decisions[0], id: "refund", ask: "환불은 언제까지 되나요?", answer, by, source: by === "past" ? "지난 대화" : "방금 하신 말" }];
    work.sheet = [
      ...(by === "past" ? [{ id: "plan-1/part/0", title: "정한 것", folded: false, body: { kind: "text", text: `환불: ${answer}` } }] : []),
      { id: "plan-1/past-summary", title: "지난 기획에서 확인한 물음", folded: true, body: { kind: "facts", rows: [
        row("지난 결정", counts), { kind: "decision", decisionId: "refund" }, row("지난 물음", "찾은 물음 1개 · 이번에는 아님 1개"), row("이번에는 아님", "알림을 바꾸지 않는다"),
      ] } },
    ];
    f.publish(snapshot);
  }, [answer, by, counts]);
  await showPast(borrowed, "past", "채움 1개 · 고침 0개");
  const past = page.getByTestId("akra-part-plan-1/past-summary");
  assert.ok(await past.getByText(borrowed).isHidden(), "the past answers stay folded");
  await past.getByRole("button").click();
  assert.match(await past.innerText(), /채움 1개 · 고침 0개[^]*환불은 언제까지 되나요\?[^]*사흘[^]*지난 대화[^]*이번에는 아님/);
  await showPast(corrected, "person", "채움 0개 · 고침 1개");
  assert.match(await past.innerText(), /채움 0개 · 고침 1개[^]*이레[^]*방금 하신 말/);
  assert.doesNotMatch(await page.getByTestId("akra-sheet").innerText(), /사흘|지난 대화/);
  await hidden.captureViewport({ path: join(output, "past-corrected.png"), stage: "corrected past answer" });
  await page.evaluate(() => window.__akraSheetFixture.sample("feature"));
  passed("a corrected past answer leaves no old one on the sheet");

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
  assert.equal(await page.getByTestId("akra-send").getAttribute("title"), "말하기 (Enter)");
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
  await page.evaluate(() => {
    const f = window.__akraSheetFixture, state = f.source.getSnapshot();
    const second = structuredClone(state.works[0]);
    second.work.id = "other";
    second.work.goal = "다른 일";
    f.publish({ ...state, works: [...state.works, second] });
  });
  const select = page.getByTestId("akra-work-select");
  await select.selectOption("other");
  await page.getByTestId("akra-stop").click();
  await page.getByTestId("akra-stop-cancel").click();
  assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls)).length, 0);
  await page.getByTestId("akra-stop").click();
  await select.selectOption("");
  assert.equal(await page.getByTestId("akra-stop-confirm").count(), 0);
  await select.selectOption("other");
  await page.getByTestId("akra-stop").click();
  await page.getByTestId("akra-stop-confirm").waitFor();
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  await hidden.captureViewport({ path: join(output, "stop.png"), stage: "stop" });
  await page.getByTestId("akra-stop-confirm").click();
  await page.getByTestId("akra-stage").filter({ hasText: "멈춤" }).waitFor();
  assert.equal(await page.getByTestId("akra-stop").count(), 0);
  assert.equal(await page.getByTestId("akra-pick-below").count(), 0);
  await select.selectOption("");
  await page.getByTestId("akra-pick-below").waitFor();
  const sentStop = await page.evaluate(() => window.__akraSheetFixture.calls);
  assert.equal(sentStop.length, 1);
  assert.equal(sentStop[0].method, "akra/work/stop");
  assert.equal(sentStop[0].params.workId, "other");
  passed("stop confirmation is scoped to one work and leaves the neighbor active");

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
  for (const code of ["Enter", "NumpadEnter"]) {
    assert.deepEqual(await commitComposition(page.getByTestId("akra-input"), code, {}, 3),
      { composingDown: true, trailingDown: false });
  }
  assert.equal(await page.getByTestId("akra-input").inputValue(), "keyboard message");
  assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls)).length, 0);
  await page.getByTestId("akra-input").press("Enter");
  await page.waitForFunction(() => window.__akraSheetFixture.calls.length === 1);
  assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls))[0].params.text, "keyboard message");
  passed("IME commit/repeated Enter never sends; after keyup a fresh Enter sends exactly once");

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
  await page.getByTestId("akra-input").fill(Array.from({ length: 20 }, (_, i) => "입력 " + i).join("\n"));
  await page.waitForFunction(() => {
    const node = document.querySelector('[data-testid="akra-talk"]');
    return node.scrollHeight - node.scrollTop - node.clientHeight < 48;
  });
  await page.getByTestId("akra-input").fill("");
  await page.waitForFunction(() => {
    const node = document.querySelector('[data-testid="akra-talk"]');
    return node.scrollHeight - node.scrollTop - node.clientHeight < 48;
  });
  await page.getByTestId("akra-talk").evaluate((node) => { node.scrollTop = 0; node.dispatchEvent(new Event("scroll")); });
  await page.evaluate(() => {
    const f = window.__akraSheetFixture, state = f.source.getSnapshot();
    f.publish({ ...state, works: state.works.map((view) => ({ ...view, work: { ...view.work, questions: [{ ...view.work.questions[0], text: "An updated question" }] } })) });
  });
  await page.getByText("An updated question").waitFor();
  assert.equal(await page.getByTestId("akra-talk").evaluate((node) => node.scrollTop), 0);
  await page.getByTestId("akra-input").fill(Array.from({ length: 20 }, (_, i) => "다시 입력 " + i).join("\n"));
  assert.equal(await page.getByTestId("akra-talk").evaluate(node => node.scrollTop), 0);
  passed("question updates and composer resize follow the bottom without stealing the reader's scroll");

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
  const longText = Array.from({ length: 40 }, (_, i) => "긴 글 " + i).join("\n");
  await page.getByTestId("akra-input").fill(longText);
  await page.waitForFunction(() => document.querySelector('[data-testid="akra-input"]').offsetHeight === 220);
  const overflow = await page.getByTestId("akra-input").evaluate(node => ({
    height: node.offsetHeight, client: node.clientHeight, content: node.scrollHeight, overflow: getComputedStyle(node).overflowY,
  }));
  assert.equal(overflow.height, 220);
  assert.ok(overflow.content > overflow.client);
  assert.equal(overflow.overflow, "auto");
  // macOS moves the caret with other keys: Home and End only scroll there.
  const mac = process.platform === "darwin";
  await page.getByTestId("akra-input").press(mac ? "Meta+ArrowUp" : "Control+Home");
  for (let line = 0; line < 20; line += 1) await page.getByTestId("akra-input").press("ArrowDown");
  await page.getByTestId("akra-input").press(mac ? "Meta+ArrowLeft" : "Home");
  const middle = await page.getByTestId("akra-input").evaluate(node => ({
    cursor: node.selectionStart, scroll: node.scrollTop, lineHeight: Number.parseFloat(getComputedStyle(node).lineHeight),
  }));
  assert.equal(middle.cursor, longText.indexOf("긴 글 20"));
  assert.ok(middle.scroll > 0);
  await page.keyboard.insertText("중간 ");
  const edited = longText.slice(0, middle.cursor) + "중간 " + longText.slice(middle.cursor);
  assert.equal(await page.getByTestId("akra-input").inputValue(), edited);
  assert.equal(await page.getByTestId("akra-input").evaluate(node => node.selectionStart), middle.cursor + 3);
  assert.ok(await page.getByTestId("akra-input").evaluate((node, before) =>
    Math.abs(node.scrollTop - before.scroll) <= before.lineHeight * 2, middle), "editing a middle line keeps the reading position");
  await page.getByTestId("akra-input").press(mac ? "Meta+ArrowDown" : "Control+End");
  await page.waitForFunction(() => {
    const node = document.querySelector('[data-testid="akra-input"]');
    return node.scrollTop + node.clientHeight >= node.scrollHeight - Number.parseFloat(getComputedStyle(node).paddingBottom) - 2;
  });
  assert.equal(await page.getByTestId("akra-input").evaluate(node => node.selectionStart), edited.length);
  await page.keyboard.insertText(" 마지막");
  assert.equal(await page.getByTestId("akra-input").inputValue(), edited + " 마지막");
  await page.waitForFunction(() => {
    const node = document.querySelector('[data-testid="akra-input"]');
    return node.scrollTop + node.clientHeight >= node.scrollHeight - Number.parseFloat(getComputedStyle(node).paddingBottom) - 2;
  });
  passed("220px long draft preserves middle-line caret/scroll and keeps its last edited line visible");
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
  for (const [platform, key] of [["Windows", "Ctrl+Enter"], ["Linux", "Ctrl+Enter"], ["Mac", "⌘+Enter"]]) {
    await open("feature", "en", platform);
    const send = page.getByTestId("akra-send");
    assert.equal(await send.getAttribute("title"), "Send (Enter)");
    await page.getByTestId("akra-input").fill("shortcut fixture");
    await send.hover();
    assert.equal(await send.innerText(), "Send");
    await page.getByTestId("settings-open").click();
    await page.getByTestId("settings-send-key").getByRole("button").last().click();
    await page.waitForFunction(expected => document.querySelector('[data-testid="akra-send"]').title === expected, "Send (" + key + ")");
    await page.keyboard.press("Escape");
    await page.locator("dialog.settings-modal[open]").waitFor({ state: "detached" });
    await send.hover();
    assert.equal(await send.getAttribute("title"), "Send (" + key + ")");
    assert.deepEqual(await page.evaluate(() => window.__akraSheetFixture.calls), []);
    await page.getByTestId("akra-input").press(platform === "Mac" ? "Meta+Enter" : "Control+Enter");
    await page.waitForFunction(() => window.__akraSheetFixture.calls.length === 1);
    assert.equal((await page.evaluate(() => window.__akraSheetFixture.calls))[0].params.text, "shortcut fixture");
    passed(platform + " user-agent fixture displays the matching shortcut; keyboard sends once (not native OS proof)");
  }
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
