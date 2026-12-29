// 화면 시험: 변경 패널을 닫거나, 다른 탭이나 다른 대화에 갔다 와도 펼친 파일과 보던 줄이 그대로 있다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

import { _electron as electron } from "playwright-core";

import { drawAlways } from "./fixtures/hiddenWindow.mjs";
import { compare, pickView } from "./fixtures/reviewMenu.mjs";
import * as fake from "../fake-gateway/fakeGateway.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const root = await mkdtemp(join(tmpdir(), "akra-review-place-"));
const run = promisify(execFile);
const gitEnv = { ...Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_"))), GIT_MASTER: "1" };
/** 바뀐 파일 12개가 있는 저장소이다. 한 파일의 diff 가 화면보다 길다. */
const repository = async (name) => {
  const folder = join(root, name);
  await mkdir(folder);
  const git = (...args) => run("git", ["-c", "user.name=Tester", "-c", "user.email=fixture@localhost.invalid", "-c", "commit.gpgsign=false", ...args], { cwd: folder, windowsHide: true, env: gitEnv });
  const files = Array.from({ length: 12 }, (_, index) => `file-${String(index).padStart(2, "0")}.ts`);
  const write = (changed) => Promise.all(files.map((file) => writeFile(join(folder, file),
    Array.from({ length: 80 }, (_, line) => `const ${name}_${file.slice(5, 7)}_${line} = ${changed && line % 2 ? "after" : "before"};`).join("\n") + "\n")));
  await git("init", "-q", "-b", "main");
  await git("config", "core.autocrlf", "false");
  // 이 파일의 diff 는 5,000줄을 넘어서 1,000줄씩 나누어 보인다.
  const long = (word) => writeFile(join(folder, "long.txt"), Array.from({ length: 3000 }, (_, line) => `${word} ${line}`).join("\n") + "\n");
  await write(false);
  await long("before");
  await git("add", ".");
  await git("commit", "-qm", "files");
  await write(true);
  await long("after");
  return folder;
};
const folders = { first: await repository("first"), second: await repository("second") };
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const threads = Object.entries(folders).map(([id, cwd], index) => ({ ...listed, id, name: `대화 ${id}`, cwd, updatedAt: 100 - index }));
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : threads, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...threads.find(({ id }) => id === params.threadId), turns: [] }, cwd: folders[params.threadId] } };
    if (method === "thread/turns/list") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile") };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setContentSize(1400, 900));
  await drawAlways(app);
  const open = (name) => page.getByTestId("thread-entry").filter({ hasText: `대화 ${name}` }).click({ timeout: 30_000 });
  await open("first");
  const toggle = page.getByTestId("review-toggle");
  await toggle.click();
  const file = (name) => page.locator(`[data-git-path="${name}"]`);
  const lines = (name) => file(name).locator("[data-line]");
  await compare(page, "index_worktree");
  for (const name of ["file-01.ts", "file-04.ts", "file-07.ts"]) {
    await file(name).locator("summary").first().click();
    await lines(name).first().waitFor();
  }
  const panel = page.locator(".panel-body");
  /** 패널의 위쪽 끝에서 그 줄까지의 거리이다. */
  const topOf = async (text) => {
    const line = file("file-04.ts").locator("[data-line]").filter({ hasText: text }).first();
    await line.waitFor();
    return (await line.boundingBox()).y - (await panel.boundingBox()).y;
  };
  const LINE = "const first_04_40 = before;";
  await file("file-04.ts").locator("[data-line]").filter({ hasText: LINE }).first().evaluate((line) => line.scrollIntoView({ block: "start" }));
  await panel.evaluate((box) => { box.scrollTop -= 120; });
  await page.waitForTimeout(400);
  const before = await topOf(LINE);
  assert.ok(before > 100 && before < 200, `the line is in view: ${before}px`);

  const opened = () => page.locator("[data-git-path]:has(details[open])").evaluateAll((rows) => rows.map((row) => row.dataset.gitPath));
  const stays = async (when) => {
    await page.getByTestId("review-comparison").waitFor();
    await lines("file-07.ts").first().waitFor();
    await page.waitForTimeout(400);
    assert.deepEqual(await opened(), ["file-01.ts", "file-04.ts", "file-07.ts"], when);
    const now = await topOf(LINE);
    assert.ok(Math.abs(now - before) <= 2, `${when}: the line was at ${before}px and is at ${now}px`);
  };
  await page.getByTestId("right-panel").getByTitle("패널 닫기").click();
  await toggle.click();
  await stays("after the panel closed");
  const tab = (name) => page.locator(".panel-tab-items button").filter({ hasText: name }).first().click();
  await tab("문서");
  await file("file-04.ts").waitFor({ state: "detached" });
  await tab("변경");
  await stays("after another tab");
  console.log("PASS the opened files and the line stay when the panel closes or shows another tab");

  await open("second");
  await file("file-04.ts").waitFor();
  await page.waitForFunction(() => document.querySelectorAll("[data-git-path] details[open]").length === 0);
  await open("first");
  await stays("after another conversation");
  console.log("PASS each folder has its own opened files and place");

  // 파일의 내용이 오기 전에 사람이 움직이면 그 자리에 둔다.
  await app.evaluate(({ ipcMain }) => {
    const read = ipcMain._invokeHandlers.get("akra:git-file-diff");
    const ready = new Promise((resolve) => { globalThis.sendDiffs = resolve; });
    ipcMain.removeHandler("akra:git-file-diff");
    ipcMain.handle("akra:git-file-diff", async (...request) => { await ready; return read(...request); });
  });
  await page.getByTestId("right-panel").getByTitle("패널 닫기").click();
  await toggle.click();
  await file("file-07.ts").locator("details[open]").waitFor();
  await panel.hover();
  await page.mouse.wheel(0, -2000);
  await page.waitForFunction(() => document.querySelector(".panel-body").scrollTop === 0);
  await app.evaluate(() => globalThis.sendDiffs());
  await lines("file-07.ts").first().waitFor();
  await page.waitForTimeout(400);
  assert.equal(await panel.evaluate((box) => box.scrollTop), 0, "late contents do not move the place that the person chose");
  console.log("PASS the place that the person chooses wins over the remembered place");

  // 나누어 보이는 긴 diff 는 보던 쪽도 같다.
  const long = file("long.txt"), box = long.getByTestId("diff-lines");
  const first = () => box.evaluate((lines) => [...lines.querySelectorAll(".diff-line")].find((line) => line.getBoundingClientRect().bottom > lines.getBoundingClientRect().top)?.textContent);
  await long.locator("summary").first().click();
  await long.getByRole("button", { name: "뒤의 1,000줄" }).click();
  await box.evaluate((lines) => { lines.scrollTop = 2000; });
  await page.waitForTimeout(400);
  const read = await first();
  await page.getByTestId("right-panel").getByTitle("패널 닫기").click();
  await toggle.click();
  await box.waitFor();
  await page.waitForTimeout(400);
  assert.equal(await first(), read, "the same page of a long diff");
  console.log("PASS a long diff opens at the page that the person read");

  // 모두 접으면 다시 열어도 접혀 있다.
  await pickView(page, "review-collapse-all");
  await page.getByTestId("right-panel").getByTitle("패널 닫기").click();
  await toggle.click();
  await file("file-04.ts").waitFor();
  assert.deepEqual(await opened(), []);
  console.log("PASS folded files stay folded");
} finally {
  await app?.close();
  await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
