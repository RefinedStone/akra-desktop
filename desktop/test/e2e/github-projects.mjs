// 화면 시험 (R11): 빌드한 앱을 가짜 Gateway 에 붙여 GitHub Project 패널을 확인한다. gh 와 git 은 쓰지 않는다. main 의
// GitHub IPC 응답을 가짜로 바꾼다. Project 를 저장하고, 현재 저장소로 거르고, 이슈를 넘기면 그 저장소의 폴더가
// 고른 상태로 새 스레드의 입력창이 채워진다. 다른 저장소의 이슈는 폴더를 고르지 않는다. 턴은 만들지 않는다.
// GitHub 의 내 PR 도 같은 규칙으로 넘긴다. 팔레트는 다른 이름으로도 명령을 찾는다.
import { clickTool } from "./fixtures/toolMenu.mjs";
import { createRequire } from "node:module";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);

const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  // 공유본은 Gateway 가 준다 (#2428). 화면은 제목과 본문만 받는다.
  issueHandoffCopy: (params) => ({ sharedCopy: { title: `Issue ${params.number}`, body: `Shared body of ${params.owner}/${params.repository}#${params.number} for ${params.cwd ?? "no folder"}` } }),
});
const userData = await mkdtemp(join(tmpdir(), "akra-projects-ui-"));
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
    for (const channel of ["akra:github-project", "akra:github-repository", "akra:github-summary", "akra:github-review-prompt"]) ipcMain.removeHandler(channel);
    const pull = (number, repository, checks, unresolvedThreads, newComments = 0) => ({ number, title: `PR ${number}`, url: `https://github.com/${repository}/pull/${number}`, repository, isDraft: false, updatedAt: new Date(Date.now() - 3.5 * 86_400_000).toISOString(), author: null, checks, reviewDecision: null, unresolvedThreads, newComments, conflict: number === 25 });
    ipcMain.handle("akra:github-summary", async () => ({ ...(await globalThis.summaryHeld), login: "fixture", reviewRequests: globalThis.reviewRequests ?? [], morePullRequests: globalThis.unreadPulls ?? 4, myPullRequests: [
      pull(22, "sample/lib", "SUCCESS", 2), pull(21, "sample/widgets", "FAILURE", 0), pull(23, "sample/widgets", "SUCCESS", 0), pull(24, "sample/widgets", "SUCCESS", 0, 1), pull(25, "sample/widgets", null, 0),
    ] }));
    ipcMain.handle("akra:github-review-prompt", (_event, url, cwd) => ({ text: `Prompt for ${url} in ${cwd}\n브랜치: feat/x`, folder: null }));
    const issue = (number, repository, status) => ({ kind: "issue", title: `Issue ${number}`, url: `https://github.com/${repository}/issues/${number}`, repository, number, status });
    ipcMain.handle("akra:github-project", async (_event, project) => {
      await globalThis.projectHeld;
      if (project !== "sample/1") throw new Error(`Unexpected project ${project}`);
      return {
        title: "Sample board",
        url: "https://github.com/users/sample/projects/1",
        items: [
          issue(1, "sample/widgets", "Todo"),
          { kind: "pullRequest", title: "PR 2", url: "https://github.com/sample/widgets/pull/2", repository: "sample/widgets", number: 2, status: "In progress" },
          issue(3, "sample/lib", "Todo"),
          { kind: "draft", title: "Draft idea", url: null, repository: null, number: null, status: null },
        ],
        closedCount: globalThis.closedItems ?? 5,
        truncated: false,
      };
    });
    // 원격 주소의 대소문자가 GitHub 의 이름과 다른 경우이다.
    ipcMain.handle("akra:github-repository", (_event, cwd) => (cwd === "/work/example-app" ? "Sample/Widgets" : null));
  });
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();

  // 팔레트의 이름에는 "linear" 가 없다.
  await page.keyboard.press("ControlOrMeta+KeyK");
  const palette = page.getByTestId("palette");
  await palette.getByRole("textbox").fill("linear");
  check("the palette finds the work panel by a word that is not in its name", (await palette.getByRole("button").count()) === 1);
  await page.keyboard.press("Enter");
  const pulls = page.getByTestId("github-pull");
  await pulls.first().waitFor({ timeout: 10_000 });
  const groups = (await page.getByTestId("github-repository-group").allInnerTexts()).map((text) => [text.split("\n")[0], ...text.match(/PR \d+/g)].join(" "));
  check("PRs are grouped by repository, the open thread's repository first", groups.join("|") === "sample/widgets (4) PR 21 PR 23 PR 24 PR 25|sample/lib (1) PR 22");
  check("a PR says when it changed last", (await pulls.first().innerText()).includes("#21 · 3일"));
  check("the list says that it is not complete", (await page.getByTestId("github-panel").innerText()).includes("오래된 PR 4개는 읽지 않았습니다."));
  check("a PR in conflict says so", (await pulls.filter({ hasText: "충돌" }).allInnerTexts()).join().includes("PR 25"));
  check("a PR with failed CI, open reviews, a new comment, or a conflict can be handed off, a clean PR cannot",
    (await Promise.all([0, 1, 2, 3, 4].map((index) => pulls.nth(index).getByTestId("github-hand-off").count()))).join() === "1,0,1,1,1");
  check("the new comment is told on its PR", (await page.getByTestId("github-new-comments").allInnerTexts()).join() === "새 댓글 1건");
  const headings = () => page.getByTestId("github-panel").locator("h3").allInnerTexts();
  check("my PRs come first when nobody waits for a review", (await headings()).join("|") === "내 PR (5+)|리뷰 요청 (0)");
  await app.evaluate(() => {
    // 지운 계정이 만든 PR 은 작성자가 없다. 그래도 어느 저장소인지 보인다.
    globalThis.reviewRequests = [["sample/lib", "kim"], ["sample/widgets", null]].map(([repository, author]) => ({ number: 31, title: "Asked PR", url: `https://github.com/${repository}/pull/31`, repository, isDraft: false,
      updatedAt: "", author, checks: null, reviewDecision: null, unresolvedThreads: null, newComments: 0, conflict: false }));
  });
  await page.getByTestId("github-panel").getByRole("button", { name: "새로 고침" }).click();
  await pulls.filter({ hasText: "Asked PR" }).first().waitFor();
  check("a review that somebody waits for comes first", (await headings()).join("|") === "리뷰 요청 (2)|내 PR (5+)" && (await pulls.first().innerText()).includes("sample/lib#31 · kim"));
  check("a request without an author still names its repository", (await pulls.nth(1).innerText()).includes("sample/widgets#31"));
  const composer = page.getByTestId("composer-input");
  const waitForDraft = async (text) => {
    const deadline = Date.now() + 10_000;
    while (Date.now() < deadline) {
      if ((await composer.count()) > 0 && (await composer.inputValue()).includes(text)) return true;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    return false;
  };
  await pulls.nth(1).getByTestId("github-hand-off").click();
  check("a review request fills the composer in the folder of its repository", await waitForDraft("https://github.com/sample/widgets/pull/31 을 리뷰해 주세요. 변경은 `gh pr diff 31 --repo sample/widgets` 로 읽으세요.")
    && (await page.locator(".home-pickers").innerText()).includes("/work/example-app"));
  await pulls.nth(0).getByTestId("github-hand-off").click();
  check("a review request without a folder here leaves the folder to choose", await waitForDraft("https://github.com/sample/lib/pull/31 을 리뷰해 주세요.")
    && !(await page.locator(".home-pickers").innerText()).includes("/work/example-app"));
  const asked = await composer.inputValue();
  check("the request forbids changes and holds no text of the PR", asked.split("코드를 고치거나 GitHub 에 글을 남기지 마세요.").length === 3 && !asked.includes("Asked PR"), asked);
  check("a review request is not sent", !gateway.receivedMethods.includes("turn/start"));
  // 읽는 데 몇 초가 걸린다. 그동안, 다시 열 때, 읽지 못했을 때 앞의 목록을 둔다.
  await app.evaluate(() => { globalThis.reviewRequests = []; globalThis.summaryHeld = new Promise((_done, fail) => { globalThis.failSummary = () => fail(new Error("GitHub 로그인이 필요합니다. 터미널에서 `gh auth login` 을 실행한 뒤 새로 고치세요.")); }); });
  await clickTool(page, "work-toggle");
  await page.getByTestId("github-panel").waitFor({ state: "detached" });
  await clickTool(page, "work-toggle");
  await page.getByTestId("github-panel").getByRole("button", { name: "읽는 중…" }).waitFor();
  check("the last list stays while the panel reads again", (await pulls.count()) === 7);
  await app.evaluate(() => globalThis.failSummary());
  await page.getByTestId("github-error").filter({ hasText: "아래는 마지막으로 읽은 목록입니다." }).waitFor();
  check("a failed read keeps the last list", (await pulls.count()) === 7);
  // 앱 안의 터미널에서 로그인한다. 창으로 돌아오는 일이 없어도 목록이 저절로 나온다. 시험은 셸을 열지 않는다.
  await app.evaluate(({ ipcMain }) => {
    ipcMain.removeHandler("akra:terminal-open");
    ipcMain.handle("akra:terminal-open", (_event, { cwd }) => ({ ok: true, id: 1, cwd: cwd ?? "/home/fixture", shell: "fixture" }));
    for (const channel of ["akra:terminal-write", "akra:terminal-resize", "akra:terminal-close"]) ipcMain.removeAllListeners(channel);
    ipcMain.on("akra:terminal-write", (event, id, text) => {
      if (!text.includes("gh auth login")) return;
      // 읽기는 3초 걸리고, 출력은 1.5초마다 이어진다. 알릴 때마다 새로 읽으면 어느 읽기도 끝나지 않는다.
      globalThis.summaryHeld = { then: (done) => setTimeout(done, 3_000) };
      globalThis.output = setInterval(() => event.sender.send("akra:terminal-data", id, "Logged in\r\n"), 1_500);
    });
  });
  await page.getByTestId("gh-login").click();
  await page.getByTestId("github-error").waitFor({ state: "detached" });
  await app.evaluate(() => { clearInterval(globalThis.output); globalThis.summaryHeld = undefined; });
  await page.getByTestId("terminal-toggle").click();
  check("the next read replaces the list", (await pulls.count()) === 5);
  // 닫은 패널이 시작한 읽기가 늦게 끝난다. 그 사이에 다시 연 패널이 읽은 목록을 덮으면 안 된다.
  const reopen = async () => {
    await clickTool(page, "work-toggle");
    await page.getByTestId("github-panel").waitFor({ state: "detached" });
    await clickTool(page, "work-toggle");
    await page.getByTestId("github-panel").waitFor();
  };
  await app.evaluate(() => { globalThis.summaryHeld = new Promise((done) => { globalThis.finishOldSummary = () => done({}); }); });
  await page.getByTestId("github-panel").getByRole("button", { name: "새로 고침" }).click();
  await page.getByTestId("github-panel").getByRole("button", { name: "읽는 중…" }).waitFor();
  await app.evaluate(() => { globalThis.summaryHeld = undefined; globalThis.unreadPulls = 9; });
  await reopen();
  await page.getByText("오래된 PR 9개는 읽지 않았습니다.").waitFor();
  await app.evaluate(() => { globalThis.unreadPulls = 4; globalThis.finishOldSummary(); globalThis.summaryHeld = new Promise(() => undefined); });
  await page.waitForTimeout(300);
  await reopen();
  check("an older answer does not replace a newer list", (await page.getByText("오래된 PR 9개는 읽지 않았습니다.").count()) === 1);
  await app.evaluate(() => { globalThis.summaryHeld = undefined; });
  await reopen();
  await page.getByText("오래된 PR 4개는 읽지 않았습니다.").waitFor();
  await page.getByTestId("projects-toggle").click();
  const panel = page.getByTestId("github-project-panel");
  await panel.getByTestId("github-project-form").waitFor({ timeout: 10_000 });
  await panel.getByLabel("Project").fill("sample/1");
  await panel.getByRole("button", { name: "저장" }).click();
  await panel.getByTestId("github-project-item").first().waitFor({ timeout: 10_000 });

  const filter = panel.getByTestId("github-project-filter");
  check("the filter starts at the open thread's repository, matched without case", (await filter.inputValue()) === "sample/widgets");
  check("the filter lists each repository once", (await filter.locator("option").count()) === 3);
  check("the current repository shows its two items", (await panel.getByTestId("github-project-item").count()) === 2);
  check("items are grouped by status", (await panel.getByTestId("github-project-group").allInnerTexts()).map((text) => text.split("\n")[0]).join(",") === "Todo (1),In progress (1)");
  check("project cards have no URL-only restore action", (await panel.getByTestId("github-project-open-restore").count()) === 0);
  check("closed items are counted", (await panel.innerText()).includes("닫힌 항목 5개"));

  await filter.selectOption({ label: "전체" });
  check("all shows every item with the draft", (await panel.getByTestId("github-project-item").count()) === 4);

  // 다시 읽는 동안에도, 읽지 못해도, 다른 탭에 다녀와도 목록과 고른 저장소와 보던 자리가 남는다.
  const hold = () => app.evaluate(() => { globalThis.projectHeld = new Promise((resolve, reject) => { globalThis.endProject = (error) => error ? reject(new Error(error)) : resolve(); }); });
  const items = panel.getByTestId("github-project-item"), again = panel.getByRole("button", { name: "새로 고침" }), busy = panel.getByRole("button", { name: "읽는 중…" });
  await hold();
  await again.click();
  await busy.waitFor();
  check("the project list stays while it is read again", (await items.count()) === 4);
  await app.evaluate(() => globalThis.endProject("offline"));
  await panel.getByTestId("github-project-error").filter({ hasText: "아래는 마지막으로 읽은 목록입니다." }).waitFor();
  check("a failed read keeps the last project list", (await items.count()) === 4);
  await app.evaluate(() => { globalThis.projectHeld = undefined; globalThis.closedItems = 6; });
  await again.click();
  await panel.getByText("닫힌 항목 6개").waitFor();
  check("a good read replaces the list and removes the error", (await panel.getByTestId("github-project-error").count()) === 0);
  const style = await page.addStyleTag({ content: '[data-testid="github-project-panel"] .work-scroll { flex: none; max-height: 120px; }' });
  await panel.locator(".work-scroll").evaluate((box) => new Promise((done) => { box.addEventListener("scroll", () => requestAnimationFrame(done), { once: true }); box.scrollTop = 60; }));
  await hold();
  await page.getByTestId("github-toggle").click();
  await pulls.first().waitFor();
  await page.getByTestId("projects-toggle").click();
  await busy.waitFor();
  check("coming back shows the same list at the same place", (await items.count()) === 4 && (await filter.inputValue()) === "*" && (await panel.locator(".work-scroll").evaluate((box) => box.scrollTop)) === 60);
  await app.evaluate(() => { globalThis.endProject(); globalThis.projectHeld = undefined; });
  await again.waitFor();
  await style.evaluate((node) => node.remove());


  await filter.selectOption("sample/widgets");
  await panel.getByTestId("github-project-hand-off").first().click();
  check("hand-off fills the composer with the issue", await waitForDraft("Shared body of sample/widgets#1 for /work/example-app"));
  check("hand-off picks the folder of the issue's repository", (await page.locator(".home-pickers").innerText()).includes("/work/example-app"));

  await filter.selectOption("sample/lib");
  await panel.getByTestId("github-project-hand-off").first().click();
  check("hand-off of another repository's issue fills the composer", await waitForDraft("Shared body of sample/lib#3 for no folder"));
  check("hand-off of another repository's issue leaves the folder to choose", !(await page.locator(".home-pickers").innerText()).includes("/work/example-app"));
  check("hand-off does not send the message", !gateway.receivedMethods.includes("turn/start"));

  await page.getByTestId("github-toggle").click();
  await pulls.nth(4).getByTestId("github-hand-off").click();
  check("hand-off of another repository's PR leaves the folder to choose", await waitForDraft("Prompt for https://github.com/sample/lib/pull/22 in null")
    && !(await page.locator(".home-pickers").innerText()).includes("/work/example-app"));
  await pulls.first().getByTestId("github-hand-off").click();
  check("hand-off of a PR picks the folder of its repository", await waitForDraft("Prompt for https://github.com/sample/widgets/pull/21 in /work/example-app\n브랜치: feat/x\n지금 작업 폴더에는 이 브랜치가 없습니다.")
    && (await page.locator(".home-pickers").innerText()).includes("/work/example-app"));
  await page.getByTestId("projects-toggle").click();
  await clickTool(page, "work-toggle");
  await clickTool(page, "work-toggle");
  check("the work panel opens on the source used last", await panel.isVisible());
  await panel.getByTestId("github-project-item").first().waitFor({ timeout: 10_000 });

  await filter.selectOption({ label: "전체" });
  console.log("--- projects panel text ---");
  console.log(await panel.innerText());
  console.log("---------------------------");
  if (process.env.AKRA_QA_SCREENSHOT) {
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].showInactive());
    await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT, animations: "disabled" });
  }

  await panel.getByTestId("github-project-change").click();
  check("change shows the saved project", (await panel.getByLabel("Project").inputValue()) === "sample/1");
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
