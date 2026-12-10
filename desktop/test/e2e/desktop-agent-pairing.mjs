import assert from "node:assert/strict";
import { once } from "node:events";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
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

// Run against the native binary for this tree on Windows or macOS.
assert.ok(["win32", "darwin"].includes(process.platform));
assert.ok(process.env.AKRA_GATEWAY_BIN, "AKRA_GATEWAY_BIN must point to the native Gateway");
const desktop = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const root = await mkdtemp(join(tmpdir(), "akra-agent-e2e-"));
const repository = join(root, "repo");
await mkdir(repository);
execFileSync("git", ["init", "-q", "-b", "main", repository], { windowsHide: true });
execFileSync("git", ["-C", repository, "remote", "add", "origin", "https://github.com/example/desktop-agent-fixture.git"], { windowsHide: true });
const recordings = await Promise.all([APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING].map(async (source, index) => {
  const copy = join(root, "recording-" + index + ".jsonl");
  await writeFile(copy, (await readFile(source, "utf8")).replaceAll("/work/example-app", repository.replaceAll("\\", "/")));
  return copy;
}));
const gateway = await startFakeGateway(uniqueTestEndpoint(), recordings, {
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
    for (const channel of ["akra:github-summary", "akra:github-project", "akra:github-repository"]) ipcMain.removeHandler(channel);
    ipcMain.handle("akra:github-summary", () => ({ login: "fixture", myPullRequests: [], reviewRequests: [] }));
    ipcMain.handle("akra:github-repository", () => "example/desktop-agent-fixture");
    ipcMain.handle("akra:github-project", () => ({ title: "Fixture board", url: "https://github.com/users/example/projects/1", items: [], closedCount: 0, truncated: false }));
    ipcMain.removeHandler("akra:git-branch-summary");
    ipcMain.handle("akra:git-branch-summary", (_event, _cwd, _fresh, localOnly) => {
      globalThis.reviewLookups.push(localOnly === true);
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
  assert.deepEqual(pending.methods, ["session/status", "screen/read", "panel/open"]);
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

  await page.getByTestId("work-toggle").click();
  await page.getByTestId("github-toggle").click();
  await page.getByTestId("github-create-issue").click();
  const draftTitle = page.getByTestId("issue-create-panel").getByTestId("issue-draft-title");
  await draftTitle.fill("Private issue draft");
  openReview(target);
  assert.equal((await review.read()).status, "user_editing");
  assert.equal(await draftTitle.inputValue(), "Private issue draft");
  assert.equal(await page.getByTestId("working-tree").count(), 0);
  await page.getByTestId("issue-create-close").click();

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
  openReview(target);
  assert.deepEqual(await review.read(), { request_id: "open", status: "done", result: { panel_id: target, open: true } });
  await page.getByTestId("working-tree").waitFor();
  await awaitValue(() => app.evaluate(() => globalThis.reviewLookups.length));
  assert.deepEqual(await app.evaluate(() => globalThis.reviewLookups), [true]);
  assert.ok(!gateway.receivedMethods.slice(methodsBefore).some((method) =>
    /turn\/(start|steer)|github|git\/(push|write)|browser\/navigate/i.test(method)
  ));
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].hide());
  assert.equal(await review.read(), null, "hiding the window revokes the connection");
  console.log("Passed native Desktop IPC: bound review ID, draft and modal guards, local Git review open, and hidden-window revocation");
} finally {
  for (const socket of clients) socket.destroy();
  try { await app?.close(); }
  finally {
    await gateway.close();
    await rm(root, { recursive: true, force: true, maxRetries: 6, retryDelay: 300 });
  }
}
