// 화면 시험: 원격 브랜치에만 있는 커밋을 변경 패널이 말하고, 받거나 초안에 부탁한다. git 은 진짜이고 원격은 이 PC 의 임시 저장소이다. 모델은 부르지 않는다.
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
const base = await mkdtemp(join(tmpdir(), "akra-remote-ahead-"));
const gitEnv = { ...isolatedGitEnvironment(), GIT_MASTER: "1" };
const git = (cwd, ...args) => execFileSync("git", ["-c", "user.name=Tester", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false", ...args],
  { cwd, encoding: "utf8", windowsHide: true, env: gitEnv }).trim();
const save = async (cwd, path, text, ...more) => {
  await writeFile(join(cwd, path), `${text}\n`);
  git(cwd, "add", ".");
  git(cwd, "commit", "-q", "-m", text, ...more);
};
const origin = join(base, "origin.git"), other = join(base, "other"), repository = join(base, "app");
await mkdir(other);
git(base, "init", "-q", "--bare", origin);
git(other, "init", "-q", "-b", "feat/x");
git(other, "remote", "add", "origin", origin);
await save(other, "shared.txt", "first");
git(other, "push", "-q", "-u", "origin", "feat/x");
git(base, "clone", "-q", "-b", "feat/x", origin, repository);
await save(other, "shared.txt", "second");
await save(other, "shared.txt", "third");
git(other, "push", "-q");
git(repository, "fetch", "-q");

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
  await app.evaluate(({ dialog }) => { dialog.showMessageBox = async () => ({ response: 0, checkboxChecked: false }); });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("review-toggle").click();
  const line = page.getByTestId("remote-ahead"), push = page.getByTestId("branch-push");

  await line.filter({ hasText: "origin/feat/x 에 이 브랜치에 없는 커밋이 2개 있습니다." }).waitFor();
  assert.equal(await push.count(), 0, "there is nothing to push");
  await line.getByRole("button", { name: "받기" }).click();
  await line.waitFor({ state: "detached" });
  assert.equal(git(repository, "rev-parse", "HEAD"), git(other, "rev-parse", "HEAD"));
  assert.equal((await readFile(join(repository, "shared.txt"), "utf8")).trim(), "third");
  console.log("PASS commits that only the remote branch has are received with one click");

  // 다른 곳에서 올린 커밋을 아직 모른다. push 가 거절되면 그 커밋을 가져와서 다음에 할 일을 보인다.
  await save(other, "theirs.txt", "theirs");
  git(other, "push", "-q");
  await save(repository, "mine.txt", "mine");
  await refreshReview(page);
  await push.waitFor();
  assert.equal(await line.count(), 0);
  // 다른 창에서 일하는 동안 실패했다. 돌아와서 읽을 때까지 남는다.
  await page.evaluate(() => { document.hasFocus = () => false; });
  await push.click();
  const notice = page.locator(".toast").filter({ hasText: "push 실패: origin 의 feat/x 에 이 브랜치에 없는 커밋이 있어서 올리지 않았습니다." });
  await notice.waitFor();
  await page.waitForTimeout(7_500); // 보고 있었으면 6.5초 뒤에 사라진다.
  assert.equal(await notice.count(), 1, "a failure stays while the user works in another window");
  await notice.getByRole("button", { name: "알림 닫기" }).click();
  await notice.waitFor({ state: "detached" });
  await page.evaluate(() => { delete document.hasFocus; });
  await line.filter({ hasText: "커밋이 1개 있습니다. 합친 뒤에 push 할 수 있습니다." }).waitFor();
  assert.equal(await push.isDisabled(), true);
  assert.equal(await page.getByRole("button", { name: "push 버튼으로 이동" }).count(), 0, "the next step does not lead to a button that cannot be used");
  await line.getByRole("button", { name: "합치기를 초안에 넣기" }).click();
  const draft = await page.getByTestId("composer-input").inputValue();
  assert.match(draft, /app 의 feat\/x 브랜치에 origin\/feat\/x 의 새 커밋 1개를 합쳐 주세요\./);
  await page.waitForFunction(() => document.activeElement?.dataset.testid === "composer-input");
  console.log("PASS a refused push shows the commits of the remote and offers to merge them");

  git(repository, "pull", "-q", "--rebase");
  git(repository, "push", "-q");
  await save(repository, "mine.txt", "again", "--amend");
  await refreshReview(page);
  await line.filter({ hasText: "이 브랜치가 버린 커밋 1개가 origin/feat/x 에 남아 있습니다." }).waitFor();
  assert.equal(await line.getByRole("button").count(), 0, "merging would bring the replaced commit back");
  // 버리기만 해서 올릴 것이 없어도 받으라고 하지 않는다.
  git(repository, "reset", "-q", "--hard", "origin/feat/x~1");
  await refreshReview(page);
  await push.waitFor({ state: "detached" });
  await line.filter({ hasText: "이 브랜치가 버린 커밋 1개가" }).waitFor();
  assert.equal(await line.getByRole("button").count(), 0);
  git(other, "pull", "-q");
  await save(other, "theirs.txt", "more");
  git(other, "push", "-q");
  git(repository, "fetch", "-q");
  await refreshReview(page);
  await line.filter({ hasText: "커밋이 2개 있습니다. 그 가운데 1개는 이 브랜치가 버린 것입니다." }).waitFor();
  assert.equal(await line.getByRole("button").count(), 0);
  console.log("PASS commits that this branch dropped are told apart from new commits of the remote");

  // 창으로 돌아오면 다시 읽는다. 방금 읽었으면 읽지 않으므로 시계를 앞으로 돌린다.
  await page.evaluate(() => { const real = Date.now; window.comeBack = () => { const shift = Date.now() - real() + 20_000; Date.now = () => real() + shift; window.dispatchEvent(new Event("focus")); }; });
  const file = page.getByTestId("working-tree").getByText("note.txt", { exact: true });
  await writeFile(join(repository, "note.txt"), "note\n");
  await refreshReview(page);
  await file.waitFor();
  const row = await file.elementHandle();
  await save(other, "theirs.txt", "even more");
  git(other, "push", "-q");
  git(repository, "fetch", "-q");
  await page.evaluate(() => window.comeBack());
  await line.filter({ hasText: "커밋이 3개 있습니다." }).waitFor();
  assert.equal(await row.evaluate((element) => element.isConnected), true, "the file list, its open diffs, and its position stay");
  // 편집기에서 고쳤거나 터미널에서 커밋했으면 파일 목록도 틀리다.
  await writeFile(join(repository, "from-editor.txt"), "note\n");
  await page.evaluate(() => window.comeBack());
  await page.getByTestId("working-tree").getByText("from-editor.txt", { exact: true }).waitFor();
  await save(repository, "note.txt", "from the terminal");
  await page.evaluate(() => window.comeBack());
  await page.getByTestId("working-tree-empty").waitFor();
  await push.waitFor();
  console.log("PASS coming back to the window shows what happened outside and keeps the file list when it is still right");

  // 기준 브랜치가 앞섰다. PR 을 만들기 전에 충돌할 파일을 말한다.
  git(repository, "fetch", "-q");
  git(repository, "reset", "-q", "--hard", "origin/feat/x");
  const conflict = page.getByTestId("base-conflict"), baseText = page.getByTestId("branch-base");
  git(other, "checkout", "-q", "-b", "main", git(other, "rev-list", "--max-parents=0", "HEAD"));
  await save(other, "unrelated.txt", "clean");
  git(other, "push", "-q", "-u", "origin", "main");
  git(repository, "fetch", "-q");
  await refreshReview(page);
  await baseText.filter({ hasText: "기준 origin/main 에 새 커밋 1개" }).waitFor();
  assert.equal(await conflict.count(), 0, "a clean merge needs no line");
  const long = `components-${"with-a-long-name-".repeat(6)}total.tsx`;
  for (const path of [long, "b.txt", "c.txt"]) await save(repository, path, "mine");
  for (const path of ["shared.txt", long, "b.txt", "c.txt"]) await save(other, path, "theirs");
  git(other, "push", "-q");
  git(repository, "fetch", "-q");
  await refreshReview(page);
  await baseText.filter({ hasText: "기준 origin/main 에 새 커밋 5개" }).waitFor();
  await conflict.filter({ hasText: `지금 origin/main 와 합치면 파일 4개가 충돌합니다: b.txt, c.txt, ${long} 외 1개` }).waitFor();
  assert.equal(await conflict.evaluate((row) => row.scrollWidth <= row.clientWidth), true, "a long file name wraps");
  assert.equal(git(repository, "status", "--porcelain"), "", "trying the merge does not touch the folder");
  await conflict.getByRole("button", { name: "충돌 고치기를 초안에 넣기" }).click();
  assert.match(await page.getByTestId("composer-input").inputValue(), /app 의 feat\/x 브랜치를 origin\/main 와 합치면 파일 4개가 충돌합니다: .* 합치고 충돌을 고쳐 주세요\. push 는 하지 마세요\./);
  console.log("PASS the panel says how far the base moved and which files would conflict");
} finally {
  if (app) await closeApp(app);
  await gateway.close();
  await rm(base, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
