import { closeApp } from "./fixtures/closeApp.mjs";
import { clickTool } from "./fixtures/toolMenu.mjs";
import assert from "node:assert/strict";
import {answerIssue, issue as draftFixture} from "./fixtures/issue-draft-service.mjs";
import { EventEmitter, once } from "node:events";
import { createServer } from "node:http";
import { WebSocketServer } from "ws";
import { mkdtemp, mkdir, writeFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { _electron as electron } from "playwright-core";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "../..");
const require = createRequire(import.meta.url);
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);
const table = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING);
for (const [method, response] of fake.loadReplayTable(fake.INTERRUPTED_TURN_RECORDING)) {
  if (!table.has(method)) table.set(method, response);
}
const endpoint = fake.uniqueTestEndpoint();
const server = createServer();
const sockets = new WebSocketServer({ server });
const userData = await mkdtemp(join(tmpdir(), "akra-jira-versions-"));
const evidence = process.env.AKRA_E2E_ARTIFACT_DIR ?? join(desktopDir, "test-results/e2e/jira-versions");
const threadId = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0].id;
await mkdir(evidence, { recursive: true });
const resource = {
  kind: "jira", key: "sample.atlassian.net/ABC-123",
  url: "https://sample.atlassian.net/browse/ABC-123", title: "ABC-123",
  source: "user", firstSeenAt: "2026-11-17T00:00:00Z",
};
const changed = { [threadId]: [] };
const profileId = "a".repeat(64);
const requests = [], events = new EventEmitter();
let twoIssues = false, heldTarget, heldSummary;
let state = { profileId, provider: "jira", revision: 0, status: "disconnected", activeConnection: null, operation: null,
  capabilities: { nativeInput: true, legacyImport: true, keyring: true } };
let gateway;
gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  issue: answerIssue,
  threadDocuments: { [threadId]: [resource] }, changedThreadDocuments: changed,
  onRequest(method) { if (method === "akra/context/refresh") events.emit("contextRefreshed"); },
  providerServices(method, params) {
    requests.push({ method, params });
    if (method === "akra/providerCredentials/state") return { result: structuredClone(state) };
    if (method === "akra/providerCredentials/connect") {
      assert.deepEqual(params.configuration, { siteUrl: "https://sample.atlassian.net", deployment: "cloud", email: "fixture@example.test" });
      assert.equal("token" in params, false);
      const connection = { profileId, provider: "jira", connectionId: "c".repeat(32), revision: 1 };
      state = { ...state, revision: 1, status: "connected",
        activeConnection: { reference: connection, metadata: { configuration: params.configuration, accountId: "jira-viewer", accountName: "Fixture Jira" } },
        operation: { profileId, provider: "jira", operationId: params.operationId, expectedRevision: 0, kind: "connect", status: "committed",
          connection, cleanupPending: false, legacySnapshotId: null, legacyCleanupAllowed: false, error: null },
      };
      gateway.sendProviderChange({ provider: "jira", profileId, revision: 1 });
      return { result: structuredClone(state.operation) };
    }
    if (method === "akra/providers/jira/draftTarget") {
      assert.ok(["ABC-123","ABC-124"].includes(params.key)); assert.deepEqual(params.connection, state.activeConnection.reference);
      const result = {connection:params.connection,cloudId:"11111111-2222-3333-4444-555555555555",projectId:"10001",issueId:params.key==="ABC-123"?"10002":"10003"};
      if (twoIssues && params.key==="ABC-123") return new Promise(resolve => { heldTarget = () => resolve({result}); });
      return {result};
    }
    if (method === "akra/providers/jira/summary") return Promise.resolve(heldSummary).then(() => ({ result: { siteUrl: "https://sample.atlassian.net",
      issues: (twoIssues ? ["ABC-123", "ABC-124"] : ["ABC-123"]).map(key => ({
        key, summary: "Fixture Jira issue", url: "https://sample.atlassian.net/browse/" + key, status: "In Progress", statusCategory: "indeterminate",
        issueType: "Task", priority: null, updatedAt: "2026-11-17T00:00:00Z",
      })) } }));
    if (method === "akra/providers/jira/issuePrompt") return { result: { text: "ABC-123\n" + resource.url + "\nSynthetic draft only." } };
    return { error: { code: -32601, message: "fixture unsupported" } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
const app = await electron.launch({ executablePath: require("electron"), args: [desktopDir], env });
try {
  await app.evaluate(({ net, ipcMain }) => {
    for (const channel of ["akra:github-summary", "akra:github-repository"]) ipcMain.removeHandler(channel);
    ipcMain.handle("akra:github-summary", () => ({ login: "fixture", myPullRequests: [], reviewRequests: [] }));
    ipcMain.handle("akra:github-repository", () => null);
    globalThis.jiraOwnerFixture = { httpCalls: 0, ipc: [] };
    const original = net.fetch.bind(net);
    net.fetch = (input, init) => {
      if (String(input).includes("sample.atlassian.net")) { globalThis.jiraOwnerFixture.httpCalls++; throw new Error("Desktop Jira HTTP forbidden"); }
      return original(input, init);
    };
    for (const [channel, handler] of [
      ["akra:provider-legacy-status", async () => {
        if (globalThis.jiraOwnerFixture.legacyFails) throw new Error("synthetic legacy read failure");
        return { kind: "absent" };
      }],
      ["akra:provider-migrate-legacy", async () => ({ kind: "held", reason: "notFound" })],
      ["akra:provider-prepare-disconnect", async () => ({ kind: "prepared" })],
      ["akra:provider-cleanup-legacy", async request => ({ kind: "committed", operationId: request.operationId, cleanupPending: false })],
      ["akra:provider-open-external", async () => undefined],
    ]) {
      ipcMain.removeHandler(channel);
      ipcMain.handle(channel, async (_event, request) => { globalThis.jiraOwnerFixture.ipc.push({ channel, request }); return handler(request); });
    }
  });
  const page = await app.firstWindow();
  const capture = async (name, expectedTestId) => {
    await page.getByTestId("documents-group").filter({ hasText: "Jira (1)" }).waitFor({ timeout: 5_000 });
    await page.getByTestId(expectedTestId).first().waitFor({ timeout: 5_000 });
    await page.evaluate(label => new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("Screenshot paint timed out: " + label)), 5_000);
      document.fonts.ready.then(() => {
        requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(() => {
          clearTimeout(timer);
          resolve();
        }, 0)));
      }, error => { clearTimeout(timer); reject(error); });
    }), name);
    await writeFile(join(evidence, name + ".png"), Buffer.from(await app.evaluate(async ({ BrowserWindow }) =>
      (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64")), "base64"));
  };
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("documents-toggle").filter({ hasText: "문서 1" }).waitFor();
  await page.getByTestId("documents-toggle").click();
  await page.getByTestId("documents-item").waitFor();
  await clickTool(page, "work-toggle");
  await page.getByTestId("jira-toggle").click();
  await page.getByTestId("jira-connect").waitFor();
  assert.equal(await page.getByTestId("jira-panel").locator('input[type="password"]').count(), 0);
  await page.getByTestId("jira-site").fill("https://sample.atlassian.net");
  await page.getByTestId("jira-email").fill("fixture@example.test");
  const connectedRefresh = once(events, "contextRefreshed", { signal: AbortSignal.timeout(15_000) });
  await page.getByTestId("jira-connect-submit").click();
  await connectedRefresh;
  await page.getByTestId("jira-issue").waitFor();
  // 버튼이 가장 많은 머리이다. 확대해도 버튼이 패널 밖으로 나가거나 서로 덮지 않는다.
  await page.evaluate(() => { for (let step = 0; step < 5; step += 1) window.akra.zoom.step("panel:work", "in"); });
  await page.waitForFunction(() => {
    const panel = document.querySelector('[data-testid="jira-panel"]'), edge = panel.getBoundingClientRect().right;
    const boxes = [...panel.querySelectorAll(".work-header button")].map((button) => button.getBoundingClientRect());
    return panel.currentCSSZoom === 2 && boxes.length === 3 && boxes.every((a, at) => a.right <= edge + 1
      && boxes.slice(at + 1).every((b) => a.right <= b.left + 1 || b.right <= a.left + 1 || a.bottom <= b.top + 1 || b.bottom <= a.top + 1));
  }, undefined, { timeout: 10_000 });
  await page.evaluate(() => window.akra.zoom.step("panel:work", "reset"));
  await page.waitForFunction(() => document.querySelector('[data-testid="jira-panel"]').currentCSSZoom === 1);
  await page.getByRole("button",{name:"수정",exact:true}).click();
  const draft = page.getByTestId("issue-draft-panel");
  await draft.getByTestId("issue-draft-body").fill("## Steps\nfixture repro\n## Impact\nfixture only");
  const published = draft.getByTestId("issue-draft-publish");
  assert.equal(await published.count(),0);
  await draft.getByTestId("issue-draft-next").click(); await published.click();
  await draft.getByTestId("issue-draft-recheck").click();
  const submissions=draftFixture.requests.filter(r=>r.method==="akra/issue/publish");
  assert.equal(submissions.length,1); assert.equal(submissions[0].params.target.jira.issueId,"10002");
  assert.deepEqual(submissions[0].params.target.jira.connection,state.activeConnection.reference);
  assert.ok(draftFixture.requests.some(r=>r.method==="akra/issue/recheck"));
  await draft.getByTestId("issue-draft-done").waitFor();
  let readSummary;
  heldSummary = new Promise(resolve => { readSummary = resolve; });
  await draft.getByTestId("issue-draft-close").click();
  await draft.waitFor({state:"detached"});
  await page.getByTestId("jira-refresh").filter({ hasText: "읽는 중…" }).waitFor();
  await page.getByTestId("jira-issue").waitFor({ timeout: 5_000 });
  readSummary(); heldSummary = undefined;
  await page.getByTestId("jira-refresh").filter({ hasText: "새로 고침" }).waitFor();
  console.log("PASS closing the draft shows the last list while it is read again");
  console.log("PASS selected Jira work item opened a revision-bound draft and reread an unknown outcome with no retry");

  // 먼저 누른 이슈의 답이 늦게 와도, 나중에 누른 이슈에서 쓰던 글을 바꾸지 않는다.
  twoIssues = true;
  await page.getByTestId("jira-refresh").click();
  await page.getByTestId("jira-issue").nth(1).waitFor();
  const openDraft = page.getByRole("button",{name:"수정",exact:true});
  await openDraft.nth(0).click();
  await openDraft.nth(1).click();
  await draft.getByRole("heading",{name:"이슈 고치기 ABC-124"}).waitFor();
  await draft.getByTestId("issue-draft-title").fill("Typed for ABC-124");
  await page.evaluate(() => { window.lateTarget = new Promise(done => window.akra.onMessage(text => {
    if (text.includes('"issueId":"10002"')) setTimeout(done, 200);
  })); });
  heldTarget();
  await page.evaluate(() => window.lateTarget);
  assert.equal(await draft.getByRole("heading",{name:"이슈 고치기 ABC-124"}).count(), 1, "a late answer does not replace the open editor");
  assert.equal(await draft.getByTestId("issue-draft-title").inputValue(), "Typed for ABC-124");
  await draft.getByTestId("issue-draft-close").click();
  await page.getByTestId("confirm").getByRole("button",{name:"닫기"}).click();
  await draft.waitFor({state:"detached"});
  console.log("PASS a late Jira draft target does not replace the editor that opened after it");

  // 연결은 바뀌었고 그 뒤의 읽기만 실패했다. 폼은 닫히고 오류는 남는다.
  await app.evaluate(() => { globalThis.jiraOwnerFixture.legacyFails = true; });
  await page.getByRole("button",{name:"연결 변경"}).click();
  await page.getByTestId("jira-site").fill("https://sample.atlassian.net");
  await page.getByTestId("jira-email").fill("fixture@example.test");
  await page.getByTestId("jira-connect-submit").click();
  await page.getByTestId("jira-error").waitFor();
  await page.getByTestId("jira-connect").waitFor({state:"detached"});
  await app.evaluate(() => { globalThis.jiraOwnerFixture.legacyFails = false; });
  gateway.sendProviderChange({ provider: "jira", profileId, revision: state.revision });
  await page.getByTestId("jira-error").waitFor({state:"detached"});
  console.log("PASS a changed Jira connection closes its form when only the read after it failed");
  assert.equal(gateway.receivedMethods.some(method => method.startsWith("akra/resourceVersion/")), false);
  assert.equal(await app.evaluate(() => globalThis.jiraOwnerFixture.httpCalls), 0);
  assert.equal(await page.evaluate(() => typeof window.akra.jira), "undefined");

  await page.getByTestId("documents-toggle").click();
  changed[threadId].push(resource.key);
  await page.getByTestId("documents-refresh").click();
  await page.getByTestId("documents-changed").waitFor({ timeout: 15_000 });
  for (const width of [1440, 900]) {
    await app.evaluate(({ BrowserWindow }, width) => BrowserWindow.getAllWindows()[0].setContentSize(width, 900), width);
    await page.waitForFunction(width => innerWidth === width, width);
    await capture("changed-" + width, "documents-changed");
  }
  await page.evaluate(() => document.addEventListener("click", event => {
    if (event.target instanceof Element && event.target.closest("a")) event.preventDefault();
  }, true));
  await page.getByTestId("documents-item").getByRole("link").click();
  await page.getByTestId("documents-changed").waitFor({ state: "detached", timeout: 10_000 });
  await capture("read-900", "documents-item");
  assert.ok(!gateway.receivedMethods.some(method => ["turn/start", "turn/steer"].includes(method)));
  assert.equal(requests.some(request => JSON.stringify(request.params).includes("token")), false);
  assert.equal(JSON.stringify(await app.evaluate(() => globalThis.jiraOwnerFixture.ipc)).includes("token"), false);
  console.log("PASS Gateway-owned Jira account/context, no reverse Desktop version provider, changed/mark-read, secret-free UI/IPC and no model turns");
} finally {
  await closeApp(app); await gateway.close(); await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 250 });
}
