// 화면 시험 (#2426): 빌드한 앱을 가짜 Gateway 에 붙여 이슈 초안 패널을 확인한다. gh, git, 실제 GitHub 쓰기는 없다.
// `akra/issue/*` 는 아래의 가짜가 답한다. 쓰기와 공유본의 두 단계를 오가고, 내용이나 정책이 바뀌면
// 공유본을 다시 보게 하는지 보고, 게시함 / 모름 / 외부 변경 / 보류가 서로 다른 화면으로 보이는지 본다.
// 로컬 글이 localStorage 와 대화 입력창에 가지 않는지도 본다. 턴은 만들지 않는다.
import { clickTool } from "./fixtures/toolMenu.mjs";
import { exerciseReview, reviewKernel } from "./fixtures/draft-review.mjs";
import { answerIssue, issue, LOG_LINE, readiness, SECRET } from "./fixtures/issue-draft-service.mjs";
import { createRequire } from "node:module";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";
import { observeHiddenWindow } from "./fixtures/hiddenWindow.mjs";
import { exerciseReadiness } from "./fixtures/issue-readiness.mjs";

const issueScreenshotPath = process.env.AKRA_QA_ISSUE_DRAFT_SCREENSHOT ?? process.env.AKRA_QA_SCREENSHOT;

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);



const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], { kernel: reviewKernel, issue: answerIssue });
const userData = await mkdtemp(join(tmpdir(), "akra-issue-draft-ui-"));
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

const failures = [];
const check = (name, ok) => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}`);
  if (!ok) failures.push(name);
};

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  await app.evaluate(({ ipcMain }) => {
    for (const channel of ["akra:github-project", "akra:github-repository", "akra:github-summary"]) ipcMain.removeHandler(channel);
    ipcMain.handle("akra:github-summary", () => ({ login: "fixture", myPullRequests: [], reviewRequests: [] }));
    ipcMain.handle("akra:github-project", () => ({
      title: "Sample board",
      url: "https://github.com/users/sample/projects/1",
      items: [{ kind: "issue", title: "Issue 7", url: "https://github.com/sample/widgets/issues/7", repository: "sample/widgets", number: 7, status: "Todo" }],
      closedCount: 0,
      truncated: false,
    }));
    ipcMain.handle("akra:github-repository", (_event, cwd) => (cwd === "/work/example-app" ? "sample/widgets" : null));
  });
  const page = await app.firstWindow();
  const projects = page.getByTestId("github-project-panel");
  /** 스레드를 고르고 프로젝트 패널에서 이슈 7 의 편집기를 연다. 저장한 프로젝트가 없으면 먼저 저장한다. */
  const openEditor = async () => {
    await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
    await page.getByTestId("thread-entry").first().click();
    await clickTool(page, "work-toggle");
    await editFromProjects();
  };
  const editFromProjects = async () => {
    await page.getByTestId("projects-toggle").click();
    const edit = projects.getByTestId("github-project-edit").first();
    await projects.getByTestId("github-project-form").or(edit).first().waitFor({ timeout: 10_000 });
    if ((await edit.count()) === 0) {
      await projects.getByLabel("Project").fill("sample/1");
      await projects.getByRole("button", { name: "저장" }).click();
    }
    await edit.click();
  };
  await openEditor();

  const panel = page.getByTestId("issue-draft-panel");
  const title = panel.getByTestId("issue-draft-title");
  const body = panel.getByTestId("issue-draft-body");
  const next = panel.getByTestId("issue-draft-next");
  const publish = panel.getByTestId("issue-draft-publish");
  const copy = panel.getByTestId("issue-create-copy");
  const notice = panel.getByTestId("issue-draft-notice");
  const status = panel.getByTestId("issue-draft-status");
  const spans = panel.getByTestId("issue-draft-span");
  const until = async (condition) => {
    const deadline = Date.now() + 10_000;
    while (Date.now() < deadline) {
      if (await condition()) return true;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    return false;
  };
  const statusIs = (kind) => until(async () => (await status.count()) > 0 && (await status.getAttribute("data-status")) === kind);
  const noticeSays = (text) => until(async () => (await notice.count()) > 0 && (await notice.innerText()).includes(text));
  const publishes = () => issue.requests.filter((request) => request.method === "akra/issue/publish").length;
  /** 지금 글의 공유본을 연다. 게시 단추가 켜질 때까지 기다린다. */
  const toReview = async () => { await next.click(); await copy.waitFor(); await until(() => publish.isEnabled()); };
  const toWrite = async () => { await panel.getByTestId("issue-draft-back").click(); await title.waitFor(); };
  const selectIn = (field, text) => field.evaluate((element, wanted) => {
    const start = element.value.indexOf(wanted);
    element.focus();
    element.setSelectionRange(start, start + wanted.length);
  }, text);
  const select = (text) => selectIn(body, text);
  const mask = (kind) => panel.getByTestId("issue-create-mask").selectOption(kind);
  const shot = async (name) => {
    if (!issueScreenshotPath) return;
    const evidence = await observeHiddenWindow(app, page);
    for (const _ of [1, 2]) { await page.waitForTimeout(300); await evidence.captureViewport({ path: issueScreenshotPath.replace(/\.png$/, "-" + name + ".png"), stage: name }); }
  };

  await title.waitFor({ timeout: 10_000 });
  check("the editor starts with the remote title", await until(async () => (await title.inputValue()) === "Old title"));
  check("the open request names the issue and the folder", JSON.stringify(issue.requests[0].params) === JSON.stringify({ cwd: "/work/example-app", owner: "sample", repository: "widgets", number: 7 }));

  await body.fill(`## Steps\nrun with ${SECRET}\n${LOG_LINE}\n`);
  check("a missing required section is a validation error", await until(async () => (await panel.getByTestId("issue-draft-errors").count()) > 0 && (await panel.getByTestId("issue-draft-errors").innerText()).includes('"Impact"')));
  await next.click();
  check("an invalid draft stays on the first step and goes to the text", (await copy.count()) === 0 && await body.evaluate((element) => element === document.activeElement));
  await shot("write");

  await select(SECRET);
  await mask("secret");
  await select(LOG_LINE);
  await mask("log");
  await body.fill(`## Steps\nrun with ${SECRET}\n${LOG_LINE}\n\n## Impact\nlogin\n`);
  check("text added after the spans keeps both spans", await until(async () => (await spans.count()) === 2));
  await toReview();
  check("the shared copy removes the secret and masks the log", (await copy.innerText()).includes("[removed]") && (await copy.innerText()).includes("[[masked:2]]"));
  check("the shared copy hides both values", !(await copy.innerText()).includes(SECRET) && !(await copy.innerText()).includes(LOG_LINE));
  await toWrite();

  await exerciseReview({ panel, issue, body, check, until, toReview, toWrite });

  issue.confirmLogs = true;
  await title.fill("Policy changed");
  const decision = panel.getByTestId("issue-draft-span-decision");
  check("a changed policy exposes a decision for the existing log span", await until(async () => (await decision.count()) === 1));
  await next.click();
  check("an open decision keeps the first step and goes to the decision", (await copy.count()) === 0 && await decision.evaluate((element) => element === document.activeElement));
  await decision.selectOption("restorable_mask");
  await toReview();
  await toWrite();
  check("the explicit decision stays editable after the preview is ready", (await decision.count()) === 1);
  check("choosing the changed policy preserves both sensitive spans", (await spans.count()) === 2);

  await toReview();
  await shot("review");
  await panel.getByTestId("issue-create-auto").locator("summary").click();
  await exerciseReadiness({
    page, panel, fixture: readiness, requests: issue.requests, previewMethod: "akra/issue/preview",
    publish, errorId: "issue-draft-action-error", until, check,
  });

  await toWrite();
  check("the publish button is only next to the shared copy", (await publish.count()) === 0);
  await title.fill("New title");

  // 고친 글이 있으면 어느 길로 떠나도 먼저 묻는다. 취소하면 글과 가림이 남는다.
  const discard = page.getByTestId("confirm");
  const rightPanel = page.getByTestId("right-panel");
  const asksAndKeeps = async (leave) => {
    await leave();
    const asked = await until(async () => (await discard.count()) === 1) && (await discard.innerText()).includes("저장되지 않습니다");
    await discard.getByRole("button", { name: "취소", exact: true }).click();
    return asked && await until(async () => (await discard.count()) === 0) && (await title.inputValue()) === "New title"
      && (await body.inputValue()).includes(SECRET) && (await spans.count()) === 2;
  };
  check("closing an edited draft asks first and cancel keeps it", await asksAndKeeps(() => panel.getByTestId("issue-draft-close").click()));
  check("another panel tab asks first and cancel keeps the draft", await asksAndKeeps(() => rightPanel.locator('.panel-tab-items button[aria-pressed="false"]').first().click()));
  check("closing the side panel asks first and cancel keeps the draft", await asksAndKeeps(() => rightPanel.getByTitle("패널 닫기").click()));

  // #2858: 게시 중 실행되는 코드 검증기를 취소한다. 원격 쓰기는 없다.
  await toReview();
  check("the second step shows the changed title", (await copy.innerText()).includes("New title"));
  issue.holdValidation = true;
  issue.validationFinished = false;
  await publish.click();
  await panel.getByTestId("issue-draft-cancel-validation").click();
  check("cancelling a running validator blocks the publish", await noticeSays("검증을 취소해서 게시하지 않았습니다"));
  check("the publish request carried its validation id", typeof issue.requests.filter((request) => request.method === "akra/issue/publish").at(-1)?.params.validationId === "string");
  check("nothing was written after the cancel", issue.remote.title === "Old title");
  check("the cancel button goes away with the result", (await panel.getByTestId("issue-draft-cancel-validation").count()) === 0);

  // 막혀도 같은 공유본을 보고 있다. 다시 누르면 새로 검증한다.
  await until(() => publish.isEnabled());
  issue.holdValidation = true;
  issue.validationFinished = true;
  await publish.click();
  await panel.getByTestId("issue-draft-cancel-validation").click();
  check("a cancel after the result is final is shown as refused", await until(async () => ((await panel.getByTestId("issue-draft-cancel-validation-state").textContent()) ?? "").includes("취소하지 못했습니다")));
  check("a refused cancel can be retried while the publish runs", await panel.getByTestId("issue-draft-cancel-validation").isEnabled());
  issue.heldPublish?.resolve("failed");
  check("the finished validation keeps its own result", await noticeSays("검증을 통과하지 못해서") && (await panel.getByTestId("issue-draft-errors").innerText()).includes("통과하지 못했습니다"));

  await until(() => publish.isEnabled());
  issue.policyVersion = "p2";
  await publish.click();
  check("an approval of an older policy is refused and returns to writing", await noticeSays("이슈 정책이 바뀌었습니다") && (await publish.count()) === 0);
  check("nothing was written after the refusal", issue.remote.title === "Old title");

  await toReview();
  issue.policyVersion = "p3";
  await panel.getByTestId("issue-create-auto").locator("summary").click();
  await panel.getByTestId("issue-draft-readiness-refresh").click();
  check("a policy change seen by a new check closes the shared copy", await noticeSays("공유본이나 정책이 바뀌었습니다") && (await publish.count()) === 0);

  await toReview();
  issue.externalEdit = true;
  await publish.click();
  check("an external edit is shown as a known external change", await statusIs("external_change"));
  check("the external change status names its state", (await status.innerText()).includes("쓰는 동안 이슈가 바뀌었습니다"));
  await panel.getByTestId("issue-draft-reload").click();
  check("reload shows the remote text and keeps the local draft", await until(async () => (await panel.getByTestId("issue-draft-remote").count()) > 0)
    && (await panel.getByTestId("issue-draft-remote").innerText()).includes("Edited elsewhere") && (await title.inputValue()) === "New title");

  await toReview();
  await publish.click();
  check("a restorable mask without a saved record is held", await statusIs("held"));
  await shot("held");
  issue.loseAnswer = "needs_confirmation";
  await panel.getByTestId("issue-draft-shared-only").click();
  check("a lost answer is shown as an unknown publish result", await statusIs("needs_confirmation"));
  check("the unknown status names its state", (await status.innerText()).includes("게시했는지 모릅니다"));
  check("no new publish or edit can start while the result is unknown", (await publish.count()) === 0 && (await title.count()) === 0);
  await panel.getByTestId("issue-draft-close").click();
  check("closing with an unknown result says that the sent publish is not cancelled", await until(async () => (await discard.count()) === 1)
    && (await discard.innerText()).includes("이미 보낸 게시는 닫아도 취소되지 않습니다"));
  await discard.getByRole("button", { name: "취소", exact: true }).click();
  check("cancel keeps the unknown result on the screen", await until(async () => (await discard.count()) === 0) && await statusIs("needs_confirmation"));
  const sent = publishes();

  // #2429: 창을 다시 불러온다. renderer 의 상태는 모두 없어진다. 다시 연 편집기는 `open` 이 준 의도 상태를 보여주고
  // 게시를 다시 보내지 않는다.
  await page.reload();
  await openEditor();
  check("after a reload the editor shows the unknown publish result again", await statusIs("needs_confirmation"));
  check("after a reload no new publish can start", (await publish.count()) === 0 && (await next.count()) === 0);
  check("the reload sent no publish", publishes() === sent);
  check("the local text did not survive the reload", !(await page.locator("body").innerText()).includes(SECRET));

  await panel.getByTestId("issue-draft-recheck").click();
  check("a recheck that sees the approved copy is publish confirmed", await statusIs("confirmed"));
  check("the confirmed status names its state", (await status.innerText()).includes("게시했습니다"));
  await shot("confirmed");
  await panel.getByTestId("issue-draft-continue").click();
  check("after the publish the editor holds the remote shared copy", await until(async () => (await title.count()) > 0 && (await body.inputValue()).includes("[[masked:2]]")));
  check("the recheck sent no new publish", publishes() === sent);

  // 답을 잃은 뒤의 기록: 보내기 전에 실패했으면 다시 게시할 수 있고, 이미 확인되었으면 끝이고, 읽지 못하면 다시 읽기만 한다.
  await title.fill("Second title");
  await toReview();
  issue.loseAnswer = "unsent";
  await publish.click();
  check("a failure before the write keeps the shared copy and can be retried",
    await until(async () => (await panel.getByTestId("issue-draft-action-error").count()) > 0) && await until(() => publish.isEnabled()));
  issue.loseAnswer = "confirmed";
  await publish.click();
  check("a lost answer whose record is confirmed is shown as published", await statusIs("confirmed"));
  await panel.getByTestId("issue-draft-continue").click();
  await until(async () => (await title.count()) > 0 && (await title.inputValue()) === "Second title");
  await title.fill("Third title");
  await toReview();
  const openIssue = issue.requests.length;
  issue.loseAnswer = "needs_confirmation";
  issue.failOpen = true;
  await publish.click();
  check("a lost answer without a readable record stays unknown", await statusIs("unread") && (await publish.count()) === 0);
  await panel.getByTestId("issue-draft-read-again").click();
  check("reading again without a record keeps the unknown result", await noticeSays("아직 읽지 못했습니다") && await statusIs("unread"));
  issue.failOpen = false;
  await panel.getByTestId("issue-draft-read-again").click();
  check("the record decides the result once it can be read", await statusIs("needs_confirmation"));
  check("only one publish was sent for the unknown result", issue.requests.slice(openIssue).filter((request) => request.method === "akra/issue/publish").length === 1);
  issue.loseAnswer = undefined;
  await panel.getByTestId("issue-draft-recheck").click();
  await statusIs("confirmed");
  await panel.getByTestId("issue-draft-continue").click();
  await title.waitFor();
  const stored = await page.evaluate(() => JSON.stringify({ ...window.localStorage }) + JSON.stringify({ ...window.sessionStorage }));
  check("the local text is not in browser storage", !stored.includes(SECRET) && !stored.includes(LOG_LINE));
  const composer = page.getByTestId("composer-input");
  check("the local text is not in the chat composer", (await composer.count()) === 0 || !(await composer.inputValue()).includes(SECRET));
  check("no turn was started", !gateway.receivedMethods.includes("turn/start") && !gateway.receivedMethods.includes("turn/steer"));

  console.log("--- issue draft panel text ---");
  console.log(await panel.innerText());
  console.log("------------------------------");

  await panel.getByTestId("issue-draft-close").click();
  check("closing returns to the project list", await until(async () => (await page.getByTestId("github-project-panel").count()) > 0));

  await editFromProjects();
  await title.waitFor({ timeout: 10_000 });
  await panel.getByTestId("issue-draft-close").click();
  check("closing an unedited draft does not ask", await until(async () => (await panel.count()) === 0) && (await discard.count()) === 0);
  await editFromProjects();
  await title.waitFor({ timeout: 10_000 });
  const remoteTitle = await title.inputValue();
  await title.fill("Discarded title");
  await title.fill(remoteTitle);
  await panel.getByTestId("issue-draft-close").click();
  check("a draft put back to the remote text does not ask", await until(async () => (await panel.count()) === 0) && (await discard.count()) === 0);
  // GitHub 의 본문은 줄바꿈이 \r\n 일 수 있다. 가리는 자리는 입력창에서 고른 글과 같아야 한다.
  issue.remote = { title: "Form issue", body: `### Steps\r\n\r\nfirst\r\nsecond\r\nuse ${SECRET} here\r\n\r\n### Impact\r\n\r\nlogin` };
  await editFromProjects();
  const sections = panel.getByTestId("issue-create-section");
  await title.waitFor({ timeout: 10_000 });
  check("each required section of the remote text has its own field", (await sections.count()) === 2 && (await sections.nth(1).inputValue()) === "login");
  await next.click();
  await copy.waitFor();
  check("an unchanged issue can be read but not published", await publish.isDisabled());
  await toWrite();
  await title.fill("Form issue renamed");
  await toReview();
  check("a title edit keeps the body, also its end",
    issue.requests.filter((request) => request.method === "akra/issue/preview").at(-1).params.text.body === issue.remote.body.replaceAll("\r\n", "\n"));
  await toWrite();
  await selectIn(sections.first(), SECRET);
  await mask("secret");
  await selectIn(sections.nth(1), "login");
  await mask("name");
  await sections.first().fill((await sections.first().inputValue()).replace("first", "first line, longer"));
  await toReview();
  check("a mask in a body with CRLF covers exactly the selected text", (await copy.innerText()).includes("use [removed] here"));
  check("a mask in a later section follows edits in an earlier section", (await copy.innerText()).trimEnd().endsWith("### Impact\n\n[removed]"));
  await shot("sections");
  await toWrite();
  await rightPanel.locator('.panel-tab-items button[aria-pressed="false"]').first().click();
  await discard.getByRole("button", { name: "닫기", exact: true }).click();
  check("confirming discards a draft with only a marked span and opens the chosen panel", await until(async () => (await panel.count()) === 0) && (await rightPanel.getAttribute("data-panel")) !== "work");
} catch (error) {
  check(`flow finished without error (${String(error).split("\n")[0]})`, false);
} finally {
  // 창을 닫으면 앱이 끝난다. app.close() 는 쓰지 않는다 (P2 기록 참고).
  const exited = new Promise((resolve) => app.process().once("exit", resolve));
  for (const window of app.windows()) await window.close();
  await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 10_000))]);
  await gateway.close();
  await rm(userData, { recursive: true, force: true });
}

process.exit(failures.length === 0 ? 0 : 1);
