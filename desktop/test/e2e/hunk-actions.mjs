// 실제 git 과 Electron IPC 를 사용한다. Gateway 대화와 확인 창의 답만 시험에서 제공한다.
import { closeApp } from "./fixtures/closeApp.mjs";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { promisify } from "node:util";
import { _electron as electron } from "playwright-core";
import { openDiffTools, pickFile, pickView, refreshReview } from "./fixtures/reviewMenu.mjs";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "../..");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);
const root = await mkdtemp(join(tmpdir(), "akra-hunk-ui-"));
const run = promisify(execFile);
const git = async (...args) => (await run("git", ["-c", "user.name=Tester", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false", ...args], { cwd: root, windowsHide: true })).stdout;
await git("init", "-q", "-b", "main");
await git("config", "core.autocrlf", "false");
const lines = Array.from({ length: 45 }, (_, index) => `line ${index + 1}`);
const file = join(root, "example.txt");
await writeFile(file, `${lines.join("\n")}\n`);
await git("add", "example.txt");
await git("commit", "-q", "-m", "Initial");
lines[1] = "already staged";
await writeFile(file, `${lines.join("\n")}\n`);
await git("add", "example.txt");
lines[15] = "stage this hunk";
lines[35] = "discard this hunk";
await writeFile(file, `${lines.join("\n")}\n`);
// 바뀐 파일은 12개이다. 앱의 자료와 녹화는 세지 않는다.
await writeFile(join(root, ".git/info/exclude"), "user-data/\nrecording-*.jsonl\n");
for (let index = 1; index <= 11; index += 1) await writeFile(join(root, `new-${index}.txt`), "new\n");

const recordings = [];
for (const [index, source] of [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING].entries()) {
  const target = join(root, `recording-${index}.jsonl`);
  await writeFile(target, (await readFile(source, "utf8")).replaceAll("/work/example-app", root.replaceAll("\\", "/")));
  recordings.push(target);
}
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, recordings);
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "user-data") };
delete env.ELECTRON_RUN_AS_NODE;
const app = await electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"), args: [desktopDir], env });
try {
  await app.evaluate(({ dialog }) => {
    let confirmations = 0;
    dialog.showMessageBox = async () => ({ response: confirmations++ === 0 ? 1 : 0, checkboxChecked: false });
  });
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("review-toggle").click();
  const entry = page.getByTestId("git-file").filter({ hasText: "example.txt" });
  await entry.locator("summary").first().click();
  await entry.getByTestId("snapshot-diff").waitFor();
  await pickFile(page, entry, "git-parts");
  await page.getByTestId("git-hunk-stage").first().waitFor();
  assert.equal(await page.getByTestId("git-hunk").count(), 2);
  // 위 막대의 단추는 다음 할 일과 본 파일의 수를 자르지 않는다.
  const next = page.getByTestId("review-toggle").getByText("다음: 검토 0/12", { exact: true });
  assert.ok(await next.evaluate((element) => element.scrollWidth <= element.clientWidth), "the number of files is not cut");
  // 덩어리는 문법 색과 좌우 비교가 있는 표시로 그린다 (P-12). 기본은 좌우 비교이고, 버튼이 한 줄 보기로 바꾼다.
  const firstHunk = page.getByTestId("git-hunk").first();
  await firstHunk.locator('[data-diff-style="split"]').waitFor();
  await firstHunk.getByText("stage this hunk").waitFor();
  await pickView(page, "diff-style-toggle");
  await firstHunk.locator('[data-diff-style="unified"]').waitFor();
  await pickView(page, "diff-style-toggle");
  await firstHunk.locator('[data-diff-style="split"]').waitFor();
  if (process.env.AKRA_QA_SCREENSHOT) {
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].showInactive());
    await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT, animations: "disabled" });
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setSize(1000, 800));
    await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT.replace(".png", "-compact.png"), animations: "disabled" });
    await page.getByTitle("밝은 화면 / 어두운 화면", { exact: true }).click();
    await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT.replace(".png", "-compact-dark.png"), animations: "disabled" });
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setSize(1200, 800));
    await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT.replace(".png", "-dark.png"), animations: "disabled" });
  }
  // 한 부분을 스테이지해도 파일과 남은 부분이 그대로 있다. 이어서 고를 수 있게 다음 부분의 단추로 간다.
  const diff = entry.getByTestId("snapshot-diff");
  await openDiffTools(page, entry);
  await entry.getByLabel("고를 첫 줄").fill("16");
  await entry.getByLabel("고를 끝 줄").fill("16");
  await entry.getByRole("button", { name: "이 줄 보기" }).click();
  await entry.getByTestId("snapshot-context").waitFor();
  await diff.evaluate((element) => { element.dataset.kept = "1"; });
  await page.getByTestId("git-hunk-stage").first().click();
  await page.getByText("스테이지 전 변경 · 1개", { exact: true }).waitFor();
  await page.waitForFunction(() => document.activeElement?.dataset.testid === "git-hunk-stage");
  assert.equal(await diff.getAttribute("data-kept"), "1", "the same content keeps its place");
  assert.equal(await entry.getByLabel("고를 첫 줄").inputValue(), "16");
  await entry.getByTestId("snapshot-context").waitFor();
  const staged = await git("diff", "--cached");
  assert.ok(staged.includes("+already staged"));
  assert.ok(staged.includes("+stage this hunk"));
  assert.ok(!staged.includes("+discard this hunk"));
  // 편집기에서 바꾼 내용은 창으로 돌아올 때 보인다. 더한 줄과 지운 줄의 수가 같아도 그렇다.
  await page.evaluate(() => { const real = window.setTimeout.bind(window); window.setTimeout = (run, wait, ...rest) => real(run, wait > 10_000 && wait <= 15_000 ? 50 : wait, ...rest); });
  await writeFile(file, (await readFile(file, "utf8")).replace("discard this hunk", "discard this line"));
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await diff.getByText("discard this line").first().waitFor();
  await page.getByTestId("git-hunk").getByText("discard this line").first().waitFor();
  // 앱 안의 터미널에서 한 일도 보인다. 그때는 창으로 돌아오는 일이 없다. 시험은 셸을 열지 않는다.
  await app.evaluate(({ ipcMain }) => {
    ipcMain.removeHandler("akra:terminal-open");
    ipcMain.handle("akra:terminal-open", (_event, { cwd }) => ({ ok: true, id: 1, cwd, shell: "fixture" }));
    for (const channel of ["akra:terminal-write", "akra:terminal-resize", "akra:terminal-close"]) ipcMain.removeAllListeners(channel);
    ipcMain.on("akra:terminal-write", (event, id, text) => { if (text.includes("\r")) event.sender.send("akra:terminal-data", id, "done"); });
  });
  await page.getByTestId("terminal-toggle").click();
  await page.getByTestId("terminal-dock").locator(".xterm-helper-textarea").waitFor({ state: "attached" });
  await writeFile(file, (await readFile(file, "utf8")).replace("discard this line", "discard the line"));
  await page.getByTestId("terminal-dock").locator(".xterm-helper-textarea").press("Enter");
  await diff.getByText("discard the line").first().waitFor();
  await writeFile(file, (await readFile(file, "utf8")).replace("discard the line", "discard this line"));
  await page.getByTestId("terminal-dock").locator(".xterm-helper-textarea").press("Enter");
  await diff.getByText("discard this line").first().waitFor();
  await page.getByTestId("terminal-toggle").click();
  // 새 내용을 읽는 동안에는 앞의 내용이 보인다. 그때 "봤음" 을 눌러도 보지 않은 새 내용은 본 것이 되지 않는다.
  const mark = entry.getByTestId("git-file-reviewed");
  await app.evaluate(({ ipcMain }) => {
    const channel = "akra:git-file-diff", read = ipcMain._invokeHandlers.get(channel);
    globalThis.diffsHeld = 0;
    const held = new Promise((done) => { globalThis.finishDiffs = done; });
    ipcMain.removeHandler(channel);
    ipcMain.handle(channel, async (...args) => { globalThis.diffsHeld += 1; await held; return read(...args); });
  });
  await writeFile(file, (await readFile(file, "utf8")).replace("discard this line", "discard that line"));
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  for (let i = 0; i < 100 && await app.evaluate(() => globalThis.diffsHeld) === 0; i += 1) await page.waitForTimeout(50);
  await diff.getByText("discard this line").first().waitFor();
  await mark.click();
  await entry.locator('[data-testid="git-file-reviewed"][aria-pressed="true"]').waitFor();
  await app.evaluate(() => globalThis.finishDiffs());
  await entry.locator('[data-testid="git-file-reviewed"][aria-pressed="false"]').waitFor();
  await entry.locator("summary").first().click();
  await diff.getByText("discard that line").first().waitFor();
  await pickFile(page, entry, "git-parts");
  await page.getByTestId("git-hunk").getByText("discard that line").first().waitFor();
  assert.equal(await page.getByTestId("git-hunk").count(), 1);
  // 클릭 전에 비활성화와 재활성화를 구독한다. 재활성화가 취소 응답의 완료이다.
  const cancellationFinished = page.getByTestId("git-hunk-discard").evaluate((button) => {
    return new Promise((resolve, reject) => {
      const signal = AbortSignal.timeout(5000);
      let wasDisabled = false;
      const observer = new MutationObserver(() => {
        wasDisabled ||= button.disabled;
        if (wasDisabled && !button.disabled) {
          observer.disconnect();
          resolve();
        }
      });
      signal.addEventListener("abort", () => { observer.disconnect(); reject(signal.reason); }, { once: true });
      observer.observe(button, { attributes: true, attributeFilter: ["disabled"] });
    });
  });
  await page.getByTestId("git-hunk-discard").click();
  await cancellationFinished;
  assert.ok((await readFile(file, "utf8")).includes("discard that line"));
  await page.getByTestId("git-hunk-discard").click();
  await page.getByTestId("git-hunks").waitFor({ state: "detached" });
  assert.equal(await git("diff", "--", "example.txt"), "");
  assert.equal(await git("diff", "--cached"), staged);
  // 스테이지한 뒤 작업 파일을 HEAD 로 되돌리면 HEAD 기준 diff 는 비어 있다. 스테이지 전 변경은 그래도 부분으로 다룬다.
  await writeFile(file, await git("show", "HEAD:example.txt"));
  await refreshReview(page);
  await page.getByTestId("git-hunk").first().waitFor();
  await entry.getByTestId("snapshot-diff").waitFor({ state: "detached" });
  console.log("PASS hunk stage preserves earlier staged content; cancel keeps the hunk; discard changes only the chosen unstaged hunk");
} finally {
  await closeApp(app);
  await gateway.close();
  // Windows may release directory handles shortly after the child has exited.
  await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 250 });
}
