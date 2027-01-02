// 화면 시험: 다른 대화로 간 뒤에 PR 의 CI 가 끝나면 알리고, 누르면 그 대화의 변경 패널을 연다. PR 의 상태는 가짜이고 시계를 빨리 돌린다. 모델은 부르지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, loadReplayTable, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";
import { closeApp } from "./fixtures/closeApp.mjs";

const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const userData = await mkdtemp(join(tmpdir(), "akra-checks-notice-"));
/** Codex 앱이 돌리는 턴이다. 이 app-server 는 그 대화를 열지 않았다. */
let other = null;
const OTHER_CWD = join(userData, "other-app");
const listed = loadReplayTable(APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const gateway = await startFakeGateway(uniqueTestEndpoint(), [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list" && other && !params.archived) return { result: { data: [{ ...listed, id: "other", name: "other app", cwd: OTHER_CWD, status: { type: "notLoaded" }, updatedAt: other.at }], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/turns/list" && params.threadId === "other") return { result: { nextCursor: null, backwardsCursor: null,
      data: [{ id: "t", error: null, items: [], startedAt: other.at, ...(other.runs ? { status: "interrupted", completedAt: null, durationMs: null } : { status: "completed", completedAt: other.at + 5, durationMs: 5_000 }) }] } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  await app.evaluate(({ ipcMain }) => {
    globalThis.checks = "PENDING";
    globalThis.reads = 0;
    ipcMain.removeHandler("akra:git-branch-summary");
    // Codex 앱의 대화는 다른 폴더에 있고, 그 폴더의 PR 은 #8 이다.
    ipcMain.handle("akra:git-branch-summary", (_event, asked) => ++globalThis.reads && ({ ok: true, branch: "feat/x", remoteBranch: "origin/feat/x", repository: "example/app", base: "origin/dev", commits: [], truncated: false,
      pullRequest: { number: JSON.stringify(asked).includes("other-app") ? 8 : 7, title: "Order", url: "https://github.com/example/app/pull/7", state: "OPEN", isDraft: false, baseBranch: "dev", checks: globalThis.checks, openComments: 2 }, pullRequestError: null }));
  });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.evaluate(() => {
    globalThis.notices = [];
    globalThis.Notification = class { static permission = "granted"; constructor(title, { body }) { globalThis.notices.push(`${title}: ${body}`); } close() {} };
  });
  await page.clock.install();
  const thread = page.getByTestId("thread-entry").first(), toast = page.locator(".toast").filter({ hasText: "PR #7" });
  await thread.click();
  await page.getByTestId("top-pr").filter({ hasText: "PR #7" }).waitFor();
  await page.getByTestId("fleet-open").click();
  await page.getByTestId("fleet").waitFor();
  await app.evaluate(() => { globalThis.checks = "FAILURE"; });
  await page.clock.fastForward(61_000);
  await toast.filter({ hasText: "PR #7의 CI가 실패했습니다. 해결할 의견이 2개 있습니다." }).waitFor();
  assert.deepEqual(await page.evaluate(() => globalThis.notices), ["Akra: PR #7의 CI가 실패했습니다. 해결할 의견이 2개 있습니다."]);
  await toast.getByRole("button", { name: "보기" }).click();
  await page.locator(".thread.selected[data-thread-id]").waitFor();
  await page.getByTestId("working-tree").waitFor();
  console.log("PASS checks that end after the user left are told, and the notice opens the changes of that conversation");

  // 이번에는 대화를 보고 있지 않을 때 턴이 끝난다. 화면은 이 폴더를 읽지 않는다.
  await page.getByTestId("fleet-open").click();
  await page.getByTestId("fleet").waitFor();
  const reads = () => app.evaluate(() => globalThis.reads), threadId = await thread.getAttribute("data-thread-id");
  const readAfter = async (count) => { for (let i = 0; i < 100 && await reads() <= count; i += 1) await new Promise((done) => setTimeout(done, 100)); assert.ok(await reads() > count); };
  await app.evaluate(() => { globalThis.checks = "PENDING"; });
  let before = await reads();
  gateway.sendAppServerNotification("thread/status/changed", { threadId, status: { type: "active", activeFlags: [] } });
  await thread.getByRole("img", { name: "진행 중", exact: true }).waitFor();
  gateway.sendAppServerNotification("thread/status/changed", { threadId, status: { type: "idle" } });
  await readAfter(before);
  await app.evaluate(() => { globalThis.checks = "SUCCESS"; });
  before = await reads();
  await page.clock.fastForward(61_000);
  await readAfter(before);
  await page.clock.fastForward(16_000);
  await toast.filter({ hasText: "PR #7의 CI가 모두 통과했습니다." }).waitFor();
  console.log("PASS the checks of a turn that ended while the user was elsewhere are told too");

  // Codex 앱이 PR 을 올리고 턴을 끝냈다. 그 대화는 Akra 에서 연 적이 없다.
  await toast.first().waitFor({ state: "detached", timeout: 60_000 });
  const row = page.getByTestId("thread-entry").filter({ hasText: "other app" });
  // 목록을 읽는 타이머는 시계를 바꾸기 전에 시작했다. 창으로 돌아와도 읽는다.
  const comeBack = () => page.evaluate(() => window.dispatchEvent(new Event("focus")));
  other = { at: Math.floor(await page.evaluate(() => Date.now()) / 1_000), runs: true };
  await comeBack();
  await row.getByRole("img", { name: "진행 중", exact: true }).waitFor();
  await app.evaluate(() => { globalThis.checks = "PENDING"; });
  other = { at: other.at + 1, runs: false };
  before = await reads();
  await comeBack();
  await row.getByRole("img", { name: "진행 중", exact: true }).waitFor({ state: "detached" });
  await readAfter(before);
  await app.evaluate(() => { globalThis.checks = "FAILURE"; });
  await page.clock.fastForward(61_000);
  await page.locator(".toast").filter({ hasText: "PR #8의 CI가 실패했습니다." }).getByRole("button", { name: "보기" }).click();
  await page.locator('.thread.selected[data-thread-id="other"]').waitFor();
  console.log("PASS the checks of a turn that the Codex app ran are told too");
} finally {
  if (app) await closeApp(app);
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
