import { clickTool } from "./fixtures/toolMenu.mjs";
import assert from "node:assert/strict";
import { once } from "node:events";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, utimes, writeFile } from "node:fs/promises";
import { createConnection } from "node:net";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import {
  APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint,
} from "../fake-gateway/fakeGateway.ts";
import { compare, pickFile } from "./fixtures/reviewMenu.mjs";

// Run against the native binary for this tree on Windows or macOS.
assert.ok(["win32", "darwin"].includes(process.platform));
assert.ok(process.env.AKRA_GATEWAY_BIN, "AKRA_GATEWAY_BIN must point to the native Gateway");
const desktop = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const root = await mkdtemp(join(tmpdir(), "akra-agent-e2e-"));
const repository = join(root, "repo");
const secondRepo = join(root, "second-repo");
const secondThread = { id: "secondary-review-thread", name: "Second review repository", preview: "", cwd: secondRepo.replaceAll("\\", "/"), updatedAt: 1 };
await mkdir(repository);
await mkdir(secondRepo);
execFileSync("git", ["init", "-q", "-b", "main", repository], { windowsHide: true });
execFileSync("git", ["init", "-q", "-b", "main", secondRepo], { windowsHide: true });
execFileSync("git", ["-C", repository, "remote", "add", "origin", "https://github.com/example/desktop-agent-fixture.git"], { windowsHide: true });
const privateFile = join(repository, "private-review-file.txt");
const unchangedFile = join(repository, "unchanged.txt");
await writeFile(privateFile, "first line\nold content\nthird line\n");
await writeFile(unchangedFile, "unchanged\n");
execFileSync("git", ["-C", repository, "add", "--", "private-review-file.txt", "unchanged.txt"], { windowsHide: true });
execFileSync("git", ["-C", repository, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
  "-c", "commit.gpgSign=false", "commit", "-qm", "fixture"], { windowsHide: true });
await writeFile(privateFile, "first line\nprivate new content\nthird line\n");
const recordings = await Promise.all([APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING].map(async (source, index) => {
  const copy = join(root, "recording-" + index + ".jsonl");
  const records = (await readFile(source, "utf8")).replaceAll("/work/example-app", repository.replaceAll("\\", "/"))
    .split(/\r?\n/).filter(Boolean).map((line) => {
      if (index !== 0) return line;
      const record = JSON.parse(line);
      const frame = JSON.parse(record.text);
      if (!Array.isArray(frame.result?.data)) return line;
      frame.result.data.push(secondThread);
      return JSON.stringify({ ...record, text: JSON.stringify(frame) });
    });
  await writeFile(copy, records.join("\n") + "\n");
  return copy;
}));
const resumeFixture = (await readFile(recordings[1], "utf8")).split(/\r?\n/).filter(Boolean)
  .map((line) => JSON.parse(JSON.parse(line).text)).find((frame) => frame.result?.thread)?.result;
assert.ok(resumeFixture);
const gateway = await startFakeGateway(uniqueTestEndpoint(), recordings, {
  appServer(method, params) {
    if ((method === "thread/resume" || method === "thread/read") && params.threadId === secondThread.id) {
      return { result: { ...resumeFixture, cwd: secondThread.cwd, thread: { ...resumeFixture.thread, ...secondThread, turns: [] } } };
    }
    if (method === "thread/turns/list" && params.threadId === secondThread.id) return { result: { data: [], nextCursor: null } };
  },
  issue(method) {
    if (method === "akra/issue/readinessBarrier") return { ok: true };
    if (method !== "akra/issue/create/open") throw new Error("the issue draft is never published");
    return {
      repository: { provider: "github", serverId: "github.com", repositoryId: "R_fixture", projectScope: { workspaceDir: repository } },
      intent: { intentId: "fixture-draft", state: "prepared", created: null, sharedCopy: null, restoreLinkRequired: false, restoreLinkFinalized: false, predecessorIntentId: null },
      title: "", body: "", template: { status: "resolved", path: null, reason: null, requiredInputs: [], unsupportedInputs: [] }, requiredSections: [],
      spanActions: { secret: "remove", name: "restorable_mask", path: "restorable_mask", log: "restorable_mask" },
    };
  },
});
const env = {
  ...process.env,
  AKRA_HOME: join(root, "home"),
  AKRA_DESKTOP_USER_DATA: join(root, "profile"),
  AKRA_GATEWAY_ENDPOINT: gateway.endpoint,
};
delete env.ELECTRON_RUN_AS_NODE;
delete env.AKRA_DESKTOP_HIDDEN;

let app;
const clients = [];
async function awaitValue(read) {
  const end = Date.now() + 8_000;
  for (;;) {
    const value = await read();
    if (value) return value;
    assert.ok(Date.now() < end, "timed out waiting for Desktop pairing");
    await new Promise((resolveValue) => setTimeout(resolveValue, 30));
  }
}

try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktop], env });
  await app.evaluate(({ dialog, clipboard, ipcMain }) => {
    globalThis.testPairing = {};
    globalThis.reviewLookups = [];
    globalThis.reviewLookupCwds = [];
    for (const channel of ["akra:github-summary", "akra:github-project", "akra:github-repository"]) ipcMain.removeHandler(channel);
    ipcMain.handle("akra:github-summary", () => ({ login: "fixture", myPullRequests: [], reviewRequests: [] }));
    ipcMain.handle("akra:github-repository", () => "example/desktop-agent-fixture");
    ipcMain.handle("akra:github-project", () => ({ title: "Fixture board", url: "https://github.com/users/example/projects/1", items: [], closedCount: 0, truncated: false }));
    ipcMain.removeHandler("akra:git-branch-summary");
    ipcMain.handle("akra:git-branch-summary", (_event, cwd, _fresh, localOnly) => {
      globalThis.reviewLookups.push(localOnly === true);
      globalThis.reviewLookupCwds.push(cwd.replaceAll("\\", "/"));
      return {
        ok: true, branch: "main", remoteBranch: null, repository: "example/desktop-agent-fixture",
        pullRequest: localOnly ? null : { number: 13, title: "Synthetic PR", url: "https://github.com/example/desktop-agent-fixture/pull/13",
          state: "OPEN", isDraft: false, baseBranch: "main", checks: null },
        pullRequestError: null, base: null, commits: [], truncated: false,
      };
    });
    const original = dialog.showMessageBox.bind(dialog);
    dialog.showMessageBox = async (window, options) => {
      if (options.message === "이 창에 외부 CLI 연결") return { response: 0, checkboxChecked: false };
      if (options.message.startsWith("외부 CLI가 ")) {
        return new Promise((resolveDialog) => {
          const finish = (response) => resolveDialog({ response, checkboxChecked: false });
          globalThis.testConfirmation = { detail: options.detail, finish };
          options.signal.addEventListener("abort", () => finish(1), { once: true });
        });
      }
      if (options.message !== "이 창의 외부 CLI 연결을 허용합니까?") return original(window, options);
      globalThis.testPairing.code = /[0-9]{6}/.exec(options.detail)[0];
      return new Promise((resolveDialog) => {
        const finish = (response) => resolveDialog({ response, checkboxChecked: false });
        globalThis.testPairing.finish = finish;
        options.signal.addEventListener("abort", () => finish(1), { once: true });
      });
    };
    clipboard.writeText = (value) => { globalThis.testPairing.command = value; };
  });

  async function openPairing() {
    await app.evaluate(({ BrowserWindow, Menu }) => {
      const window = BrowserWindow.getAllWindows()[0];
      globalThis.testPairing = {};
      Menu.getApplicationMenu().getMenuItemById("desktop-agent-pair").click({}, window, {});
    });
    const command = await awaitValue(() => app.evaluate(() => globalThis.testPairing.command));
    const endpoint = /desktop-agent-connect '([^']+)'$/.exec(command)?.[1];
    assert.ok(endpoint);
    const socket = createConnection(endpoint);
    clients.push(socket);
    await once(socket, "connect", { signal: AbortSignal.timeout(8_000) });
    const reader = createInterface({ input: socket })[Symbol.asyncIterator]();
    return {
      socket,
      send: (request) => socket.write(JSON.stringify(request) + "\n"),
      read: async () => {
        let timer;
        try {
          const line = await Promise.race([
            reader.next(),
            new Promise((_, reject) => { timer = setTimeout(() => reject(new Error("agent reply timed out")), 8_000); }),
          ]);
          return line.done ? null : JSON.parse(line.value);
        } finally { clearTimeout(timer); }
      },
    };
  }

  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor();

  await awaitValue(() => app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].isVisible()));
  const premature = await openPairing();
  premature.send({ request_id: "early", method: "session/status" });
  assert.deepEqual(await premature.read(), { request_id: "early", status: "denied" });
  assert.equal(await premature.read(), null);

  const approved = await openPairing();
  approved.send({ request_id: "pair", method: "session/pair" });
  const pending = await approved.read();
  assert.equal(pending.status, "awaiting_user");
  assert.deepEqual(pending.methods, ["session/status", "screen/read", "panel/open", "theme/read", "theme/prepare", "thread/prepare", "review/read", "review/navigate"]);
  assert.equal(pending.pairing_code, await awaitValue(() => app.evaluate(() => globalThis.testPairing.code)));
  await app.evaluate(() => globalThis.testPairing.finish(0));
  assert.deepEqual(await approved.read(), { request_id: "pair", status: "done" });
  approved.send({ request_id: "other", method: "session/status", window_id: "other-window" });
  assert.equal((await approved.read()).status, "denied");
  approved.send({ request_id: "status", method: "session/status" });
  assert.deepEqual(await approved.read(), { request_id: "status", status: "done" });
  await page.getByTestId("thread-entry").first().click();
  assert.equal(await approved.read(), null, "switching the actual Desktop thread revokes the connection");
  await page.getByTestId("composer-input").waitFor();
  await awaitValue(() => app.evaluate(() => globalThis.reviewLookups.includes(false)));

  const review = await openPairing();
  review.send({ request_id: "pair_review", method: "session/pair" });
  assert.equal((await review.read()).status, "awaiting_user");
  await awaitValue(() => app.evaluate(() => globalThis.testPairing.code));
  await app.evaluate(() => globalThis.testPairing.finish(0));
  assert.equal((await review.read()).status, "done");

  const methodsBefore = gateway.receivedMethods.length;
  await app.evaluate(() => { globalThis.reviewLookups = []; });
  review.send({ request_id: "screen", method: "screen/read" });
  const screen = await review.read();
  assert.equal(screen.status, "done");
  const target = screen.result.panels[0].id;
  assert.match(target, /^[0-9a-f-]{36}$/);
  assert.deepEqual(screen.result, { view: "thread", panels: [{ id: target, kind: "review", open: false }] });

  const openReview = (target_id) => review.send({ request_id: "open", method: "panel/open", params: { target_id } });
  openReview("previous-renderer");
  assert.equal((await review.read()).status, "stale");
  await page.getByTestId("composer-input").fill("private synthetic draft");
  openReview(target);
  assert.equal((await review.read()).status, "user_editing");
  assert.equal(await page.getByTestId("working-tree").count(), 0);
  await page.getByTestId("composer-input").fill("");

  await clickTool(page, "work-toggle");
  await page.getByTestId("github-toggle").click();
  await page.getByTestId("github-create-issue").click();
  const draftTitle = page.getByTestId("issue-create-panel").getByTestId("issue-draft-title");
  await draftTitle.fill("Private issue draft");
  openReview(target);
  assert.equal((await review.read()).status, "user_editing");
  assert.equal(await draftTitle.inputValue(), "Private issue draft");
  assert.equal(await page.getByTestId("working-tree").count(), 0);
  await page.getByTestId("issue-create-close").click();
  await page.getByTestId("confirm").getByRole("button", { name: "닫기", exact: true }).click();

  await app.evaluate(({ BrowserWindow }) => {
    const parent = BrowserWindow.getAllWindows()[0];
    globalThis.testAgentModal = new BrowserWindow({ parent, modal: true, show: true, width: 320, height: 180 });
  });
  try {
    openReview(target);
    assert.equal((await review.read()).status, "needs_user");
  } finally {
    await app.evaluate(() => globalThis.testAgentModal?.destroy());
  }
  const index = join(repository, ".git", "index");
  const beforeIndex = await readFile(index);
  const touched = new Date(Date.now() - 60_000);
  await utimes(unchangedFile, touched, touched);
  openReview(target);
  assert.deepEqual(await review.read(), { request_id: "open", status: "done", result: { panel_id: target, open: true } });
  await page.getByTestId("working-tree").waitFor();
  await awaitValue(() => app.evaluate(() => globalThis.reviewLookups.length));
  assert.deepEqual(await app.evaluate(() => globalThis.reviewLookups), [true]);

  const readReview = async () => {
    review.send({ request_id: "read_review", method: "review/read" });
    const response = await review.read();
    assert.equal(response.status, "done");
    assert.equal(response.result.items.length, 1);
    return response.result.items[0];
  };
  const navigate = async (target_id, action, options = {}) => {
    review.send({ request_id: "navigate", method: "review/navigate", params: { target_id, action, ...options } });
    return review.read();
  };
  await page.getByTestId("git-file").waitFor();
  assert.deepEqual(await readFile(index), beforeIndex, "opening the CLI review leaves the Git index intact");
  const item = await readReview();
  assert.match(item.item_id, /^[a-f0-9-]{36}$/);
  assert.deepEqual(item, { item_id: item.item_id, line: null, status: "closed" });
  assert.equal((await navigate("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa", "select")).status, "stale");
  assert.deepEqual((await navigate(item.item_id, "select")).result, { ...item, status: "selected" });
  assert.equal(await page.getByTestId("git-file").getAttribute("open"), null);
  assert.deepEqual((await navigate(item.item_id, "open")).result, { ...item, status: "selected" });
  const snapshot = page.getByTestId("snapshot-diff");
  await snapshot.waitFor();
  assert.equal((await navigate(item.item_id, "line", { side: "new", line: 2 })).status, "stale");
  const loaded = await readReview();
  assert.equal((await navigate(loaded.item_id, "line", { side: "new", line: 99 })).status, "denied");
  assert.deepEqual((await navigate(loaded.item_id, "line", { side: "new", line: 2 })).result,
    { item_id: loaded.item_id, line: 2, status: "selected" });
  const context = snapshot.getByTestId("snapshot-context");
  await context.getByText("private new content", { exact: true }).waitFor();
  assert.equal(await snapshot.getByLabel("선택 시작 행").inputValue(), "2");
  assert.deepEqual(await readFile(index), beforeIndex, "CLI review leaves the Git index byte-for-byte intact");

  await pickFile(page, page.getByTestId("git-file"), "git-parts");
  await page.getByTestId("git-hunks").waitFor();
  await page.getByTestId("git-file").locator(":scope > summary").click();
  await snapshot.waitFor({ state: "detached" });
  const reopenedFrom = await readReview();
  const beforeReopen = await readFile(index);
  const retouched = new Date(Date.now() - 120_000);
  await utimes(unchangedFile, retouched, retouched);
  assert.equal((await navigate(reopenedFrom.item_id, "open")).status, "done");
  await snapshot.waitFor();
  assert.equal(await page.getByTestId("git-hunks").count(), 0, "closed hunk controls stay unloaded on CLI reopen");
  assert.deepEqual(await readFile(index), beforeReopen, "CLI reopening leaves the Git index intact");
  const reopened = await readReview();
  await compare(page, "head_index");
  assert.equal((await navigate(reopened.item_id, "line", { side: "new", line: 2 })).status, "stale");
  assert.ok(!gateway.receivedMethods.slice(methodsBefore).some((method) =>
    /turn\/(start|steer)|github|git\/(push|write)|browser\/navigate/i.test(method)
  ));

  async function prepare(client, method, params) {
    await app.evaluate(() => { globalThis.testConfirmation = undefined; });
    client.send({ request_id: "prepare", method, params });
    const reply = await client.read();
    assert.equal(reply.status, "awaiting_user");
    assert.match(reply.result.preparation_id, /^[0-9a-f-]{36}$/);
    assert.ok(Date.parse(reply.result.expires_at) > Date.now());
    const detail = await awaitValue(() => app.evaluate(() => globalThis.testConfirmation?.detail));
    return { id: reply.result.preparation_id, detail };
  }

  async function confirmationStatus(client, id) {
    return await awaitValue(async () => {
      client.send({ request_id: "confirm_result", method: "session/status" });
      const preparation = (await client.read()).result?.preparation;
      if (preparation?.id === id && preparation.status !== "awaiting_user") return preparation.status;
    });
  }

  review.send({ request_id: "theme", method: "theme/read" });
  const theme = (await review.read()).result.theme;
  const targetTheme = theme === "light" ? "dark" : "light";
  const labels = { light: "밝은 테마", dark: "어두운 테마" };
  const documentTheme = () => page.locator("html").getAttribute("data-theme");
  review.send({ request_id: "other_setting", method: "theme/prepare", params: { approval_policy: "always" } });
  assert.equal((await review.read()).status, "denied");
  review.send({ request_id: "other_profile", method: "thread/prepare", params: { thread_id: "unlisted-thread" } });
  assert.equal((await review.read()).status, "stale");
  review.send({ request_id: "remote_thread", method: "thread/prepare", params: { thread_id: "remote:unlisted-thread" } });
  assert.equal((await review.read()).status, "denied");

  const canceled = await prepare(review, "theme/prepare", { theme: targetTheme });
  assert.equal(canceled.detail, "현재: " + labels[theme] + "\n적용: " + labels[targetTheme]);
  assert.equal(await documentTheme(), theme);
  await app.evaluate(() => globalThis.testConfirmation.finish(1));
  assert.equal(await confirmationStatus(review, canceled.id), "denied");
  assert.equal(await documentTheme(), theme);

  const expired = await prepare(review, "theme/prepare", { theme: targetTheme });
  await app.evaluate(() => {
    globalThis.testClock = Date.now;
    Date.now = () => globalThis.testClock() + 46_000;
    globalThis.testConfirmation.finish(0);
  });
  try {
    assert.equal(await confirmationStatus(review, expired.id), "timeout");
  } finally {
    await app.evaluate(() => { Date.now = globalThis.testClock; });
  }
  assert.equal(await documentTheme(), theme);

  const stale = await prepare(review, "theme/prepare", { theme: targetTheme });
  const toggleTheme = page.getByTitle("밝은 화면 / 어두운 화면");
  await toggleTheme.click();
  await toggleTheme.click();
  assert.equal(await documentTheme(), theme);
  await app.evaluate(() => globalThis.testConfirmation.finish(0));
  assert.equal(await confirmationStatus(review, stale.id), "stale");
  assert.equal(await documentTheme(), theme);

  const accepted = await prepare(review, "theme/prepare", { theme: targetTheme });
  await app.evaluate(() => globalThis.testConfirmation.finish(0));
  assert.equal(await confirmationStatus(review, accepted.id), "done");
  assert.equal(await documentTheme(), targetTheme);
  review.send({ request_id: "read_theme", method: "theme/read" });
  assert.deepEqual(await review.read(), { request_id: "read_theme", status: "done", result: { theme: targetTheme } });

  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].hide());
  assert.equal(await review.read(), null, "hiding the window revokes the connection");
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].show());
  await page.getByTestId("new-folder-thread").click();
  await page.getByTestId("thread-entry").first().waitFor();
  const thread = await openPairing();
  thread.send({ request_id: "pair_thread", method: "session/pair" });
  assert.equal((await thread.read()).status, "awaiting_user");
  await awaitValue(() => app.evaluate(() => globalThis.testPairing.code));
  await app.evaluate(() => globalThis.testPairing.finish(0));
  assert.equal((await thread.read()).status, "done");
  const targetThread = { thread_id: "01a1abfb-8f0a-7581-a8e4-c2953347f470" };
  const preparedThread = await prepare(thread, "thread/prepare", targetThread);
  assert.equal(preparedThread.detail, "현재: 열린 로컬 스레드 없음\n적용: Run node --version");
  assert.equal(await page.locator('[data-testid="thread-entry"].selected').count(), 0);
  await app.evaluate(() => globalThis.testConfirmation.finish(0));
  await page.locator('[data-testid="thread-entry"].selected').waitFor();
  assert.equal(await thread.read(), null, "opening the confirmed thread revokes the previous connection");
  await app.evaluate(() => { globalThis.reviewLookupCwds = []; });
  await page.getByTestId("thread-entry").filter({ hasText: secondThread.name }).click();
  await page.locator('[data-testid="thread-entry"].selected').filter({ hasText: secondThread.name }).waitFor();
  await awaitValue(() => app.evaluate((_, cwd) => globalThis.reviewLookupCwds.some((actual) =>
    process.platform === "win32" ? actual.toLowerCase() === cwd.toLowerCase() : actual === cwd), secondThread.cwd));
  const anotherRepo = await openPairing();
  anotherRepo.send({ request_id: "pair_other_repo", method: "session/pair" });
  assert.equal((await anotherRepo.read()).status, "awaiting_user");
  await awaitValue(() => app.evaluate(() => globalThis.testPairing.code));
  await app.evaluate(() => globalThis.testPairing.finish(0));
  assert.equal((await anotherRepo.read()).status, "done");
  anotherRepo.send({ request_id: "other_repo", method: "review/navigate", params: { target_id: loaded.item_id, action: "select" } });
  assert.equal((await anotherRepo.read()).status, "stale");
  await app.evaluate(({ BrowserWindow, Menu }) => {
    Menu.getApplicationMenu().getMenuItemById("desktop-agent-disconnect").click({}, BrowserWindow.getAllWindows()[0], {});
  });
  assert.equal(await anotherRepo.read(), null, "the Desktop menu revokes the connection");
  assert.ok(!gateway.receivedMethods.slice(methodsBefore).some((method) => /^turn\/(start|steer)$/.test(method)));
  console.log("Passed native Desktop IPC: review item and line navigation, snapshot and range guards, confirmed actions, and session revocation");
} finally {
  for (const socket of clients) socket.destroy();
  try { await app?.close(); }
  finally {
    await gateway.close();
    await rm(root, { recursive: true, force: true, maxRetries: 6, retryDelay: 300 });
  }
}
