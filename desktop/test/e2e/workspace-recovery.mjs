// #2834: real Electron UI, synthetic Gateway inventory, isolated userData, no model turns.
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { _electron as electron } from "playwright-core";
import { closePop, openPop, option } from "./fixtures/composerBar.mjs";
import { everyFolderExists } from "./fixtures/folders.mjs";
import { observeHiddenWindow } from "./fixtures/hiddenWindow.mjs";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-workspace-recovery-"));
const endpoint = fake.uniqueTestEndpoint();
const entry = (requestId, reasons) => ({
  record: {
    requestId, repositoryDir: "/fixture/repository",
    workspaceDir: `/fixture/conversation-workspaces/${requestId}`,
    branch: `akra-conversation/${requestId}`, baseCommit: "a".repeat(40),
    state: "prepared", reason: null,
  },
  currentHead: reasons.includes("workspace_missing") ? null : "a".repeat(40),
  reasons, cleanupAllowed: false,
});
const first = entry("allocation-1", ["tracked_changes", "thread_ownership_unconfirmed", "remote_retention_unconfirmed", "untracked_files_unconfirmed"]);
const second = entry("allocation-2", ["workspace_missing", "thread_ownership_unconfirmed"]);
const requests = [];
let malformed = false;
const head = "a".repeat(40);
let branchCommit = "b".repeat(40);
let headBranch = "work";
const listResponse = readFileSync(fake.APPROVAL_THREAD_LIST_RECORDING, "utf8").trim().split("\n").map(line => JSON.parse(JSON.parse(line).text)).at(-1);
const template = listResponse.result.data[0];
let firstPrepare;
let holdPrepare;
let holdGraph = Promise.resolve();
let prepared;
let sentMessage;
let answerTurn;
let turnFails = false;
let laterThreads = 0;
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.BASIC_RECORDING], {
  gitGraph: () => holdGraph.then(() => ({repository: true, head, rows: [], refs: [
    {name: `agent/${"long-name-".repeat(14)}`, kind: "local_branch", target: head},
    {name: headBranch, kind: "local_branch", target: head, head: true},
    {name: "feature/dev", kind: "local_branch", target: head},
    {name: "origin/dev", kind: "remote_branch", target: head},
    {name: "origin/feature", kind: "remote_branch", target: branchCommit},
  ]})),
  appServer(method, params) {
    if (method === "thread/start" && prepared) return {result:{thread: {
      ...template, id: sentMessage ? `prepared-thread-${++laterThreads}` : "prepared-thread", name: "Isolated fixture", cwd: params.cwd, turns: [],
      gitInfo: {branch: prepared.branch, sha: prepared.baseCommit}, status:{type:"idle"},
    }}};
    if (method === "turn/start") {
      sentMessage = params;
      const replyAfter = new Promise(resolve => { answerTurn = resolve; });
      if (turnFails) return {replyAfter, error:{code:-32000,message:"Synthetic send failure"}};
      return {replyAfter, result:{turn:{id: "fixture-turn", status:"inProgress", items:[], error:null}}};
    }
    if (!method.startsWith("akra/conversationWorkspace/")) return undefined;
    requests.push({ method, params });
    if (method === "akra/conversationWorkspace/get") return {result: null};
    if (method === "akra/conversationWorkspace/prepare") {
      if (firstPrepare) return {error:{code:-32000,message:"Synthetic prepare failure"},replyAfter:firstPrepare};
      prepared = {...entry(params.requestId, []).record, repositoryDir:params.cwd, baseCommit:params.baseCommit};
      return {result: prepared, ...(holdPrepare && {replyAfter: holdPrepare})};
    }
    if (malformed) return { result: { items: [{ ...first, cleanupAllowed: true }], nextAfter: null } };
    if (prepared) return { result: { items: [entry(prepared.requestId, ["thread_ownership_unconfirmed"])], nextAfter: null } };
    return { result: params.after
      ? { items: [second], nextAfter: null }
      : { items: [first], nextAfter: first.record.requestId } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData, AKRA_HOME: userData };
delete env.ELECTRON_RUN_AS_NODE;
const app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir], env });
try {
  const page = await app.firstWindow();
  const { window: targetWindow, assertHidden, captureViewport } = await observeHiddenWindow(app, page);
  page.setDefaultTimeout(15_000);
  const folderPicker = page.getByTestId("home").locator(".home-pickers .picker");
  const selectRepository = async () => {
    await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
    await page.getByTestId("thread-entry").first().waitFor({ timeout: 15_000 });
    await everyFolderExists(app, page);
    await folderPicker.locator(":scope > button").click();
    await folderPicker.getByRole("option").filter({ hasNotText: "폴더 고르기" }).first().click();
    await page.getByRole("button", { name: "격리 공간 복구 목록", exact: true }).click();
  };
  const resize = async (width, height) => {
    await targetWindow.evaluate((window, size) => window.setContentSize(size.width, size.height), { width, height });
    await assertHidden(`content resize ${width}x${height}`);
  };
  await resize(1280, 800);
  // #3380: the checked placeholder must still reach the native dialog.
  await app.evaluate(({ BrowserWindow, dialog }) => {
    const original = dialog.showOpenDialog;
    globalThis.folderDialogCall = new Promise(resolve => {
      dialog.showOpenDialog = async (owner, options) => {
        dialog.showOpenDialog = original;
        resolve({ owned: owner === BrowserWindow.getAllWindows()[0], properties: options?.properties });
        return { canceled: true, filePaths: [] };
      };
    });
  });
  const chooseFolder = folderPicker.locator(":scope > button");
  await chooseFolder.click();
  const chooseOption = folderPicker.locator(".menu > button");
  await chooseOption.click();
  const dialogCall = await app.evaluate(() => Promise.race([
    globalThis.folderDialogCall,
    new Promise(resolve => setTimeout(resolve, 5_000, null)),
  ]));
  assert.deepEqual(dialogCall, { owned: true, properties: ["openDirectory"] });
  await chooseOption.waitFor({ state: "detached" });
  await chooseFolder.waitFor({ state: "visible" });
  console.log("PASS choosing another folder opens an owned folder dialog and cancel leaves the folder unset");

  await selectRepository();
  const rows = page.getByTestId("workspace-recovery-entry");
  await rows.filter({ hasText: first.record.requestId }).waitFor();
  assert.equal(await rows.count(), 1);
  assert.equal(await page.getByTestId("composer-input").count(), 1);
  assert.match(await rows.innerText(), /커밋되지 않은 파일 변경/);
  assert.match(await rows.innerText(), /대화 소유권/);
  assert.match(await rows.innerText(), /원격 보관 상태/);
  assert.match(await rows.innerText(), /추적하지 않는 파일/);
  assert.equal(await rows.getByRole("button").count(), 0);
  console.log("PASS dirty and unconfirmed allocations show preservation reasons without cleanup actions");

  const shots = process.env.AKRA_QA_SCREENSHOT_DIR;
  if (shots) {
    mkdirSync(shots, { recursive: true });
    await captureViewport({ path: join(shots, "workspace-recovery-desktop.png"), stage: "desktop recovery capture" });
    await page.getByTitle(/^사이드바/).click();
    await resize(560, 760);
    await captureViewport({ path: join(shots, "workspace-recovery-narrow.png"), stage: "narrow recovery capture" });
    await resize(1280, 800);
    await page.getByTitle(/^사이드바/).click();
  }
  await page.getByRole("button", { name: "다음 공간", exact: true }).click();
  await rows.filter({ hasText: second.record.requestId }).waitFor();
  assert.equal(await rows.count(), 1);
  assert.match(await rows.innerText(), /작업 공간 경로가 없습니다/);
  assert.equal(requests.at(-1).params.after, first.record.requestId);
  console.log("PASS inventory pagination preserves the server cursor and explains missing paths");

  malformed = true;
  await page.getByRole("button", { name: "목록 새로 고침", exact: true }).click();
  await page.getByRole("alert").waitFor();
  assert.equal(await rows.count(), 0);
  assert.match(await page.getByRole("alert").innerText(), /응답을 검증하지 못했습니다/);
  malformed = false;
  await page.getByRole("button", { name: "목록 새로 고침", exact: true }).click();
  await rows.filter({ hasText: first.record.requestId }).waitFor();
  console.log("PASS malformed cleanup authorization fails closed and explicit refresh recovers");

  await page.reload();
  await assertHidden("reload");
  await selectRepository();
  await rows.filter({ hasText: first.record.requestId }).waitFor();
  assert.equal(await rows.count(), 1);
  assert.equal(requests.at(-1).params.after, null);
  assert(requests.every(request => request.method === "akra/conversationWorkspace/inventory"));
  assert(!gateway.receivedMethods.some(method => method.startsWith("turn/") || method === "thread/start"));
  await assertHidden("workspace recovery complete");
  console.log("PASS reload reads durable allocation inventory without preparing, deleting, or starting turns");

  const branch = page.getByRole("combobox", {name:"기준 브랜치"});
  assert.equal(await branch.count(),0);
  await page.getByRole("combobox", {name:"작업 위치"}).selectOption("isolated");
  // 지금 브랜치의 이름이 보이고, 대개 고르는 기준이 먼저 온다. 긴 이름이 칸을 넓히지 않는다.
  await branch.locator("optgroup").first().waitFor({state:"attached"});
  assert.equal(await branch.locator("option:checked").textContent(), "현재 브랜치 · work");
  assert.deepEqual(await branch.locator("optgroup").evaluateAll(groups => groups.map(group => [group.label, group.children.length])),
    [["자주 쓰는 기준", 1], ["로컬 브랜치", 3], ["원격 브랜치", 1]]);
  const wide = await page.getByTestId("home").evaluate(home => home.scrollWidth - home.clientWidth);
  assert.ok(wide <= 0 && (await branch.boundingBox()).width <= 240, `a long branch name must not widen the form: ${wide}`);
  // 홈을 연 뒤에 브랜치를 바꿨으면, 준비하는 동안의 글은 시작하는 브랜치의 이름이다.
  headBranch = "moved";
  let rejectMoved;
  firstPrepare = new Promise(resolve => { rejectMoved = resolve; });
  await page.getByTestId("composer-input").fill("Start from the current branch");
  await page.getByTestId("composer-send").click();
  await page.getByTestId("workspace-start").getByRole("status").filter({hasText:"moved 기준 격리 공간 준비 중"}).waitFor();
  rejectMoved();
  await page.getByTestId("workspace-start").getByRole("button",{name:"새 대화로 돌아가기"}).click();
  requests.length = 0;
  await branch.selectOption({label:"origin/feature"});
  const text = "Prepare the isolated fixture";
  await page.getByTestId("composer-input").fill(text);
  // 글은 다른 화면에 갔다 와도, 앱을 다시 켜도 남는다. 어디에서 시작할지도 함께 남아야 다른 곳에서 시작하지 않는다.
  const chosen = async () => [await page.getByTestId("composer-input").inputValue(), await page.getByRole("combobox", {name:"작업 위치"}).inputValue(), await branch.locator("option:checked").textContent()];
  const startFolder = await folderPicker.locator(":scope > button").innerText();
  const baseRead = () => page.waitForFunction(() => document.querySelector('select[aria-label="기준 브랜치"]:enabled') !== null);
  await page.getByTestId("fleet-open").click();
  await page.getByTestId("home").waitFor({ state: "detached" });
  await page.getByTestId("new-thread").click();
  await baseRead();
  assert.deepEqual(await chosen(), [text, "isolated", "origin/feature"], "after another screen");
  await page.waitForTimeout(500);
  await page.reload();
  await page.getByRole("combobox", {name:"작업 위치"}).waitFor();
  await baseRead();
  assert.deepEqual(await chosen(), [text, "isolated", "origin/feature"], "after a restart");
  requests.length = 0;
  // 홈을 연 뒤에 생긴 커밋에서 시작한다. 다시 시도는 처음 시작한 커밋을 그대로 쓴다.
  const startCommit = branchCommit = "c".repeat(40);
  let rejectFirst;
  firstPrepare = new Promise(resolve => { rejectFirst = resolve; });
  await page.getByTestId("composer-send").click();
  const pending = page.getByTestId("workspace-start");
  await pending.getByRole("status").filter({hasText:"origin/feature 기준 격리 공간 준비 중"}).waitFor();
  await pending.getByText(text,{exact:true}).waitFor();
  assert(!gateway.receivedMethods.some(method => method === "thread/start" || method === "turn/start"));
  assert.equal(await page.getByTestId("home").count(),0);
  rejectFirst();
  await pending.getByRole("alert").filter({hasText:"Synthetic prepare failure"}).waitFor();
  firstPrepare = undefined;
  branchCommit = "d".repeat(40);
  await pending.getByRole("button",{name:"다시 시도",exact:true}).click();
  await page.getByTestId("thread-entry").getByText("Isolated fixture",{exact:true}).waitFor();
  await page.getByTestId("composer-input").waitFor();
  const prepares = requests.filter(request => request.method === "akra/conversationWorkspace/prepare");
  assert.equal(prepares.length,2);
  assert.deepEqual(prepares[1].params,prepares[0].params);
  assert.equal(prepares[0].params.baseCommit,startCommit);
  assert.equal(gateway.receivedMethods.filter(method => method === "thread/start").length,1);
  await page.getByTestId("new-folder-thread").click();
  // 시작한 대화의 격리 공간이 아니라 처음의 폴더를 다시 고른다.
  const chooseStartFolder = async () => {
    await folderPicker.locator(":scope > button").click();
    await folderPicker.getByRole("option").filter({ hasText: startFolder.split("\n").at(-1) }).first().click();
    assert.equal(await folderPicker.locator(":scope > button").innerText(), startFolder);
  };
  await chooseStartFolder();
  await baseRead();
  const turnAsked = async () => {
    for (let waited = 0; !answerTurn && waited < 10_000; waited += 20) await page.waitForTimeout(20);
    assert(answerTurn, "the first message is sent");
  };
  // 첫 메시지의 답이 오기 전에 다음 기준을 고른다. 늦은 답이 그 기준을 지우지 않는다.
  assert.equal(await branch.locator("option:checked").textContent(), "현재 브랜치 · moved", "the base belonged to the request that started");
  await branch.selectOption({label:"origin/dev"});
  answerTurn();
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]').value === "");
  await page.waitForTimeout(300);
  assert.deepEqual(await chosen(), ["", "isolated", "origin/dev"], "a late answer keeps the next base");
  assert.equal(gateway.receivedMethods.filter(method => method === "turn/start").length,1);
  assert.equal(sentMessage.threadId,"prepared-thread");
  assert.equal(sentMessage.input[0].text,text);
  // 첫 전송이 실패하고 새 대화에 이미 쓴 글이 있으면, 요청은 새 대화 화면에 남는다. 그사이 고르지 않았으면 기준도 돌아온다.
  const failStart = async (between) => {
    turnFails = true;
    await page.getByTestId("composer-input").fill("Try again later");
    await page.getByTestId("composer-send").click();
    await page.getByTestId("home").waitFor({state:"detached"});
    await page.getByTestId("workspace-start").waitFor({state:"detached"});
    while (!answerTurn) await new Promise(resolve => setTimeout(resolve, 20));
    await page.getByTestId("composer-input").fill("typed in the new thread");
    await page.getByTestId("new-folder-thread").click();
    await chooseStartFolder();
    await baseRead();
    assert.equal(await branch.locator("option:checked").textContent(), "현재 브랜치 · moved");
    await between();
    answerTurn();
    answerTurn = null;
    await page.getByText("Synthetic send failure").first().waitFor();
    await page.waitForTimeout(300);
    return chosen();
  };
  answerTurn = null;
  assert.deepEqual(await failStart(async () => {}), ["Try again later", "isolated", "origin/dev"], "the base comes back with the request");
  assert.deepEqual(await failStart(async () => {
    await branch.selectOption({label:"origin/feature"});
    await branch.selectOption("");
  }), ["Try again later", "isolated", "현재 브랜치 · moved"], "the last choice stays");
  // 준비하는 동안 다른 대화를 보러 가도 시작은 이어진다. 보던 대화는 그대로이다.
  turnFails = false;
  const begin = async (request) => {
    let release;
    answerTurn = null;
    holdPrepare = new Promise(resolve => { release = resolve; });
    await page.getByTestId("composer-input").fill(request);
    await page.getByTestId("composer-send").click();
    await preparing.getByText(request, {exact:true}).waitFor();
    await page.getByTestId("thread-entry").filter({hasNotText:"Isolated fixture"}).first().click();
    await preparing.waitFor({state:"detached"});
    return release;
  };
  const preparing = page.getByTestId("workspace-start");
  const title = () => page.locator(".top-title strong").innerText();
  const turns = () => gateway.receivedMethods.filter(method => method === "turn/start").length;
  const sentSoFar = turns();
  let release = await begin("Go on without me");
  const watchedTitle = await title();
  release();
  await turnAsked();
  answerTurn();
  assert.equal(sentMessage.input[0].text, "Go on without me");
  await page.waitForTimeout(300);
  assert.equal(await title(), watchedTitle, "the conversation in view stays");
  // 돌아오면 다른 폴더에서도 준비 화면이 보이고, 끝나면 그 대화가 열린다.
  await page.getByTestId("new-folder-thread").click();
  await chooseStartFolder();
  await baseRead();
  assert.equal(await page.getByTestId("composer-input").inputValue(), "");
  await option(await openPop(page, "next-turn-policy"), "dangerFullAccess").click();
  await closePop(page, "next-turn-policy");
  await page.getByRole("button", {name:"넓은 권한 적용 확인",exact:true}).click();
  let releaseGraph;
  holdGraph = new Promise(resolve => { releaseGraph = resolve; });
  release = await begin("Come back to it");
  const other = page.locator(".project-header").filter({hasNotText:startFolder.split("\n")[0]}).first();
  await other.getByTestId("new-thread").click();
  await preparing.getByText("Come back to it", {exact:true}).waitFor();
  releaseGraph();
  release();
  await preparing.waitFor({state:"detached"});
  await page.locator(".top-title strong").filter({hasText:"Isolated fixture"}).waitFor();
  await turnAsked();
  answerTurn();
  assert.equal(turns(), sentSoFar + 2, "each request is sent one time");
  assert.equal(sentMessage.input[0].text, "Come back to it");
  assert.equal(sentMessage.sandboxPolicy.type, "dangerFullAccess", "the permission of the request, not of the folder in view");
  // 떠나 있을 때 실패하면 알린다. 글은 새 대화 화면에 있다.
  await page.getByTestId("new-folder-thread").click();
  await chooseStartFolder();
  await baseRead();
  // 다른 폴더의 화면을 거친 넓은 권한은 다음 대화에서 다시 확인한다.
  await page.getByRole("button", {name:"넓은 권한 적용 확인",exact:true}).click();
  let reject;
  firstPrepare = new Promise(resolve => { reject = resolve; });
  await begin("Tell me when it fails");
  reject();
  await page.locator(".toast").filter({hasText:"격리 공간에서 시작하지 못했습니다. 글은 새 대화 화면에 있습니다. Synthetic prepare failure"}).waitFor();
  firstPrepare = holdPrepare = undefined;
  await page.getByTestId("new-folder-thread").click();
  await chooseStartFolder();
  await baseRead();
  assert.equal(await page.getByTestId("composer-input").inputValue(), "Tell me when it fails");
  assert.equal(turns(), sentSoFar + 2);
  // 다시 시도한 뒤에 떠나도, 첫 메시지의 답이 오기 전에는 같은 글을 다시 보내지 못한다.
  firstPrepare = Promise.resolve();
  answerTurn = null;
  await page.getByTestId("composer-send").click();
  await preparing.getByRole("alert").waitFor();
  firstPrepare = undefined;
  holdPrepare = new Promise(resolve => { release = resolve; });
  await preparing.getByRole("button",{name:"다시 시도",exact:true}).click();
  await page.getByTestId("thread-entry").filter({hasNotText:"Isolated fixture"}).first().click();
  release();
  await turnAsked();
  await page.getByTestId("new-folder-thread").click();
  assert.equal(await page.getByTestId("composer-input").inputValue(), "Tell me when it fails");
  assert.equal(await page.getByTestId("composer-send").isDisabled(), true, "the same request cannot be sent again");
  answerTurn();
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]').value === "");
  assert.equal(turns(), sentSoFar + 3);
  holdPrepare = undefined;
  await chooseStartFolder();
  console.log("PASS an isolated start goes on while the person looks at another conversation");
  await page.getByTestId("composer-input").fill("");
  await page.getByRole("button", { name: "격리 공간 복구 목록", exact: true }).click();
  await rows.getByText("Isolated fixture", { exact: true }).waitFor();
  await rows.getByRole("button", { name: "대화 열기", exact: true }).click();
  await page.getByTestId("gateway-info").getByText("Isolated fixture", { exact: true }).waitFor();
  console.log("PASS a listed space opens its conversation");
  console.log("PASS selected branch SHA, immediate conversation view, durable prepare retry, and first submission through the fake Gateway");
} finally {
  await app.close();
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
