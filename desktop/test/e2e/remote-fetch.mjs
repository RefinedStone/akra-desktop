// 화면 시험: 격리 공간의 기준을 고르는 곳에서 원격의 새 커밋을 가져온다. git 은 진짜이고 원격은 이 PC 의 임시 저장소이다. 모델은 부르지 않는다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, symlink, utimes, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const base = await mkdtemp(join(tmpdir(), "akra-remote-fetch-"));
const git = (cwd, ...args) => execFileSync("git", ["-c", "user.name=Tester", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", ...args], { cwd, encoding: "utf8" }).trim();
const origin = join(base, "origin.git"), other = join(base, "other"), repository = join(base, "app");
git(base, "init", "-q", "--bare", "-b", "main", origin);
git(base, "clone", "-q", origin, other);
git(other, "checkout", "-q", "-b", "main");
git(other, "commit", "-q", "--allow-empty", "-m", "first");
git(other, "push", "-q", "origin", "main");
// 사람이 링크를 거쳐 연 폴더이다. git 은 실제 경로(`cloned`)로 답한다.
const cloned = join(base, "cloned");
git(base, "clone", "-q", origin, cloned);
await symlink(cloned, repository, "junction");
git(repository, "fetch", "-q", "origin");
const days = Date.now() / 1000 - 8 * 86_400 - 60;
await utimes(join(repository, ".git", "FETCH_HEAD"), days, days);
git(other, "commit", "-q", "--allow-empty", "-m", "second");
git(other, "push", "-q", "origin", "main");
const second = git(other, "rev-parse", "HEAD");
const docs = join(repository, "docs");
await mkdir(docs);

const template = (await readFile(new URL("../fake-gateway/fixtures/thread-start.jsonl", import.meta.url), "utf8"))
  .trim().split(/\r?\n/).map((line) => JSON.parse(JSON.parse(line).text)).find((frame) => frame.result?.thread).result.thread;
const prepared = [];
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING], {
  gitGraph: () => {
    const [head, remote] = git(repository, "rev-parse", "HEAD", "origin/main").split(/\s+/);
    return { repository: true, head, rows: [], refs: [{ name: "main", kind: "local_branch", target: head, head: true }, { name: "origin/main", kind: "remote_branch", target: remote }] };
  },
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : ["listed", "below"].map((id) => ({ ...template, id, name: id, cwd: id === "below" ? docs : repository, turns: [] })), nextCursor: null } };
    if (method === "akra/conversationWorkspace/get") return { result: null };
    if (method === "akra/conversationWorkspace/prepare") {
      prepared.push(params.baseCommit);
      return { error: { code: -32000, message: "여기까지만 시험한다" } };
    }
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(base, "user-data") };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().waitFor();
  const picker = page.getByTestId("home").locator(".home-pickers .picker").first();
  const choose = async (folder) => { await picker.locator(":scope > button").click(); await picker.getByRole("option").filter({ hasText: folder }).filter({ hasNotText: folder === docs ? "폴더 고르기" : docs }).click(); };
  // 저장소의 하위 폴더에서 시작한다. 저장소의 다른 폴더에서 돌던 턴이 끝나면 상태를 다시 읽는다.
  await choose(docs);
  const state = page.getByTestId("home-folder-state");
  await state.getByText("main", { exact: true }).waitFor();
  // 저장소의 맨 위는 브랜치와 함께 읽는다.
  await state.click();
  await page.getByTestId("branch-commits").waitFor();
  gateway.sendAppServerNotification("thread/status/changed", { threadId: "listed", status: { type: "active", activeFlags: [] } });
  const running = page.getByTestId("thread-entry").getByRole("img", { name: "진행 중" });
  await running.waitFor();
  await writeFile(join(docs, "guide.md"), "one\n");
  gateway.sendAppServerNotification("thread/status/changed", { threadId: "listed", status: { type: "idle" } });
  await state.getByText("main · 새 파일 1개", { exact: true }).waitFor();
  await rm(join(docs, "guide.md"));
  await page.getByTestId("review-toggle").click();
  console.log("PASS the start screen reads the folder again after a turn elsewhere in the repository");
  await choose(repository);
  const line = page.getByTestId("remote-fetch");
  await page.getByLabel("작업 위치").selectOption("isolated");
  await line.filter({ hasText: "origin 의 브랜치는 8일 전에 가져온 상태입니다." }).waitFor();

  // 원격에 닿지 못하면 이유를 말하고, 가져온 때는 바뀌지 않는다.
  git(repository, "remote", "set-url", "origin", join(base, "gone.git"));
  await line.getByRole("button", { name: "지금 가져오기" }).click();
  await line.getByRole("alert").filter({ hasText: "가져오지 못했습니다." }).filter({ hasText: "gone.git" }).waitFor();
  assert.match(await line.innerText(), /8일 전에/);
  // 실패하면 git 이 기록을 비운다. 화면을 다시 열면 모른다고 말한다.
  await page.getByLabel("작업 위치").selectOption("existing");
  await page.getByLabel("작업 위치").selectOption("isolated");
  await line.filter({ hasText: "origin 을 언제 가져왔는지 모릅니다." }).waitFor();
  git(repository, "remote", "set-url", "origin", origin);

  await page.getByLabel("기준 브랜치").selectOption({ label: "origin/main" });
  // 가져오는 중에 보내면 가져오기 전의 커밋에서 시작한다. 그래서 끝날 때까지 받지 않는다. 다른 화면에 갔다가 와도 같다.
  await app.evaluate(({ ipcMain }) => {
    const channel = "akra:git-fetch", real = ipcMain._invokeHandlers.get(channel);
    ipcMain.removeHandler(channel);
    ipcMain.handle(channel, async (...args) => { await new Promise((release) => { globalThis.releaseFetch = release; }); return real(...args); });
  });
  await line.getByRole("button", { name: "지금 가져오기" }).click();
  await line.getByRole("button", { name: "가져오는 중…" }).waitFor();
  await page.getByLabel("작업 위치").selectOption("existing");
  await page.getByLabel("작업 위치").selectOption("isolated");
  await page.waitForFunction(() => !document.querySelector('select[aria-label="기준 브랜치"]').disabled);
  await page.getByTestId("composer-input").fill("새 커밋에서 시작한다");
  await page.getByTestId("composer-send").click();
  await page.getByText("원격의 새 커밋을 가져오는 중입니다. 끝난 뒤에 보내세요.").waitFor();
  assert.equal(await page.getByTestId("composer-input").inputValue(), "새 커밋에서 시작한다");
  assert.deepEqual(prepared, []);
  await app.evaluate(() => globalThis.releaseFetch());
  await line.filter({ hasText: "origin 의 브랜치는 방금 가져온 상태입니다." }).waitFor();
  assert.equal(await line.getByRole("alert").count(), 0);
  await page.waitForFunction(() => !document.querySelector('select[aria-label="기준 브랜치"]').disabled);
  assert.equal(await page.getByLabel("기준 브랜치").locator("option:checked").innerText(), "origin/main", "the chosen base stays");
  await page.getByTestId("composer-send").click();
  await page.getByText("여기까지만 시험한다").waitFor();
  assert.deepEqual(prepared, [second], "the isolated space starts from the commit that was just fetched");
  assert.notEqual(git(repository, "rev-parse", "HEAD"), second, "the local branch does not move");
  console.log("PASS an isolated space starts from the commit that was just fetched");

  // 기존 폴더에서 시작하면 그 폴더의 브랜치에 받기까지 한다.
  await page.getByRole("button", { name: "새 스레드로 돌아가기" }).click();
  await page.getByLabel("작업 위치").selectOption("existing");
  const receive = line.getByRole("button", { name: "최신 커밋 받기" });
  await state.getByText("main · 원격에 새 커밋 1개", { exact: true }).waitFor();
  const release = () => app.evaluate(async () => { while (!globalThis.releaseFetch) await new Promise((next) => setTimeout(next, 20)); globalThis.releaseFetch(); globalThis.releaseFetch = null; });
  const click = async () => { await receive.click(); await release(); };
  await app.evaluate(() => { globalThis.releaseFetch = null; });
  gateway.sendAppServerNotification("thread/status/changed", { threadId: "listed", status: { type: "active", activeFlags: [] } });
  await running.waitFor();
  await click();
  await line.getByRole("alert").filter({ hasText: "이 폴더에서 턴이 돌고 있습니다." }).waitFor();
  assert.notEqual(git(repository, "rev-parse", "HEAD"), second, "an agent works in the folder");
  gateway.sendAppServerNotification("thread/status/changed", { threadId: "listed", status: { type: "idle" } });
  await running.waitFor({ state: "detached" });
  if (process.env.SHOT) await writeFile(process.env.SHOT, Buffer.from(await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64")), "base64"));
  await receive.click();
  await page.getByTestId("composer-send").click();
  await page.getByText("원격의 새 커밋을 가져오는 중입니다. 끝난 뒤에 보내세요.").waitFor();
  assert(!gateway.receivedMethods.includes("thread/start"));
  await release();
  await page.getByText("main 브랜치에 새 커밋 1개를 받았습니다.", { exact: true }).waitFor();
  await state.getByText("main", { exact: true }).waitFor();
  assert.equal(git(repository, "rev-parse", "HEAD"), second);
  assert.equal(await line.getByRole("alert").count(), 0);
  await click();
  await page.getByText("main 브랜치는 이미 최신입니다.", { exact: true }).waitFor();
  // 스스로 버린 커밋을 되살리지 않는다.
  const first = git(repository, "rev-parse", "HEAD~1");
  git(repository, "reset", "-q", "--hard", first);
  await click();
  await line.getByRole("alert").filter({ hasText: "main 에서 버린 커밋이 원격에 남아 있습니다." }).waitFor();
  assert.equal(git(repository, "rev-parse", "HEAD"), first);
  // push 하는 곳이 다르면 원격 브랜치와 비교하지 않는다. 뒤에 있어도 최신이라고 말하지 않는다. 누른 뒤에 바꾼다: 화면이 먼저 알면 단추가 "지금 가져오기"이다.
  await receive.click();
  git(repository, "remote", "set-url", "--push", "origin", join(base, "elsewhere.git"));
  await release();
  await line.getByRole("alert").filter({ hasText: "이 브랜치가 최신인지 원격과 비교할 수 없습니다." }).waitFor();
  assert.equal(git(repository, "rev-parse", "HEAD"), first);
  const fetchOnly = line.getByRole("button", { name: "지금 가져오기" });
  await fetchOnly.waitFor();
  git(repository, "remote", "set-url", "--delete", "--push", "origin", "elsewhere");
  git(repository, "merge", "-q", "--ff-only", "origin/main");
  await fetchOnly.click();
  await release();
  await receive.waitFor();
  git(repository, "commit", "-q", "--allow-empty", "-m", "mine");
  git(other, "commit", "-q", "--allow-empty", "-m", "third");
  git(other, "push", "-q", "origin", "main");
  const mine = git(repository, "rev-parse", "HEAD");
  await click();
  await line.getByRole("alert").filter({ hasText: "main 에 이 PC 에만 있는 커밋이 있습니다." }).waitFor();
  assert.equal(git(repository, "rev-parse", "HEAD"), mine);
  console.log("PASS a conversation in the folder itself starts from the newest commit");
} finally {
  await app?.close();
  await gateway.close();
  await rm(base, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
