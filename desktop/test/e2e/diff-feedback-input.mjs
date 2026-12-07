// #2827 input regressions: keyboard-only feedback, composing Enter/Escape, split/unified and zoom rows,
// thread/worktree round trip, and duplicate clicks or new notes while a send is in flight. No model turn.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { isolatedGitEnvironment } from "./fixtures/isolatedGit.ts";
import { APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const root = await mkdtemp(join(tmpdir(), "akra-feedback-input-"));
const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const repoA = join(root, "repo-a"), repoB = join(root, "repo-b");
const cwdA = repoA.replaceAll("\\", "/"), cwdB = repoB.replaceAll("\\", "/");
const threadA = "01a1abfb-8f0a-7581-a8e4-c2953347f470", threadB = "01a1abfb-8f0a-7581-a8e4-c2953347f471";
const gitEnv = { ...isolatedGitEnvironment(), GIT_MASTER: "1" };
const git = (cwd, ...args) => execFileSync("git", ["-c", "core.autocrlf=false", "-c", "user.name=Fixture",
  "-c", "user.email=fixture@localhost.invalid", "-c", "commit.gpgsign=false", ...args], { cwd, encoding: "utf8", windowsHide: true, env: gitEnv });

try {
  for (const repo of [repoA, repoB]) {
    await mkdir(repo);
    git(repo, "init", "-q");
    await writeFile(join(repo, "review.txt"), "one\nbase\nend\n");
    git(repo, "add", "--", "review.txt");
    git(repo, "commit", "-qm", "base");
    await writeFile(join(repo, "review.txt"), "one\ncandidate\nend\n");
  }
  const index = git(repoA, "diff", "--cached");
  const recordings = [];
  for (const [i, source] of [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING].entries()) {
    const recording = join(root, `gateway-${i}.jsonl`);
    await writeFile(recording, (await readFile(source, "utf8")).replaceAll("/work/example-app", cwdA));
    recordings.push(recording);
  }
  const frames = (await readFile(recordings[1], "utf8")).split("\n").filter(Boolean).map(line => JSON.parse(JSON.parse(line).text));
  const resumeId = frames.find(frame => frame.method === "thread/resume").id;
  const resumeA = frames.find(frame => frame.id === resumeId && frame.result).result;
  const resumeB = JSON.parse(JSON.stringify(resumeA).replaceAll(threadA, threadB).replaceAll(cwdA, cwdB));
  const starts = [];
  let hold = null;
  const gateway = await startFakeGateway(uniqueTestEndpoint(), recordings, { appServer(method, params, id) {
    if (method === "thread/list") return { result: { data: [
      { id: threadA, name: "Feedback A", preview: "Feedback A", cwd: cwdA, updatedAt: 1762350899 },
      { id: threadB, name: "Feedback B", preview: "Feedback B", cwd: cwdB, updatedAt: 1762350898 },
    ], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" && params.threadId === threadB) return { result: resumeB };
    if (method === "akra/context/manifest") return { result: { manifest: { id: "a".repeat(64), entries: [] }, changed: false, unverifiedCount: 0 } };
    if (method !== "turn/start" && method !== "turn/steer") return;
    starts.push({ id, params });
    return { result: { turn: { id: "received-turn" }, turnId: params.expectedTurnId }, replyAfter: hold?.promise };
  } });
  // The app runs Git too, so it must not inherit GIT_DIR or GIT_INDEX_FILE from the invoking shell.
  const env = { ...isolatedGitEnvironment(), AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile") };
  delete env.ELECTRON_RUN_AS_NODE;
  const app = await electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
    args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  try {
    const page = await app.firstWindow();
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
    const entry = name => page.getByTestId("thread-entry").filter({ hasText: name });
    await entry("Feedback A").click();
    await page.getByTestId("conversation").waitFor();
    const composer = page.getByTestId("composer-input");
    const cards = page.getByTestId("file-attachment-card");
    const notes = () => page.getByLabel("피드백 수정").evaluateAll(list => list.map(note => note.value));
    await composer.fill("keep body");
    await page.getByTestId("review-toggle").click();
    await page.getByLabel("비교", { exact: true }).selectOption("index_worktree");
    const file = page.getByTestId("git-file").filter({ has: page.locator('summary > code[title="review.txt"]') });
    await file.locator("summary").first().click();
    const view = file.getByTestId("snapshot-diff");
    await view.locator('[data-diff-style="split"]').waitFor();

    // Split selection survives unified mode and 150% review zoom, then the card keeps the same file row.
    await view.locator('[data-additions] [data-column-number="2"]').click();
    assert.equal(await view.getByLabel("선택 시작 행").inputValue(), "2");
    await page.getByTestId("diff-style-toggle").click();
    await view.locator('[data-diff-style="unified"]').waitFor();
    await page.evaluate(() => { for (let i = 0; i < 3; i += 1) window.akra.zoom.step("panel:review", "in"); });
    await page.waitForFunction(() => getComputedStyle(document.querySelector('[data-zoom-scope="panel:review"]')).zoom === "1.5");
    assert.deepEqual([await view.getByLabel("선택 면").inputValue(), await view.getByLabel("선택 시작 행").inputValue(),
      await view.getByLabel("선택 끝 행").inputValue()], ["new", "2", "2"]);
    await view.getByTestId("snapshot-context").locator('[data-context-line="2"][data-selected="true"] code')
      .filter({ hasText: "candidate" }).waitFor();
    await file.getByRole("button", { name: "AI에게 피드백" }).click();
    assert.equal(await page.getByTestId("feedback-selection").textContent(), "candidate\n");
    await page.getByLabel("수정 지시", { exact: true }).fill("mode note");
    await page.getByRole("button", { name: "지시에 담기" }).click();
    const modeCard = cards.filter({ hasText: "review.txt:2–2 · 이후" });
    await modeCard.locator("summary").filter({ hasText: "원래 선택 보기" }).click();
    assert.equal(await modeCard.locator("mark").textContent(), "candidate\n");
    await page.evaluate(() => window.akra.zoom.step("panel:review", "reset"));
    await page.getByTestId("diff-style-toggle").click();
    await view.locator('[data-diff-style="split"]').waitFor();
    assert.equal(await modeCard.locator("mark").textContent(), "candidate\n");

    // Keyboard only from the range fields to the composer card.
    const tabTo = async name => {
      for (let i = 0; i < 20; i += 1) {
        await page.keyboard.press("Tab");
        if (await page.evaluate(label => document.activeElement?.textContent === label, name)) return;
      }
      assert.fail(`Tab did not reach ${name}`);
    };
    await view.getByLabel("선택 면").focus();
    await page.keyboard.press("Tab");
    await page.keyboard.press("ControlOrMeta+A");
    await page.keyboard.type("3");
    await page.keyboard.press("Tab");
    await page.keyboard.press("ControlOrMeta+A");
    await page.keyboard.type("3");
    await tabTo("원문 범위 보기");
    await page.keyboard.press("Enter");
    await view.getByTestId("snapshot-context").locator('[data-context-line="3"][data-selected="true"]').waitFor();
    await tabTo("AI에게 피드백");
    await page.keyboard.press("Enter");
    await page.getByTestId("feedback-selection").filter({ hasText: "end" }).waitFor();
    // The label's accessible name grows with the typed value, so address the editor field directly.
    const instruction = page.locator(".diff-feedback-editor textarea");
    assert.ok(await instruction.evaluate(element => element === document.activeElement), "the instruction field takes focus");

    // Exercise Chromium's composition pipeline in the isolated fixture, not the real OS Korean keyboard.
    // This is distinct from the synthetic key events below and must not count as physical IME acceptance.
    const observed = await instruction.evaluateHandle(element => {
      const events = [];
      const abort = new AbortController();
      for (const type of ["compositionstart", "compositionupdate", "compositionend", "keydown"]) {
        element.addEventListener(type, event => events.push({
          type: event.type, trusted: event.isTrusted, key: event.key, composing: event.isComposing,
        }), { signal: abort.signal });
      }
      return { events, abort };
    });
    const cdp = await page.context().newCDPSession(page);
    try {
      for (const key of ["Enter", "Escape"]) {
        await instruction.fill("");
        await cdp.send("Input.imeSetComposition", { text: "한글", selectionStart: 2, selectionEnd: 2 });
        assert.equal(await instruction.inputValue(), "한글");
        await page.keyboard.press(key);
        assert.equal(await page.getByTestId("feedback-selection").count(), 1, key + " must not close the feedback editor");
        assert.equal(await cards.count(), 1, key + " must not add a feedback card");
        await cdp.send("Input.imeSetComposition", { text: "", selectionStart: 0, selectionEnd: 0 });
      }
      await instruction.fill("");
      await cdp.send("Input.imeSetComposition", { text: "한글", selectionStart: 2, selectionEnd: 2 });
      await cdp.send("Input.insertText", { text: "한글" });
      assert.equal(await instruction.inputValue(), "한글", "Chromium commits the composed Korean text once");
      const events = await observed.evaluate(state => state.events);
      console.log("Chromium composition event receipt", JSON.stringify(events));
      assert.ok(events.some(event => event.type === "compositionstart" && event.trusted), "Chromium started a trusted composition");
      // CDP compositionend is not trusted on this Chromium build, unlike the composing keydowns.
      assert.ok(events.some(event => event.type === "compositionend"), "Chromium ended a composition");
      for (const key of ["Enter", "Escape"]) assert.ok(events.some(event =>
        event.type === "keydown" && event.trusted && event.composing && event.key === key),
      key + " reached Chromium as a trusted composing keydown");
      assert.ok(await page.getByRole("button", { name: "지시에 담기" }).isEnabled(), "committed text reached the controlled editor");
      assert.equal(starts.length, 0, "composition never submits a turn");
      console.log("PASS Chromium Korean composition pipeline (not a physical OS IME)");
    } finally {
      await observed.evaluate(state => state.abort.abort());
      await observed.dispose();
      await cdp.detach();
      await instruction.fill("");
    }

    // Composing Enter/Escape (synthetic isComposing; a real Korean IME is a human check) neither adds nor closes.
    await page.keyboard.type("키보드");
    for (const key of ["Enter", "Escape"]) {
      await instruction.evaluate((element, name) => {
        element.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true, data: "지" }));
        element.dispatchEvent(new KeyboardEvent("keydown", { key: name, code: name, keyCode: 229, isComposing: true, bubbles: true, cancelable: true }));
        element.dispatchEvent(new KeyboardEvent("keyup", { key: name, code: name, keyCode: 229, isComposing: true, bubbles: true }));
        element.dispatchEvent(new CompositionEvent("compositionend", { bubbles: true, data: "지" }));
      }, key);
        assert.equal(await page.getByTestId("feedback-selection").count(), 1, `${key} while composing must not close the editor`);
      assert.equal(await cards.count(), 1, `${key} while composing must not add a card`);
    }
    await page.keyboard.press("Enter");
    await page.keyboard.type("지시");
    assert.equal(await instruction.inputValue(), "키보드\n지시", "plain Enter inserts a line break");
    assert.equal(await cards.count(), 1, "plain Enter does not add a card");
    await tabTo("지시에 담기");
    await page.keyboard.press("Enter");
    await page.getByTestId("feedback-selection").waitFor({ state: "detached" });
    assert.deepEqual(await notes(), ["mode note", "키보드\n지시"]);
    await page.keyboard.type("!");
    assert.equal(await composer.inputValue(), "keep body!", "a typed key returns to the composer");
    assert.equal(starts.length, 0, "collecting feedback never calls the model");

    // Another thread in another worktree keeps its own draft; returning restores this one.
    await entry("Feedback B").click();
    await page.getByTestId("conversation").waitFor();
    await page.waitForFunction(() => document.querySelectorAll('[data-testid="file-attachment-card"]').length === 0);
    assert.equal(await composer.inputValue(), "");
    await composer.fill("other worktree body");
    await entry("Feedback A").click();
    await cards.nth(1).waitFor();
    assert.equal(await composer.inputValue(), "keep body!");
    assert.deepEqual(await notes(), ["mode note", "키보드\n지시"]);
    await entry("Feedback B").click();
    await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "other worktree body");
    assert.equal(await composer.inputValue(), "other worktree body");
    assert.equal(await cards.count(), 0);
    await entry("Feedback A").click();
    await cards.nth(1).waitFor();

    // A double click and clicks during the held request send once; a note added in flight stays in the draft.
    await page.getByText("보낼 정확한 내용 미리보기").click();
    const preview = await page.getByTestId("file-message-preview").innerText();
    if (await page.getByLabel("비교", { exact: true }).inputValue() !== "index_worktree") {
      await page.getByLabel("비교", { exact: true }).selectOption("index_worktree");
    }
    if (await view.count() === 0) await file.locator("summary").first().click();
    hold = Promise.withResolvers();
    await page.getByTestId("composer-send").dblclick();
    await page.waitForFunction(() => document.querySelector('[data-testid="composer-send"]')?.disabled === true);
    for (let i = 0; starts.length === 0 && i < 100; i += 1) await new Promise(resolve => setTimeout(resolve, 50));
    assert.equal(starts.length, 1, "the held request reached the Gateway once");
    await page.getByTestId("composer-send").click({ force: true });
    await page.getByTestId("composer-send").dispatchEvent("click");
    await view.getByLabel("선택 시작 행").fill("1");
    await view.getByLabel("선택 끝 행").fill("1");
    await view.getByRole("button", { name: "원문 범위 보기" }).click();
    await file.getByRole("button", { name: "AI에게 피드백" }).click();
    await page.getByTestId("feedback-selection").filter({ hasText: "one" }).waitFor();
    await page.getByLabel("수정 지시", { exact: true }).fill("in-flight note");
    await page.getByRole("button", { name: "지시에 담기" }).click();
    assert.equal(starts.length, 1, "duplicate clicks must not create another request");
    hold.resolve();
    await page.getByTestId("attachment-receipt").and(page.locator('[data-status="acknowledged"]')).waitFor();
    assert.equal(starts.length, 1);
    assert.equal(starts[0].params.input[0].text, preview);
    assert.deepEqual(JSON.parse(preview).quotedContext.map(item => item.feedback), ["mode note", "키보드\n지시"]);
    await page.waitForFunction(() => document.querySelectorAll('[data-testid="file-attachment-card"]').length === 1);
    assert.deepEqual(await notes(), ["in-flight note"]);
    assert.equal(await composer.inputValue(), "");
    assert.equal(git(repoA, "diff", "--cached"), index);
    console.log("PASS Electron keyboard-only feedback, composing Enter/Escape, split/unified and zoom rows, thread/worktree drafts, single send with in-flight note");
  } finally {
    const child = app.process();
    await app.close();
    assert.ok(child.exitCode !== null || child.signalCode !== null, "fixture must quit Electron");
    await gateway.close();
  }
} finally { await rm(root, { recursive: true, force: true, maxRetries: 5 }); }
