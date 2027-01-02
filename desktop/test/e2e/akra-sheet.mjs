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

  // Production preparation is driven by the real renderer, not direct prepare RPCs from the test.
  await open("feature", "en");
  await page.evaluate(() => {
    const f=window.__akraSheetFixture, data=structuredClone(f.source.getSnapshot()), base=data.works[0];
    const fixture=window.__watchPrewarm={pending:[], batches:[], unexpectedWrites:[]};
    const work=(id, project, workspace, stage, generation=1) => ({...structuredClone(base), work:{...base.work,
      id, project, projectId:{id:project,generation}, stage, questions:[],
      repository:{id:"R_"+project,workspace,baseBranch:"dev"}}});
    // Earlier active projects must not starve behind recent completed jobs in the same checkout.
    data.works=[
      work("active-a","a","/fixture/a","doing"),
      work("active-b","b","/fixture/b","checking"),
      work("stopped","stopped","/fixture/stopped","stopped"),
      work("old-generation","old","/fixture/old","doing",1),
      work("locked","locked","/fixture/locked","doing"),
      work("unreadable","unreadable","/fixture/unreadable","doing"),
      work("completed-c","c","/fixture/c","done"),
      work("completed-d","d","/fixture/d","done"),
      work("current-one","current","/work/sample-booking","done"),
      work("current-two","current","/work/sample-booking","done"),
      work("current-three","current","/work/sample-booking","done"),
    ];
    data.projects=[...new Set(data.works.map(v=>v.work.project))].map(id=>({id,generation:id==="old"?2:1,
      name:id==="locked"?null:id,state:"idle",reason:id==="unreadable"?"unreadable":null,
      workIds:data.works.filter(v=>v.work.project===id).map(v=>v.work.id)}));
    data.parts=[]; data.others={count:0,working:0}; data.lockChanges=1;
    data.said=[{...data.said[0],workId:"active-a"}];
    f.source.prepare=async folder=>{fixture.pending.push(folder);};
    f.source.watch=async request=>{
      if (request.action!=="list") {
        fixture.unexpectedWrites.push(structuredClone(request));
        throw Error("unexpected watch mutation");
      }
      fixture.batches.push(fixture.pending.splice(0));
      return [];
    };
    f.publish(data);
  });
  await page.waitForFunction(()=>window.__watchPrewarm.batches.length>0);
  const prewarmExpected=["/work/sample-booking","/fixture/b","/fixture/a","/fixture/d"];
  assert.deepEqual(await page.evaluate(()=>window.__watchPrewarm.batches.at(-1)), prewarmExpected,
    "selected workspace + three distinct visible workspaces, active first, latest in each tier");
  assert.deepEqual(await page.evaluate(()=>window.__watchPrewarm.unexpectedWrites),[],"prewarming cannot mutate a watch on snapshot change");
  await page.evaluate(()=>{
    window.__watchPrewarm.batches.length=0;
    window.dispatchEvent(new Event("focus")); // do not focus the user's real desktop
  });
  await page.waitForFunction(()=>window.__watchPrewarm.batches.length>0);
  assert.deepEqual(await page.evaluate(()=>window.__watchPrewarm.batches.at(-1)), prewarmExpected);
  assert.deepEqual(await page.evaluate(()=>window.__watchPrewarm.unexpectedWrites),[],"prewarming cannot mutate a watch on focus");
  assert.deepEqual(await page.evaluate(()=>window.__akraSheetFixture.calls),[]);
  passed("V4 renderer prewarms current plus three distinct visible active-first workspaces on change and focus");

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
  {
    // V3. 주어진 소속과 세대만 쓴다. 저장소와 일의 이름은 일부러 모두 같게 둔다.
    await hidden.window.evaluate(window => window.setSize(1280, 850));
    const many = async (count = 3) => {
      await open("feature");
      await page.evaluate(count => {
        const f = window.__akraSheetFixture;
        const data = structuredClone(f.source.getSnapshot());
        const names = ["키캡", "말랭이", "별빛 서점", "우리 동네에서 매주 토요일에만 여는 작은 도서관",
          "Sunrise Community Garden Booking Calendar", "메모", "메모"];
        const goals = ["환불을 넣어 줘", "예약 화면을 고쳐 줘", "절판을 표시해 줘"];
        const project = i => ({ id: "project-" + i, generation: 4 });
        data.lockChanges = 0;
        data.projects = Array.from({ length: count }, (_, i) => ({
          ...project(i), name: names[i] ?? "프로젝트 " + (i + 1), state: i < 2 ? "deciding" : "working",
          reason: i < 2 ? "answer" : "place", workIds: ["job-" + i],
        }));
        data.others = { count: 300 - count, working: 1 };
        const initial = data.works[0];
        const question = { id: "q", decisionId: null, text: "이번 주에 적용할까요?",
          options: [{ id: "yes", label: "이번 주" }, { id: "no", label: "다음 주" }] };
        data.works = data.projects.map((p, i) => ({ ...initial, dotRoom: null, work: {
          ...initial.work, id: p.workIds[0], projectId: project(i), project: "옛 이름", goal: goals[i] ?? "일 " + (i + 1),
          questions: i < 2 ? [question] : [], revision: 7, stage: i < 2 ? "deciding" : "doing",
          sheet: [{ id: "extra", title: "자세한 설명", folded: true, body: { kind: "text", text: "확인할 내용\n".repeat(46) } }],
        } }));
        data.works.push(...["done", "stopped"].map(stage => ({
          ...data.works[0], work: { ...data.works[0].work, id: stage, stage, goal: "이전 " + stage, questions: [] },
        })));
        data.projects[0].workIds.push("done", "stopped");
        data.said = [
          { ...data.said[0], number: 1, who: "me", text: goals.join(". "), workId: null, answers: [] },
          { ...data.said[0], number: 2, who: "akra", text: "프로젝트마다 따로 맡겼습니다.", workId: null, answers: [1] },
        ];
        data.parts = data.projects.map((p, order) => ({
          id: { number: 1, order }, occurrence: 0, text: data.works[order].work.goal, version: 3,
          project: project(order), workId: p.workIds[0], state: "assigned",
        }));
        const context = { projects: data.projects.map((p, i) => ({ project: {
          ...project(i), name: "목록의 다른 이름", locked: false, aliases: [], places: [],
        }, talks: 0 })), pieces: [] };
        f.source.context = { getSnapshot: () => context, subscribe: () => () => {}, refresh: async () => {}, lends: async () => [] };
        f.publish(data);
      }, count);
      const progress = page.getByTestId("akra-progress-toggle");
      await progress.waitFor();
      if (await progress.getAttribute("aria-expanded") === "false") await progress.click();
      await page.getByRole("tablist", { name: "말한 프로젝트" }).waitFor();
    };
    await many();
    const tabs = page.getByRole("tablist", { name: "말한 프로젝트" }).getByRole("tab");
    const jumps = page.getByTestId("akra-decisions").getByRole("button");
    const answers = page.getByTestId("akra-choice");
    const inputV3 = page.getByTestId("akra-input");
    assert.equal(await tabs.count(), 3);
    assert.equal(await page.getByTestId("akra-sheet").count(), 0, "V3 starts with the project overview");
    assert.equal(await jumps.count(), 2);
    assert.equal(await answers.count(), 2);
    assert.equal(await page.getByTestId("akra-project").count(), 0);
    await tabs.nth(2).click();
    assert.match(await page.getByTestId("akra-sheet").innerText(), /절판을 표시해 줘/);
    assert.match(await page.getByTestId("akra-context").innerText(), /별빛 서점 맥락/);
    assert.match(await page.getByTestId("akra-project-hint").innerText(), /자동으로 이어/);
    assert.doesNotMatch(await page.getByTestId("akra-workspace").innerText(), /옛 이름|목록의 다른 이름/);
    await hidden.captureViewport({ path: join(output, "many.png"), stage: "many" });
    await jumps.first().click();
    assert.equal(await answers.first().evaluate(node => document.activeElement.contains(node)), true);
    await page.evaluate(() => window.__akraSheetFixture.fail(true));
    await answers.first().getByRole("button", { name: "이번 주" }).click();
    await answers.first().getByRole("alert").waitFor();
    await page.evaluate(() => window.__akraSheetFixture.fail(false));
    await tabs.nth(0).click();
    await jumps.last().click();
    await answers.last().getByText("다음 주").click();
    await page.waitForFunction(() => document.querySelectorAll('[data-testid="akra-choice"]').length === 1);
    assert.deepEqual(await page.evaluate(() => window.__akraSheetFixture.calls.map(c => c.params)), [
      { workId: "job-0", questionId: "q", optionId: "yes" }, { workId: "job-1", questionId: "q", optionId: "no" },
    ]);
    assert.equal(await jumps.count(), 1);
    assert.match(await jumps.first().getAttribute("aria-label"), /키캡/);
    await page.evaluate(() => {
      const f = window.__akraSheetFixture, data = structuredClone(f.source.getSnapshot());
      data.works[0].work.questions = []; // 다른 창의 답
      const candidates = data.projects.slice(0, 2).map(({ id, generation, name }) => ({ project: { id, generation }, name }));
      data.said.push({ ...data.said[0], number: 3, text: "알림도 넣고. 색도 바꿔." });
      data.parts.push(...["알림도 넣고", "색도 바꿔"].map((text, order) => ({
        id: { number: 3, order }, text, occurrence: 0, state: "asking", project: null, workId: null, version: 2, candidates,
      })));
      f.publish(data);
    });
    const parts = page.getByTestId("akra-part-choice");
    await parts.last().waitFor();
    assert.equal(await parts.count(), 2);
    await parts.first().getByText("어느 프로젝트에 관한 내용인가요?", { exact: true }).waitFor();
    assert.equal(await answers.count(), 0);
    await inputV3.fill("지우면 안 되는 초안");
    await jumps.last().click();
    await parts.last().getByText("말랭이").click();
    await parts.first().getByText("키캡").click();
    assert.deepEqual(await page.evaluate(() => window.__akraSheetFixture.calls.slice(2).map(c => c.params.assignment)), [1, 0].map(order => ({
      partId: { number: 3, order }, version: 2, project: { id: "project-" + order, generation: 4 }, previous: null,
    })));
    assert.equal(await inputV3.inputValue(), "지우면 안 되는 초안");
    passed("V3 global links focus both same-id questions, isolate lost ACKs and overlapping project candidates by part");

    const select = page.getByTestId("akra-work-select");
    await select.selectOption("done");
    assert.equal(await page.getByTestId("akra-stage").textContent(), "완료");
    await select.selectOption("stopped");
    assert.match(await page.getByTestId("akra-sheet").innerText(), /새로 말씀/);
    await select.selectOption("job-0");
    const correction = page.getByTestId("akra-correct");
    const changeProject = correction.locator("summary", { hasText: "담당 프로젝트 변경" });
    await changeProject.focus();
    await changeProject.press("Enter");
    await correction.getByText("다른 프로젝트를 선택하면 현재 작업이 중단됩니다. 이미 만든 PR과 병합한 변경 사항은 기존 작업에 남습니다.", { exact: true }).waitFor();
    await page.getByTestId("akra-correct").getByText("말랭이", { exact: true }).click();
    assert.deepEqual(await page.evaluate(() => window.__akraSheetFixture.calls.at(-1).params), {
      text: "말랭이", workspace: null, assignment: { partId: { number: 1, order: 0 }, version: 3,
        project: { id: "project-1", generation: 4 }, previous: { workId: "job-0", revision: 7 } },
    });
    assert.match(await page.getByTestId("akra-context").innerText(), /키캡 맥락/);
    await tabs.nth(1).click();
    await page.getByTestId("akra-send").click();
    assert.deepEqual(await page.evaluate(() => window.__akraSheetFixture.calls.at(-1).params), { text: "지우면 안 되는 초안", workspace: null });
    passed("V3 earlier work, revision-guarded correction, server-owned selection and folderless speech");

    await many();
    await page.evaluate(() => {
      const f = window.__akraSheetFixture, data = structuredClone(f.source.getSnapshot());
      data.projects.unshift(data.projects.pop());
      data.said.push({ ...data.said[0], number: 3, workId: "job-2", text: "품절 표시도." });
      f.publish(data);
    });
    await tabs.first().filter({ hasText: "별빛 서점" }).waitFor();
    assert.equal(await tabs.first().getAttribute("aria-selected"), "true");
    await page.getByTestId("akra-map-toggle").click();
    assert.match(await page.getByTestId("akra-map").innerText(), /별빛 서점/);
    assert.doesNotMatch(await page.getByTestId("akra-map").innerText(), /목록의 다른 이름|옛 이름|키캡/);
    await page.getByTestId("akra-map-toggle").click();
    await tabs.first().click();
    await page.getByTestId("akra-sheet").getByText("절판을 표시해 줘", { exact: true }).waitFor();
    await page.evaluate(() => {
      const f = window.__akraSheetFixture, data = structuredClone(f.source.getSnapshot());
      data.lockChanges += 1;
      data.projects[0].name = null;
      data.said.push({ ...data.said[1], number: 4, workId: "job-1", text: "예약이 끝났습니다." });
      f.publish(data);
    });
    await tabs.first().getByText("잠긴 프로젝트").waitFor();
    assert.doesNotMatch(await page.getByTestId("akra-workspace").evaluate(node => node.outerHTML), /별빛 서점|목록의 다른 이름|옛 이름/);
    assert.match(await page.getByTestId("akra-sheet").innerText(), /잠금으로 가린 일/);
    assert.doesNotMatch(await page.getByTestId("akra-sheet").innerText(), /절판을 표시해 줘/);
    await page.evaluate(() => {
      const f = window.__akraSheetFixture, data = structuredClone(f.source.getSnapshot());
      data.lockChanges += 1;
      data.projects.shift();
      delete data.works[2].work.projectId;
      data.works[2].work.project = "(잠긴 프로젝트)";
      data.works[2].work.repository = null;
      f.publish(data);
    });
    assert.doesNotMatch(await page.getByTestId("akra-workspace").evaluate(node => node.outerHTML), /별빛 서점|목록의 다른 이름|옛 이름/);
    passed("V3 follows a person's project, keeps its map aligned, and retires locked or forgotten display names");

    await many(7);
    const changedProject = () => page.evaluate(() => {
      const f = window.__akraSheetFixture, data = structuredClone(f.source.getSnapshot());
      data.projects.unshift(data.projects.splice(2, 1)[0]);
      data.said.push({ ...data.said[0], number: 6, text: "별빛 서점도.", workId: "job-2" });
      f.publish(data);
    });
    await page.evaluate(() => {
      const f = window.__akraSheetFixture, data = structuredClone(f.source.getSnapshot());
      const candidates = [0, 6, 5].map(index => {
        const { id, generation, name } = data.projects[index];
        return { project: { id, generation }, name };
      });
      data.parts.push({ id: { number: 1, order: 8 }, occurrence: 1, version: 1, text: "알림도.",
        project: null, state: "asking", workId: null, candidates });
      f.publish(data);
    });
    await parts.first().waitFor();
    assert.deepEqual(await parts.first().getByRole("button").allTextContents(), ["키캡", "메모 · 2", "메모 · 1"]);
    assert.match(await tabs.nth(5).innerText(), /메모 · 1/);
    await parts.first().getByText("메모 · 1").click();
    assert.equal(await page.evaluate(() => window.__akraSheetFixture.calls[0].params.assignment.project.id), "project-5");
    await tabs.first().click();
    await page.getByTestId("akra-correct").locator("summary").click();
    await page.getByTestId("akra-correct").getByText("메모 · 2").click();
    assert.equal(await page.evaluate(() => window.__akraSheetFixture.calls[1].params.assignment.project.id), "project-6");
    passed("V3 duplicate labels point to the same projects in tabs, reversed candidates, and corrections");

    await many();
    await page.evaluate(() => {
      const f = window.__akraSheetFixture, data = structuredClone(f.source.getSnapshot());
      data.works[0].bots = Array.from({ length: 25 }, (_, n) => ({
        attemptId: "a-" + n, chunkId: null, role: "plan", engine: "codex", state: "thrown",
      }));
      f.publish(data);
    });
    await page.getByTestId("akra-map-toggle").click();
    const columns = page.getByTestId("akra-map").locator(".akra-scroll");
    await columns.last().evaluate(node => { node.scrollTop = 134; });
    assert.equal(await columns.first().evaluate(node => node.scrollTop), 0);
    await changedProject();
    await page.getByTestId("akra-follow").waitFor();
    assert.equal(await columns.last().evaluate(node => node.scrollTop), 134);
    assert.match(await page.getByTestId("akra-map").innerText(), /키캡/);
    passed("V3 reading the second map column holds the project and bot scroll independently of the first column");

    await many();
    await hidden.window.evaluate(window => window.setSize(945, 530));
    await page.evaluate(() => window.__akraSheetFixture.zoom(1.5));
    await page.waitForFunction(() => getComputedStyle(document.querySelector(".main-view")).zoom === "1.5");
    const narrowToggle = page.getByTestId("akra-progress-toggle");
    await page.waitForFunction(() => document.querySelector('[data-testid="akra-progress-toggle"]').getAttribute("aria-expanded") === "false");
    await narrowToggle.click();
    await page.waitForFunction(() => {
      const root = document.querySelector('[data-testid="akra-workspace"]');
      return [".akra-talk", ".akra-projects"].every(selector =>
        root.querySelector(selector)?.clientWidth >= root.clientWidth - 3);
    }, undefined, { timeout: 5000 });
    await tabs.first().click();
    await page.getByTestId("akra-part-extra").getByRole("button").click();
    const panel = page.getByTestId("akra-sheet").locator(".akra-scroll");
    const offset = await panel.evaluate(node => { node.scrollTop = 6; return node.scrollTop; });
    assert.ok(offset > 0, "the narrow detail has its own scroll");
    await changedProject();
    await page.getByTestId("akra-follow").waitFor();
    assert.equal(await panel.evaluate(node => node.scrollTop), offset);
    assert.match(await page.getByTestId("akra-sheet").innerText(), /환불/);
    passed("V3 reading a narrow panel also keeps the current sheet");

    await many(12);
    assert.match(await tabs.nth(5).innerText(), /메모 · 1/);
    assert.match(await tabs.nth(6).innerText(), /메모 · 2/);
    await tabs.first().click();
    const fold = page.getByTestId("akra-part-extra").getByRole("button");
    if (await fold.getAttribute("aria-expanded") !== "true") await fold.click();
    const sheetScroll = page.getByTestId("akra-sheet").locator(".akra-scroll");
    await sheetScroll.evaluate(node => { node.scrollTop = 120; });
    await inputV3.fill("쓰고 있는 한글");
    await inputV3.evaluate(node => {
      node.setSelectionRange(3, 3);
      node.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
      const f = window.__akraSheetFixture, data = structuredClone(f.source.getSnapshot());
      data.works[1].work.stage = "done";
      data.works[1].work.questions = [];
      data.projects[1].state = "idle";
      data.projects[1].reason = null;
      data.projects.unshift(data.projects.splice(2, 1)[0]);
      data.said.push({ ...data.said[0], number: 3, text: "절판도 부탁해.", workId: "job-2" },
        { ...data.said[1], number: 4, text: "고쳤습니다.", workId: "job-1" });
      f.publish(data);
    });
    await page.getByTestId("akra-follow").waitFor();
    assert.equal(await inputV3.inputValue(), "쓰고 있는 한글");
    assert.equal(await inputV3.evaluate(node => document.activeElement === node && node.selectionStart), 3);
    assert.equal(await fold.getAttribute("aria-expanded"), "true");
    assert.equal(await sheetScroll.evaluate(node => node.scrollTop), 120);
    assert.match(await page.getByTestId("akra-sheet").innerText(), /환불을 넣어 줘/);
    await commitComposition(inputV3);
    assert.deepEqual(await page.evaluate(() => window.__akraSheetFixture.calls), []);
    await page.getByTestId("akra-follow").click();
    assert.equal(await page.getByTestId("akra-sheet").count(), 0, "back closes details");
    assert.ok(await inputV3.evaluate(node => node === document.activeElement));
    assert.equal(await inputV3.inputValue(), "쓰고 있는 한글");
    if (await page.getByTestId("akra-progress-toggle").getAttribute("aria-expanded") === "false") await page.getByTestId("akra-progress-toggle").click();
    await tabs.first().click();
    assert.match(await page.getByTestId("akra-sheet").innerText(), /절판을 표시해 줘/);
    passed("V3 typing and IME preserve the draft, caret, scroll, fold and sheet when a different project finishes");

    await hidden.window.evaluate(window => window.setSize(945, 780));
    await page.evaluate(() => window.__akraSheetFixture.zoom(1.5));
    await page.waitForFunction(() => getComputedStyle(document.querySelector(".main-view")).zoom === "1.5");
    await page.getByTestId("akra-focus-completed").locator("summary").click();
    assert.equal(await tabs.count(), 12);
    await tabs.first().press("End");
    assert.equal(await tabs.last().getAttribute("aria-selected"), "true");
    assert.ok(await tabs.last().evaluate(node => node === document.activeElement && node.closest(".akra-focus-list").scrollTop > 0));
    assert.ok(await page.getByTestId("akra-workspace").evaluate(node => node.scrollWidth <= node.clientWidth + 1));
    await hidden.captureViewport({ path: join(output, "many-zoom.png"), stage: "many-zoom" });
    await tabs.last().press("ArrowRight");
    assert.equal(await tabs.first().getAttribute("aria-selected"), "true");
    await tabs.first().press("ArrowLeft");
    await tabs.last().press("Home");
    assert.equal(await tabs.first().getAttribute("aria-selected"), "true");
    passed("V3 twelve projects at 150 percent in a narrow window with vertical roving focus, Home, End and wrapped arrows");

    // Only exact IDs supplied by Gateway can move a question out of Decisions.
    for (const language of ["ko", "en"]) {
      await open("feature", language);
      await page.evaluate(() => {
        const f = window.__akraSheetFixture, data = structuredClone(f.source.getSnapshot());
        const original = data.works[0];
        const question = id => ({ id, decisionId: null, text: "Same technical-looking question?", options: [{ id: "yes", label: "Answer" }] });
        const chunk = (id, state, number) => ({ ...original.work.chunks[0], id, state, attemptId: null,
          title: "Hidden long implementation title", note: null, pull: number ? { repositoryId: "fixture-repo", number, headSha: "fixture-head" } : null });
        const old = (id, fields = {}) => ({
          ...original, dotRoom: null, bots: [], ...fields,
          work: { ...original.work, id, project: "Earlier", projectId: undefined, stage: "doing",
            goal: id === "older-active" ? "An extremely long request ".repeat(15) : id,
            budget: { ...original.work.budget, sendsLeft: 0 }, questions: [], chunks: [], ...fields.work },
        });
        const technicalIds = ["technical", ...Array.from({length:9}, (_, i) => "technical-"+(i+2))];
        const technical = old("older-active", { technicalQuestionIds: technicalIds,
          work: { questions: [...technicalIds.map(question), question("product")],
            chunks: [chunk("merged", "merged", 10), chunk("review", "checking", 12), chunk("dropped", "dropped", null)] } });
        const legacy = old("older-legacy", { work: { questions: [question("legacy")], budget: { sendsLeft: 2, until: 1 } },
          bots: [{ attemptId: "research-1", chunkId: null, engine: "dot", role: "research", state: "thrown" }] });
        const done = old("older-completed", { work: { stage: "done", goal: "completed record" } });
        const protectedWork = old("older-hidden", { technicalQuestionIds: ["protected"], work: { project: "(잠긴 프로젝트)",
          repository: null, goal: "SECRET-GOAL", questions: [{ ...question("protected"), text: "SECRET-QUESTION" }], chunks: [chunk("secret", "checking", 999)] } });
        data.works = [done, technical, legacy, protectedWork];
        data.projects = []; data.parts = []; data.others = { count: 0, working: 0 }; data.lockChanges = 1;
        data.said = [{ ...data.said[0], workId: "older-completed" }];
        f.publish(data);
      });
      const toggle = page.getByTestId("akra-progress-toggle");
      await toggle.waitFor();
      if (await toggle.getAttribute("aria-expanded") === "false") await toggle.click();
      const overview = page.getByTestId("akra-focus-project"), tech = page.getByTestId("akra-technical");
      await overview.waitFor();
      assert.equal(await page.getByTestId("akra-sheet").count(), 0);
      assert.equal(await page.getByTestId("akra-decisions").getByRole("button").count(), 2, "unclassified identical wording remains a personal decision");
      assert.equal(await tech.evaluate(el => el.open), false);
      const card = overview.getByTestId("akra-focus-work").first();
      assert.match(await card.innerText(), language === "ko" ? /병합 1\/2개/ : /1\/2 merged/);
      assert.equal(await card.getByTestId("akra-focus-pr").count(), 2);
      assert.equal(await card.getByTestId("akra-focus-review-wait").count(), 1);
      const budget = language === "ko" ? "남은 요청이 없어요" : "Budget exhausted";
      assert.equal((await card.innerText()).split(budget).length - 1, 1);
      assert.ok((await card.locator(".akra-focus-title").innerText()).length < 64);
      assert.match(await overview.innerText(), language === "ko" ? /진행 대상 3개/ : /3 active work items/);
      assert.match(await overview.getByTestId("akra-focus-assignee").last().innerText(), /Dot/);
      assert.equal(await page.getByTestId("akra-focus-completed").count(), 0, "finished work inside an active project folds separately");
      assert.equal(await overview.locator("details.akra-focus-completed").evaluate(el => el.open), false);
      assert.doesNotMatch(await page.getByTestId("akra-workspace").evaluate(el => el.outerHTML), /SECRET-GOAL|SECRET-QUESTION|PR #999/);
      assert.equal(await page.evaluate(() => window.__akraSheetFixture.calls.length), 0, "display is never an automatic dispatch");
      await tech.locator("summary").click();
      await tech.getByTestId("akra-hide-check").first().click();
      await tech.getByTestId("akra-hide-all-checks").click();
      assert.equal(await tech.count(), 0);
      assert.equal(await page.getByTestId("akra-decisions").getByRole("button").count(), 2);
      await page.getByTestId("akra-restore-checks").click();
      assert.equal(await page.evaluate(() => window.__akraSheetFixture.calls.length), 0);
      await tech.locator("summary").click();
      assert.equal(await tech.getByRole("button", { name: "Answer", exact: true }).count(),10);
      await tech.getByRole("button", { name: "Answer", exact: true }).first().click();
      assert.deepEqual(await page.evaluate(() => window.__akraSheetFixture.calls.map(c => c.params)), [
        { workId: "older-active", questionId: "technical", optionId: "yes" },
      ]);
      await card.getByRole("button").click();
      await page.getByTestId("akra-sheet").waitFor();
      await page.getByTestId("akra-follow").click();
      assert.ok(await page.getByTestId("akra-input").evaluate(el => el === document.activeElement));
      assert.equal(await page.getByTestId("akra-sheet").count(), 0);
      await hidden.window.evaluate(window => window.setSize(647, 780));
      await page.evaluate(() => {
        const f = window.__akraSheetFixture, data = structuredClone(f.source.getSnapshot());
        data.works = data.works.map(view => ({ ...view, work: { ...view.work,
          questions: view.work.id === "older-legacy" ? view.work.questions : view.work.id === "older-active" ?
            view.technicalQuestionIds.map(id=>({id,decisionId:null,text:"Same technical-looking question?",options:[{id:"yes",label:"Answer"}]})) : [] } }));
        f.publish(data);
      });
      if (await toggle.getAttribute("aria-expanded") === "true") await toggle.click();
      const jump = page.getByTestId("akra-decisions").getByRole("button");
      assert.equal(await jump.count(), 1, "ten technical checks plus one product decision are one user decision");
      assert.doesNotMatch(await jump.innerText(), /Same technical-looking question/);
      assert.equal(await overview.isVisible(), false);
      assert.ok(await page.getByTestId("akra-workspace").evaluate(el => el.scrollWidth <= el.clientWidth + 1));
      assert.ok(await jump.evaluate(el => el.scrollWidth <= el.clientWidth + 1));
      await jump.click();
      const decision = await jump.getAttribute("aria-controls");
      assert.ok(await page.evaluate(id => document.activeElement === document.getElementById(id), decision));
      assert.equal(await page.getByTestId("akra-technical").getByRole("button", {name:"Answer",exact:true,includeHidden:true}).count(),10);
      const send = page.getByTestId("akra-send");
      assert.ok(await send.isVisible());
      assert.ok(await send.evaluate(el => {
        const a = el.getBoundingClientRect(), b = document.querySelector('[data-testid="akra-workspace"]').getBoundingClientRect();
        return a.left >= b.left && a.right <= b.right + 1 && a.bottom <= b.bottom + 1;
      }));
      await hidden.window.evaluate(window => window.setSize(945, 780));
      passed("V3 " + language + " explicit technical IDs, old-work ordering, budget, merged ratio, PR review wait, locks and no automatic send");
    }
  }
  // The real product watch sheet, with a synthetic CI provider. No external calls.
  for (const language of ["ko", "en"]) {
    await open("feature", language);
    await hidden.window.evaluate(win => win.setSize(945,780));
    await page.evaluate(() => {
      const f = window.__akraSheetFixture, data = structuredClone(f.source.getSnapshot());
      const key = {id:"ci-project",generation:1};
      const view = data.works[0];
      view.work = {...view.work,id:"ci-work",version:4,project:"Fixture CI",projectId:key,stage:"done",
        repository:{id:"R_fixture",workspace:"/fixture/ci",baseBranch:"dev"},questions:[]};
      data.works = [view]; data.projects=[{...key,name:"Fixture CI",state:"idle",reason:null,workIds:["ci-work"]}];
      data.parts=[]; data.others={count:0,working:0}; data.lockChanges=1;
      data.said=[{...data.said[0],workId:"ci-work"}];
      let rows=[];
      const draft=window.__watchDraftFixture={hold:false,resolve:null,node:null};
      f.source.watch=async request => {
        if(request.action==="list") {
          if(draft.hold) return new Promise(resolve=>{draft.resolve=resolve;});
          return structuredClone(rows);
        }
        f.calls.push({method:"akra/work/watch",params:request});
        if(request.action==="register") rows=[{kind:"ci",workId:"ci-work",version:1,status:"changed",
          path:".github/workflows/ci.yml",pointer:"",baseline:"a".repeat(40),commit:"b".repeat(40),checkedAt:Date.now(),
          repairsLeft:0,deadline:0,ready:false,ci:{workflowId:"42",provider:"github-actions",baselineRun:"11",
            baselineAttempt:1,currentRun:"12",currentAttempt:1,readsLeft:510,until:Date.now()+86400000}}];
        else if(request.action==="recheck") rows=rows.map(row=>({...row,version:2,status:"healthy",ci:{...row.ci,currentAttempt:2}}));
        else if(request.action==="revoke") rows=[];
        else throw Error("unexpected write");
        return structuredClone(rows);
      };
      f.publish(data);
    });
    const toggle=page.getByTestId("akra-progress-toggle");
    if(await toggle.getAttribute("aria-expanded")==="false") await toggle.click();
    await page.getByTestId("akra-focus-completed").locator("summary").click();
    await page.getByTestId("akra-focus-work").getByRole("button").click();
    await page.getByTestId("akra-watch-open").click();
    let sheet=page.getByTestId("akra-guard");

    await sheet.getByText(language==="ko"?"완료 커밋의 JSON 값을 새 감시 기준으로 등록합니다. 값이 달라지면 알려드립니다. 완료 당시 이 설정의 동작을 시험했다는 근거는 아닙니다.":"Register a JSON value from the completed commit as a new watch criterion. Akra will notify you if its value changes. This does not show that the setting's behavior was tested when the work was completed.",{exact:true}).waitFor();
    assert.equal(await sheet.getByText(language==="ko"?"완료 커밋 CI 통과":"CI pass on completed commit",{exact:true}).count(),0);
    const path=sheet.getByPlaceholder("preferences.json"), pointer=sheet.getByPlaceholder("/rememberModel");
    await path.fill("preferences.json");
    await pointer.fill("/rememberModel");
    const register=sheet.locator("button.primary");
    assert.ok(await register.isEnabled());
    await path.focus();
    await path.evaluate(el => { el.setSelectionRange(3,8); window.__watchDraftFixture.node=el; });
    await page.evaluate(() => {
      const f=window.__akraSheetFixture, next=structuredClone(f.source.getSnapshot());
      window.__watchDraftFixture.hold=true;
      // Another project's new progress does not alter the chosen work/version or lock generation.
      const other=structuredClone(next.works[0]), key={id:"other-project",generation:1};
      other.work={...other.work,id:"other-work",version:9,project:"Other project",projectId:key,stage:"doing",
        repository:{id:"R_other",workspace:"/fixture/other",baseBranch:"dev"}};
      next.works.push(other);
      next.projects.push({...key,name:"Other project",state:"working",reason:null,workIds:["other-work"]});
      f.publish(next);
    });
    await page.waitForFunction(()=>!!window.__watchDraftFixture.resolve);
    await sheet.getByText(language==="ko"?"최신 검사 기록을 확인 중입니다.":"Reading the latest check record.",{exact:true}).waitFor();
    const draftIntact=async () => page.evaluate(() => {
      const el=document.querySelector('[placeholder="preferences.json"]');
      return !!el && el===window.__watchDraftFixture.node && el===document.activeElement &&
        el.value==="preferences.json" && el.selectionStart===3 && el.selectionEnd===8 &&
        document.querySelector('[placeholder="/rememberModel"]')?.value==="/rememberModel";
    });
    assert.ok(await draftIntact(),"unrelated progress cannot unmount the local draft or lose focus/caret");
    assert.equal(await register.isEnabled(),false,"revalidation cannot authorize registration");
    await register.evaluate(el=>el.click());
    assert.equal(await page.evaluate(()=>window.__akraSheetFixture.calls.length),0);
    await page.evaluate(()=>{
      const d=window.__watchDraftFixture; d.hold=false; d.resolve([]); d.resolve=null;
    });
    await page.waitForFunction(()=>!document.querySelector('[data-testid="akra-guard"] button.primary')?.disabled);
    assert.ok(await draftIntact(),"fresh absence preserves the same input, focus and selection");
    assert.equal(await page.evaluate(()=>window.__akraSheetFixture.calls.length),0);
    passed("V4 "+language+" unrelated progress preserves registration input DOM, draft, focus and caret without writes");
    await sheet.locator("select").selectOption("ci");
    // Locate the existing primary registration control; invalid IDs never send.
    const workflowInput = sheet.locator("input");
    assert.equal(await workflowInput.getAttribute("aria-invalid"), "false");
    for (const invalid of ["42x", "042", "9007199254740992"]) {
      await workflowInput.fill(invalid);
      assert.equal(await register.isEnabled(), false);
      assert.equal(await workflowInput.getAttribute("aria-invalid"), "true");
      const warning = sheet.getByRole("alert");
      const tooLarge = invalid === "9007199254740992";
      assert.match(await warning.innerText(), language === "ko"
        ? (tooLarge ? /너무 큽니다/ : /워크플로 ID를 확인/)
        : (tooLarge ? /too large/ : /Check the workflow ID/));
      assert.equal(await workflowInput.getAttribute("aria-describedby"), await warning.getAttribute("id"));
    }
    await workflowInput.clear();
    assert.equal(await sheet.getByRole("alert").count(), 0);
    assert.equal(await workflowInput.getAttribute("aria-invalid"), "false");
    assert.equal(await register.isEnabled(), false);
    await workflowInput.fill(String(Number.MAX_SAFE_INTEGER));
    assert.equal(await workflowInput.getAttribute("aria-invalid"), "false");
    assert.equal(await register.isEnabled(), true);
    await workflowInput.fill("42");
    assert.equal(await sheet.getByRole("alert").count(), 0);
    assert.equal(await workflowInput.getAttribute("aria-invalid"), "false");
    await register.click();
    await sheet.getByText(language==="ko"?"등록한 CI 검사 실패":"The registered CI check failed",{exact:true}).waitFor();
    assert.match(await sheet.innerText(), /#42/);
    assert.match(await sheet.innerText(), /#12/);
    await sheet.getByText(language==="ko"?"완료 커밋 CI 통과":"CI pass on completed commit",{exact:true}).waitFor();
    await sheet.getByText(language==="ko"?"실행 #11, 시도 1":"Run #11, attempt 1",{exact:true}).waitFor();
    assert.equal(await sheet.getByText(language==="ko"?"등록한 설정 기준":"Registered setting baseline",{exact:true}).count(),0);
    assert.equal(await sheet.locator("button.primary").count(),0,"CI cannot offer a repair or grant");
    assert.equal(await page.getByTestId("akra-guard-notice").count(),1);
    await sheet.getByRole("button",{name:language==="ko"?"다시 확인":"Check again",exact:true}).click();
    await sheet.getByText(language==="ko"?"등록한 CI 검사 통과":"The registered CI check passed",{exact:true}).waitFor();
    assert.equal(await page.getByTestId("akra-guard-notice").count(),0);
    await sheet.getByRole("button",{name:language==="ko"?"감시 중단":"Stop watching",exact:true}).click();
    await sheet.waitFor({state:"hidden"});
    assert.deepEqual(await page.evaluate(()=>window.__akraSheetFixture.calls.map(c=>c.params)),[
      {action:"register",workId:"ci-work",workVersion:4,version:0,workflowId:42},
      {action:"recheck",workId:"ci-work",workVersion:4,version:1},
      {action:"revoke",workId:"ci-work",workVersion:4,version:2},
    ]);
    passed("V4 CI "+language+" registration, notification-only failure, read recheck, revoke and exact RPCs");
  }


  // Several independent watches: notices, latest scope and delayed replies are exercised in the real renderer.
  await open("feature", "en");
  await hidden.window.evaluate(win => win.setSize(647,780));
  await page.evaluate(() => {
    const f = window.__akraSheetFixture, data = structuredClone(f.source.getSnapshot()), base = data.works[0];
    const work = (id, generation = 1) => ({...structuredClone(base), work:{...structuredClone(base.work),
      id,version:4,project:"Project "+id,projectId:{id,generation},stage:"done",goal:"Goal "+id,questions:[],
      repository:{id:"R_"+id,workspace:"/fixture/"+id,baseBranch:"dev"}}});
    data.works = ["json-a","json-b","ci-c"].map(id => work(id));
    data.projects = data.works.map(v => ({...v.work.projectId,name:v.work.project,state:"idle",reason:null,workIds:[v.work.id]}));
    data.parts=[]; data.others={count:0,working:0}; data.lockChanges=1;
    data.said=[{...data.said[0],workId:"json-a"}];
    const card = id => ({workId:id,version:1,status:"changed",path:"evidence-"+id+".json",pointer:"/rememberModel",
      expected:true,observed:false,baseline:"a".repeat(40),commit:"b".repeat(40),checkedAt:Date.now(),
      repairsLeft:0,deadline:0,ready:true});
    const rows = [card("json-a"),card("json-b"),{...card("ci-c"),kind:"ci",ready:false,path:".github/workflows/check.yml",
      ci:{workflowId:"42",provider:"github-actions",baselineRun:"11",baselineAttempt:1,currentRun:"12",
        currentAttempt:1,readsLeft:1,until:Date.now()+86400000}}];
    const control = window.__watchControl = {rows, lists:0, pauseList:false, listReply:null, writeReply:null};
    f.source.watch = async request => {
      if (request.action === "list") {
        control.lists++;
        if (control.pauseList) return new Promise(resolve => {control.listReply=resolve;});
        return structuredClone(control.rows);
      }
      f.calls.push({method:"akra/work/watch",params:request});
      return new Promise(resolve => {control.writeReply=resolve;});
    };
    f.publish(data);
  });
  const notices = page.getByTestId("akra-guard-notice");
  const repairNotice = notices.getByRole("button",{name:/2 decisions/});
  const ciNotice = notices.getByRole("button",{name:/1 to review/});
  await repairNotice.waitFor(); await ciNotice.waitFor();
  assert.equal(await notices.getByRole("button").count(),2);
  assert.ok(await notices.evaluate(el => el.scrollWidth <= el.clientWidth+1));
  await ciNotice.click();
  let sheet = page.getByTestId("akra-guard");
  await sheet.getByText("The registered CI check failed",{exact:true}).waitFor();
  assert.equal(await sheet.locator("button.primary").count(),0);
  await sheet.getByTestId("akra-watch-select").selectOption("json-b");
  await sheet.getByText(/evidence-json-b/).waitFor();
  await sheet.getByText("Registered setting baseline",{exact:true}).waitFor();
  await sheet.getByText("This value was read from the completed commit and newly registered. This does not show that the setting's behavior was tested when the work was completed.",{exact:true}).waitFor();
  await sheet.getByText("The setting differs from its registered baseline",{exact:true}).waitFor();
  assert.equal(await sheet.getByText("CI pass on completed commit",{exact:true}).count(),0);
  // A new work version (e.g. update from another window) invalidates the old watch until a fresh list returns.
  await page.evaluate(() => {
    const f=window.__akraSheetFixture, next=structuredClone(f.source.getSnapshot());
    window.__watchControl.pauseList=true;
    next.works.find(v=>v.work.id==="json-b").work.version++;
    f.publish(next);
  });
  await sheet.getByText("Reading the latest check record.",{exact:true}).waitFor();
  assert.equal(await sheet.locator("input").count(),0,"unconfirmed absence is not a registration");
  assert.equal(await sheet.locator("button.primary").count(),0,"stale approval cannot be clicked");
  await page.waitForFunction(()=>!!window.__watchControl.listReply);
  await page.evaluate(() => {
    const c=window.__watchControl; c.pauseList=false; c.listReply(structuredClone(c.rows)); c.listReply=null;
  });
  await sheet.getByText(/evidence-json-b/).waitFor();
  await page.getByTestId("akra-input").focus();
  await page.evaluate(() => {
    const c=window.__watchControl;
    c.rows=c.rows.map(row=>row.workId==="json-b"?{...row,status:"reconfirm",version:2}:row);
    window.dispatchEvent(new Event("focus"));
  });
  await sheet.getByText("Repair paused because dev moved. The same setting still differs.",{exact:true}).waitFor();
  assert.ok(await page.getByTestId("akra-input").evaluate(el=>el===document.activeElement),"polling must not steal keyboard focus");
  // A write admitted at generation 1 replies after its project is locked at generation 2.
  await sheet.getByRole("button",{name:"Continue this repair on the new base",exact:true}).evaluate(el => {el.click(); el.click();});
  await page.waitForFunction(()=>!!window.__watchControl.writeReply);
  await page.evaluate(() => {
    const f=window.__akraSheetFixture, c=window.__watchControl, next=structuredClone(f.source.getSnapshot());
    const old=structuredClone(c.rows);
    next.projects=next.projects.map(p=>p.id==="json-b"?{...p,name:null,generation:2,reason:null}:p);
    next.lockChanges=2;
    c.rows=c.rows.filter(row=>row.workId!=="json-b");
    f.publish(next);
    c.old=old;
  });
  await sheet.waitFor({state:"hidden"});
  await page.evaluate(()=>window.__watchControl.writeReply(window.__watchControl.old));
  // The queued list must use the new scope rather than the delayed write's old generation.
  await notices.getByRole("button",{name:/1 decision/}).waitFor();
  await ciNotice.waitFor();
  await repairNotice.waitFor({state:"hidden"});
  await ciNotice.click();
  sheet=page.getByTestId("akra-guard");
  await sheet.getByText("The registered CI check failed",{exact:true}).waitFor();
  assert.equal(await sheet.getByTestId("akra-watch-select").locator('option[value="json-b"]').count(),0);
  assert.doesNotMatch(await page.getByTestId("akra-workspace").evaluate(el=>el.outerHTML),/evidence-json-b/);
  assert.deepEqual(await page.evaluate(()=>window.__akraSheetFixture.calls.map(c=>c.params)),[
    {action:"reconfirm",workId:"json-b",workVersion:5,version:2},
  ]);

  // Unknown or exhausted CI is a notice, never a JSON repair affordance.
  await page.evaluate(() => {
    const c=window.__watchControl;
    c.rows=c.rows.map(row=>row.workId==="ci-c"?{...row,status:"unknown",version:2,commit:null,checkedAt:0,
      ci:{...row.ci,currentRun:null,currentAttempt:null,readsLeft:0,until:Date.now()-1000}}:row);
    window.dispatchEvent(new Event("focus"));
  });
  await sheet.getByText("CI result not verified",{exact:true}).waitFor();
  assert.equal(await sheet.getByRole("button",{name:"Check again",exact:true}).isEnabled(),false);
  assert.equal(await sheet.locator("button.primary").count(),0);
  assert.doesNotMatch(await sheet.innerText(),/Restored on dev|1970/);
  await page.evaluate(() => {
    const c=window.__watchControl;
    c.rows=c.rows.map(row=>row.workId==="ci-c"?{...row,status:"changed",version:3,ci:undefined}:row);
    window.dispatchEvent(new Event("focus"));
  });
  await sheet.getByRole("alert").waitFor();
  assert.equal(await sheet.locator("button.primary").count(),0,"missing CI details cannot turn a notice into a repair");
  await sheet.getByTestId("akra-watch-select").selectOption("json-a");
  await sheet.getByText(/evidence-json-a/).waitFor();
  // Deferral dismisses just the selected decision and is never a repair or implicit dispatch.
  await sheet.getByRole("button",{name:"Decide later",exact:true}).click();
  await page.waitForFunction(()=>window.__akraSheetFixture.calls.length===2);
  await page.evaluate(() => {
    const c=window.__watchControl;
    const f=window.__akraSheetFixture, next=structuredClone(f.source.getSnapshot());
    c.rows=c.rows.map(row=>row.workId==="json-a"?{...row,status:"paused",version:2}:row);
    // Real mutations publish work/changed before the watch RPC finishes.
    f.publish(next);
  });
  await sheet.getByText("Reading the latest check record.",{exact:true}).waitFor();
  await page.evaluate(() => {
    const c=window.__watchControl;
    c.writeReply(structuredClone(c.rows));
  });
  await sheet.waitFor({state:"hidden"});
  assert.equal(await notices.getByRole("button",{name:/decision/}).count(),0);
  await ciNotice.waitFor();
  assert.deepEqual(await page.evaluate(()=>window.__akraSheetFixture.calls.at(-1).params),
    {action:"later",workId:"json-a",workVersion:4,version:1});
  await hidden.window.evaluate(win => win.setSize(945,780));
  passed("V4 simultaneous JSON/CI notices, keyboard focus, pending version and lock change after delayed write");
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
