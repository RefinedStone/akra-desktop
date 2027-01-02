// 화면 시험: 합쳐진 뒤에 이 PC 에 남은 브랜치를 골라서 지운다. git 은 진짜이고 원격은 이 PC 의 임시 저장소이다. 모델은 부르지 않는다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const base = await mkdtemp(join(tmpdir(), "akra-branch-cleanup-"));
const git = (cwd, ...args) => execFileSync("git", ["-c", "user.name=Tester", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", ...args], { cwd, encoding: "utf8" }).trim();
const origin = join(base, "origin.git"), repository = join(base, "app");
git(base, "init", "-q", "--bare", "-b", "main", origin);
git(base, "clone", "-q", origin, repository);
git(repository, "checkout", "-q", "-b", "main");
git(repository, "commit", "-q", "--allow-empty", "-m", "first");
const long = `feat/${"a-very-long-branch-name-".repeat(6)}end`;
for (const name of ["feat/login", "feat/keep", long]) git(repository, "branch", name);
git(repository, "checkout", "-q", "-b", "feat/mine");
await writeFile(join(repository, "mine.txt"), "mine\n");
git(repository, "add", ".");
git(repository, "commit", "-q", "-m", "mine");
git(repository, "checkout", "-q", "main");
git(repository, "push", "-q", "origin", "main");

const template = (await readFile(new URL("../fake-gateway/fixtures/thread-start.jsonl", import.meta.url), "utf8"))
  .trim().split(/\r?\n/).map((line) => JSON.parse(JSON.parse(line).text)).find((frame) => frame.result?.thread).result.thread;
const refsDigest = () => git(repository, "for-each-ref", "refs/heads").length.toString();
let graphReads = 0;
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING], {
  gitGraph: () => {
    graphReads += 1;
    const head = git(repository, "rev-parse", "HEAD");
    return { repository: true, head, refsDigest: refsDigest(), rows: [], refs: [{ name: "main", kind: "local_branch", target: head, head: true }] };
  },
  gitRefs: () => ({ refsDigest: refsDigest() }),
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [{ ...template, id: "one", name: "one", cwd: repository, turns: [] }], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...template, id: "one", name: "one", cwd: repository, turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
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
  await page.getByTestId("thread-entry").first().click({ timeout: 30_000 });
  // 이름을 아는 사람은 명령 창에서 "브랜치 정리"로 그래프를 연다.
  await page.keyboard.press("ControlOrMeta+k");
  await page.getByTestId("palette").getByRole("textbox").fill("브랜치 정리");
  await page.keyboard.press("Enter");
  const open = page.getByTestId("git-repository-menu");
  await open.click();
  await page.getByTestId("git-repository-menu-list").getByRole("button", { name: "브랜치 정리" }).click();
  const dialog = page.getByTestId("branch-cleanup");
  const choice = (name) => dialog.getByRole("checkbox", { name: new RegExp(name) });
  await choice("feat/login").waitFor();
  assert.equal(await dialog.getByRole("checkbox").count(), 3, "the branch on the screen, the base, and a branch with its own commit are not offered");
  // 합쳐진 PR 이 없으면 사람이 고른다.
  assert.equal(await dialog.getByRole("button", { name: "0개 지우기" }).isDisabled(), true);
  const inside = await dialog.evaluate((node) => [node.scrollWidth <= node.clientWidth, [...node.querySelectorAll("label")].every((label) => label.scrollWidth <= label.clientWidth)]);
  assert.deepEqual(inside, [true, true], "a long name does not push the other columns out");
  await dialog.getByRole("button", { name: "모두 고르기" }).click();
  await choice("feat/keep").uncheck();
  if (process.env.SHOT) {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    await writeFile(process.env.SHOT, Buffer.from(await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64")), "base64"));
  }
  const colors = await dialog.getByRole("button", { name: "2개 지우기" }).evaluate((node) => { const style = getComputedStyle(node); return [style.color, style.backgroundColor]; });
  assert.notEqual(colors[0], colors[1], "the panel does not restyle the button of the dialog");
  const before = graphReads;
  await dialog.getByRole("button", { name: "2개 지우기" }).click();
  await page.getByText("브랜치 2개를 지웠습니다.").waitFor();
  await dialog.waitFor({ state: "detached" });
  assert.deepEqual(git(repository, "for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads").split(/\r?\n/), ["feat/keep", "feat/mine", "main"]);
  for (let wait = 0; graphReads === before && wait < 40; wait += 1) await page.waitForTimeout(100);
  assert.ok(graphReads > before, "the graph is read again");
  assert.equal(await open.evaluate((node) => node === document.activeElement), true, "the focus goes back to the button");
  console.log("PASS the chosen merged branches of this computer are deleted");
} finally {
  await app?.close();
  await gateway.close();
  await rm(base, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
