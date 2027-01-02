// #2827 input regressions: keyboard-only feedback, composing Enter/Escape, split/unified and zoom rows,
// thread/worktree round trip, and duplicate clicks or new notes while a send is in flight. No model turn.
// A card whose code is still in its place goes out after staging or a commit; a rename asks first. No step writes to GitHub.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { chmod, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { isolatedGitEnvironment } from "./fixtures/isolatedGit.ts";
import { APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";
import { compare, openDiffTools, pickView } from "./fixtures/reviewMenu.mjs";

const root = await mkdtemp(join(tmpdir(), "akra-feedback-input-"));
const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const repoA = join(root, "repo-a"), repoB = join(root, "repo-b");
const cwdA = repoA.replaceAll("\\", "/"), cwdB = repoB.replaceAll("\\", "/");
const threadA = "01a1abfb-8f0a-7581-a8e4-c2953347f470", threadB = "01a1abfb-8f0a-7581-a8e4-c2953347f471", threadC = "01a1abfb-8f0a-7581-a8e4-c2953347f472";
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
  const resumeC = JSON.parse(JSON.stringify(resumeA).replaceAll(threadA, threadC));
  // 가짜 gh 는 받은 인자를 적고 실패한다. Windows 는 셸 스크립트를 실행하지 않으므로 Gateway 요청만 본다.
  const ghLog = join(root, "gh.log");
  await mkdir(join(root, "bin"));
  await writeFile(join(root, "bin", "gh"), `#!/bin/sh\nprintf '%s\\n' "$*" >> '${ghLog}'\nexit 1\n`);
  await chmod(join(root, "bin", "gh"), 0o755);
  const methods = [];
  const starts = [];
  let hold = null;
  const gateway = await startFakeGateway(uniqueTestEndpoint(), recordings, { onRequest: method => methods.push(method), appServer(method, params, id) {
    if (method === "thread/list") return { result: { data: [
      { id: threadA, name: "Feedback A", preview: "Feedback A", cwd: cwdA, updatedAt: 1762350899 },
      { id: threadB, name: "Feedback B", preview: "Feedback B", cwd: cwdB, updatedAt: 1762350898 },
      { id: threadC, name: "Feedback C", preview: "Feedback C", cwd: cwdA, updatedAt: 1762350897 },
    ], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" && params.threadId === threadB) return { result: resumeB };
    if (method === "thread/resume" && params.threadId === threadC) return { result: resumeC };
    if (method === "akra/context/manifest") return { result: { manifest: { id: "a".repeat(64), entries: [] }, changed: false, unverifiedCount: 0 } };
    if (method !== "turn/start" && method !== "turn/steer") return;
    starts.push({ id, params });
    return { result: { turn: { id: "received-turn" }, turnId: params.expectedTurnId }, replyAfter: hold?.promise };
  } });
  // The app runs Git too, so it must not inherit GIT_DIR or GIT_INDEX_FILE from the invoking shell.
  const env = { ...isolatedGitEnvironment(), PATH: join(root, "bin") + delimiter + process.env.PATH, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile") };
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
    const notes = () => page.getByLabel("담은 의견").evaluateAll(list => list.map(note => note.value));
    await composer.fill("keep body");
    await page.getByTestId("review-toggle").click();
    await compare(page, "index_worktree");
    const file = page.getByTestId("git-file").filter({ has: page.locator('summary > code[title="review.txt"]') });
    await file.locator("summary").first().click();
    const view = file.getByTestId("snapshot-diff");
    await view.locator('[data-diff-style="split"]').waitFor();

    // Split selection survives unified mode and 150% review zoom, then the card keeps the same file row.
    await view.locator('[data-additions] [data-column-number="2"]').click();
    assert.equal(await view.getByLabel("고를 첫 줄").inputValue(), "2");
    await pickView(page, "diff-style-toggle");
    await view.locator('[data-diff-style="unified"]').waitFor();
    await page.evaluate(() => { for (let i = 0; i < 3; i += 1) window.akra.zoom.step("panel:review", "in"); });
    await page.waitForFunction(() => getComputedStyle(document.querySelector('[data-zoom-scope="panel:review"]')).zoom === "1.5");
    assert.deepEqual([await view.getByLabel("고를 쪽").inputValue(), await view.getByLabel("고를 첫 줄").inputValue(),
      await view.getByLabel("고를 끝 줄").inputValue()], ["new", "2", "2"]);
    // 줄을 고르면 그 줄 밑에 단추가 있다. 앞뒤 줄은 부탁할 때만 읽는다.
    assert.equal(await view.getByTestId("snapshot-context").count(), 0);
    await view.getByRole("button", { name: "앞뒤 줄 보기" }).click();
    await view.getByTestId("snapshot-context").locator('[data-context-line="2"][data-selected="true"] code')
      .filter({ hasText: "candidate" }).waitFor();
    await file.getByRole("button", { name: "AI에게 피드백" }).click();
    await view.getByLabel("AI에게 보낼 의견").waitFor();
    // 폼에서 글을 끌어 골라도 고른 줄은 그대로이다.
    await page.getByLabel("AI에게 보낼 의견").fill("drag inside the form");
    const area = await page.getByLabel("AI에게 보낼 의견").boundingBox();
    await page.mouse.move(area.x + 12, area.y + 16);
    await page.mouse.down();
    await page.mouse.move(area.x + 90, area.y + 16, { steps: 4 });
    await page.mouse.up();
    assert.ok(await page.getByLabel("AI에게 보낼 의견").evaluate(field => field.selectionEnd > field.selectionStart), "the text is selected");
    assert.equal(await view.getByLabel("고를 첫 줄").inputValue(), "2");
    await page.getByLabel("AI에게 보낼 의견").fill("mode note");
    // 좁은 창에서는 변경 패널이 대화를 덮는다. 담은 뒤에도 그 줄에서 이어서 보고, 입력창에 가는 길을 알림이 준다.
    await page.setViewportSize({ width: 1000, height: 900 });
    await page.getByRole("button", { name: "초안에 담기" }).click();
    await view.getByTestId("pending-comment").filter({ hasText: "mode note" }).waitFor();
    await page.waitForFunction(() => document.activeElement?.textContent === "AI에게 피드백");
    const modeCard = cards.filter({ hasText: "review.txt:2" });
    await page.locator(".toast").filter({ hasText: "의견을 초안에 담았습니다." }).getByRole("button", { name: "입력창으로" }).click();
    await modeCard.waitFor();
    await page.waitForFunction(() => document.activeElement?.dataset.testid === "composer-input");
    await page.setViewportSize({ width: 1280, height: 900 });
    await modeCard.locator("summary").filter({ hasText: "고른 코드" }).click();
    assert.equal(await modeCard.locator("mark").textContent(), "candidate\n");
    await page.evaluate(() => window.akra.zoom.step("panel:review", "reset"));
    await pickView(page, "diff-style-toggle");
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
    await openDiffTools(page, file);
    await view.getByLabel("고를 쪽").focus();
    await page.keyboard.press("Tab");
    await page.keyboard.press("ControlOrMeta+A");
    await page.keyboard.type("3");
    await page.keyboard.press("Tab");
    await page.keyboard.press("ControlOrMeta+A");
    await page.keyboard.type("3");
    await tabTo("이 줄 보기");
    await page.keyboard.press("Enter");
    await view.getByTestId("snapshot-context").locator('[data-context-line="3"][data-selected="true"]').waitFor();
    await tabTo("AI에게 피드백");
    await page.keyboard.press("Enter");
    await view.getByLabel("AI에게 보낼 의견").waitFor();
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
        assert.equal(await instruction.count(), 1, key + " must not close the feedback editor");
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
      assert.ok(await page.getByRole("button", { name: "초안에 담기" }).isEnabled(), "committed text reached the controlled editor");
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
        assert.equal(await instruction.count(), 1, `${key} while composing must not close the editor`);
      assert.equal(await cards.count(), 1, `${key} while composing must not add a card`);
    }
    await page.keyboard.press("Enter");
    await page.keyboard.type("지시");
    assert.equal(await instruction.inputValue(), "키보드\n지시", "plain Enter inserts a line break");
    assert.equal(await cards.count(), 1, "plain Enter does not add a card");
    await tabTo("초안에 담기");
    await page.keyboard.press("Enter");
    await page.getByLabel("AI에게 보낼 의견").waitFor({ state: "detached" });
    assert.deepEqual(await notes(), ["mode note", "키보드\n지시"]);
    // 담은 뒤에는 그 줄의 단추에 있다. 다음 줄을 이어서 본다.
    await page.waitForFunction(() => document.activeElement?.textContent === "AI에게 피드백");
    await composer.fill("keep body!");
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

    // 쓰는 중에 다른 줄을 골라도 폼은 그 줄에 있다. 같은 폴더의 다른 대화에는 폼이 없고, 같은 줄의 단추가 있다.
    const shown = async () => {
      if (await page.getByTestId("review-comparison").count() === 0) await compare(page, "index_worktree");
      // 이 폴더에서 펼친 파일은 다른 대화에서도 펼쳐져 있다.
      if (!await file.evaluate((details) => details.open)) await file.locator("summary").first().click();
      await view.locator('[data-diff-style="split"]').waitFor();
    };
    const line = number => view.locator(`[data-additions] [data-column-number="${number}"]`);
    await shown();
    await line(2).click();
    await file.getByRole("button", { name: "AI에게 피드백" }).click();
    await view.getByLabel("AI에게 보낼 의견").fill("still open");
    await line(1).click();
    await file.getByRole("button", { name: "AI에게 피드백" }).waitFor();
    assert.equal(await view.getByLabel("AI에게 보낼 의견").inputValue(), "still open");
    await entry("Feedback C").click();
    await page.getByLabel("AI에게 보낼 의견").waitFor({ state: "detached" });
    await shown();
    await line(3).click();
    await line(2).click();
    await file.getByRole("button", { name: "AI에게 피드백" }).waitFor();
    assert.equal(await view.getByTestId("pending-comment").count(), 0, "the drafts of another conversation do not show");
    await entry("Feedback A").click();
    await page.getByLabel("AI에게 보낼 의견").waitFor();
    assert.equal(await page.getByLabel("AI에게 보낼 의견").inputValue(), "still open");
    // Ctrl+Enter 는 담기만 한다. 빈 글은 담지 않는다.
    await page.getByLabel("AI에게 보낼 의견").fill(" ");
    await page.getByLabel("AI에게 보낼 의견").press("ControlOrMeta+Enter");
    assert.equal(await cards.count(), 2);
    await page.getByLabel("AI에게 보낼 의견").fill("by the keyboard");
    await page.getByLabel("AI에게 보낼 의견").press("ControlOrMeta+Enter");
    await cards.nth(2).waitFor();
    assert.equal(starts.length, 0, "Ctrl+Enter in the form does not send");
    await cards.nth(2).getByRole("button", { name: "첨부 삭제" }).click();
    await page.waitForFunction(() => document.querySelectorAll('[data-testid="file-attachment-card"]').length === 2);

    // A double click and clicks during the held request send once; a note added in flight stays in the draft.
    await page.getByText("보낼 내용 그대로 보기").click();
    const preview = await page.getByTestId("file-message-preview").innerText();
    if (await page.getByTestId("review-comparison").count() === 0) await compare(page, "index_worktree");
    if (await view.count() === 0) await file.locator("summary").first().click();
    await openDiffTools(page, file);
    hold = Promise.withResolvers();
    await page.getByTestId("composer-send").dblclick();
    await page.waitForFunction(() => document.querySelector('[data-testid="composer-send"]')?.disabled === true);
    for (let i = 0; starts.length === 0 && i < 100; i += 1) await new Promise(resolve => setTimeout(resolve, 50));
    assert.equal(starts.length, 1, "the held request reached the Gateway once");
    await page.getByTestId("composer-send").click({ force: true });
    await page.getByTestId("composer-send").dispatchEvent("click");
    await view.getByLabel("고를 첫 줄").fill("1");
    await view.getByLabel("고를 끝 줄").fill("1");
    await view.getByRole("button", { name: "이 줄 보기" }).click();
    await file.getByRole("button", { name: "AI에게 피드백" }).click();
    await page.getByLabel("AI에게 보낼 의견", { exact: true }).fill("in-flight note");
    await page.getByRole("button", { name: "초안에 담기" }).click();
    assert.equal(starts.length, 1, "duplicate clicks must not create another request");
    hold.resolve();
    await page.getByTestId("sent-comments").waitFor();
    assert.equal(starts.length, 1);
    assert.equal(starts[0].params.input[0].text, preview);
    assert.deepEqual(JSON.parse(preview).quotedContext.map(item => item.feedback), ["mode note", "키보드\n지시"]);
    await page.waitForFunction(() => document.querySelectorAll('[data-testid="file-attachment-card"]').length === 1);
    assert.deepEqual(await notes(), ["in-flight note"]);
    assert.equal(await composer.inputValue(), "");
    assert.equal(git(repoA, "diff", "--cached"), index);

    // 고른 자리의 코드가 바뀐 카드는 막히고, 동의해야 고를 때의 코드로 보낸다. 코드가 그대로이면 묻지 않는다.
    const sendAfter = async (change, asks) => {
      const before = starts.length;
      change();
      await composer.fill("stale check");
      await page.getByTestId("composer-send").click();
      if (asks) {
        const card = cards.first();
        const reason = card.getByRole("alert");
        await reason.filter({ hasText: "고른 뒤에 이 자리의 코드가 바뀌었습니다." }).waitFor();
        assert.doesNotMatch(await reason.innerText(), /[0-9a-f]{12}/, "the reason does not show IDs");
        assert.equal(starts.length, before, "a stale card must not send");
        await card.getByLabel("고를 때의 코드로 보내기").check();
        await page.getByTestId("composer-send").click();
      }
      await page.waitForFunction(() => document.querySelectorAll('[data-testid="file-attachment-card"]').length === 0);
      assert.equal(starts.length, before + 1);
      return JSON.parse(starts.at(-1).params.input[0].text).quotedContext;
    };
    // 스테이지하고 다른 파일을 커밋한다. 고른 줄의 코드는 그대로이다.
    const worktreeBytes = await readFile(join(repoA, "review.txt"), "utf8");
    const indexed = await sendAfter(() => {
      git(repoA, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "-q", "--allow-empty", "--only", "-m", "another commit");
      git(repoA, "add", "--", "review.txt");
    }, false);
    assert.equal(await readFile(join(repoA, "review.txt"), "utf8"), worktreeBytes);
    assert.equal(git(repoA, "diff"), "");
    assert.deepEqual(indexed.map(({ filePath, selected, useOriginal }) => [filePath, selected, useOriginal]), [["review.txt", "one\n", false]]);
    // 이름을 바꾸면 이전 경로의 선택은 stale 이다.
    await compare(page, "head_index");
    await file.locator('[data-testid="snapshot-diff"][data-source="head_index"]').waitFor();
    await openDiffTools(page, file);
    await view.getByLabel("고를 쪽").selectOption("new");
    await view.getByLabel("고를 첫 줄").fill("2");
    await view.getByLabel("고를 끝 줄").fill("2");
    await view.getByRole("button", { name: "이 줄 보기" }).click();
    await file.getByRole("button", { name: "AI에게 피드백" }).click();
    await page.getByLabel("AI에게 보낼 의견", { exact: true }).fill("rename note");
    await page.getByRole("button", { name: "초안에 담기" }).click();
    const renamed = await sendAfter(() => git(repoA, "mv", "review.txt", "renamed.txt"), true);
    assert.deepEqual(renamed.map(({ filePath, selected, useOriginal }) => [filePath, selected, useOriginal]), [["review.txt", "candidate\n", true]]);

    // 카드를 담고 보내는 동안 GitHub 쓰기 요청이나 gh 실행이 없다.
    const ghCalls = (await readFile(ghLog, "utf8").catch(() => "")).split("\n").filter(Boolean);
    assert.deepEqual(ghCalls.filter(args => /^(pr|issue|release|repo|gist|label) (create|comment|review|edit|merge|close|delete)|^api .*(-X|--method) ?(POST|PATCH|PUT|DELETE)|mutation/i.test(args)), []);
    assert.deepEqual(methods.filter(method => /github|pull|issue|comment|review|publish|push|git\/(execute|commit)/i.test(method)), []);
    console.log("PASS no question after staging and a commit, a question after a rename; no GitHub write", JSON.stringify({ gh: ghCalls, methods: [...new Set(methods)] }));
    console.log("PASS Electron keyboard-only feedback, composing Enter/Escape, split/unified and zoom rows, thread/worktree drafts, single send with in-flight note");
  } finally {
    const child = app.process();
    await app.close();
    assert.ok(child.exitCode !== null || child.signalCode !== null, "fixture must quit Electron");
    await gateway.close();
  }
} finally { await rm(root, { recursive: true, force: true, maxRetries: 5 }); }
