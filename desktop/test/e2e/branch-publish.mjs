// 게시 화면을 실제 Electron 에서 확인한다. 원격 쓰기는 가짜 IPC 응답으로 막는다.
import { closeApp } from "./fixtures/closeApp.mjs";
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { _electron as electron } from "playwright-core";

import { exitAsk } from "./fixtures/exitAsk.mjs";
import { refreshReview } from "./fixtures/reviewMenu.mjs";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "../..");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);
const listReply = (await readFile(fake.APPROVAL_THREAD_LIST_RECORDING,"utf8")).trim().split("\n").map(line => JSON.parse(JSON.parse(line).text)).at(-1);
const threadId = listReply.result.data[0].id;
let reviewedHead = "a".repeat(40);
let archives = 0;
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  kernel: { kernel: "fixture-repo", queries: {}, onRequest(method, params) {
    if (method !== "akra/kernel/query") return;
    if (params.query?.type === "feature_bindings") {
      return { result: { type: "feature_bindings", repository: "sample/widgets", pr_review: "observe" } };
    }
    if (params.query?.type !== "pr_review_result") return;
    if (params.query.number === 8 || params.query.number === 13) {
      return { result: { type: "pr_review_result", number: params.query.number, review: null } };
    }
    assert.equal(params.query.number, 12);
    return { result: { type: "pr_review_result", number: 12, review: {
      head: reviewedHead,
      result: { status: "reviewed", backend: "fixture-review", result: {
        summary: "One issue in the fixture.",
        findings: [{ path: "src/example.rs", line: 23, severity: "medium", body: "<b>Keep this finding as text.</b>" },
          ...["unheard-of", "low", "critical", "high"].map((severity) => ({ path: "src/order.rs", line: 1, severity, body: "Order." }))],
      } },
    } } };
  } },
  // 첫 번째 보관은 실패한다.
  appServer(method) { if (method === "thread/archive") return ++archives === 1 ? { error: { code: -32000, message: "fixture archive failed" } } : { result: {} }; },
});
const userData = await mkdtemp(join(tmpdir(), "akra-publish-ui-"));
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
const app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir], env });
try {
  await app.evaluate(({ ipcMain }, root) => {
    let pushed = false;
    let created = false;
    let pushAttempts = 0;
    let checks = null;
    let conflict = false;
    let behind = false;
    let withoutChecks = false;
    let offline = false;
    let edited = false;
    let heldStatus = null;
    let finishSummary;
    let holdSummary = false;
    let offlineReads = 0;
    let prNumber = 12;
    let prState = "OPEN";
    let head = "a".repeat(40);
    let failRead = false;
    let holdRead = false;
    let finishRead;
    const prUrl = () => "https://github.com/sample/widgets/pull/" + prNumber;
    const check = { id: 3, name: "Desktop screen tests", url: "https://github.com/sample/widgets/actions/runs/1/job/3" };
    globalThis.handoffFixture = {
      failChecks() { checks = "FAILURE"; },
      failNextRead() { failRead = true; },
      holdNextRead() { holdRead = true; },
      ready() { return !!finishRead; },
      finish() { finishRead(); finishRead = undefined; },
      replacePr() { prNumber = 13; head = "c".repeat(40); },
      setConflict(value, onlyRemote = false) { conflict = value; behind = onlyRemote; },
      setEdited(value) { edited = value; },
      holdStatus() { heldStatus = []; },
      heldStatus() { return heldStatus.length; },
      /** 마지막에 시작한 것이 먼저 끝난다. 그 목록을 그린 뒤에 나머지가 끝난다. */
      finishStatus() { const held = heldStatus; heldStatus = null; held.pop()(); setTimeout(() => { for (const finish of held) finish(); }, 1_500); },
      holdNextSummary() { holdSummary = true; },
      summaryHeld() { return !!finishSummary; },
      finishSummary() { finishSummary(); finishSummary = undefined; },
      setOffline(value) { offline = value; return offlineReads; },
      setChecks(value, none = false) { checks = value; withoutChecks = none; },
      markMerged() { prState = "MERGED"; checks = "SUCCESS"; },
      returns: [],
      root,
    };
    for (const channel of ["akra:git-operator", "akra:git-status", "akra:git-branch-summary", "akra:git-push", "akra:git-create-pull-request",
      "akra:github-failed-checks", "akra:github-check-excerpt", "akra:github-review-comments"]) ipcMain.removeHandler(channel);
    const assertTarget = (url, oid) => {
      if (url !== prUrl() || oid !== head) throw new Error("Unexpected handoff target");
    };
    ipcMain.handle("akra:github-failed-checks", (_event, url, oid) => {
      assertTarget(url, oid);
      return { items: [check, { ...check, id: check.id + 1, name: "Stopped job", cancelled: true }], truncated: false };
    });
    ipcMain.handle("akra:github-check-excerpt", (_event, url, oid, id) => {
      assertTarget(url, oid);
      if (id !== check.id) throw new Error("Unexpected requested job");
      if (failRead) {
        failRead = false;
        throw new Error("fixture log unavailable");
      }
      if (holdRead) {
        holdRead = false;
        return new Promise(resolve => { finishRead = () => resolve({ ...check, text: "Stale result must be discarded" }); });
      }
      return { ...check, text: "Expected widget; got null" };
    });
    ipcMain.handle("akra:github-review-comments", (_event, url, oid) => {
      assertTarget(url, oid);
      return { items: [
        { url: url + "#discussion_r1", author: "first-reviewer", location: "src/app.ts:8", text: "Leave this one out" },
        { url: url + "#discussion_r2", author: "selected-reviewer", location: "src/app.ts:9", text: "Explain the retry" },
        { url: url + "#issuecomment-3", author: "deep-reviewer", location: null, text: "### Deep review\n\n<sub>Badge</sub> `<sub>code</sub>`\n\n<div>Block <b>point</b></div>\n\n" + "- **P2** a long point of the review\n".repeat(60) },
      ], truncated: false, resolved: 2 };
    });
    ipcMain.handle("akra:git-status", () => {
      const status = fileStatus();
      return heldStatus ? new Promise((done) => heldStatus.push(() => done(status))) : status;
    });
    const returned = () => globalThis.handoffFixture.returns.length > 0;
    const fileStatus = () => ({ ok: true, branch: returned() ? "main" : "feat/example", files: edited ? [{ path: "from-editor.txt", originalPath: null, status: " M", untracked: false, directory: false, added: 1, removed: 0 }] : [], truncated: false });
    ipcMain.handle("akra:git-branch-summary", () => {
      const summary = branchSummary();
      if (!holdSummary) return summary;
      holdSummary = false;
      return new Promise((done) => { finishSummary = () => done(summary); });
    });
    const branchSummary = () => returned() ? { ok: true, branch: "main", remoteBranch: "origin/main", landing: true, headOid: "e".repeat(40), hasUnpushedCommits: false,
      repository: "sample/widgets", base: "origin/main", truncated: false, commits: [], pullRequest: null, pullRequestError: null } : ({
      ...(offline ? { read: ++offlineReads } : {}), ok: true, branch: "feat/example", remoteBranch: pushed ? "origin/feat/example" : null,
      headOid: behind ? "d".repeat(40) : head, hasUnpushedCommits: !pushed, ...(behind ? { remoteAhead: { kind: "commits", tip: head, count: 2, dropped: 0 } } : {}),
      repository: "sample/widgets", base: "origin/main", truncated: true, ...(created && prState === "MERGED" ? { returnTo: { name: "main", root: globalThis.handoffFixture.root } } : {}), pullRequestError: offline ? offline === true ? "fixture network down" : offline : null,
      commits: [{ sha: "abc1234", shortSha: "abc1234", subject: "Add example", author: "Tester", committedAt: 0, pushed }],
      newPullRequestBody: "## 까닭\n\n## 확인",
      pullRequest: created ? { number: prNumber, title: "feat(example): 명령과 출력의 긴 줄을 자르지 않고, 긴 글을 모두 편다", url: prUrl(), state: prState, isDraft: prState === "OPEN", baseBranch: "main", headOid: head, checks, conflict, withoutChecks }
        : { number: 8, title: "Previous PR", url: "https://github.com/sample/widgets/pull/8", state: "MERGED", isDraft: false, baseBranch: "main", headOid: "b".repeat(40), checks: "SUCCESS" },
    });
    const policy = { reviewed: false, rules: [], disabled_automatic: [] };
    globalThis.__protection = policy;
    ipcMain.handle("akra:git-operator", (_event, _cwd, action, name) => {
      if (action === "review") policy.reviewed = true;
      else if (action === "add") policy.rules.push(name);
      else if (action === "force-push") throw new Error("destination " + name + " is automatically protected");
      else if (action !== "list") throw new Error("unexpected operator action " + action);
      return action === "list" ? JSON.stringify({ remote: "origin", url: "https://github.com/sample/widgets", automatic: ["main", "prerelease"], policy }) : "보호 설정을 저장했습니다.";
    });
    // 첫 번째 가져오기는 실패한다. 돌아간 뒤에는 폴더가 main 이다.
    let fetches = 0;
    for (const channel of ["akra:git-fetch", "akra:git-return-to-base"]) ipcMain.removeHandler(channel);
    ipcMain.handle("akra:git-fetch", () => ++fetches === 1 ? { ok: false, message: "fixture network down" } : { ok: true });
    ipcMain.handle("akra:git-return-to-base", (_event, _cwd, target) => { globalThis.handoffFixture.returns.push(target); return { ok: true, updated: true }; });
    ipcMain.handle("akra:git-push", async () => {
      if (++pushAttempts === 1) {
        await new Promise((release) => { globalThis.__releasePush = release; });
        return { ok: false, message: globalThis.__pushDenied };
      }
      pushed = true;
      return { ok: true, url: null };
    });
    let createAttempts = 0;
    globalThis.setCreatedElsewhere = (value) => { created = value; };
    ipcMain.on("akra:report-unsaved", (_event, texts) => { globalThis.unsavedTexts = texts; });
    ipcMain.handle("akra:git-create-pull-request", (_event, _cwd, draft) => {
      if (draft.body !== "written before looking elsewhere") throw new Error("the body differs from the form");
      if (draft.title !== "Add example" || draft.base !== "main" || draft.draft !== true) throw new Error("Unexpected PR draft");
      if (++createAttempts === 1) return { ok: false, message: "GraphQL: fixture says no\n(createPullRequest)" };
      created = true;
      return { ok: true, url: null };
    });
  }, resolve(desktopDir));
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("review-toggle").click();
  await page.getByTestId("branch-push").waitFor();
  const merged = page.getByTestId("merged-thread-offer");
  assert.equal(await merged.count(),0,"a merged PR at another head must not prompt");
  const delivery = page.getByTestId("delivery-progress");
  await delivery.getByRole("button", { name: "push 버튼으로 이동", exact: true }).click();
  assert.equal(await page.getByTestId("branch-push").evaluate(button => document.activeElement === button), true);
  assert.equal(await page.getByTestId("branch-pr-new").count(), 0);
  const protectedPush = page.getByTestId("protected-push");
  await protectedPush.getByText("강제 push 와 보호 브랜치", { exact: true }).click();
  await protectedPush.locator('[data-testid="protected-branch"][data-kind="automatic"]').filter({ hasText: "prerelease" }).waitFor();
  const force = protectedPush.getByRole("button", { name: "강제 push…" });
  assert.equal(await force.isDisabled(), true, "an unreviewed list must not allow a force push");
  await protectedPush.getByRole("button", { name: "이 목록으로 검토 완료" }).click();
  await protectedPush.getByRole("status").filter({ hasText: "보호 목록을 저장했습니다." }).waitFor();
  await protectedPush.getByLabel("보호할 브랜치나 패턴").fill("release/*");
  await protectedPush.getByRole("button", { name: "보호 추가" }).click();
  await protectedPush.locator('[data-testid="protected-branch"][data-kind="added"]').filter({ hasText: "release/*" }).waitFor();
  const destination = protectedPush.getByLabel("강제로 push 할 origin 의 브랜치");
  assert.equal(await destination.inputValue(), "feat/example");
  await destination.fill("main");
  await force.click();
  await protectedPush.getByRole("alert").filter({ hasText: "main 은(는) 보호 브랜치입니다." }).waitFor();
  // 다른 곳에서 목적지를 바꾸면 목록은 다시 검토하지 않은 상태가 된다. 다시 펼치면 검토할 수 있다.
  await app.evaluate(() => { globalThis.__protection.reviewed = false; });
  const heading = protectedPush.getByText("강제 push 와 보호 브랜치", { exact: true });
  await heading.click();
  await heading.click();
  await protectedPush.getByRole("button", { name: "이 목록으로 검토 완료" }).waitFor();
  assert.equal(await force.isDisabled(), true, "a list changed elsewhere must be reviewed again");
  console.log("PASS opening the section lists the protected branches, a refusal says what to do, and reopening reads the list again");
  // push 는 hook 때문에 몇 분 걸릴 수 있다. 패널을 닫았다 열어도 하는 중이라고 말하고 다시 누를 수 없다.
  await page.getByTestId("branch-push").click();
  const pushing = page.getByTestId("branch-push").filter({ hasText: "push 하는 중…" });
  await pushing.waitFor();
  await page.getByTestId("review-toggle").click();
  await pushing.waitFor({ state: "detached" });
  await page.getByTestId("review-toggle").click();
  await pushing.waitFor();
  assert.equal(await pushing.isDisabled(), true, "a running push cannot be started again");
  // hook 의 기록은 길다. 알림은 짧게 말하고, 까닭은 단추 아래에 남아서 고르거나 스레드에 넘길 수 있다.
  const denied = [...Array.from({ length: 40 }, (_, i) => `ok ${i}`), "lint: cart.ts:1 is wrong"].join("\n");
  await page.getByTestId("review-toggle").click();
  await pushing.waitFor({ state: "detached" });
  await app.evaluate((_, text) => { globalThis.__pushDenied = text; globalThis.__releasePush(); }, denied);
  await page.getByText("push 실패 · 까닭은 변경 패널에 있습니다", { exact: true }).waitFor();
  await page.getByTestId("review-toggle").click();
  const why = page.getByTestId("git-failure");
  await why.waitFor();
  assert.equal(await why.locator("pre").textContent(), denied);
  assert.ok(await why.locator("pre").evaluate((box) => box.scrollTop > 0 && box.scrollHeight - box.scrollTop - box.clientHeight < 2), "the end of the record, where the reason is, shows first");
  await why.getByRole("button", { name: "오류 고치기를 초안에 넣기" }).click();
  const asked = page.getByTestId("composer-input");
  assert.match(await asked.inputValue(), /에서 push 에 실패했습니다\. [\s\S]*```\nok 0\n[\s\S]*lint: cart\.ts:1 is wrong\n```/);
  await asked.fill("");
  console.log("PASS the reason of a failed push stays in the panel and goes to the draft");
  assert.equal(await page.getByTestId("branch-push").innerText(), "push");
  await delivery.getByRole("button", { name: "push 버튼으로 이동", exact: true }).waitFor();
  await page.getByTestId("branch-push").click();
  await page.getByTestId("branch-pr-new").waitFor();
  assert.equal(await why.count(), 0, "the reason goes away when the push works");
  await delivery.getByRole("button", { name: "PR 만들기 버튼으로 이동", exact: true }).click();
  assert.equal(await page.getByTestId("branch-pr-new").evaluate(button => document.activeElement === button), true);
  assert.equal(await page.getByTestId("branch-push").count(), 0);
  await page.getByTestId("branch-pr-new").click();
  const form = page.getByTestId("branch-pr-form");
  await form.waitFor();
  const unsaved = () => app.evaluate(() => globalThis.unsavedTexts ?? []);
  assert.deepEqual(await unsaved(), [], "a form that nobody changed is not lost text");
  assert.equal(await form.getByLabel("제목", { exact: true }).inputValue(), "Add example");
  assert.equal(await form.getByLabel("대상 브랜치").inputValue(), "main");
  await form.getByLabel("초안으로 만들기").check();
  const [box, label] = await form.locator(".publish-check, .publish-check > input").evaluateAll((parts) => parts.map((part) => part.getBoundingClientRect().left)).then(([outer, inner]) => [inner, outer]);
  assert.equal(box, label, "a checkbox starts at the left edge of its form");
  assert.equal(await form.getByLabel("본문").inputValue(), "## 까닭\n\n## 확인", "the form starts with the template of the repository");
  // 실제 저장소의 양식은 17~43줄이다. 칸이 글만큼 커지고, 아주 길면 창의 절반에서 멈춘다.
  const bodyBox = async (lines) => {
    await form.getByLabel("본문").fill(Array.from({ length: lines }, (_, i) => `- [ ] item ${i}`).join("\n"));
    return form.getByLabel("본문").evaluate((box) => ({ hidden: box.scrollHeight - box.clientHeight, height: box.offsetHeight / innerHeight }));
  };
  assert.ok((await bodyBox(17)).hidden <= 1, "the body shows all lines of a template");
  const longBody = await bodyBox(80);
  assert.ok(longBody.hidden > 0 && longBody.height <= 0.51, `a long body leaves room for the buttons: ${JSON.stringify(longBody)}`);
  await form.getByLabel("본문").fill("written before looking elsewhere");
  await page.getByTestId("review-toggle").click();
  await form.waitFor({ state: "detached" });
  await page.getByTestId("review-toggle").click();
  await form.waitFor();
  assert.equal(await form.getByLabel("본문").inputValue(), "written before looking elsewhere", "the text of the PR stays when the panel closes");
  assert.equal(await form.getByLabel("초안으로 만들기").isChecked(), true);
  // 패널을 닫아도 남는 글도 앱을 끄면 사라진다. 그래서 닫혀 있어도 묻는다.
  await page.getByTestId("review-toggle").click();
  await form.waitFor({ state: "detached" });
  assert.match(await exitAsk(app, "close"), /쓰던 PR 글/);
  // 그 사이에 다른 곳에서 PR 을 만들었다. 쓴 글은 보이고 만들기만 막는다.
  const submit = form.getByRole("button", { name: "PR 만들기", exact: true });
  const elsewhere = async (value) => {
    await app.evaluate((_electron, created) => globalThis.setCreatedElsewhere(created), value);
    await page.getByTestId("review-view-menu").click();
    await page.getByTestId("review-refresh").click();
  };
  await page.getByTestId("review-toggle").click();
  await form.waitFor();
  await elsewhere(true);
  await form.getByText("지금은 이 브랜치로 PR 을 만들 수 없습니다.").waitFor();
  assert.equal(await submit.isDisabled(), true);
  assert.equal(await form.getByLabel("본문").inputValue(), "written before looking elsewhere");
  await elsewhere(false);
  await form.getByText("지금은 이 브랜치로 PR 을 만들 수 없습니다.").waitFor({ state: "detached" });
  if (process.env.AKRA_QA_SCREENSHOT) {
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].showInactive());
    await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT, animations: "disabled" });
  }
  await form.getByRole("button", { name: "PR 만들기", exact: true }).click();
  // 실패하면 까닭이 양식 안에 남고, 쓴 글도 그대로이다.
  await form.getByTestId("git-failure").getByText("GraphQL: fixture says no").waitFor();
  assert.equal(await page.getByTestId("git-failure").count(), 1);
  assert.equal(await form.getByLabel("본문").inputValue(), "written before looking elsewhere");
  await form.getByRole("button", { name: "PR 만들기", exact: true }).click();
  await page.getByTestId("branch-pr").waitFor();
  assert.equal(await page.getByTestId("git-failure").count(), 0);
  assert.ok(await page.getByTestId("branch-pr").getByText("긴 글을 모두 편다").evaluate((title) => title.scrollWidth <= title.clientWidth), "the title of the PR shows to its end");
  await delivery.getByText("다음: CI", { exact: true }).waitFor();
  assert.equal(await page.getByTestId("branch-pr-new").count(), 0);
  assert.equal(await page.getByTestId("branch-pr-form").count(), 0);
  assert.deepEqual(await unsaved(), [], "the text is sent");
  const review = page.getByTestId("pr-review-result");
  await review.getByText("One issue in the fixture.").waitFor();
  await review.getByText("src/example.rs:23").waitFor();
  await review.getByText("보통", { exact: true }).waitFor();
  assert.deepEqual(await review.locator("li strong").allInnerTexts(), ["심각", "높음", "보통", "낮음", "unheard-of"], "the most severe finding comes first");
  await review.getByText("결과는 이 컴퓨터에만 저장 · 검토한 곳: fixture-review").waitFor();
  await review.getByText("<b>Keep this finding as text.</b>").waitFor();
  assert.equal(await review.locator("b").count(), 0);
  reviewedHead = "d".repeat(40);
  await review.getByRole("button", { name: "검토 새로 고침" }).click();
  await review.getByText("이전 커밋 ddddddd 의 검토입니다.").waitFor();
  assert.ok(!gateway.receivedMethods.includes("akra/kernel/command"));
  console.log("PASS stored PR review shows summary, severity, and plain-text findings");
  console.log("PASS push refreshes the panel, PR form sends the draft, and the created PR replaces the form");

  const input = page.getByTestId("composer-input");
  await input.fill("Existing draft text\n");
  await input.evaluate(element => {
    const data = new DataTransfer();
    data.items.add(new File([new Uint8Array(64)], "evidence.png", { type: "image/png" }));
    element.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
  });
  const image = page.getByTestId("attachments").locator("img");
  await image.waitFor();
  const handoff = page.getByTestId("github-handoff");
  const openChecks = handoff.getByRole("button", { name: "실패 기록 넘기기" });
  const selectCheck = handoff.getByRole("button", { name: "Desktop screen tests" });
  await app.evaluate(() => globalThis.handoffFixture.failChecks());
  await refreshReview(page);
  await openChecks.click();
  await handoff.getByRole("listitem").filter({ hasText: "Stopped job 취소됨" }).waitFor();
  await app.evaluate(() => globalThis.handoffFixture.failNextRead());
  await selectCheck.click();
  await handoff.getByRole("alert").filter({ hasText: "실패 로그를 읽지 못했습니다." }).waitFor();
  assert.equal(await input.inputValue(), "Existing draft text\n");
  // 좁은 창에서는 변경 패널이 대화를 덮는다. 초안에 붙이면 나란히 놓여서 입력창이 보이고 포커스를 받는다.
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setSize(1000, 800));
  await input.waitFor({ state: "hidden" });
  await selectCheck.click();
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]').value.includes("Expected widget; got null"));
  await page.waitForFunction(() => document.activeElement?.dataset.testid === "composer-input");
  await openChecks.waitFor();
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setSize(1200, 800));
  assert.match(await input.inputValue(), /^Existing draft text\n\n> CI 실패 · Desktop screen tests\n> https:\/\/github\.com/);
  await handoff.getByRole("button", { name: "PR 리뷰 댓글 넘기기" }).click();
  const selectedReview = handoff.getByRole("listitem").filter({ hasText: "selected-reviewer" });
  await handoff.getByText("해결한 의견 2개는 뺐습니다.").waitFor();
  const long = handoff.getByRole("listitem").filter({ hasText: "deep-reviewer" });
  await long.getByRole("heading", { name: "Deep review" }).waitFor();
  await long.getByText("Badge <sub>code</sub>", { exact: true }).waitFor();
  await long.getByText("Block point", { exact: true }).waitFor();
  assert.ok(await long.evaluate(item => item.getBoundingClientRect().height < innerHeight), "a long review leaves the others on the screen");
  if (process.env.SHOT) for (let shot = 0; shot < 3; shot += 1) {
    await page.waitForTimeout(150);
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    writeFileSync(process.env.SHOT, Buffer.from(png, "base64"));
  }
  // 코드에 남긴 의견은 한 번에 넣는다. PR 대화의 글은 남아서 목록이 열려 있다.
  const beforeReviews = await input.inputValue();
  await handoff.getByRole("button", { name: "코드에 남긴 의견 2개 모두 추가" }).click();
  await page.waitForFunction(() => /> Leave this one out\n\n> PR 리뷰 · selected-reviewer[^]*> Explain the retry\n\n$/.test(document.querySelector('[data-testid="composer-input"]').value));
  assert.equal(await selectedReview.getByRole("button", { name: "초안에 추가함" }).isDisabled(), true);
  assert.equal(await long.getByRole("button", { name: "이 댓글을 초안에 추가" }).isEnabled(), true);
  await input.fill(beforeReviews);
  for (let i = 0; i < 2; i += 1) await handoff.getByRole("button", { name: "PR 리뷰 댓글 넘기기" }).click();
  await selectedReview.getByRole("button", { name: "이 댓글을 초안에 추가" }).click();
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]').value.includes("Explain the retry"));
  const draft = await input.inputValue();
  assert.match(draft, /#discussion_r2/);
  assert.match(draft, /Expected widget; got null/);
  assert.doesNotMatch(draft, /Leave this one out/);
  assert.equal(await image.count(), 1);

  const startHeldRead = async () => {
    await app.evaluate(() => globalThis.handoffFixture.holdNextRead());
    await openChecks.click();
    await selectCheck.click();
    await handoff.getByRole("status").filter({ hasText: "실패 로그를 읽는 중" }).waitFor();
    assert.equal(await app.evaluate(() => globalThis.handoffFixture.ready()), true);
  };
  await startHeldRead();
  await app.evaluate(() => globalThis.handoffFixture.replacePr());
  await refreshReview(page);
  await page.getByTestId("branch-pr").getByText("PR #13", { exact: true }).waitFor();
  await app.evaluate(() => globalThis.handoffFixture.finish());
  await startHeldRead();
  assert.equal(await input.inputValue(), draft);
  assert.equal(await image.count(), 1);
  await page.getByTestId("new-folder-thread").click();
  await handoff.waitFor({ state: "detached" });
  await page.getByTestId("thread-entry").first().click();
  await input.waitFor();
  await app.evaluate(() => globalThis.handoffFixture.finish());
  await page.evaluate(() => new Promise(resolveFrame => requestAnimationFrame(() => requestAnimationFrame(resolveFrame))));
  assert.equal(await input.inputValue(), draft);
  assert.ok(!gateway.receivedMethods.some(method => method === "turn/start" || method === "turn/steer"));
  console.log("PASS GitHub handoff quotes only the selected source, preserves the draft and attachment, and discards old PR and thread replies");
  const currentThread = page.getByTestId("thread-entry").first();
  gateway.sendAppServerNotification("thread/status/changed",{threadId,status:{type:"idle"}});
  await currentThread.click({button:"right"});
  await page.getByTestId("thread-menu-unread").click();
  await currentThread.getByRole("img",{name:"읽지 않음",exact:true}).waitFor();
  await currentThread.click();
  await currentThread.getByRole("img",{name:"읽지 않음",exact:true}).waitFor({state:"detached"});
  if (!(await page.getByTestId("working-tree").isVisible())) await page.getByTestId("review-toggle").click();
  // CI 는 앱 밖에서 끝난다. 기다리는 동안 저절로 다시 읽는다. 시험은 1분을 짧게 줄인다.
  const pr = page.getByTestId("branch-pr"), setChecks = (...state) => app.evaluate((_electron, values) => globalThis.handoffFixture.setChecks(...values), state);
  await page.evaluate(() => { const real = window.setInterval.bind(window); window.setInterval = (run, wait, ...rest) => real(run, wait === 60_000 ? 100 : wait, ...rest);
    const timeout = window.setTimeout.bind(window); window.setTimeout = (run, wait, ...rest) => timeout(run, wait > 10_000 && wait <= 15_000 ? 100 : wait, ...rest); });
  await setChecks("PENDING");
  await refreshReview(page);
  await pr.getByText("CI 진행 중").waitFor();
  // 네트워크가 끊기면 PR 은 마지막으로 읽은 것이다. 그렇다고 말하고, 저절로 읽는 일은 계속한다.
  await app.evaluate(() => globalThis.handoffFixture.setOffline(true));
  for (let i = 0, reads = 0; reads < 3; i += 1) {
    assert.ok(i < 100, "the panel stopped reading the PR again");
    await page.waitForTimeout(100);
    reads = await app.evaluate(() => globalThis.handoffFixture.setOffline(true));
  }
  await page.getByTestId("branch-pr-old").filter({ hasText: "마지막으로 읽은 상태입니다. fixture network down" }).waitFor();
  assert.equal(await page.getByTestId("gh-login").count(), 0, "a login does not help when the network is down");
  // 로그인이 끝났으면 터미널을 열어 준다. 시험은 셸을 열지 않는다.
  await app.evaluate(({ ipcMain }) => {
    globalThis.typed = "";
    ipcMain.removeHandler("akra:terminal-open");
    ipcMain.handle("akra:terminal-open", (_event, { cwd }) => ({ ok: true, id: 1, cwd: cwd ?? "/home/fixture", shell: "fixture" }));
    for (const channel of ["akra:terminal-write", "akra:terminal-resize", "akra:terminal-close"]) ipcMain.removeAllListeners(channel);
    ipcMain.on("akra:terminal-write", (_event, _id, text) => { globalThis.typed += text; });
    globalThis.handoffFixture.setOffline("GitHub 로그인이 필요합니다. 터미널에서 `gh auth login` 을 실행한 뒤 새로 고치세요.");
  });
  await page.getByTestId("gh-login").click();
  for (let i = 0; i < 100 && !(await app.evaluate(() => globalThis.typed)); i += 1) await page.waitForTimeout(100);
  assert.match(await app.evaluate(() => globalThis.typed), /gh auth login\r$/);
  await page.getByTestId("terminal-toggle").click();
  await app.evaluate(() => globalThis.handoffFixture.setOffline(true));
  // 그동안 편집기에서 바꾼 파일은 보인다.
  const editedFile = page.getByTestId("working-tree").getByText("from-editor.txt", { exact: true });
  await app.evaluate(() => globalThis.handoffFixture.setEdited(true));
  await editedFile.waitFor();
  await app.evaluate(() => globalThis.handoffFixture.setEdited(false));
  await editedFile.waitFor({ state: "detached" });
  await app.evaluate(() => globalThis.handoffFixture.setOffline(false));
  await page.getByTestId("branch-pr-old").waitFor({ state: "detached" });
  // 파일을 늦게 읽는 사이에 CI 가 끝나서 저절로 읽는 일이 멈춰도, 읽던 파일 목록은 보인다. 먼저 시작한 읽기가 나중에 끝난다.
  const heldStatus = async (count) => { while (await app.evaluate(() => globalThis.handoffFixture.heldStatus()) < count) await page.waitForTimeout(50); };
  await app.evaluate(() => globalThis.handoffFixture.holdStatus());
  await heldStatus(1);
  const before = await app.evaluate(() => { globalThis.handoffFixture.setEdited(true); return globalThis.handoffFixture.heldStatus(); });
  await heldStatus(before + 1);
  await setChecks("SUCCESS");
  await pr.getByText("CI 통과").waitFor();
  await app.evaluate(() => globalThis.handoffFixture.finishStatus());
  await editedFile.waitFor();
  await page.waitForTimeout(2_500);
  assert.equal(await editedFile.count(), 1, "an older file list must not replace a newer one");
  await app.evaluate(() => globalThis.handoffFixture.setEdited(false));
  await refreshReview(page);
  await editedFile.waitFor({ state: "detached" });
  // 새로 고침이 늦게 끝나도 창으로 돌아온 뒤에 읽은 것을 덮지 않는다.
  await setChecks("FAILURE");
  await app.evaluate(() => globalThis.handoffFixture.holdNextSummary());
  await refreshReview(page);
  while (!(await app.evaluate(() => globalThis.handoffFixture.summaryHeld()))) await page.waitForTimeout(50);
  await setChecks("PENDING");
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await pr.getByText("CI 진행 중").waitFor();
  await setChecks("SUCCESS");
  await pr.getByText("CI 통과").waitFor();
  await app.evaluate(() => globalThis.handoffFixture.finishSummary());
  await page.waitForTimeout(300);
  assert.equal(await pr.getByText("CI 통과").count(), 1, "an older answer must not replace a newer one");
  console.log("PASS the end of the checks shows without a refresh");
  // 검사를 돌리지 않는 저장소에서는 오지 않을 CI 를 기다리게 하지 않는다.
  await setChecks(null, true);
  await refreshReview(page);
  await delivery.locator('[aria-current="step"]').getByText("병합", { exact: true }).waitFor();
  await delivery.getByText("CI", { exact: true }).waitFor({ state: "detached" });
  await setChecks("FAILURE");
  // 충돌한 PR 은 검사를 시작하지 않는다. 실패한 검사보다 충돌이 먼저이다.
  // 다른 PC 에서 올린 커밋이 있으면 그것부터 받는다. 오래된 커밋 위에서 고치면 안 된다.
  await app.evaluate(() => globalThis.handoffFixture.setConflict(true, true));
  await refreshReview(page);
  await delivery.getByRole("button", { name: "원격 커밋부터 받기" }).click();
  await page.locator(":focus").getByText("받기", { exact: true }).waitFor();
  await app.evaluate(() => globalThis.handoffFixture.setConflict(true));
  await refreshReview(page);
  await page.getByTestId("branch-pr").getByText("충돌", { exact: true }).waitFor();
  await delivery.locator('[aria-current="step"]').getByText("충돌", { exact: true }).waitFor();
  assert.match(await page.getByTestId("top-pr").getAttribute("class"), /badge-bad/);
  assert.equal(await openChecks.count(), 0, "the log of an old check does not explain a conflict");
  const kept = await input.inputValue();
  await delivery.getByRole("button", { name: "충돌 고치기를 초안에 넣기" }).click();
  assert.match((await input.inputValue()).slice(kept.trimEnd().length), /feat\/example 브랜치가 PR #\d+ 의 대상 브랜치 main 와 충돌합니다\./);
  await input.fill(kept);
  // GitHub 가 충돌이 풀렸다고 답하면 표시도 사라진다.
  await app.evaluate(() => globalThis.handoffFixture.setConflict(false));
  await refreshReview(page);
  await delivery.locator('[aria-current="step"]').getByText("CI 실패", { exact: true }).waitFor();
  assert.equal(await page.getByTestId("branch-pr").getByText("충돌", { exact: true }).count(), 0);
  console.log("PASS a PR in conflict names the conflict before the checks and offers to fix it");
  await app.evaluate(() => globalThis.handoffFixture.markMerged());
  // GitHub 에서 병합하고 바로 창으로 돌아왔다. 방금 읽었어도 조금 뒤에 다시 읽는다.
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await merged.waitFor();
  await delivery.getByRole("button", { name: "최신 main 브랜치로 돌아가기", exact: true }).waitFor();
  assert.equal(await page.getByTestId("branch-pr-new").count(), 0, "a merged branch without new commits offers no new PR");
  await merged.getByRole("button",{name:"나중에",exact:true}).click();
  await merged.waitFor({state:"detached"});
  await refreshReview(page);
  assert(!gateway.receivedMethods.includes("thread/archive"));
  await merged.waitFor({state:"detached"});
  await page.evaluate(() => {
    const key = Object.keys(localStorage).find(candidate => candidate.startsWith("akra:merged-thread-snooze:"));
    if (!key) throw new Error("Missing saved snooze");
    localStorage.removeItem(key);
    window.dispatchEvent(new StorageEvent("storage",{key}));
  });
  await merged.waitFor();
  await merged.getByText("대화를 보관합니다. 파일과 작업 공간은 보존합니다.",{exact:true}).waitFor();
  if (process.env.SHOT) {
    await page.evaluate(async () => { for (let i = 0; i < 4; i += 1) await new Promise(requestAnimationFrame); });
    await writeFile(process.env.SHOT, Buffer.from(await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64")), "base64"));
  }
  // 폴더를 되돌리지 못하면 보관하지 않는다. 체크를 끄면 보관만 한다.
  const finish = merged.getByRole("button",{name:"완료로 정리",exact:true});
  assert.equal(await merged.getByLabel("폴더를 최신 main 브랜치로 되돌리기").isChecked(), true);
  await finish.click();
  await merged.getByRole("alert").getByText("fixture network down").waitFor();
  assert(!gateway.receivedMethods.includes("thread/archive"));
  // 커밋하지 않은 변경이 있으면 되돌리기를 권하지 않는다.
  await app.evaluate(() => globalThis.handoffFixture.setEdited(true));
  await refreshReview(page);
  await merged.getByLabel("폴더를 최신 main 브랜치로 되돌리기").waitFor({ state: "detached" });
  await app.evaluate(() => globalThis.handoffFixture.setEdited(false));
  await refreshReview(page);
  await merged.getByLabel("폴더를 최신 main 브랜치로 되돌리기").waitFor();
  await finish.click();
  // 폴더는 되돌렸다. 보관만 다시 한다.
  await merged.getByRole("alert").getByText("fixture archive failed").waitFor();
  await delivery.waitFor({ state: "detached" });
  await finish.click();
  await page.getByTestId("home").waitFor();
  await page.getByText(/^대화를 보관했습니다\. 폴더를 최신 main 브랜치로 되돌렸습니다\. 남은 .+ 브랜치는 그래프의 "브랜치 정리"에서 지울 수 있습니다\.$/).waitFor();
  // 대화의 폴더는 이 PC 에 없다. 새 스레드는 저장소의 맨 위 폴더에서 시작한다.
  await page.locator(".home-pickers .picker-path").getByText(resolve(desktopDir), { exact: true }).waitFor();
  assert.equal(gateway.receivedMethods.filter(method => method === "thread/archive").length,2);
  assert.deepEqual(await app.evaluate(() => globalThis.handoffFixture.returns), [{ from: "feat/example", headOid: "c".repeat(40), base: "main" }]);
  console.log("PASS unread reopens as read and only explicit current-PR cleanup archives the thread");
} finally {
  await closeApp(app);
  await gateway.close();
  await rm(userData, { recursive: true, force: true });
}
