// #2436: hidden Electron + 가짜 Gateway. GitHub 쓰기/모델 호출 없이 생성 의도 재개와 승인 경계를 검증한다.
import { clickTool } from "./fixtures/toolMenu.mjs";
import { createHash } from "node:crypto";
import { createRequire } from "node:module";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { _electron as electron } from "playwright-core";
import { exerciseReadiness, readinessFixture } from "./fixtures/issue-readiness.mjs";

const issueScreenshotPath = process.env.AKRA_QA_ISSUE_CREATE_SCREENSHOT ?? process.env.AKRA_QA_SCREENSHOT;

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = process.env.AKRA_E2E_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);
const SECRET = "synthetic-create-secret-0000";
const LOG = "synthetic-create-log-1111";
const target = { cwd: "/work/example-app", owner: "sample", repository: "widgets" };
const repository = { provider: "github", serverId: "github.com", repositoryId: "R_widgets", projectScope: { workspaceDir: target.cwd } };
const resultUrl = "https://github.com/sample/widgets/issues/501";
const hash = (copy) => ({ version: 1, sha256: createHash("sha256").update(JSON.stringify(copy)).digest("hex") });
const clone = (value) => structuredClone(value);
const readiness = readinessFixture();
const issue = { policy: "p1", intent: null, approval: null, sequence: 0, outcome: "held", creates: 0, loseNextRestartReply: false, nextPublish: null, form: null, validatorFails: false, requests: [], violations: [] };

function newIntent(predecessorIntentId = null) {
  issue.approval = null;
  issue.intent = {
    intentId: "create-" + ++issue.sequence, state: "prepared", created: null, sharedCopy: null,
    restoreLinkRequired: false, restoreLinkFinalized: false, predecessorIntentId,
  };
}
function opened() {
  if (!issue.intent) newIntent();
  const recoveryOnly = ["sent", "needs_confirmation", "confirmed", "abandoned"].includes(issue.intent.state);
  return clone({
    repository, intent: issue.intent,
    title: issue.intent.sharedCopy?.title ?? "", body: issue.intent.sharedCopy?.body ?? "### Steps\n\n\n\n### Impact\n\n\n",
    template: recoveryOnly
      ? { status: "recovery_only", path: null, reason: null, requiredInputs: [], unsupportedInputs: [] }
      : { status: "resolved", path: ".github/ISSUE_TEMPLATE/bug.md", reason: null, requiredInputs: [{ label: "Steps", kind: "section", options: [] }], unsupportedInputs: [] },
    requiredSections: recoveryOnly ? [] : ["Impact"],
    ...issue.form,
    spanActions: { secret: "remove", name: "restorable_mask", path: "restorable_mask", log: "restorable_mask" },
  });
}
const sectionText = (body, label) => body.split(new RegExp("^### " + label + "$", "m"))[1]?.split(/^### /m)[0];
function makePreview(text) {
  const undecided = text.spans.flatMap((span, index) => span.class === null && span.decision === null ? [index] : []);
  if (undecided.length) return { preview: { status: "needs_confirmation", spanIndexes: undecided }, approval: null };
  const copy = { title: text.title, body: text.body };
  const markers = [];
  for (const [index, span] of text.spans.map((span, index) => [index, span]).sort((a, b) => b[1].start - a[1].start)) {
    const mask = span.decision === "restorable_mask" || (span.decision === null && span.class === "log");
    const marker = "[[masked:" + (index + 1) + "]]";
    if (mask) markers.unshift({ marker, field: span.field });
    copy[span.field] = copy[span.field].slice(0, span.start) + (mask ? marker : "[removed]") + copy[span.field].slice(span.end);
  }
  const errors = [
    ...(!copy.title.trim() ? [{ field: "title", label: null, kind: "empty" }] : []),
    ...[["template_field", "Steps"], ...(issue.form?.requiredSections ?? ["Impact"]).filter((label) => label !== "Steps").map((label) => ["required_section", label])].flatMap(([field, label]) => {
      const value = sectionText(copy.body, label);
      return value?.trim() ? [] : [{ field, label, kind: value === undefined ? "missing" : "empty" }];
    }),
    ...(issue.form?.template.requiredInputs ?? []).flatMap(({ label, kind, options }) =>
      kind === "dropdown" && !options.includes(sectionText(copy.body, label)?.trim()) ? [{ field: "template_field", label, kind: "invalid_format" }] : []),
  ];
  const unreadable = issue.form?.template.status === "unreadable";
  if (unreadable) errors.length = 0;
  const draftApproval = { sharedCopyHash: hash(copy), policyVersion: issue.policy, templateVersion: "t1" };
  return {
    preview: { status: "ready", sharedCopy: copy, markers, errors, validatorAbsent: unreadable, publishable: errors.length === 0 && !unreadable, approval: draftApproval },
    approval: unreadable ? null : { ...draftApproval, repository: clone(repository), intentId: issue.intent.intentId },
  };
}
function frozenPreview(text) {
  if (JSON.stringify({ title: text.title, body: text.body }) !== JSON.stringify(issue.intent.sharedCopy) || text.spans.length !== 0) {
    issue.violations.push("frozen preview replaced the approved shared copy");
  }
  const result = makePreview({ ...issue.intent.sharedCopy, spans: [] });
  result.approval = issue.approval.policyVersion === issue.policy ? clone(issue.approval) : null;
  return result;
}
function answerCreate(method, params) {
  issue.requests.push(clone({ method, params }));
  if (method === "akra/issue/create/open") return opened();
  if (method === "akra/issue/create/restart") {
    if (params.previousIntentId !== issue.intent.intentId) throw new Error("현재 생성 의도가 아닙니다.");
    if (["sent", "needs_confirmation"].includes(issue.intent.state) && !params.acknowledgeUncertain) throw new Error("중복 가능성 확인이 필요합니다.");
    const predecessor = issue.intent.intentId;
    newIntent(predecessor);
    if (issue.loseNextRestartReply) {
      issue.loseNextRestartReply = false;
      throw new Error("새 생성 의도를 저장한 뒤 응답을 읽지 못했습니다.");
    }
    return opened();
  }
  if (method === "akra/issue/readinessBarrier") return { ok: true };
  if (params.intentId !== issue.intent.intentId) throw new Error("현재 생성 의도가 아닙니다.");
  if (method === "akra/issue/create/preview") {
    const frozen = issue.intent.state !== "prepared";
    const result = frozen ? frozenPreview(params.text) : makePreview(params.text);
    return Promise.resolve(readiness.reply(result.preview, frozen)).then((preview) => ({ ...result, preview }));
  }
  if (method === "akra/issue/create/publish") {
    const answer = issue.nextPublish;
    issue.nextPublish = null;
    if (answer) return answer();
    const prepared = issue.intent.state === "prepared";
    if (!prepared && !["held", "recorded"].includes(issue.intent.state)) return { status: "refused", reason: "intent_requires_confirmation" };
    const result = prepared ? makePreview(params.text) : frozenPreview(params.text);
    if (!result.preview.publishable) return { status: "blocked", preview: result };
    if (!result.approval || JSON.stringify(params.approval) !== JSON.stringify(result.approval)) return { status: "refused", reason: "approval_mismatch" };
    if (issue.validatorFails) {
      const preview = { ...result.preview, publishable: false, errors: [{ field: "code_validator", label: "policy-check", kind: "failed" }] };
      return { status: "blocked", preview: { preview, approval: null } };
    }
    if (prepared) {
      issue.intent.sharedCopy = clone(result.preview.sharedCopy);
      issue.approval = clone(params.approval);
    } else if (!params.sharedCopyOnly) {
      issue.violations.push("a frozen intent was sent without explicit shared-only consent");
      return { status: "held", intent: clone(issue.intent) };
    }
    if (prepared && (issue.outcome === "held" || issue.outcome === "recorded")) {
      issue.intent.state = issue.outcome;
      return { status: "held", intent: clone(issue.intent) };
    }
    issue.creates += 1;
    issue.intent.state = issue.outcome === "lost-with-recovery" ? "sent" : "needs_confirmation";
    issue.intent.restoreLinkRequired = !params.sharedCopyOnly && issue.outcome === "lost-with-recovery";
    if (issue.outcome === "lost-with-recovery") throw new Error("생성 요청 뒤 응답을 읽지 못했습니다.");
    return { status: "needs_confirmation", intent: clone(issue.intent) };
  }
  if (method === "akra/issue/create/recheck") {
    if (issue.intent.state === "sent") issue.intent.state = "needs_confirmation";
    if (issue.intent.state === "confirmed") issue.intent.restoreLinkFinalized = true;
    return clone(issue.intent);
  }
  if (method === "akra/issue/create/confirm") {
    if (params.url !== resultUrl) throw new Error("승인한 저장소 또는 공유본과 일치하지 않는 URL입니다.");
    issue.intent.state = "confirmed";
    issue.intent.created = { issue: { ...clone(repository), issueId: "I_501" }, locator: { owner: "sample", repository: "widgets", number: 501 }, url: resultUrl };
    return clone(issue.intent);
  }
  throw new Error("알 수 없는 생성 메서드");
}

const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], { issue: answerCreate });
const userData = await mkdtemp(join(tmpdir(), "akra-issue-create-ui-"));
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
const failures = [];
const check = (name, ok) => {
  console.log((ok ? "PASS " : "FAIL ") + name);
  if (!ok) failures.push(name);
};
const until = async (condition) => {
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    if (await condition()) return true;
    await new Promise((resolve) => setTimeout(resolve, 80));
  }
  return false;
};
const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  await app.evaluate(({ ipcMain }) => {
    for (const channel of ["akra:github-summary", "akra:github-project", "akra:github-repository"]) ipcMain.removeHandler(channel);
    ipcMain.handle("akra:github-summary", () => ({ login: "sample", myPullRequests: [], reviewRequests: [] }));
    ipcMain.handle("akra:github-repository", (_event, cwd) => cwd === "/work/example-app" ? "sample/widgets" : null);
    ipcMain.handle("akra:github-project", () => ({
      title: "Sample board", url: "https://github.com/users/sample/projects/1",
      items: [{ kind: "issue", title: "Issue 7", url: "https://github.com/sample/widgets/issues/7", repository: "sample/widgets", number: 7, status: "Todo" }],
      closedCount: 0, truncated: false,
    }));
  });
  const page = await app.firstWindow();
  const consoleMessages = [];
  page.on("console", (message) => consoleMessages.push(message.text()));
  const panel = page.getByTestId("issue-create-panel");
  const title = panel.getByTestId("issue-draft-title");
  const body = panel.getByTestId("issue-draft-body");
  const section = (label) => panel.getByLabel(new RegExp("^" + label));
  const next = panel.getByTestId("issue-create-next");
  const publish = panel.getByTestId("issue-create-publish");
  const status = panel.getByTestId("issue-create-status");
  const publishCount = () => issue.requests.filter(({ method }) => method === "akra/issue/create/publish").length;
  const statusIs = (state) => until(async () => (await status.count()) > 0 && (await status.getAttribute("data-status")) === state);
  const openWork = async () => {
    await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
    await page.getByTestId("thread-entry").first().click();
    await clickTool(page, "work-toggle");
    await page.getByTestId("github-toggle").click();
  };
  const openGitHub = async () => {
    const entry = page.getByTestId("github-create-issue");
    if (!await until(() => entry.isEnabled())) throw new Error("새 이슈 진입이 활성화되지 않았습니다.");
    await entry.click();
    await status.waitFor();
  };
  const mark = async (value, kind) => {
    await section("Steps").evaluate((element, wanted) => {
      const start = element.value.indexOf(wanted);
      element.focus();
      element.setSelectionRange(start, start + wanted.length);
    }, value);
    await panel.getByTestId("issue-create-mask").selectOption(kind);
  };
  const review = async () => {
    await next.click();
    await publish.and(page.locator(":enabled")).waitFor();
  };
  const reviewAndPublish = async () => {
    await review();
    await publish.click();
  };
  const manual = () => panel.getByTestId("issue-create-manual").locator("summary").click();
  const fillValid = async (heading, withLog = false) => {
    await title.fill(heading);
    await section("Steps").fill(withLog ? LOG : "재현");
    await section("Impact").fill("영향");
    if (withLog) await mark(LOG, "log");
  };

  await openWork();
  await openGitHub();
  check("생성 대상에는 저장소와 cwd만 있고 아직 이슈 번호가 없다", JSON.stringify(issue.requests[0].params) === JSON.stringify(target));
  check("템플릿 필드와 필수 섹션마다 빈 칸이 있고, 처음부터 잘못이라고 하지 않는다",
    await until(async () => (await panel.locator(".issue-create-field i").count()) === 3) &&
    await section("Steps").inputValue() === "" && await section("Impact").inputValue() === "" && (await panel.locator(".issue-create-field b").count()) === 0);
  await next.click();
  check("빈 칸이 있으면 넘어가지 않고 첫 칸으로 간다", await title.evaluate((element) => element === document.activeElement) &&
    (await panel.locator(".issue-create-field b").count()) === 3 && (await publish.count()) === 0);
  await title.fill("새 오류");
  await section("Steps").fill(SECRET + "\n" + LOG);
  check("필수 섹션을 채우기 전에는 공유본 단계로 가지 않는다", await until(async () => (await status.innerText()).includes("고칠 것 1개")));
  await next.click();
  check("고칠 칸이 하나이면 그 칸으로 간다", await section("Impact").evaluate((element) => element === document.activeElement) && (await publish.count()) === 0);
  await panel.getByTestId("issue-create-close").click();
  const discard = page.getByTestId("confirm");
  check("쓰던 글이 있으면 닫기 전에 묻는다", await until(async () => (await discard.count()) === 1) && (await discard.innerText()).includes("저장되지 않습니다"));
  await discard.getByRole("button", { name: "취소", exact: true }).click();
  check("취소하면 쓰던 글이 남는다", await title.inputValue() === "새 오류" && await section("Steps").inputValue() === SECRET + "\n" + LOG);
  // 패널을 바꾸거나 닫는 다른 길도 같은 것을 묻는다.
  const rightPanel = page.getByTestId("right-panel");
  const kept = async () => await title.inputValue() === "새 오류" && await section("Steps").inputValue() === SECRET + "\n" + LOG;
  const asks = async (leave) => {
    await leave();
    const asked = await until(async () => (await discard.count()) === 1);
    await discard.getByRole("button", { name: "취소", exact: true }).click();
    return asked && await until(async () => (await discard.count()) === 0);
  };
  const asksAndKeeps = async (leave) => await asks(leave) && await kept();
  check("다른 탭을 누르면 먼저 묻고 취소하면 글이 남는다", await asksAndKeeps(() => rightPanel.locator('.panel-tab-items button[aria-pressed="false"]').first().click()));
  check("패널 닫기도 먼저 묻는다", await asksAndKeeps(() => rightPanel.getByTitle("패널 닫기").click()));
  check("단축키로 패널을 닫아도 먼저 묻는다", await asksAndKeeps(() => page.keyboard.press("ControlOrMeta+\\")));
  // 창과 앱을 닫거나 새로 고칠 때는 main 이 운영체제 창으로 묻는다. 답만 바꿔 끼운다. 따로 정하지 않으면 마지막 단추(버리기)이다.
  await app.evaluate(({ dialog }) => {
    globalThis.exitAsks = [];
    globalThis.exitAnswer = 0;
    dialog.showMessageBoxSync = (...args) => { globalThis.exitAsks.push(args.at(-1)); return globalThis.exitAnswer ?? args.at(-1).buttons.length - 1; };
  });
  const askedBy = async (action) => {
    const asks = await app.evaluate(({ app: electronApp, BrowserWindow, Menu }, kind) => {
      globalThis.exitAsks = [];
      const [window] = BrowserWindow.getAllWindows();
      if (kind === "close") window.close();
      else if (kind === "quit") electronApp.quit();
      else Menu.getApplicationMenu().getMenuItemById("reload").click(undefined, window);
      return globalThis.exitAsks;
    }, action);
    return asks.length === 1 && (asks[0].message + (asks[0].detail ?? "")).includes("쓰던 이슈 글") && !JSON.stringify(asks).includes("새 오류");
  };
  for (const [action, name] of [["close", "창을 닫기"], ["quit", "앱을 끝내기"], ["reload", "화면을 새로 고치기"]]) {
    check(`${name} 전에 묻고 취소하면 글이 남는다`, await askedBy(action) && await kept());
  }
  await app.evaluate(() => { globalThis.exitAnswer = null; });
  const conversation = page.getByTestId("conversation");
  await page.getByTestId("new-thread").first().click();
  const left = await until(async () => (await conversation.count()) === 0) && await kept();
  await page.getByTestId("thread-entry").first().click();
  check("대화를 떠났다가 돌아와도 글이 남고 묻지 않는다", left && await until(async () => (await conversation.count()) === 1) && await kept() && (await discard.count()) === 0);
  await mark(SECRET, "secret");
  await mark(LOG, "unknown");
  check("종류를 모르는 구간은 처리를 고르기 전에 넘어가지 않는다", await until(async () => (await status.innerText()).includes("처리를 고르세요")));
  await next.click();
  check("처리를 고를 자리로 간다", await panel.getByTestId("issue-draft-span-decision").evaluate((element) => element === document.activeElement));
  await panel.getByTestId("issue-draft-span-decision").selectOption("restorable_mask");
  await section("Impact").fill("영향\n\n끝의 빈 줄도 쓸 수 있다\n");
  check("칸에서 줄을 바꿀 수 있고 앞 칸의 가림이 남는다", await section("Impact").inputValue() === "영향\n\n끝의 빈 줄도 쓸 수 있다\n" && (await panel.getByTestId("issue-draft-span").count()) === 2);
  await review();
  const shared = await panel.getByTestId("issue-create-copy").innerText();
  check("공유본은 제거와 복원 표식을 반영한다", shared.includes("[removed]") && shared.includes("[[masked:2]]") && !shared.includes(SECRET) && !shared.includes(LOG));
  check("공유본은 템플릿의 섹션 제목을 지킨다", shared.includes("## Steps") && shared.includes("## Impact"));
  await panel.getByTestId("issue-create-auto").locator("summary").click();
  await exerciseReadiness({
    page, panel, fixture: readiness, requests: issue.requests, previewMethod: "akra/issue/create/preview",
    approval: null, publish, errorId: "issue-create-error", until, check,
  });
  if (issueScreenshotPath) {
    await panel.getByTestId("issue-draft-readiness").scrollIntoViewIfNeeded();
    await page.screenshot({ path: issueScreenshotPath, animations: "disabled" });
  }
  await panel.getByTestId("issue-create-back").click();
  await title.fill("수정한 새 오류");
  check("원문을 고치면 새 공유본이 올 때까지 다음으로 가지 못한다", await next.isDisabled() && (await publish.count()) === 0);
  await review();
  check("고친 뒤에는 새 공유본을 보여 준다", (await panel.getByTestId("issue-create-copy").innerText()).includes("수정한 새 오류"));
  issue.policy = "p2";
  await publish.click();
  check("현재 정책과 다른 승인은 서버 거절 뒤 첫 단계로 돌아간다", await until(async () => (await panel.getByTestId("issue-create-notice").count()) > 0) && (await publish.count()) === 0 && await title.inputValue() === "수정한 새 오류");
  check("거절된 승인은 새 이슈를 만들지 않는다", issue.creates === 0 && issue.intent.state === "prepared");
  await review();
  issue.policy = "p2b";
  await panel.getByTestId("issue-create-auto").locator("summary").click();
  await panel.getByTestId("issue-draft-readiness-refresh").click();
  check("보고 있는 동안 정책이 바뀌면 그 화면에서 만들지 못한다", await until(async () => (await publish.count()) === 0) && (await panel.getByTestId("issue-create-notice").innerText()).includes("다시 확인"));
  const written = async () => await title.inputValue() === "수정한 새 오류" && await section("Steps").inputValue() === SECRET + "\n" + LOG && (await panel.getByTestId("issue-draft-span").count()) === 2;
  issue.nextPublish = () => { throw new Error("저장소를 읽지 못했습니다."); };
  await reviewAndPublish();
  await panel.getByTestId("issue-create-reopen").waitFor();
  check("보내기 전에 실패해도 기록을 읽기 전에는 다시 보낼 수 없고, 닫기 전에 묻는다", (await publish.count()) === 0 && await asks(() => panel.getByTestId("issue-create-close").click()));
  const lostIntent = clone(issue.intent);
  newIntent(lostIntent.intentId);
  await panel.getByTestId("issue-create-reopen").click();
  await panel.getByTestId("issue-create-kept").waitFor();
  check("다른 곳에서 시작한 새 기록에는 쓰던 글을 넣지 않고 복사할 수 있게 남긴다", (await title.count()) === 0 && (await publish.count()) === 0 &&
    (await panel.getByTestId("issue-create-kept").inputValue()).startsWith("수정한 새 오류\n\n"));
  issue.intent = lostIntent;
  await panel.getByTestId("issue-create-reopen").click();
  check("보내지 않은 것이 확인되면 쓰던 글과 가림이 돌아온다", await until(async () => (await title.count()) === 1) && await written() && issue.creates === 0);
  issue.nextPublish = () => ({ status: "refused", reason: "intent_not_current" });
  await reviewAndPublish();
  check("다른 기록 때문에 거절되면 쓰던 글을 복사할 수 있게 남긴다", await until(async () => (await panel.getByTestId("issue-create-notice").count()) > 0) && await written() &&
    (await panel.getByTestId("issue-create-notice").innerText()).includes("복사"));
  await reviewAndPublish();
  check("복원 자료를 기록하지 못한 생성은 Held로 고정된다", await statusIs("held"));
  check("Held는 원문 편집기를 닫고 승인한 공유본만 보여 준다", (await title.count()) === 0 && (await panel.getByTestId("issue-create-copy").innerText()).includes("[[masked:2]]"));
  check("Held의 원문은 화면에서 제거된다", !(await panel.innerText()).includes(SECRET) && !(await panel.innerText()).includes(LOG));
  check("고정된 게시본은 준비검사를 다시 하지 않는다", (await panel.getByTestId("issue-draft-readiness").count()) === 0);
  const firstIntent = issue.intent.intentId;
  const beforeResume = publishCount();
  await panel.getByTestId("issue-create-close").click();

  await page.getByTestId("projects-toggle").click();
  const project = page.getByTestId("github-project-panel");
  await project.getByLabel("Project", { exact: true }).fill("sample/1");
  await project.getByRole("button", { name: "저장", exact: true }).click();
  await project.getByTestId("github-project-filter").waitFor();
  await project.getByTestId("github-project-filter").selectOption("*");
  check("Project 전체 보기에서는 생성 저장소를 먼저 골라야 한다", await project.getByTestId("github-project-create").isDisabled());
  await project.getByTestId("github-project-filter").selectOption("sample/widgets");
  await project.getByTestId("github-project-create").click();
  check("Project에서 다시 열어도 같은 Held 의도이며 재게시하지 않는다", await statusIs("held") && issue.intent.intentId === firstIntent && publishCount() === beforeResume);
  issue.policy = "p3";
  await panel.getByTestId("issue-create-close").click();
  await project.getByTestId("github-project-create").click();
  check("고정된 승인과 현재 정책이 다르면 공유본 재개를 막는다", await until(async () => (await panel.getByTestId("issue-create-frozen-policy").count()) > 0 && (await panel.getByTestId("issue-create-shared-only").count()) === 0));
  await panel.getByTestId("issue-create-restart").click();
  check("명시적 새 초안만 새로운 생성 의도를 만든다", await statusIs("prepared") && issue.intent.intentId !== firstIntent && issue.intent.predecessorIntentId === firstIntent);
  check("새 초안은 이전 시도와 별도 이슈를 만든다는 관계를 표시한다", (await panel.getByTestId("issue-create-predecessor").innerText()).includes("별도의 새 이슈"));
  const restartOne = issue.requests.filter(({ method }) => method === "akra/issue/create/restart").at(-1);
  check("아직 보내지 않은 의도의 교체는 불확실 승인 없이 요청한다", restartOne.params.previousIntentId === firstIntent && restartOne.params.acknowledgeUncertain === false);

  issue.outcome = "recorded";
  await fillValid("기록된 생성");
  // 코드 검증은 만들 때만 돈다. 다음 미리보기가 와도 이유가 남아야 한다.
  const previewCount = () => issue.requests.filter(({ method }) => method === "akra/issue/create/preview").length;
  const blockedReasonStays = async (send) => {
    issue.validatorFails = true;
    const before = previewCount();
    await send.click();
    const shown = await until(async () => previewCount() > before && await send.isEnabled() && (await panel.getByTestId("issue-draft-errors").count()) === 1);
    issue.validatorFails = false;
    return shown && (await panel.getByTestId("issue-draft-errors").innerText()).includes("policy-check");
  };
  await review();
  check("검증이 실패한 이유가 공유본 단계에 남고 다시 만들 수 있다", await blockedReasonStays(publish) && issue.creates === 0);
  await publish.click();
  check("Recorded도 기존 공유본을 고정하여 재개한다", await statusIs("recorded") && (await title.count()) === 0);
  const sharedOnly = panel.getByTestId("issue-create-shared-only");
  check("복원 없이 만든다는 것을 적은 단추만 고정된 공유본을 보낸다", issue.creates === 0 && (await sharedOnly.innerText()).includes("복원 없이"));
  check("보류된 공유본도 검증이 실패한 이유를 보여 준다", await blockedReasonStays(sharedOnly) && issue.creates === 0);
  await sharedOnly.click();
  check("공유본만 게시한 뒤에는 결과 확인 상태로 바뀐다", await statusIs("needs_confirmation") && issue.creates === 1);
  const sharedRequest = issue.requests.filter(({ method }) => method === "akra/issue/create/publish").at(-1).params;
  check("공유본 재개는 같은 의도와 전체 저장소 승인을 보낸다", sharedRequest.sharedCopyOnly && sharedRequest.intentId === issue.intent.intentId && JSON.stringify(sharedRequest.approval.repository) === JSON.stringify(repository));
  const beforeReload = publishCount();
  const sentIntent = issue.intent.intentId;
  await page.reload();
  await openWork();
  await openGitHub();
  check("창 재시작은 이전 의도를 재개하고 create를 자동 재시도하지 않는다", await statusIs("needs_confirmation") && issue.intent.intentId === sentIntent && publishCount() === beforeReload && issue.creates === 1);
  check("확인 필요 상태에는 생성·편집 버튼이 없다", (await panel.getByTestId("issue-create-publish").count()) === 0 && (await title.count()) === 0);
  await panel.getByTestId("issue-create-recheck").click();
  check("확인 조회는 create를 추가하지 않는다", await statusIs("needs_confirmation") && publishCount() === beforeReload && issue.creates === 1);
  await manual();
  await panel.getByTestId("issue-create-result-url").fill("https://github.com/other/widgets/issues/501");
  await panel.getByTestId("issue-create-confirm").click();
  check("일치하지 않는 URL은 확인 실패로 남는다", await until(async () => (await panel.getByTestId("issue-create-error").count()) > 0) && issue.intent.state === "needs_confirmation");
  await panel.getByTestId("issue-create-result-url").fill(resultUrl);
  await panel.getByTestId("issue-create-confirm").click();
  check("정확한 URL 확인 뒤에는 생성 확인으로 표시한다", await statusIs("confirmed") && (await panel.getByTestId("issue-create-open-result").count()) === 1);

  await panel.getByTestId("issue-create-restart").click();
  await statusIs("prepared");
  issue.outcome = "lost-with-recovery";
  await fillValid("복원 연결 있는 생성", true);
  await reviewAndPublish();
  check("보낸 뒤 응답 오류는 결과 미확정으로 잠근다", await until(async () => (await panel.getByTestId("issue-create-reopen").count()) > 0) && await statusIs("needs_confirmation"));
  const afterLost = publishCount();
  await panel.getByTestId("issue-create-reopen").click();
  check("Sent 기록 재조회도 생성 요청을 반복하지 않는다", await until(async () => (await status.getAttribute("data-status")) === "needs_confirmation" && (await panel.getByTestId("issue-create-result-url").count()) === 1) && publishCount() === afterLost);
  await manual();
  await panel.getByTestId("issue-create-result-url").fill(resultUrl);
  await panel.getByTestId("issue-create-confirm").click();
  check("생성 완료와 복원 연결 대기를 별도 상태로 보여 준다", await statusIs("restore_pending") && (await status.innerText()).includes("이슈를 만들었습니다: #501") && (await status.innerText()).includes("되돌릴 연결을 아직"));
  const restoreCreates = issue.creates;
  await panel.getByTestId("issue-create-recheck").click();
  check("복원 연결 재확인은 create를 반복하지 않고 완료된다", await statusIs("confirmed") && issue.intent.restoreLinkFinalized && issue.creates === restoreCreates && publishCount() === afterLost);

  await panel.getByTestId("issue-create-restart").click();
  await statusIs("prepared");
  issue.outcome = "send";
  await fillValid("불확실 요청의 명시적 교체");
  await reviewAndPublish();
  await statusIs("needs_confirmation");
  const uncertainId = issue.intent.intentId;
  await manual();
  check("불확실 생성의 새 초안은 중복 가능성 확인 전에는 막힌다", await panel.getByTestId("issue-create-restart").isDisabled());
  await panel.getByTestId("issue-create-restart-ack").check();
  const restartCount = issue.requests.filter(({ method }) => method === "akra/issue/create/restart").length;
  const beforeLostRestart = { sequence: issue.sequence, publishes: publishCount(), creates: issue.creates };
  issue.loseNextRestartReply = true;
  await panel.getByTestId("issue-create-restart").click();
  check("새 초안 저장 뒤 응답을 잃으면 생성 기록 재조회로 복구하게 한다",
    await until(async () => (await panel.getByTestId("issue-create-reopen").count()) === 1) &&
    issue.sequence === beforeLostRestart.sequence + 1);
  const successorId = issue.intent.intentId;
  await panel.getByTestId("issue-create-reopen").click();
  check("응답을 잃은 재시작은 저장된 새 의도를 다시 열어 복구한다",
    await statusIs("prepared") && issue.intent.intentId === successorId && issue.intent.predecessorIntentId === uncertainId);
  check("재시작 복구는 새 의도를 중복 저장하거나 생성 POST를 추가하지 않는다",
    issue.sequence === beforeLostRestart.sequence + 1 &&
    issue.requests.filter(({ method }) => method === "akra/issue/create/restart").length === restartCount + 1 &&
    publishCount() === beforeLostRestart.publishes && issue.creates === beforeLostRestart.creates);
  const finalRestart = issue.requests.filter(({ method }) => method === "akra/issue/create/restart").at(-1).params;
  check("불확실 교체 요청에 사용자 확인이 전달된다", finalRestart.previousIntentId === uncertainId && finalRestart.acknowledgeUncertain === true);

  // 템플릿의 칸 종류와 읽지 못한 템플릿이다.
  const template = { status: "resolved", path: ".github/ISSUE_TEMPLATE/bug.yml", reason: null, unsupportedInputs: [{ label: "첨부", reason: "파일 칸" }],
    requiredInputs: [{ label: "Severity", kind: "dropdown", options: ["low", "high"] }, { label: "Version", kind: "input", options: [] }] };
  issue.form = { template, requiredSections: ["Steps", "Impact"], body: "### Severity\n\n\n\n### Version\n\n\n\n### Steps\n\n\n\n### Impact\n\n\n" };
  await panel.getByTestId("issue-create-close").click();
  await openGitHub();
  check("쓴 글이 없으면 묻지 않고 닫고, 직접 확인할 칸을 알린다", (await panel.getByTestId("issue-create-unsupported").innerText()).includes("첨부"));
  check("고르는 칸은 템플릿의 값만 보여 준다", (await section("Severity").locator("option").allInnerTexts()).join() === "고르세요,low,high");
  check("한 줄 칸은 한 줄 입력이다", await section("Version").evaluate((element) => element.tagName) === "INPUT");
  await section("Severity").selectOption("high");
  await section("Version").fill("1.2.3");
  await fillValid("템플릿의 칸");
  await review();
  const formCopy = await panel.getByTestId("issue-create-copy").innerText();
  check("고른 값과 한 줄 값이 그 섹션에 들어간다", /### Severity\n\nhigh\n\n### Version\n\n1\.2\.3\n\n### Steps/.test(formCopy));
  // 쓰는 동안 선택지가 바뀌고 필수 섹션이 늘었다. 쓰던 글을 잃지 않고 고칠 수 있어야 한다.
  await panel.getByTestId("issue-create-back").click();
  issue.form = { ...issue.form, template: { ...template, requiredInputs: [{ label: "Severity", kind: "dropdown", options: ["minor", "critical"] }, template.requiredInputs[1]] },
    requiredSections: ["Steps", "Impact", "Logs"], body: issue.form.body + "\n### Logs\n\n\n" };
  await mark("재현", "log");
  const reread = panel.getByTestId("issue-create-refresh-template");
  check("쓰는 동안 템플릿이 바뀌면 다시 읽는 단추를 준다", await until(() => reread.isVisible()) && (await status.innerText()).includes("템플릿이 바뀌었습니다"));
  await reread.click();
  check("새 선택지와 새 섹션이 보이고 쓰던 글과 가림이 남는다", await until(async () => (await section("Logs").count()) === 1) &&
    (await section("Severity").locator("option").allInnerTexts()).join() === "high,minor,critical" && await title.inputValue() === "템플릿의 칸" &&
    await section("Steps").inputValue() === "재현" && (await panel.getByTestId("issue-draft-span").innerText()).includes("재현"));
  await section("Severity").selectOption("critical");
  await section("Logs").fill("로그");
  await review();
  const rereadCopy = await panel.getByTestId("issue-create-copy").innerText();
  check("바뀐 템플릿으로 공유본을 만든다", rereadCopy.includes("critical") && rereadCopy.includes("[[masked:1]]") && /### Logs\n\n로그/.test(rereadCopy));
  await rightPanel.locator('.panel-tab-items button[aria-pressed="false"]').first().click();
  await discard.getByRole("button", { name: "닫기", exact: true }).click();
  check("버린다고 답하면 누른 패널이 열린다", await until(async () => (await panel.count()) === 0) && (await rightPanel.getAttribute("data-panel")) !== "work");
  await clickTool(page, "work-toggle");
  await page.getByTestId("github-toggle").click();
  issue.form = { template: { ...template, status: "unreadable", requiredInputs: [], unsupportedInputs: [] }, requiredSections: [], body: "" };
  await openGitHub();
  check("읽지 못한 템플릿을 알리고 본문은 한 칸으로 보인다", (await panel.getByTestId("issue-draft-template-problem").innerText()).includes("읽지 못했습니다") && (await body.count()) === 1);
  await title.fill("막힌 글");
  await body.fill("본문");
  await until(() => next.isEnabled());
  await next.click();
  check("읽지 못한 템플릿으로는 공유본 단계로 가지 않는다", (await publish.count()) === 0 && (await status.innerText()).includes("템플릿"));
  await title.fill("");
  await body.fill("");

  const storage = await page.evaluate(() => JSON.stringify({ ...localStorage }) + JSON.stringify({ ...sessionStorage }));
  const composer = page.getByTestId("composer-input");
  check("원문을 브라우저 저장소에 남기지 않는다", !storage.includes(SECRET) && !storage.includes(LOG));
  check("원문을 대화 입력창이나 콘솔에 넣지 않는다", ((await composer.count()) === 0 || !(await composer.inputValue()).includes(SECRET)) && !consoleMessages.some((text) => text.includes(SECRET) || text.includes(LOG)));
  check("고정된 공유본과 승인 계약을 유지한다", issue.violations.length === 0);
  check("모델 턴을 시작하지 않는다", !gateway.receivedMethods.includes("turn/start") && !gateway.receivedMethods.includes("turn/steer"));
  await panel.getByTestId("issue-create-close").click();
  check("닫으면 GitHub 작업 목록으로 돌아간다", await until(async () => (await page.getByTestId("github-panel").count()) > 0));
  check("쓰던 글이 없으면 새로 고치기 전에 묻지 않는다", !await askedBy("reload") && await app.evaluate(() => globalThis.exitAsks.length === 0));
  await openWork();
  await openGitHub();
  await title.fill("새로 고치면 버릴 글");
  const reload = async () => {
    const loaded = page.waitForEvent("load");
    const asked = await askedBy("reload");
    await loaded;
    return asked;
  };
  const asked = await reload();
  check("버린다고 답하면 화면을 새로 읽고 표시도 지운다", asked && await until(async () => (await panel.count()) === 0)
    && !await reload() && await app.evaluate(() => globalThis.exitAsks.length === 0));
} catch (error) {
  check("화면 흐름 완료: " + String(error).split("\n")[0], false);
} finally {
  const exited = new Promise((resolve) => app.process().once("exit", resolve));
  for (const window of app.windows()) await window.close();
  await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 10_000))]);
  await gateway.close();
  await rm(userData, { recursive: true, force: true });
}
process.exit(failures.length === 0 ? 0 : 1);
