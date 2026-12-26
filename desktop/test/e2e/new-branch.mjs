// 화면 시험: PR 을 받는 브랜치에서 하던 일을 변경 패널에서 새 브랜치로 옮긴다. git 은 진짜이고 원격은 이 PC 의 임시 저장소이다. 모델은 부르지 않는다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";
import { closeApp } from "./fixtures/closeApp.mjs";
import { isolatedGitEnvironment } from "./fixtures/isolatedGit.ts";
import { refreshReview } from "./fixtures/reviewMenu.mjs";

const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const base = await mkdtemp(join(tmpdir(), "akra-new-branch-"));
const gitEnv = { ...isolatedGitEnvironment(), GIT_MASTER: "1" };
const git = (cwd, ...args) => execFileSync("git", ["-c", "user.name=Tester", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false", ...args],
  { cwd, encoding: "utf8", windowsHide: true, env: gitEnv }).trim();
const save = async (cwd, path, text, ...more) => {
  await writeFile(join(cwd, path), `${text}\n`);
  git(cwd, "add", ".");
  git(cwd, "commit", "-q", "-m", text, ...more);
};
const origin = join(base, "origin.git"), repository = join(base, "app");
await mkdir(repository);
git(base, "init", "-q", "--bare", "-b", "dev", origin);
git(repository, "init", "-q", "-b", "dev");
git(repository, "remote", "add", "origin", origin);
await save(repository, "shared.txt", "first");
git(repository, "push", "-q", "-u", "origin", "dev");
git(repository, "remote", "set-head", "origin", "dev");

const recordings = [];
for (const [index, source] of [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING].entries()) {
  const recording = join(base, `gateway-${index}.jsonl`);
  await writeFile(recording, (await readFile(source, "utf8")).replaceAll("/work/example-app", repository.replaceAll("\\", "/")));
  recordings.push(recording);
}
const gateway = await startFakeGateway(uniqueTestEndpoint(), recordings);
const env = { ...isolatedGitEnvironment(), AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(base, "user-data") };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  // push 의 확인 창이다. 원격은 이 PC 의 임시 저장소이다.
  await app.evaluate(({ dialog, ipcMain }) => {
    dialog.showMessageBox = async () => ({ response: 0, checkboxChecked: false });
    // GitHub 저장소에서 `dev` 가 PR 을 받는다. 나머지는 진짜 git 이 읽은 그대로이다. gh 는 부르지 않는다.
    const channel = "akra:git-branch-summary", read = ipcMain._invokeHandlers.get(channel);
    ipcMain.removeHandler(channel);
    ipcMain.handle(channel, async (...args) => {
      const summary = await read(...args);
      const merged = globalThis.mergedHead && summary.headOid === globalThis.mergedHead;
      return { ...summary, repository: "sample/app", ...(summary.branch === "dev" ? { landing: true } : merged ? { returnTo: { name: "dev", root: args[1] }, hasUnpushedCommits: null,
        pullRequest: { number: 7, title: "Two", url: "https://github.com/sample/app/pull/7", state: "MERGED", isDraft: false, baseBranch: "dev", headOid: globalThis.mergedHead, checks: "SUCCESS" } } : {}) };
    });
  });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("review-toggle").click();
  const shot = async (path) => {
    await page.evaluate(async () => { for (let i = 0; i < 4; i += 1) await new Promise(requestAnimationFrame); });
    await writeFile(path, Buffer.from(await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64")), "base64"));
  };
  const panel = page.getByTestId("working-tree"), delivery = page.getByTestId("delivery-progress"), form = page.getByTestId("new-branch");
  const branch = () => git(repository, "symbolic-ref", "--short", "HEAD");
  const step = (label) => delivery.locator('[aria-current="step"]').getByText(label, { exact: true }).waitFor();

  await panel.getByTestId("working-tree-empty").waitFor();
  await panel.getByTestId("branch-commits").waitFor();
  assert.equal(await delivery.count() + await form.count(), 0, "a clean landing branch has nothing to deliver");

  await writeFile(join(repository, "shared.txt"), "changed\n");
  await writeFile(join(repository, "staged.txt"), "staged\n");
  git(repository, "add", "staged.txt");
  await refreshReview(page);
  await panel.getByTestId("git-file-reviewed").first().click();
  await panel.locator('[data-testid="git-file-reviewed"][aria-pressed="true"]').waitFor();
  await panel.locator('[data-testid="git-file-reviewed"][aria-pressed="false"]').click();
  await step("브랜치");
  await form.getByText("dev 는 PR 을 받는 브랜치입니다. 하던 일을 새 브랜치로 옮기면 PR 을 만들 수 있습니다.", { exact: true }).waitFor();
  if (process.env.SHOT) await shot(process.env.SHOT);
  await delivery.getByRole("button", { name: "새 브랜치 이름으로 이동" }).click();
  await page.keyboard.type("dev");
  await page.keyboard.press("Enter");
  await form.getByRole("alert").getByText("이 저장소에 dev 브랜치가 이미 있습니다.").waitFor();
  assert.equal(branch(), "dev");
  await form.getByLabel("새 브랜치 이름").fill("feat/one");
  await form.getByRole("button", { name: "새 브랜치로 옮기기" }).click();
  await page.getByText("feat/one 브랜치로 옮겼습니다.", { exact: true }).waitFor();
  await form.waitFor({ state: "detached" });
  await step("커밋");
  assert.equal(branch(), "feat/one");
  assert.equal(git(repository, "status", "--porcelain"), "M shared.txt\nA  staged.txt");
  assert.equal(await panel.getByLabel("커밋 메시지").evaluate((field) => document.activeElement === field), true, "the next place is the commit message");
  console.log("PASS the changes on the landing branch move to a new branch before the commit");

  // 이미 그 브랜치에 커밋했다. 커밋도 옮기고, 떠난 브랜치는 원격의 자리로 되돌린다.
  git(repository, "stash", "-q", "-u");
  git(repository, "switch", "-q", "dev");
  await save(repository, "mine.txt", "mine");
  const mine = git(repository, "rev-parse", "HEAD");
  await refreshReview(page);
  await step("브랜치");
  await form.getByText("push 전 커밋도 옮기고, dev 는 origin/dev 로 되돌립니다.").waitFor();
  await form.getByLabel("새 브랜치 이름").fill("feat/two");
  await page.keyboard.press("Enter");
  await page.getByText("feat/two 브랜치로 옮겼습니다. dev 는 origin/dev 로 되돌렸습니다.", { exact: true }).waitFor();
  await step("push");
  assert.deepEqual([branch(), git(repository, "rev-parse", "HEAD"), git(repository, "rev-parse", "dev")], ["feat/two", mine, git(repository, "rev-parse", "origin/dev")]);
  console.log("PASS unpushed commits move too, and the old branch goes back to its remote");

  // GitHub 에서 병합됐다. 터미널 없이 새 dev 로 돌아간다.
  git(repository, "push", "-q", "origin", "feat/two:dev");
  git(repository, "update-ref", "refs/remotes/origin/dev", "dev");
  await app.evaluate((_electron, head) => { globalThis.mergedHead = head; }, mine);
  await refreshReview(page);
  await delivery.getByRole("button", { name: "최신 dev 브랜치로 돌아가기", exact: true }).click();
  await page.getByText('폴더를 최신 dev 브랜치로 되돌렸습니다. 남은 feat/two 브랜치는 그래프의 "브랜치 정리"에서 지울 수 있습니다.', { exact: true }).waitFor();
  await delivery.waitFor({ state: "detached" });
  assert.deepEqual([branch(), git(repository, "rev-parse", "HEAD")], ["dev", mine]);
  await app.evaluate(() => { globalThis.mergedHead = null; });
  console.log("PASS a merged branch is left for the newest base");

  // 브랜치가 없으면 커밋할 수 없다. 터미널로 보내지 않고 여기서 만든다.
  git(repository, "switch", "-q", "--detach", "dev");
  await writeFile(join(repository, "shared.txt"), "detached\n");
  await refreshReview(page);
  await panel.locator('[data-testid="git-file-reviewed"][aria-pressed="false"]').click();
  await step("브랜치");
  await form.getByText("지금은 브랜치가 없습니다.").waitFor();
  await form.getByLabel("새 브랜치 이름").fill("feat/three");
  await page.keyboard.press("Enter");
  await panel.getByLabel("커밋 메시지").waitFor();
  assert.equal(branch(), "feat/three");
  console.log("PASS a commit without a branch gets one in the panel");

  // 새 스레드 화면은 고른 폴더의 지금 상태를 말한다. 대화를 열지 않고 정리할 수 있다.
  await page.getByTestId("review-toggle").click();
  await panel.waitFor({ state: "detached" });
  await page.getByTestId("new-folder-thread").click();
  const state = page.getByTestId("home-folder-state");
  await state.getByText("feat/three · 바뀐 파일 1개", { exact: true }).waitFor();
  await state.click();
  await panel.getByTestId("git-file-reviewed").waitFor();
  assert.equal(await panel.getByTestId("review-folders").count(), 0, "the folders of the last conversation are not shown here");
  if (process.env.SHOT_HOME) await shot(process.env.SHOT_HOME);
  // 고른 줄은 새 스레드의 초안으로 간다. 화면에 없는 마지막 대화의 초안이 아니다.
  await panel.locator('[data-git-path="shared.txt"] summary').first().click();
  await panel.locator('[data-additions] [data-column-number="1"]').click();
  await panel.getByTestId("diff-quote").click();
  await page.waitForFunction(() => document.querySelector('[data-testid="home"] [data-testid="composer-input"]')?.value.includes("shared.txt"));
  await panel.getByLabel("커밋 메시지").fill("three");
  await panel.getByRole("button", { name: /모두 스테이지/ }).click();
  await panel.getByRole("button", { name: /^스테이지한 1개 커밋$/ }).click();
  await state.getByText("feat/three", { exact: true }).waitFor();
  assert.equal(git(repository, "log", "-1", "--format=%s"), "three");
  await page.getByLabel("작업 위치").selectOption("isolated");
  await state.waitFor({ state: "detached" });
  console.log("PASS the start screen names the state of the folder and opens its changes");
} finally {
  if (app) await closeApp(app);
  await gateway.close();
  await rm(base, { recursive: true, force: true, maxRetries: 5, retryDelay: 250 });
}
