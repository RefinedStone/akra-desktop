// 화면 시험 (plan 17 R7 C3): Claude host 에 새 대화를 만들고 한 턴을 보낸다. 실제 claude 와 모델 턴은 쓰지 않는다.
// 가짜 Gateway 의 host `claude` 가 대신한다. 다른 원격 host 와 달리 이 PC 의 작업 폴더를 보낸다.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";

import { graphFixture } from "./fixtures/gitGraphGateway.mjs";
import { refreshReview } from "./fixtures/reviewMenu.mjs";
import { clickTool } from "./fixtures/toolMenu.mjs";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);

const HOST = "claude";
const messages = readFileSync(fake.THREAD_START_RECORDING, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(JSON.parse(line).text));
const recordedRequest = messages.find((message) => message.method === "thread/start");
const recordedStart = messages.find((message) => message.id === recordedRequest.id && message.method === undefined).result;

let thread = null;
/** 있으면 새 대화의 답을 이때까지 미룬다. */
let startHeld;
let terminalThreads = null;
/** Codex 대화와 같은 폴더의 Claude 대화이다. 한 단계에서만 있다. */
let beside = null;
let pullRequests = [];
/** 터미널의 Claude Code 가 연 대화이다. */
let terminals = [];
let codexSearchFails = false;
let codexSearchHeld;
/** 그 대화에 터미널에서 더한 턴이다. */
let terminalTurns = [];
/** 대화를 연 뒤에 바뀐 세션이다. 첫 턴이 세션을 만든다. */
let session = "";
let readStatus = "idle";
let recorded = true;
let openPid = null;
const graphFolders = [];
/** 저장소 커널에 붙은 폴더, 스킬을 읽은 폴더, 새 이슈의 폴더이다. */
const asked = { "akra/kernel/attach": [], "skills/list": [], "akra/issue/create/open": [] };
const { handlers: graph } = graphFixture();
const userData = realpathSync(mkdtempSync(join(tmpdir(), "akra-e2e-claude-")));
// 터미널에서 만든 Claude 대화의 저장소이다. 파일 하나를 바꾸어 두었다.
const repository = join(userData, "other-app");
mkdirSync(repository);
const git = (...args) => execFileSync("git", ["-c", "user.name=Tester", "-c", "user.email=fixture@localhost.invalid", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false", ...args], { cwd: repository, windowsHide: true });
git("init", "-q", "-b", "claude-work");
writeFileSync(join(repository, "a.txt"), "one\n");
git("add", ".");
git("commit", "-qm", "first");
writeFileSync(join(repository, "a.txt"), "two\n");
const starts = [];
const turnInputs = [];
/** 턴마다 고른 모델과 추론 수준이다. 고르지 않은 값은 보내지 않는다. */
const turnSettings = [];
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING, fake.THREAD_START_RECORDING], {
  hosts: [HOST],
  onRequest(method, params, host) { if (host !== HOST) asked[method]?.push(JSON.stringify(params)); },
  ...graph,
  gitGraph(params) {
    graphFolders.push(params.cwd);
    return graph.gitGraph(params);
  },
  appServer(method, params, _id, host) {
    if (method === "skills/list") return { result: { data: [{ cwd: params.cwds?.[0] ?? "", errors: [], skills: [{ name: "fixture-review", description: "Reviews.", path: join(userData, "none", "fixture-review", "SKILL.md"), scope: "user", enabled: true, pluginId: null }] }] } };
    // 두 앱이 따로 답한다. Codex 가 답하지 않아도 Claude 에서 찾은 것은 보인다.
    if (method === "thread/search" && host !== HOST) return codexSearchFails ? { error: { code: -32600, message: "closed" } }
      : { replyAfter: codexSearchHeld, result: { data: [{ thread: { ...recordedStart.thread, preview: "Run node", recencyAt: codexSearchHeld ? 9_999_999_999 : 1 }, snippet: "Codex changed a.txt" }], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/search") return { result: { data: [{ thread: terminalThreads[0], snippet: "... Changed a.txt" }], nextCursor: null, backwardsCursor: null } };
    if (method === "fuzzyFileSearch") return { result: { files: [{ root: params.roots[0], path: `found-in/${params.roots[0].split(/[\\/]/).at(-1)}.ts`, match_type: "file", file_name: "a.ts", score: 1, indices: null }] } };
    // 첫 목록은 녹화가 답한다. 다시 읽기에만 터미널 대화를 준다.
    if (method === "thread/loaded/list" && host === HOST && terminalThreads) return !terminals ? { error: { code: -32000, message: "fixture" } } : { result: { data: terminals.map(({ threadId }) => threadId), nextCursor: null, akraTerminals: terminals } };
    if (method === "thread/list" && host === HOST && terminalThreads) return { result: { data: terminalThreads, nextCursor: null } };
    const known = beside?.id === params.threadId ? beside : terminalThreads?.find(({ id }) => id === params.threadId);
    if (known?.id === "claude-terminal-1") return null; // 열리지 않는 대화이다.
    const answerTurns = (turns) => (method === "thread/resume" ? { result: { ...recordedStart, cwd: known.cwd, model: "claude", thread: { ...known, turns } } }
      : { result: { data: turns.reverse().slice(0, params.limit), nextCursor: null, backwardsCursor: null } });
    if (known && (method === "thread/resume" || method === "thread/turns/list")) return answerTurns([
      { id: "turn-0", status: "completed", error: null, items: [
        { type: "fileChange", id: "f0", status: "completed", changes: [{ path: "a.txt", kind: { type: "update", move_path: null }, diff: "@@ -1 +1 @@\n-one\n+two\n" }] },
        { type: "dynamicToolCall", id: "g0", namespace: null, tool: "Agent", arguments: { description: "Find the callers", prompt: "Read every caller.\n\n- Do not edit files.\n- Report path and line.", subagent_type: "Explore" }, status: "completed", success: true, contentItems: [{ type: "inputText", text: "Two callers." }] },
        { type: "dynamicToolCall", id: "q0", namespace: null, tool: "AskUserQuestion", arguments: { questions: [{ question: "두 호출을 함께 고칠까요?", header: "범위", options: [] }, { question: "언제 배포할까요?", header: "배포", options: [] }] }, status: "completed", success: true,
          contentItems: [{ type: "inputText", text: 'Your questions have been answered: "두 호출을 함께 고칠까요?"="함께 고친다 (Recommended)", "언제 배포할까요?"="검토가 끝난 뒤, 월요일에". You can now continue with these answers in mind.' }] },
        { type: "agentMessage", id: "a0", text: "Changed a.txt" },
        { type: "akraRecap", id: "r0", text: "a.txt 를 고쳤습니다. 다음은 시험입니다." },
      ] },
      ...terminalTurns,
    ]);
    if (known && method === "thread/read") return { result: { thread: { ...known, sessionId: session, akraRecorded: recorded, akraOpenPid: openPid, akraPullRequests: pullRequests, status: { type: readStatus, activeFlags: [] } } } };
    if (method === "thread/read" && host === HOST && params.threadId === thread?.id) return { result: { thread: { ...thread, sessionId: session, akraRecorded: false, status: { type: "systemError" } } } };
    if (method === "model/list") return { result: { data: [["terminal", "Sent name", { code: "terminal_model", values: ["claude-opus-5-6"] }], ["sonnet", "Sonnet", null]].map(([model, displayName, hostText], index) => ({
      id: model, model, displayName, hostText, description: "", hidden: false, isDefault: index === 0, defaultReasoningEffort: index ? "medium" : "xhigh",
      supportedReasoningEfforts: ["medium", "xhigh"].map((effort) => ({ reasoningEffort: effort, description: effort })),
    })), nextCursor: null } };
    if (method === "thread/start") {
      starts.push(params);
      thread = { ...recordedStart.thread, id: "claude-e2e", cwd: params.cwd, updatedAt: 2_000_000_001, turns: [] };
      return { replyAfter: startHeld, result: { ...recordedStart, cwd: params.cwd, model: "terminal", reasoningEffort: "xhigh", thread } };
    }
    if (method === "turn/start" && (known || params.threadId === thread?.id)) {
      turnInputs.push(params.input);
      turnSettings.push([params.model, params.effort].join());
      const turn = { id: `turn-${turnInputs.length}`, status: "inProgress", error: null, items: [] };
      // 실제 host 는 답 바로 뒤에 시작을 알린다.
      if (known) setImmediate(() => gateway.sendAppServerNotification("turn/started", { threadId: params.threadId, turn }, HOST));
      return { result: { turn } };
    }
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData, AKRA_HOME: userData };
delete env.ELECTRON_RUN_AS_NODE;

/** 어느 대화이든 Claude host 가 받은 턴의 수이다. */
const sentTurns = () => gateway.remoteReceivedMethods.filter((method) => method === "turn/start").length;
const failures = [];
const check = (name, ok) => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}`);
  if (!ok) failures.push(name);
};

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  check("a hidden window cannot show notifications of the system", (await page.evaluate(() => Notification.permission)) === "denied");
  await page.evaluate(() => {
    window.notices = [];
    window.Notification = class { static permission = "granted"; constructor(title, { body }) { this.text = [title, body]; window.notices.push(this); } close() {} };
    window.focus = () => undefined;
  });
  await page.getByTestId("thread-entry").first().click({ timeout: 15_000 });
  check("Claude is not shown before the user allows it", (await page.getByTestId("remote-host").count()) === 0);

  await page.getByTestId("settings-open").click();
  const allow = page.getByTestId(`settings-remote-write-${HOST}`);
  await allow.waitFor({ timeout: 10_000 });
  check("the permission is off by default and names Claude Code",
    !(await allow.isChecked()) && (await page.getByTestId("settings").innerText()).includes("Claude Code 대화"));
  await page.getByTestId("settings").getByTitle("닫기").click();
  // 처음 켤 때는 사이드바의 한 줄에서 켠다. 무엇이 달라지는지 먼저 말한다.
  const offer = page.getByTestId("claude-offer"), confirm = page.getByTestId("confirm");
  await page.getByTestId("claude-offer-open").click();
  check("the offer says what turning on does", (await confirm.innerText()).includes("터미널에서 한 Claude Code 대화"));
  await confirm.getByRole("button", { name: "취소" }).click();
  check("a refused offer changes nothing", (await offer.count()) === 1 && (await page.getByTestId("remote-host").count()) === 0);
  await page.getByTestId("claude-offer-open").click();
  await confirm.getByRole("button", { name: "켜기" }).click();
  await page.getByTestId("remote-host").waitFor();
  await page.getByTestId("settings-open").click();
  await allow.uncheck();
  await page.getByTestId("remote-host").waitFor({ state: "detached" });
  check("a user who turned it off is not asked again", (await offer.count()) === 0);
  await allow.check();
  await page.getByTestId("settings").getByTitle("닫기").click();

  // 숨긴 창은 1초에 한 번 그릴 때가 있어서 `page.screenshot` 이 멈춘다.
  const shoot = async (name) => {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    writeFileSync(process.env.SHOT.replace(".png", `${name}.png`), Buffer.from(png, "base64"));
  };
  const section = page.locator(`[data-testid="remote-host"][data-host="${HOST}"]`);
  await section.getByTestId("remote-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 15_000 });
  terminalThreads = Array.from({ length: 12 }, (_, index) => ({
    ...recordedStart.thread, id: `claude-terminal-${index}`, sessionId: `old-${index}`, preview: `Terminal ${index}`, name: `Terminal ${index}`, cwd: repository, updatedAt: 2_000_000_000 - index, turns: [], akraRecap: null,
  }));
  await section.getByTestId("remote-reload").click();
  await section.getByTestId("remote-thread-entry").filter({ hasText: "Terminal 0" }).waitFor({ timeout: 10_000 });
  check("a reload adds the terminal conversations with their folder, five at first",
    (await section.getByTestId("remote-thread-entry").count()) === 5 && (await section.innerText()).includes("other-app"));
  if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT.replace(".png", "-list.png"), animations: "disabled" });
  await section.getByTestId("remote-show-all").click();
  check("the whole list can be opened", (await section.getByTestId("remote-thread-entry").count()) >= 12);
  await section.getByTestId("remote-show-all").click();
  // Claude 의 줄에도 오른쪽 클릭 메뉴가 있다. 이름과 보관을 바꾸는 요청은 Claude host 에 없다. 사용자의 클립보드와 폴더 창은 쓰지 않는다.
  await page.evaluate(() => { window.copied = []; navigator.clipboard.writeText = async (text) => { window.copied.push(text); }; });
  const claudeRow = (name) => section.getByTestId("remote-thread-entry").filter({ hasText: name });
  const fromMenu = async (name, item) => { await claudeRow(name).click({ button: "right" }); await page.getByTestId(`thread-menu-${item}`).click(); };
  await claudeRow("Terminal 3").click({ button: "right" });
  check("the menu of a Claude conversation has only what works there", JSON.stringify(await page.getByTestId("thread-menu").getByRole("menuitem").allTextContents())
    === JSON.stringify(["고정", "읽지 않음으로 표시", "폴더 열기", "경로 복사", "ID 복사"]));
  if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT.replace(".png", "-menu.png"), animations: "disabled" });
  await page.keyboard.press("Escape");
  check("the tooltip has the whole title and the folder", await claudeRow("Terminal 3").getAttribute("title") === `Terminal 3\n${repository}`);
  check("Escape gives the focus back to the row", await claudeRow("Terminal 3").evaluate((element) => element === document.activeElement));
  // 첫 턴이 세션을 바꾸므로 목록의 값이 아니라 지금 읽은 값을 복사한다.
  session = "now-3";
  await fromMenu("Terminal 3", "copy-id");
  await page.waitForFunction(() => window.copied.length === 1);
  await fromMenu("Terminal 3", "copy-path");
  check("the copied id is the session that the host has now", JSON.stringify(await page.evaluate(() => window.copied)) === JSON.stringify(["now-3", repository]));
  await fromMenu("Terminal 3", "unread");
  await claudeRow("Terminal 3").getByRole("img", { name: "읽지 않음" }).waitFor({ timeout: 10_000 });
  await fromMenu("Terminal 3", "pin");
  await claudeRow("Terminal 3").getByTestId("remote-pinned").waitFor({ timeout: 10_000 });
  const titles = () => section.locator(".thread-title").allTextContents();
  check("a pinned conversation is first and leaves five others", (await titles())[0] === "Terminal 3" && (await titles()).length === 6);
  if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT.replace(".png", "-pinned.png"), animations: "disabled" });
  await fromMenu("Terminal 3", "pin");
  await section.getByTestId("remote-pinned").waitFor({ state: "detached", timeout: 10_000 });
  // 기록 속의 폴더는 이 PC 에 없다. 있는 것으로 답한다.
  await app.evaluate(({ ipcMain }) => {
    ipcMain.removeHandler("akra:folder-exists");
    ipcMain.handle("akra:folder-exists", () => !globalThis.foldersGone);
  });
  await section.getByTestId("remote-new-thread").click();
  const source = page.getByTestId("remote-source");
  await source.waitFor({ timeout: 10_000 });
  check("a new conversation sends the work folder of the open conversation", starts.length === 1 && starts[0].cwd?.endsWith("example-app")
    && !gateway.receivedMethods.includes("thread/start"));
  const banner = page.getByTestId("remote-banner");
  const bannerText = await banner.innerText();
  check("the banner names the folder and the sandbox in one line",
    bannerText.includes(starts[0].cwd) && bannerText.includes(process.platform === "win32" ? "sandbox 필요" : "작업 폴더 쓰기") && (await banner.boundingBox()).height < 50);
  check("a conversation without an answer has no session to go on with", bannerText.includes("터미널에서 시작"));
  await page.getByTestId("claude-policy").click();
  check("the permission button tells the whole rule", (await page.getByTestId("claude-policy-pop").innerText()).includes("sandbox 밖에서 실행하기 전에는 묻습니다"));
  if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT.replace(".png", "-policy.png"), animations: "disabled" });
  await page.keyboard.press("Escape");

  // 터미널에 저장한 모델과 수준이 보인다. 고른 값은 다음 턴에 한 번 보내고, host 가 이어서 쓴다. 권한은 고를 수 없다.
  const chip = (name) => page.getByTestId(`next-turn-${name}`);
  await chip("effort").filter({ hasText: "xhigh" }).waitFor({ timeout: 10_000 });
  check("the model and the effort of the terminal are beside the input, and no permission to choose",
    (await chip("model").innerText()).includes("claude-opus-5-6") && (await chip("policy").count()) === 0);
  await chip("model").click();
  // 고정한 수준만 지울 수 있게, 이미 따르고 있어도 다시 고를 수 있다.
  await page.getByTestId("next-turn-model-pop").locator('[data-value="terminal"]').click();
  check("the settings of the terminal can be chosen again, with the effort of the terminal", (await chip("model").getAttribute("class")).includes("chip-pending")
    && (await chip("effort").innerText()).includes("xhigh"));
  if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT.replace(".png", "-models.png"), animations: "disabled" });
  await page.getByTestId("next-turn-model-pop").locator('[data-value="sonnet"]').click();
  await page.keyboard.press("Escape");
  check("another model starts with its own effort", (await chip("model").innerText()).includes("Sonnet") && (await chip("effort").innerText()).includes("medium"));
  if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT.replace(".png", "-model.png"), animations: "disabled" });

  await page.getByTestId("composer-input").fill("hello Claude");
  await page.getByTestId("composer-send").click();
  await page.locator('[data-testid="next-turn-model"]:not(.chip-pending)').filter({ hasText: "Sonnet" }).waitFor({ timeout: 10_000 });
  gateway.sendAppServerNotification("thread/settings/updated", { threadId: thread.id, threadSettings: { model: "sonnet", effort: "medium" } }, HOST);
  await chip("model").filter({ hasText: "Sonnet" }).waitFor({ timeout: 10_000 });
  check("the choice goes with the turn and stays", turnSettings.join(" ") === "sonnet,medium");
  gateway.sendAppServerNotification("turn/started", { threadId: thread.id, turn: { id: "turn-1", status: "inProgress", error: null, items: [] } }, HOST);
  await page.getByTestId("composer-interrupt").waitFor({ timeout: 10_000 });
  // Claude host 가 보내는 모양이다 (crates/outbound/src/adapter/outbound/claude_cli/host/items.rs).
  const at = { threadId: thread.id, turnId: "turn-1" };
  const userMessage = { type: "userMessage", id: "u1", content: [{ type: "text", text: "hello Claude", text_elements: [] }] };
  gateway.sendAppServerNotification("item/started", { ...at, item: userMessage, startedAtMs: 1 }, HOST);
  gateway.sendAppServerNotification("item/completed", { ...at, item: userMessage, completedAtMs: 1 }, HOST);
  gateway.sendAppServerNotification("item/started", { ...at, item: { type: "agentMessage", id: "a1", text: "" }, startedAtMs: 1 }, HOST);
  gateway.sendAppServerNotification("item/agentMessage/delta", { ...at, itemId: "a1", delta: "Hello from" }, HOST);
  await page.getByText("Hello from").waitFor({ timeout: 10_000 });
  const approval = { ...at, itemId: "c0", startedAtMs: 1, kind: "command", environmentId: null, command: "curl example.com", cwd: thread.cwd, reason: "허용하면 sandbox 밖에서 실행할 수 있습니다." };
  gateway.sendServerRequest(HOST, { id: "claude-approval-1", method: "item/commandExecution/requestApproval", params: approval });
  const card = page.getByTestId("approval");
  await card.waitFor({ timeout: 10_000 });
  check("the card shows the command and that it can leave the sandbox", (await card.innerText()).includes("curl example.com") && (await card.innerText()).includes("sandbox 밖"));
  if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT.replace(".png", "-approval.png"), animations: "disabled" });
  await page.getByTestId("approval-accept").click();
  await card.waitFor({ state: "detached", timeout: 10_000 });
  for (let tries = 0; gateway.serverRequestReplies.length === 0 && tries < 50; tries += 1) await new Promise((resolve) => setTimeout(resolve, 100));
  check("the answer goes to the Claude host once", JSON.stringify(gateway.serverRequestReplies) === JSON.stringify([{ host: HOST, requestId: "claude-approval-1", result: { decision: "accept" } }]));
  const report = join(userData, "report.md").replaceAll("\\", "/");
  writeFileSync(report, "first result");
  const shot = join(userData, "shot.png").replaceAll("\\", "/");
  writeFileSync(shot, Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64"));
  const items = [
    userMessage,
    { type: "agentMessage", id: "a1", text: "Hello from Claude" },
    { type: "agentMessage", id: "a2", text: `[report](<${report}>) \`${report}:3\`` },
    { type: "commandExecution", id: "c1", command: "ls -a", cwd: thread.cwd, commandActions: [], status: "completed", aggregatedOutput: "a.txt", akraTitle: "List the files" },
    { type: "imageView", id: "i1", path: shot, status: "completed" },
    { type: "dynamicToolCall", id: "i2", tool: "Read", arguments: { file_path: "/work/src/gone.png" }, status: "failed", success: false, contentItems: [{ type: "inputText", text: "File does not exist." }] },
    { type: "fileChange", id: "f1", status: "completed", changes: [{ path: "a.txt", kind: { type: "update", move_path: null }, diff: "-one\n+two\n" }] },
    { type: "dynamicToolCall", id: "d1", tool: "Grep", arguments: { pattern: "needle", path: "/work/src" }, status: "completed", success: true, contentItems: [{ type: "inputText", text: "a.txt" }] },
  ];
  gateway.sendAppServerNotification("turn/completed", { threadId: thread.id, turn: { id: "turn-1", status: "completed", error: null, items } }, HOST);
  const turn = page.locator('[data-turn-id="turn-1"][data-status="completed"]');
  await turn.getByText("Hello from Claude", { exact: true }).waitFor({ timeout: 10_000 });
  check("the input of Claude does not look like the one of ChatGPT", (await page.locator(".composer-area[data-poc]").count()) === 0);
  check("the prompt went to the Claude host once", turnInputs.length === 1 && turnInputs[0][0].text === "hello Claude" && !gateway.receivedMethods.includes("turn/start"));
  const shown = await turn.innerText();
  check("the turn shows the command, the file change, and the other tool as steps",
    ["명령 1개 실행", "파일 변경 1회", "검색 1회", "그림 1개 봄", "파일 1개 변경", "a.txt"].every((text) => shown.includes(text)));
  const activity = turn.getByTestId("item-activity").first();
  const command = activity.getByTestId("item-command").first();
  if (await command.count() === 0) await activity.getByRole("button").first().click();
  const commandLine = await command.innerText();
  await command.getByRole("button").first().click();
  check(`the row says what the command does, and the opened row shows the command (${commandLine.replaceAll("\n", " ")})`,
    commandLine.includes("List the files") && !commandLine.includes("ls -a") && (await command.innerText()).includes("ls -a"));
  const searchLine = await activity.getByTestId("item-tool").filter({ hasText: "검색" }).innerText();
  check(`a tool row says what it looked for (${searchLine.replaceAll("\n", " ")})`, searchLine.includes("needle · work/src"));
  const viewed = activity.getByTestId("item-tool").filter({ hasText: "shot.png" });
  await viewed.getByRole("button").first().click();
  check("the picture that Claude read is on the screen",
    await page.waitForFunction(() => document.querySelector(".step-image img")?.naturalWidth === 1, null, { timeout: 10_000 }).then(() => true, () => false));
  const missed = activity.getByTestId("item-tool").filter({ hasText: "src/gone.png" });
  await missed.getByRole("button").first().click();
  check("a picture that Claude could not read keeps the reason", (await missed.innerText()).includes("File does not exist.") && (await missed.locator(".step-image").count()) === 0);
  check("the first prompt names the conversation", await section.getByTestId("remote-thread-entry").filter({ hasText: "hello Claude" }).count() === 1);
  const input = page.getByTestId("composer-input");
  gateway.sendAppServerNotification("akra/claude/promptSuggestion", { ...at, suggestion: "run the tests" }, HOST);
  await page.getByTestId("next-prompt-accept").waitFor({ timeout: 10_000 });
  if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT.replace(".png", "-suggestion.png"), animations: "disabled" });
  check("the suggestion waits outside the draft", (await input.inputValue()) === "" && (await input.getAttribute("placeholder")) === "run the tests");
  await input.press("Tab");
  check("Tab puts the suggestion of Claude in the draft and sends nothing", (await input.inputValue()) === "run the tests" && sentTurns() === 1
    && ![...gateway.receivedMethods, ...gateway.remoteReceivedMethods].some((method) => method.startsWith("akra/auxiliary/")));
  await input.fill("");
  if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT, animations: "disabled" });

  await page.getByTestId("answer-file").nth(1).waitFor({ timeout: 10_000 });
  check("a file that Claude writes as code is a link", (await page.getByTestId("answer-file").nth(1).innerText()) === `${report}:3`);
  await page.getByTestId("answer-file").first().click();
  const doc = page.getByTestId("answer-document");
  await doc.getByText("first result").waitFor({ timeout: 10_000 });
  gateway.sendAppServerNotification("turn/started", { threadId: thread.id, turn: { id: "turn-2", status: "inProgress", error: null, items: [] } }, HOST);
  await page.getByTestId("composer-interrupt").waitFor({ timeout: 10_000 });
  writeFileSync(report, "second result");
  gateway.sendAppServerNotification("turn/completed", { threadId: thread.id, turn: { id: "turn-2", status: "completed", error: null, items: [
    { type: "agentMessage", id: "w1", text: "Looking at the report", phase: "commentary" },
    { type: "commandExecution", id: "w2", command: "cat report.md", cwd: thread.cwd, commandActions: [], status: "completed", aggregatedOutput: "", akraTitle: "Read the report" },
    { type: "agentMessage", id: "w3", text: "The report is new", phase: "final_answer" },
  ] } }, HOST);
  await doc.getByText("second result").waitFor({ timeout: 10_000 });
  const answered = page.locator('[data-turn-id="turn-2"]');
  check("a finished turn of Claude shows the answer and folds the work", (await answered.innerText()).includes("The report is new") && !(await answered.innerText()).includes("Looking at the report"));
  await answered.getByTestId("turn-work").click();
  await answered.getByText("Looking at the report").waitFor({ timeout: 10_000 });
  await answered.getByTestId("turn-work").click();
  check("a document is read again when the turn of Claude ends", true);
  await page.getByTestId("answer-document-close").click();
  check("the documents panel and its button count the files of Claude", await page.getByTestId("thread-file").count() === 1
    && (await page.getByTestId("documents-toggle").innerText()).trim() === "문서 1");

  // 변경, 그래프, 터미널은 화면에 있는 Claude 대화의 폴더를 본다. 마지막에 연 Codex 대화의 폴더가 아니다. 진짜 셸은 열지 않는다.
  await app.evaluate(({ ipcMain }) => {
    globalThis.terminals = [];
    ipcMain.removeHandler("akra:terminal-open");
    ipcMain.handle("akra:terminal-open", (_event, { cwd }) => { globalThis.terminals.push(cwd); return { ok: true, id: globalThis.terminals.length, cwd: globalThis.home ?? cwd, shell: "fixture" }; });
    for (const channel of ["akra:terminal-write", "akra:terminal-resize", "akra:terminal-close"]) ipcMain.removeAllListeners(channel);
    globalThis.typed = [];
    ipcMain.on("akra:terminal-write", (_event, id, text) => globalThis.typed.push(`${id} ${text}`));
  });
  await section.getByTestId("remote-thread-entry").filter({ hasText: "Terminal 0" }).click();
  await page.getByText("Changed a.txt").waitFor({ timeout: 10_000 });
  check("the window title names the Claude conversation", /^Terminal 0 - .+ - Akra ADE$/.test(await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].getTitle())));
  check("the recap of Claude is under the answer", (await page.getByTestId("item-recap").innerText()) === "요약 a.txt 를 고쳤습니다. 다음은 시험입니다.");
  if (process.env.SHOT) await shoot("");
  await page.getByTestId("review-toggle").filter({ hasText: "+1" }).waitFor({ timeout: 10_000 });
  const documentPanel = page.getByTestId("documents-panel");
  await documentPanel.getByText("적은 PR 이 없습니다").waitFor({ timeout: 10_000 });
  // 터미널의 Claude 가 그사이 PR 을 만들었다.
  pullRequests = [7, 8].map((number) => `https://github.com/acme/app/pull/${number}`);
  await page.getByTestId("documents-refresh").click();
  await documentPanel.getByText("GitHub (2)").waitFor({ timeout: 10_000 });
  const pullRequestLinks = documentPanel.getByTestId("documents-item").locator("a");
  check("the documents panel lists the pull requests of Claude, the latest first", (await pullRequestLinks.allInnerTexts()).join() === "acme/app PR #8,acme/app PR #7"
    && (await pullRequestLinks.first().getAttribute("href")) === "https://github.com/acme/app/pull/8");
  if (process.env.SHOT) await shoot("-docs");
  // 터미널에서 고른 답은 접힌 과정 밖에 보인다. 하위 작업에 준 지시는 그 줄을 펼치면 보인다.
  const decided = await page.getByTestId("claude-asked").innerText();
  check("the questions of Claude and the chosen answers are in the conversation",
    ["두 호출을 함께 고칠까요?", "함께 고친다 (Recommended)", "언제 배포할까요?", "검토가 끝난 뒤, 월요일에"].every((text) => decided.includes(text)) && !decided.includes("continue with these"));
  const task = page.getByTestId("item-tool").filter({ hasText: "Find the callers" });
  if (!(await task.isVisible())) await page.locator(".activity-summary").filter({ hasText: "하위 작업 1회" }).click();
  await task.getByRole("button").first().click();
  check("a sub-task shows what it was told, and its result",
    (await task.getByTestId("step-request").innerText()).includes("Do not edit files.") && (await task.innerText()).includes("Two callers."));
  if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT.replace(".png", "-asked.png"), animations: "disabled" });
  await task.getByRole("button").first().click();
  const bar = await page.getByTestId("gateway-info").innerText();
  check("the top bar names the folder, the conversation, and the branch of Claude", ["other-app", "Terminal 0", "claude-work"].every((text) => bar.includes(text)));
  await fromMenu("Terminal 0", "unread");
  await claudeRow("Terminal 0").getByRole("img", { name: "읽지 않음" }).waitFor({ timeout: 10_000 });
  await claudeRow("Terminal 0").click();
  await claudeRow("Terminal 0").getByRole("img", { name: "읽지 않음" }).waitFor({ state: "detached", timeout: 10_000 });
  check("a click on the open conversation marks it as read", true);
  check("a conversation of Claude has no fork button", (await page.getByTestId("thread-fork").count()) === 0);
  await page.getByRole("button", { name: "변경 검토", exact: true }).click();
  const tree = page.getByTestId("working-tree");
  await tree.locator('[data-git-path="a.txt"]').waitFor({ timeout: 10_000 });
  check("the change panel shows the files of Claude", (await tree.getByTestId("working-tree-summary").innerText()) === "파일 1개");
  await tree.locator('[data-git-path="a.txt"] summary').first().click();
  await tree.getByText("two", { exact: true }).first().waitFor({ timeout: 10_000 });
  // 고른 줄과 답변의 글은 Claude 대화의 초안에 들어간다. 보내지 않는다.
  await tree.locator('[data-additions] [data-column-number="1"]').click();
  await tree.getByTestId("diff-quote").click();
  const quoted = "a.txt 1번째 줄 (변경 후):\n```diff\n+two\n```\n\n";
  // 포커스는 다음 프레임에 온다. 그 전에 글을 고르면 고른 것이 풀린다.
  const inputFocused = () => page.waitForFunction(() => document.activeElement?.dataset.testid === "composer-input");
  await inputFocused();
  check("chosen lines go into the draft of Claude", (await input.inputValue()) === quoted && sentTurns() === 1);
  await page.getByText("Changed a.txt").selectText();
  await page.getByText("Changed a.txt").click({ button: "right" });
  await page.getByTestId("conversation-menu-quote").click();
  await inputFocused();
  check("chosen words of an answer go behind them", (await input.inputValue()) === quoted + "> Changed a.txt\n\n");
  await input.fill("");
  if (process.env.AKRA_QA_SCREENSHOT) {
    await page.evaluate(async () => { for (let i = 0; i < 3; i += 1) await new Promise(requestAnimationFrame); });
    writeFileSync(process.env.AKRA_QA_SCREENSHOT.replace(".png", "-review.png"), Buffer.from(await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64")), "base64"));
  }
  await page.getByTestId("terminal-toggle").click();
  await page.getByTestId("terminal-tab").waitFor({ timeout: 10_000 });
  for (let tries = 0; (await app.evaluate(() => globalThis.terminals.length)) === 0 && tries < 50; tries += 1) await page.waitForTimeout(100);
  check("a terminal opens in the folder of Claude", JSON.stringify(await app.evaluate(() => globalThis.terminals)) === JSON.stringify([repository]));
  await page.getByTestId("terminal-toggle").click();
  await clickTool(page, "git-graph-toggle");
  for (let tries = 0; graphFolders.length === 0 && tries < 50; tries += 1) await page.waitForTimeout(100);
  check("the graph reads the repository of Claude", graphFolders.length > 0 && graphFolders.every((folder) => folder === repository));

  // Claude 가 일하는 동안에는 그 작업 트리의 HEAD 를 바꾸지 못한다. 계획은 볼 수 있다.
  await page.getByTestId("git-graph-row").nth(3).click({ button: "right" });
  await page.getByTestId("git-action-reset").click();
  const run = page.getByTestId("git-plan-run");
  await run.waitFor({ timeout: 10_000 });
  check("a plan can run while Claude is idle", await run.isEnabled());
  const working = { threadId: "claude-terminal-0", turn: { id: "turn-9", status: "inProgress", error: null, items: [] } };
  gateway.sendAppServerNotification("turn/started", working, HOST);
  await page.getByTestId("git-plan").getByText("턴이 실행 중입니다").waitFor({ timeout: 10_000 });
  check("a running turn of Claude blocks the plan", await run.isDisabled());
  gateway.sendAppServerNotification("turn/completed", { ...working, turn: { ...working.turn, status: "interrupted" } }, HOST);
  await page.getByTestId("git-plan").getByText("턴이 실행 중입니다").waitFor({ state: "detached", timeout: 10_000 });
  check("the plan can run again after the turn", await run.isEnabled());
  await page.getByTestId("git-plan-cancel").click();
  await page.getByRole("button", { name: "이어서 하기" }).click();
  await inputFocused();
  check("a stopped turn of Claude can go on from the draft", (await input.inputValue()).length > 0 && sentTurns() === 1);
  await input.fill("");

  await section.getByTestId("remote-thread-entry").filter({ hasText: "Terminal 1" }).click();
  await page.getByTestId("gateway-info").getByText("Terminal 1", { exact: true }).waitFor({ timeout: 10_000 });
  await page.getByTestId("terminal-toggle").click();
  await page.getByTestId("terminal-add").click();
  for (let tries = 0; (await app.evaluate(() => globalThis.terminals.length)) === 1 && tries < 50; tries += 1) await page.waitForTimeout(100);
  check("a terminal opens in the folder of a conversation that is not read yet", JSON.stringify(await app.evaluate(() => globalThis.terminals)) === JSON.stringify([repository, repository]));
  await page.getByTestId("terminal-toggle").click();
  await section.getByTestId("remote-thread-entry").filter({ hasText: "Terminal 0" }).click();
  await page.getByText("Changed a.txt").waitFor({ timeout: 10_000 });

  // 대화는 앱 안의 새 터미널에서 이어진다. 두 곳이 한 세션에 함께 쓰지 않게, 일하는 동안에는 열지 않는다.
  const terminal = page.getByTestId("claude-terminal");
  // 지운 워크트리의 대화는 터미널에서 이을 수 없다. 폴더가 돌아오면 다시 이을 수 있다.
  const folderGoes = async (gone) => {
    await app.evaluate((_electron, value) => { globalThis.foldersGone = value; }, gone);
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  };
  await folderGoes(true);
  await page.getByTestId("claude-folder-missing").filter({ hasText: "이 PC 에서 찾을 수 없는 폴더입니다" }).waitFor({ timeout: 10_000 });
  check("a conversation whose folder is gone does not offer the terminal", (await terminal.count()) === 0);
  await folderGoes(false);
  await terminal.waitFor({ timeout: 10_000 });
  gateway.sendAppServerNotification("turn/started", working, HOST);
  await page.getByTitle("지금 턴이 끝난 뒤에 이어 갈 수 있습니다").waitFor({ timeout: 10_000 });
  check("a working conversation does not go on in a terminal", await terminal.isDisabled());
  gateway.sendAppServerNotification("turn/completed", { ...working, turn: { ...working.turn, status: "completed" } }, HOST);
  session = "x; calc";
  await page.locator('[data-testid="claude-terminal"]:enabled').click();
  await page.getByText("이 대화의 Claude 세션을 찾지 못했습니다.").first().waitFor({ timeout: 10_000 });
  session = "0f4b7a52-1111-4222-8333-944455556666";
  readStatus = "active";
  await terminal.click();
  await page.getByText("방금 턴이 시작되었습니다.").first().waitFor({ timeout: 10_000 });
  readStatus = "idle";
  check("a turn that starts meanwhile keeps the terminal closed", (await app.evaluate(() => globalThis.terminals.length)) === 2);
  await terminal.click();
  for (let tries = 0; (await app.evaluate(() => globalThis.typed.length)) === 0 && tries < 50; tries += 1) await page.waitForTimeout(100);
  check("a conversation goes on in a new terminal of its folder", JSON.stringify(await app.evaluate(() => [globalThis.typed, globalThis.terminals]))
    === JSON.stringify([[`3 claude --resume ${session}\r`], [repository, repository, repository]]));
  check("beside an open panel the notice is still one line and its button holds its words", (await banner.boundingBox()).height < 50
    && await terminal.evaluate((node) => node.scrollWidth <= node.clientWidth));
  check("the button waits for the start of Claude", await terminal.isDisabled());
  openPid = 4242;
  await terminal.click();
  await page.getByText("이 대화는 이미 다른 Claude Code (pid 4242) 에 열려 있습니다").first().waitFor({ timeout: 10_000 });
  openPid = null;
  // 터미널에서 일하는 Claude 는 보내기 전에 보인다.
  const terminalNote = page.getByTestId("claude-terminal-note");
  check("nothing is said about a terminal that is not there", (await terminalNote.count()) === 0);
  terminals = [{ threadId: "claude-terminal-0", status: "waiting", waitingFor: "permission prompt" }, { threadId: "claude-terminal-2", status: "busy", waitingFor: null }];
  await terminalNote.filter({ hasText: "승인을 기다립니다" }).waitFor({ timeout: 15_000 });
  await claudeRow("Terminal 0").getByRole("img", { name: "승인 대기" }).waitFor({ timeout: 10_000 });
  await claudeRow("Terminal 2").getByRole("img", { name: "진행 중" }).waitFor({ timeout: 10_000 });
  check("a Claude Code in a terminal shows what it does, and is not opened a second time", (await terminal.count()) === 0);
  if (process.env.SHOT) await shoot("-terminal");
  // 1분 동안 답이 없으면 알린다. 시계만 옮긴다.
  await page.evaluate(() => { const now = performance.now.bind(performance); performance.now = () => now() + 60_000; });
  await page.waitForFunction(() => window.notices.some(({ text }) => text.join(": ") === "Terminal 0: 터미널에서 승인을 기다립니다."), null, { timeout: 15_000 });
  check("a terminal that waits for a minute is announced once", (await page.evaluate(() => window.notices.filter(({ text }) => text[1].startsWith("터미널")).length)) === 1);
  // 상태로 묶으면 두 앱의 대화가 한 목록에 있다. Claude 구역에는 새 대화와 연결 상태만 남는다.
  const grouped = (name) => page.locator(`[data-attention-group="${name}"]`);
  await page.getByRole("button", { name: "상태", exact: true }).click();
  await grouped("mine").getByTestId("remote-thread-entry").filter({ hasText: "Terminal 0" }).waitFor({ timeout: 10_000 });
  if (process.env.SHOT) await shoot("-status");
  check("the state list holds the conversations of both apps",
    await grouped("mine").getByTestId("remote-thread-entry").filter({ hasText: "Terminal 0" }).getByTestId("thread-reason").evaluate((node) => node.innerText === "터미널에서 승인 대기" && node.scrollWidth <= node.clientWidth)
    && (await grouped("read").getByTestId("remote-thread-entry").first().innerText()).includes("other-app · Claude")
    && (await grouped("working").getByTestId("remote-thread-entry").filter({ hasText: "Terminal 2" }).count()) === 1
    && (await page.locator(".sidebar").getByTestId("thread-entry").count()) === 1);
  check("the Claude section keeps its line and gives its list away", (await section.getByTestId("remote-thread-entry").count()) === 0
    && (await section.getByTestId("remote-new-thread").isEnabled()) && (await section.getByTestId("remote-show-all").count()) === 0);
  await grouped("mine").getByTestId("remote-thread-entry").filter({ hasText: "Terminal 0" }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "고정", exact: true }).click();
  await page.getByTestId("pinned-threads").getByTestId("remote-thread-entry").filter({ hasText: "Terminal 0" }).waitFor({ timeout: 10_000 });
  await page.getByRole("button", { name: "프로젝트", exact: true }).click();
  await claudeRow("Terminal 0").getByTestId("remote-pinned").waitFor({ timeout: 10_000 });
  check("a pin made in the state list is a pin of the section", (await page.getByTestId("pinned-threads").count()) === 0);
  await claudeRow("Terminal 0").click({ button: "right" });
  await page.getByRole("menuitem", { name: "고정 해제", exact: true }).click();
  // 현황판, 배지, 다음 할 일도 Claude 의 대화를 센다.
  const badge = Number(await page.getByTestId("fleet-badge").innerText());
  await page.getByTestId("fleet-open").click();
  const fleetRow = page.getByTestId("fleet-row").filter({ hasText: "Terminal 0" });
  await fleetRow.waitFor({ timeout: 10_000 });
  check("the fleet says that Claude waits in a terminal", /터미널에서 승인 대기 · other-app · Claude/.test(await fleetRow.innerText())
    && (await page.getByTestId("fleet-claude").count()) === 0 && badge === (await page.getByTestId("fleet-row").count()) && (await page.getByTestId("fleet-running").innerText()).includes("Terminal 2"));
  if (process.env.SHOT) await shoot("-fleet");
  await page.keyboard.press("ControlOrMeta+y");
  await terminalNote.waitFor({ timeout: 10_000 });
  await page.getByTestId("fleet-open").click();
  await fleetRow.getByRole("button", { name: "대화 열기" }).click();
  await terminalNote.waitFor({ timeout: 10_000 });
  check("the next demand and the row open the Claude conversation", true);
  // 긴 턴이 터미널에서 끝나고 1분 동안 답이 없으면 읽을 것이다. 그 터미널에 글을 쓰면 읽은 것이다. 개발 서버가 오래 돌아도 턴은 끝났다.
  const terminal2 = (name) => claudeRow("Terminal 2").getByRole("img", { name });
  terminals = [terminals[0], { ...terminals[1], status: "shell", statusAtMs: Date.now() - 16 * 60_000, promptedAtMs: 1 }];
  await terminal2("진행 중").waitFor({ state: "detached", timeout: 15_000 });
  check("an answer that just came in a terminal is not unread yet", (await terminal2("읽지 않음").count()) === 0);
  await page.evaluate(() => { const now = performance.now.bind(performance); performance.now = () => now() + 60_000; });
  await terminal2("읽지 않음").waitFor({ timeout: 15_000 });
  terminals = [terminals[0], { ...terminals[1], promptedAtMs: 2 }];
  await terminal2("읽지 않음").waitFor({ state: "detached", timeout: 15_000 });
  check("an answer that waits in a terminal is unread until the person writes there", true);
  // 터미널에서 이어 간 글이 대화를 다시 열지 않아도 온다. 턴의 상태는 화면에만 있다: 이 창에서 멈출 수 없다.
  const testRun = { type: "commandExecution", id: "tc", command: "npm test", cwd: repository, processId: null, source: "agent", status: "inProgress", commandActions: [], aggregatedOutput: null, exitCode: null, durationMs: null };
  const typed = { type: "userMessage", id: "tu", content: [{ type: "text", text: "터미널에서 시험을 부탁했다", text_elements: [] }] };
  const inTerminal = (status, waitingFor, recordedAtMs) => { terminals = [{ threadId: "claude-terminal-0", status, waitingFor, recordedAtMs }]; };
  const terminalTurn = page.locator('[data-turn-id="turn-t"]');
  terminalTurns = [{ id: "turn-t", status: "completed", error: null, startedAt: Math.floor(Date.now() / 1000), items: [typed, testRun] }];
  inTerminal("busy", null, 1);
  await terminalTurn.getByText("명령을 실행하는 중").waitFor({ timeout: 15_000 });
  check("the words of the terminal come by themselves, and its turn cannot be stopped here",
    (await terminalTurn.innerText()).includes("터미널에서 시험을 부탁했다") && (await page.getByRole("button", { name: "중단" }).count()) === 0);
  inTerminal("waiting", "permission prompt", 1);
  await terminalTurn.getByText("승인을 기다리는 중").waitFor({ timeout: 15_000 });
  if (process.env.SHOT) await shoot("-running");
  terminalTurns = [{ ...terminalTurns[0], items: [typed, { ...testRun, status: "completed", exitCode: 0 }, { type: "agentMessage", id: "ta", text: "시험이 모두 지났습니다.", phase: "final_answer" }] }];
  inTerminal("idle", null, 2);
  await terminalTurn.getByText("시험이 모두 지났습니다.").waitFor({ timeout: 15_000 });
  await page.locator('[data-turn-id="turn-t"][data-status="completed"]').waitFor({ timeout: 10_000 });
  check("the answer of the terminal ends the turn", true);
  // 여기서 쓰던 글은 그 터미널의 입력칸으로 간다. 보내는 것은 사용자이다.
  const hand = page.getByTestId("claude-terminal-hand");
  const lastTyped = () => app.evaluate(() => globalThis.typed.at(-1));
  await input.fill("first line\nsecond line");
  if (process.env.SHOT) await shoot("-hand");
  // 안내가 말하는 터미널은 앱의 세 번째 탭이다.
  await page.getByTestId("terminal-tab").first().click();
  await page.getByTestId("terminal-hide").click();
  await page.getByTestId("claude-terminal-show").click();
  await page.waitForFunction(() => document.activeElement?.closest('[data-testid="terminal-view"]') !== null, null, { timeout: 10_000 });
  const shownTab = () => page.locator('[data-testid="terminal-tab"][aria-pressed="true"]').innerText();
  check("the note opens the tab that holds the conversation", (await shownTab()).startsWith("3: claude"));
  terminals = [{ ...terminals[0], status: "waiting", waitingFor: "dialog open" }];
  await hand.click();
  await page.getByText("지금 글을 받지 않습니다").first().waitFor({ timeout: 10_000 });
  check("words do not answer a menu of the terminal", (await input.inputValue()) === "first line\nsecond line" && !(await lastTyped()).includes("first line"));
  inTerminal("idle", null, 2);
  const copiedBefore = await page.evaluate(() => window.copied.length);
  await hand.click();
  await page.getByText("그 터미널에 붙여 넣으세요").first().waitFor({ timeout: 10_000 });
  check("a terminal that would run each line gets a copy instead", (await page.evaluate((from) => window.copied.slice(from), copiedBefore)).join() === "first line\nsecond line"
    && (await input.inputValue()) === "first line\nsecond line" && !(await lastTyped()).includes("first line"));
  // 붙여 넣고 돌아온 사람은 알림에서 지운다. 그 사이에 고친 글은 지우지 않는다. ↑ 로 되찾는다.
  const forget = page.locator(".toast").getByRole("button", { name: "여기서 지우기" });
  await input.fill("first line, changed");
  await forget.click();
  await page.locator(".toast").filter({ hasText: "복사한 뒤에 바뀐 초안이라 지우지 않았습니다." }).waitFor({ timeout: 10_000 });
  const kept = await input.inputValue();
  await input.fill("first line\nsecond line");
  await hand.click();
  await forget.click();
  await hand.waitFor({ state: "detached", timeout: 10_000 });
  check("a copied draft is cleared on request, but not one that changed after the copy", kept === "first line, changed" && (await input.inputValue()) === "");
  await input.press("ArrowUp");
  await hand.waitFor({ timeout: 10_000 });
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows().forEach((window) => window.webContents.send("akra:terminal-data", 3, "\u001b[?2004h")));
  await page.waitForFunction(() => [...document.querySelectorAll('[data-testid="terminal-view"]')].some((view) => view.akraTerminal?.modes.bracketedPasteMode), null, { timeout: 10_000 });
  await hand.click();
  await hand.waitFor({ state: "detached", timeout: 10_000 });
  check("the draft goes to the input of its own terminal, and nothing sends it", (await lastTyped()) === "3 \u001b[200~first line\rsecond line\u001b[201~"
    && (await input.inputValue()) === "" && await page.getByTestId("terminal-dock").isVisible());
  await page.keyboard.press("Control+j");
  for (let tries = 0; tries < 100 && (await lastTyped()) !== "3 \n"; tries += 1) await page.waitForTimeout(50);
  check("Ctrl+J in the tab of a conversation is a new line of Claude, not the key of the app", (await lastTyped()) === "3 \n" && await page.getByTestId("terminal-dock").isVisible());
  const typedLines = () => app.evaluate(() => globalThis.typed.slice(-3).join("|"));
  await page.keyboard.type("a");
  await page.keyboard.press("Shift+Enter");
  await page.keyboard.type("b");
  for (let tries = 0; tries < 100 && !(await typedLines()).endsWith("3 b"); tries += 1) await page.waitForTimeout(50);
  check("Shift+Enter in the tab of a conversation is a new line, and does not send", (await typedLines()) === "3 a|3 \n|3 b", await typedLines());
  // 한글 입력기는 조합을 끝내자마자 Enter 를 준다. xterm 은 조합한 글자를 조금 뒤에 보내므로, 줄바꿈이 앞서면 안 된다.
  await page.evaluate(async () => {
    const area = document.activeElement;
    area.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
    area.value += "요";
    area.dispatchEvent(new CompositionEvent("compositionupdate", { bubbles: true, data: "요" }));
    await new Promise((done) => setTimeout(done, 30)); // xterm 은 조합한 글의 끝 자리를 조금 뒤에 안다.
    area.dispatchEvent(new CompositionEvent("compositionend", { bubbles: true, data: "요" }));
    area.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "Enter", code: "Enter", keyCode: 13, shiftKey: true }));
  });
  await page.keyboard.press("Enter");
  for (let tries = 0; tries < 100 && !(await typedLines()).endsWith("3 \r"); tries += 1) await page.waitForTimeout(50);
  check("the new line comes after the letter that the input method just finished, and Enter still sends", (await typedLines()) === "3 요|3 \n|3 \r", JSON.stringify(await typedLines()));
  await input.press("ArrowUp");
  check("words that were handed over can be found again", (await input.inputValue()) === "first line\nsecond line");
  // 일하는 Claude 의 탭은 묻고 닫는다. 쉬는 때에는 묻지 않는다.
  inTerminal("busy", null, 2);
  await terminalNote.filter({ hasText: "일하고 있습니다" }).waitFor({ timeout: 15_000 });
  await page.getByTestId("terminal-close").nth(2).click();
  await page.getByTestId("confirm").getByRole("button", { name: "취소" }).click();
  check("a tab whose Claude works stays when the person says no", (await page.getByTestId("terminal-tab").count()) === 3);
  // 상태를 읽지 못하면 쉬는 것으로 보지 않는다.
  terminals = null;
  await terminalNote.waitFor({ state: "detached", timeout: 15_000 });
  await page.getByTestId("terminal-close").nth(2).click();
  await page.getByTestId("confirm").filter({ hasText: "확인하지 못했습니다" }).getByRole("button", { name: "취소" }).click();
  inTerminal("idle", null, 2);
  await terminalNote.filter({ hasText: "열려 있습니다" }).waitFor({ timeout: 15_000 });
  // Claude 가 그 탭에서 끝났다. 다음에 이 대화를 연 터미널은 앱의 것이 아닐 수 있다.
  terminals = [];
  await terminalNote.waitFor({ state: "detached", timeout: 15_000 });
  inTerminal("idle", null, 2);
  await hand.waitFor({ timeout: 15_000 });
  await hand.click();
  await page.waitForFunction((least) => window.copied.length >= least, copiedBefore + 2, { timeout: 10_000 });
  check("the note names no tab for a terminal that is not of the app", (await page.getByTestId("claude-terminal-show").count()) === 0);
  check("a terminal that ended gets no words", (await app.evaluate(() => globalThis.typed.filter((text) => text.includes("first line")).length)) === 1
    && (await input.inputValue()) === "first line\nsecond line");
  await input.fill("");
  // 터미널에서 되감은 턴은 사라진다.
  terminalTurns = [];
  inTerminal("idle", null, 3);
  await terminalTurn.waitFor({ state: "detached", timeout: 15_000 });
  await page.getByText("Changed a.txt").first().waitFor({ timeout: 10_000 });
  terminals = [];
  await terminalNote.waitFor({ state: "detached", timeout: 15_000 });
  await terminal.waitFor({ timeout: 10_000 });
  // 터미널로 알 수 없는 `claude -p` 나 편집기가 이어 썼다. 다른 화면에서 그 대화를 다시 누르면 새 글이 보인다.
  const chooseAgain = async () => { await page.getByTestId("fleet-open").click(); await section.getByTestId("remote-thread-entry").filter({ hasText: "Terminal 0" }).click(); };
  const headless = page.locator('[data-turn-id="turn-p"]');
  terminalTurns = [{ id: "turn-p", status: "completed", error: null, startedAt: Math.floor(Date.now() / 1000), items: [{ type: "agentMessage", id: "pa", text: "편집기에서 이어 쓴 답", phase: "final_answer" }] }];
  await chooseAgain();
  await headless.getByText("편집기에서 이어 쓴 답").waitFor({ timeout: 10_000 });
  terminalTurns = [];
  await chooseAgain();
  await headless.waitFor({ state: "detached", timeout: 10_000 });
  check("a conversation that is chosen again reads what another claude wrote", true);
  check("a session that is open elsewhere is not opened again", (await app.evaluate(() => globalThis.terminals.length)) === 3);
  // 폴더가 없으면 셸은 홈 폴더에서 열린다. 거기서는 Claude 를 실행하지 않는다.
  await app.evaluate(() => { globalThis.home = "/home/tester"; });
  session = "1f4b7a52-1111-4222-8333-944455556666";
  const typedCount = () => app.evaluate(() => globalThis.typed.length);
  const typedBefore = await typedCount();
  await terminal.click();
  await page.waitForFunction(() => {
    const buffer = [...document.querySelectorAll('[data-testid="terminal-view"]')].at(-1)?.akraTerminal?.buffer.active;
    return Array.from({ length: 3 }, (_, line) => buffer?.getLine(line)?.translateToString(true) ?? "").join("").includes("실행하지 않았습니다");
  }, null, { timeout: 10_000 });
  check("a shell in another folder does not run Claude", (await typedCount()) === typedBefore);
  // 아직 기록이 없는 대화이다. 같은 id 로 시작해야 터미널에서 한 말이 이 대화에 온다.
  await app.evaluate(() => { globalThis.home = undefined; });
  recorded = false;
  await page.locator('[data-testid="claude-terminal"]:enabled').click();
  for (let tries = 0; (await typedCount()) === typedBefore && tries < 50; tries += 1) await page.waitForTimeout(100);
  check("a conversation without a record starts with its own id", (await app.evaluate(() => globalThis.typed.at(-1))).endsWith(` claude --session-id ${session}\r`));
  recorded = true;
  await page.getByTestId("terminal-toggle").click();

  await clickTool(page, "review-toggle");
  await tree.locator('[data-git-path="a.txt"]').waitFor({ timeout: 10_000 });
  await app.evaluate(({ ipcMain }) => {
    const url = "https://github.com/acme/app/pull/8", read = ipcMain._invokeHandlers.get("akra:git-branch-summary");
    for (const channel of ["akra:git-branch-summary", "akra:github-review-comments"]) ipcMain.removeHandler(channel);
    ipcMain.handle("akra:git-branch-summary", async (...request) => {
      const summary = await read(...request);
      return { ...summary, pullRequestError: null, pullRequest: { number: 8, title: "Fix a.txt", url, state: "OPEN", isDraft: false, baseBranch: "main", headOid: "a".repeat(40), checks: "SUCCESS" } };
    });
    ipcMain.handle("akra:github-review-comments", () => ({ items: [{ url: `${url}#discussion_r1`, author: "reviewer", location: "a.txt:1", text: "Keep the first line" }], truncated: false }));
  });
  await refreshReview(page);
  await page.getByTestId("github-handoff").getByRole("button", { name: "PR 리뷰 댓글 넘기기" }).click();
  await page.getByRole("button", { name: "이 댓글을 초안에 추가" }).click();
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]').value.includes("> Keep the first line"), null, { timeout: 10_000 });
  check("a review comment goes into the draft of the Claude conversation", true);
  await page.getByTestId("composer-input").fill("");
  // 좁은 창에서는 Codex 대화처럼 변경이 넓게 보이고, 대화로 돌아갈 수 있다.
  const resize = (width) => app.evaluate(({ BrowserWindow }, size) => BrowserWindow.getAllWindows()[0].setSize(size, 800), width);
  await page.getByTestId("review-toggle").click();
  await tree.waitFor({ state: "detached" });
  await resize(1000);
  await page.getByTestId("review-toggle").click();
  await page.locator('[data-testid="right-panel"][data-maximized="true"]').waitFor({ timeout: 10_000 });
  await page.getByTestId("review-back").click();
  await page.getByTestId("composer-input").waitFor({ timeout: 10_000 });
  check("a narrow window shows the changes wide and goes back to the Claude conversation", !(await tree.isVisible()));
  await resize(1200);
  await page.getByTestId("review-toggle").click();
  await tree.waitFor({ timeout: 10_000 });
  await page.getByTestId("thread-entry").first().click();
  await tree.locator('[data-git-path="a.txt"]').waitFor({ state: "detached", timeout: 10_000 });
  check("a Codex conversation shows its own folder again", !(await page.getByTestId("gateway-info").innerText()).includes("other-app"));

  // 같은 폴더의 Claude 대화를 열었다가 Codex 대화로 왔다. 화면은 이 Claude 턴의 끝을 보지 않으므로 PR 을 따로 읽는다.
  beside = { ...recordedStart.thread, id: "claude-beside", name: "Beside", preview: "Beside", updatedAt: 2_000_000_002, turns: [] };
  gateway.sendAppServerNotification("thread/started", { thread: beside }, HOST);
  const sameFolder = section.getByTestId("remote-thread-entry").filter({ hasText: "Beside" });
  await sameFolder.click();
  await page.locator('[data-turn-id="turn-0"]').waitFor({ timeout: 10_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.locator('[data-turn-id="turn-0"]').waitFor({ state: "detached", timeout: 10_000 });
  await app.evaluate(({ ipcMain }) => {
    globalThis.branchReads = [];
    const read = ipcMain._invokeHandlers.get("akra:git-branch-summary");
    ipcMain.removeHandler("akra:git-branch-summary");
    ipcMain.handle("akra:git-branch-summary", (event, ...args) => { globalThis.branchReads.push(args[0]); return read(event, ...args); });
  });
  for (const [type, label] of [["active", "진행 중"], ["idle", "읽지 않음"]]) {
    gateway.sendAppServerNotification("thread/status/changed", { threadId: beside.id, status: type === "active" ? { type, activeFlags: [] } : { type } }, HOST);
    await sameFolder.getByRole("img", { name: label, exact: true }).waitFor({ timeout: 10_000 });
  }
  let branchReads = [];
  for (let i = 0; i < 50 && branchReads.length === 0; i += 1) {
    await page.waitForTimeout(100);
    branchReads = await app.evaluate(() => globalThis.branchReads);
  }
  check("the end of a Claude turn behind a Codex conversation of the same folder reads its PR", branchReads.length === 1 && branchReads[0] === beside.cwd);
  gateway.sendAppServerNotification("thread/archived", { threadId: beside.id }, HOST);
  await sameFolder.waitFor({ state: "detached", timeout: 10_000 });
  beside = null;

  // Claude 가 뒤에서 일한다. 사이드바와 알림이 Codex 대화와 같이 말한다.
  const background = "claude-terminal-0";
  const entry = section.getByTestId("remote-thread-entry").filter({ hasText: "Terminal 0" });
  const mark = (label) => entry.getByRole("img", { name: label, exact: true }).waitFor({ timeout: 10_000 });
  const setStatus = (type) => gateway.sendAppServerNotification("thread/status/changed", { threadId: background, status: type === "active" ? { type, activeFlags: [] } : { type } }, HOST);
  const notices = async (count) => {
    await page.waitForFunction((least) => window.notices.length >= least, count);
    return page.evaluate(() => window.notices.map(({ text }) => text.join(": ")));
  };
  await app.evaluate(({ ipcMain }) => { globalThis.working = []; ipcMain.on("akra:report-working", (_event, ...report) => { globalThis.working.push(report); }); });
  await page.evaluate(() => { window.notices.length = 0; });
  setStatus("active");
  await mark("진행 중");
  check("the app knows that Claude works", (await app.evaluate(() => globalThis.working.at(-1)))?.[0] === true);
  gateway.sendServerRequest(HOST, { id: "claude-approval-2", method: "item/commandExecution/requestApproval", params: { ...approval, threadId: background, turnId: "turn-10", itemId: "c9" } });
  await mark("승인 대기");
  check("a waiting approval of Claude is announced", (await notices(1)).at(-1) === "Terminal 0: 승인을 기다립니다.");
  await page.getByTestId("fleet-open").click();
  const waiting = page.getByTestId("fleet-row").filter({ hasText: "Terminal 0" });
  await waiting.getByText("curl example.com").waitFor({ timeout: 10_000 });
  await waiting.getByRole("button", { name: "거부" }).click();
  await waiting.waitFor({ state: "detached", timeout: 10_000 });
  check("the fleet answers the request of Claude", JSON.stringify(gateway.serverRequestReplies.at(-1)) === JSON.stringify({ host: HOST, requestId: "claude-approval-2", result: { decision: "decline" } }));
  await mark("진행 중");
  setStatus("systemError");
  await mark("실패");
  check("a failed turn of Claude is announced", (await notices(2)).at(-1) === "Terminal 0: 턴이 실패했습니다.");
  setStatus("active");
  await mark("진행 중");
  setStatus("idle");
  await mark("읽지 않음");
  check("the end of a turn of Claude is announced", (await notices(3)).at(-1) === "Terminal 0: 턴이 끝났습니다.");
  check("the app knows that nothing works", (await app.evaluate(() => globalThis.working.at(-1)))?.[0] === false);
  await page.evaluate(() => window.notices.at(-1).onclick());
  await page.getByText("Changed a.txt").waitFor({ timeout: 10_000 });
  await entry.getByRole("img", { name: "읽지 않음" }).waitFor({ state: "detached", timeout: 10_000 });
  check("a click on the notice opens the conversation and reads it", true);

  // 사이드바는 처음에 몇 개만 보인다. 이름으로 찾아 열고, 새 스레드 화면에서 이어서 한다.
  const palette = page.getByTestId("palette"), search = palette.getByRole("textbox");
  await page.keyboard.press("ControlOrMeta+k");
  await search.waitFor({ timeout: 10_000 });
  check("the palette does not offer the conversation on the screen", (await palette.locator("li").filter({ hasText: "Terminal 0" }).count()) === 0);
  await search.fill("claude terminal 6");
  const foundEntry = palette.locator("li button").filter({ hasText: "Terminal 6" });
  await foundEntry.waitFor({ timeout: 10_000 });
  check("the palette finds a conversation of Claude and says so", (await foundEntry.locator(".palette-hint").innerText()) === "other-app · Claude");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelector('[data-testid="gateway-info"]')?.textContent.includes("Terminal 6"), null, { timeout: 10_000 });
  check("Enter opens it", true);
  // 이름이 아니라 대화의 글에서 찾는다.
  await page.keyboard.press("ControlOrMeta+k");
  await search.fill("changed a.txt");
  const said = palette.locator("li button").filter({ has: page.locator("mark") });
  await said.nth(1).waitFor({ timeout: 10_000 });
  check("words in the conversations of both apps are found, the newest first",
    JSON.stringify(await said.locator(".palette-hint").allInnerTexts()) === JSON.stringify(["other-app · Claude", recordedStart.thread.cwd.split(/[\\/]/).at(-1)]));
  if (process.env.SHOT) await shoot("-search");
  // 끊긴 Claude 의 줄은 사라진다. 남아 있으면 누른 사람은 다른 대화에서 찾게 된다.
  gateway.disconnectClients();
  await said.nth(1).waitFor({ state: "detached", timeout: 10_000 });
  check("a lost Claude takes its found conversations away", (await said.locator(".palette-hint").allInnerTexts()).every((hint) => !hint.includes("Claude")));
  await said.nth(1).waitFor({ timeout: 30_000 });
  // 늦은 쪽을 기다리지 않는다. 늦게 온 줄이 위에 들어와도 고른 줄은 그대로이다.
  let releaseCodex;
  codexSearchHeld = new Promise((resolve) => { releaseCodex = resolve; });
  await search.fill("changed a.t");
  await palette.getByText("대화 내용에서 찾는 중…").waitFor({ timeout: 10_000 });
  await said.first().waitFor({ timeout: 10_000 });
  check("a slow side does not hide the other", (await said.count()) === 1 && (await palette.getByText("대화 내용에서 찾는 중…").count()) === 1);
  releaseCodex();
  await said.nth(1).waitFor({ timeout: 10_000 });
  check("a late result above keeps the chosen row", (await said.first().locator(".palette-hint").innerText()) !== "other-app · Claude"
    && (await palette.locator("li button.selected .palette-hint").innerText()) === "other-app · Claude");
  codexSearchHeld = undefined;
  codexSearchFails = true;
  await search.fill("changed a.tx");
  await palette.getByText("Codex 대화의 내용은 찾지 못했습니다.").waitFor({ timeout: 10_000 });
  check("a side that does not answer is named, and the other side stays", (await said.count()) === 1);
  await said.click();
  await page.getByTestId("find-count").filter({ hasText: "턴 1/1" }).waitFor({ timeout: 10_000 });
  check("a found conversation of Claude opens at the words", (await page.getByTestId("find-input").inputValue()) === "changed a.tx"
    && (await page.getByTestId("gateway-info").innerText()).includes("Terminal 0"));
  await page.keyboard.press("Escape");
  await page.keyboard.press("ControlOrMeta+k");
  await search.fill("claude terminal 6");
  await foundEntry.waitFor({ timeout: 10_000 });
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelector('[data-testid="gateway-info"]')?.textContent.includes("Terminal 6"), null, { timeout: 10_000 });
  const askedLast = async (method) => {
    const wanted = JSON.stringify(repository).slice(1, -1);
    for (let tries = 0; !asked[method].at(-1)?.includes(wanted) && tries < 50; tries += 1) await page.waitForTimeout(100);
    return asked[method].at(-1)?.includes(wanted) ? "" : `last: ${asked[method].at(-1)}`;
  };
  const kernelProblem = await askedLast("akra/kernel/attach");
  check(`the Akra and issue panels use the repository of Claude ${kernelProblem}`, !kernelProblem);
  await clickTool(page, "skills-toggle");
  const skillProblem = await askedLast("skills/list");
  check(`the skills panel uses the folder of Claude ${skillProblem}`, !skillProblem);
  await page.locator('[data-testid="skill-row"][data-skill$=":fixture-review"]').waitFor({ timeout: 10_000 });
  check("a conversation of Claude offers no skill to insert, and says why", (await page.getByTestId("skills-panel").getByTestId("skill-use").count()) === 0
    && (await page.getByTestId("skills-blocked").innerText()).includes("확인하지 못해서"));
  // 목록에 이미 있는 대화에 요약이 나중에 생긴다. 실제 요약은 가운데 값이 141자이다.
  terminalThreads[2] = { ...terminalThreads[2], updatedAt: terminalThreads[2].updatedAt + 1, akraRecap: `두 파일을 고쳤고 시험이 남았습니다. ${"다음에는 남은 시험을 돌리고 결과를 정리합니다. ".repeat(5)}` };
  await section.getByTestId("remote-reload").click();
  terminals = [{ threadId: "claude-terminal-1", status: "busy", waitingFor: null }];
  await page.keyboard.press("ControlOrMeta+n");
  await page.getByTestId("resume-threads").locator("li").filter({ hasText: "Terminal 1" }).filter({ hasText: "터미널에서 작업 중" }).waitFor({ timeout: 15_000 });
  check("a conversation to go on with says that Claude works in a terminal", true);
  terminals = [];
  const resume = page.getByTestId("resume-threads").locator("li").filter({ hasText: "· Claude" }).first();
  await resume.waitFor({ timeout: 10_000 });
  const recapped = page.getByTestId("resume-threads").locator("li").filter({ hasText: "Terminal 2" });
  await recapped.filter({ hasText: "두 파일을 고쳤고 시험이 남았습니다." }).waitFor({ timeout: 10_000 });
  check("a conversation to go on with says what Claude wrote while the user was away", (await recapped.boundingBox()).height < 80);
  if (process.env.SHOT) await recapped.scrollIntoViewIfNeeded();
  if (process.env.SHOT) await shoot("-home");
  check("a new thread starts in the folder of the conversation that was on the screen", (await page.locator(".home-pickers .picker-name").first().innerText()) === "other-app");
  // 고른 폴더는 사이드바의 Codex 폴더에 없다. 업무 패널은 보이는 저장소의 폴더에서 이슈를 만든다.
  await app.evaluate(({ ipcMain }, folder) => {
    for (const channel of ["akra:github-summary", "akra:github-repository"]) ipcMain.removeHandler(channel);
    ipcMain.handle("akra:github-summary", () => ({ login: "sample", myPullRequests: [], reviewRequests: [] }));
    ipcMain.handle("akra:github-repository", (_event, cwd) => cwd === folder ? "sample/other-app" : "sample/example-app");
  }, repository);
  await clickTool(page, "work-toggle");
  await page.getByTestId("github-create-issue").click();
  const issueProblem = await askedLast("akra/issue/create/open");
  check(`a new issue of the chosen folder starts in that folder ${issueProblem}`, !issueProblem);
  const resumed = (await resume.locator(".recent-title").innerText()).split("\n")[0].trim();
  await resume.getByRole("button").click();
  await page.waitForFunction((title) => document.querySelector('[data-testid="gateway-info"]')?.textContent.includes(title), resumed, { timeout: 10_000 });
  check("the new-thread screen offers to go on with Claude", true);

  // Claude 의 파일도 이 PC 에 있다. `@` 와 끌어 놓은 파일은 그 폴더의 경로가 된다.
  await entry.click();
  await page.getByTestId("gateway-info").getByText("Terminal 0", { exact: true }).waitFor({ timeout: 10_000 });
  await input.click();
  await page.keyboard.type("see @a");
  await page.getByTestId("mention-list").waitFor({ timeout: 10_000 });
  await page.keyboard.press("Enter");
  check("@ finds a file in the folder of Claude", (await input.inputValue()) === "see found-in/other-app.ts ");
  await input.fill("");
  await page.evaluate(() => { const picker = document.createElement("input"); picker.type = "file"; picker.id = "dropped-file"; document.body.append(picker); });
  await page.locator("#dropped-file").setInputFiles(join(repository, "a.txt"));
  await input.evaluate((node) => {
    const data = new DataTransfer();
    data.items.add(document.querySelector("#dropped-file").files[0]);
    node.dispatchEvent(new DragEvent("drop", { dataTransfer: data, bubbles: true, cancelable: true }));
  });
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value !== "", null, { timeout: 10_000 });
  check(`a dropped file is a path in the folder of Claude (${await input.inputValue()})`, (await input.inputValue()).trim() === "a.txt");
  await input.fill("");

  // 일하는 Claude 에는 글을 더할 수 없다. 보내기는 예약이고, 턴이 끝나면 새 턴으로 간다.
  await entry.click();
  await page.getByTestId("gateway-info").getByText("Terminal 0", { exact: true }).waitFor({ timeout: 10_000 });
  const busy = { threadId: background, turn: { id: "turn-30", status: "inProgress", error: null, items: [] } };
  gateway.sendAppServerNotification("turn/started", busy, HOST);
  await page.getByTestId("composer-interrupt").waitFor({ timeout: 10_000 });
  // 턴이 도는 동안에는 저절로 읽지 않는다. 버튼은 읽는다.
  if (!(await documentPanel.isVisible())) await clickTool(page, "documents-toggle");
  await documentPanel.getByText("GitHub (2)").waitFor({ timeout: 10_000 });
  pullRequests = [...pullRequests, "https://github.com/acme/app/pull/9"];
  await page.getByTestId("documents-refresh").click();
  await documentPanel.getByText("GitHub (3)").waitFor({ timeout: 10_000 });
  check("the pull requests are read again during a turn when the user asks", true);
  const sentBefore = sentTurns();
  await input.fill("after this turn");
  const sendLabel = (await page.getByTestId("composer-send").innerText()).trim();
  await input.press("Enter");
  const queued = page.getByTestId("queued-inputs");
  await queued.getByText("after this turn").waitFor({ timeout: 10_000 });
  check(`Enter keeps the text for the next turn of Claude (${sendLabel})`, sendLabel === "끝나면 보내기" && sentTurns() === sentBefore && (await input.inputValue()) === "");
  const pastePicture = () => input.evaluate((node, base64) => {
    const data = new DataTransfer();
    data.items.add(new File([Uint8Array.from(atob(base64), (letter) => letter.charCodeAt(0))], "a.png", { type: "image/png" }));
    node.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
  }, "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==");
  const attached = page.getByTestId("attachment-remove");
  await input.fill("with a picture");
  await pastePicture();
  await attached.waitFor({ timeout: 10_000 });
  await input.press("Enter");
  await queued.getByText("이미지 1개").waitFor({ timeout: 10_000 });
  check("a picture waits with its text", (await input.inputValue()) === "" && (await attached.count()) === 0 && (await queued.locator("li").count()) === 2);
  if (process.env.AKRA_QA_SCREENSHOT_DIR) {
    await input.fill("one more");
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    writeFileSync(join(process.env.AKRA_QA_SCREENSHOT_DIR, "claude-queue.png"), Buffer.from(png, "base64"));
    await input.fill("");
  }
  const closeNotice = await app.evaluate(({ BrowserWindow, dialog }) => {
    let detail;
    const show = dialog.showMessageBoxSync;
    dialog.showMessageBoxSync = (...args) => { detail = args.at(-1).detail; return args.at(-1).cancelId; };
    BrowserWindow.getAllWindows()[0].close();
    dialog.showMessageBoxSync = show;
    return detail;
  });
  check(`closing the window tells of the waiting text (${closeNotice})`, Boolean(closeNotice?.includes("예약 입력 2건")));
  gateway.sendAppServerNotification("turn/completed", { ...busy, turn: { ...busy.turn, status: "completed" } }, HOST);
  await queued.getByText("after this turn").waitFor({ state: "detached", timeout: 10_000 });
  check("the text goes to Claude once when the turn ends", sentTurns() === sentBefore + 1 && turnInputs.at(-1)[0].text === "after this turn");
  check("a later turn does not send the choice again", turnSettings.at(-1) === ",");
  const next = { ...busy, turn: { ...busy.turn, id: `turn-${turnInputs.length}`, status: "completed" } };
  gateway.sendAppServerNotification("turn/completed", next, HOST);
  await queued.waitFor({ state: "detached", timeout: 10_000 });
  const [words, image] = turnInputs.at(-1);
  check("the picture goes to Claude with its text", sentTurns() === sentBefore + 2 && words.text === "with a picture" && image.url.startsWith("data:image/png;base64,"));
  // Claude 를 꺼도 쓴 글은 남는다. 다시 켜도 보내지 않는다.
  await page.getByTestId("composer-interrupt").waitFor({ timeout: 10_000 });
  await input.fill("keep me");
  await pastePicture();
  await attached.waitFor({ timeout: 10_000 });
  await input.press("Enter");
  await queued.getByText("keep me").waitFor({ timeout: 10_000 });
  for (let count = 1; count <= 4; count += 1) {
    await pastePicture();
    await attached.nth(count - 1).waitFor({ timeout: 10_000 });
  }
  await input.press("Enter");
  await queued.getByText("이미지 4개").waitFor({ timeout: 10_000 });
  await page.getByTestId("settings-open").click();
  await allow.uncheck();
  await section.waitFor({ state: "detached", timeout: 10_000 });
  await allow.check();
  await page.getByTestId("settings").getByTitle("닫기").click();
  await entry.click();
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "keep me", null, { timeout: 10_000 });
  await input.press("Enter");
  await page.locator(".composer-area .error").getByText("1개를 빼세요").waitFor({ timeout: 10_000 });
  check("turning Claude off gives the waiting text and picture back to the draft", (await attached.count()) === 5 && sentTurns() === sentBefore + 2 && (await queued.count()) === 0);
  // 새 스레드 화면에서 쓰던 글을 Claude 로 보낼 수 있다. 폴더는 그 화면에서 고른 것이다.
  await page.keyboard.press("ControlOrMeta+n");
  const homeClaude = page.getByTestId("home-claude");
  await homeClaude.waitFor({ timeout: 10_000 });
  const chosenFolder = await page.locator(".home-pickers .picker-path").first().innerText();
  await page.getByLabel("작업 위치").selectOption("isolated");
  check("an isolated space is only for Codex", await homeClaude.isDisabled());
  await page.getByLabel("작업 위치").selectOption("existing");
  await input.fill("written before the choice");
  await pastePicture();
  await attached.waitFor({ timeout: 10_000 });
  if (process.env.SHOT) await shoot("-start");
  // 만드는 동안 다른 곳을 고르면 쓰던 글은 새 스레드 화면에 남는다.
  let answerStart;
  startHeld = new Promise((resolve) => { answerStart = resolve; });
  await homeClaude.click();
  await page.getByLabel("작업 위치").selectOption("isolated");
  answerStart();
  startHeld = undefined;
  await page.waitForFunction(() => document.querySelector('[data-testid="home-claude"]')?.title.startsWith("격리"), null, { timeout: 10_000 });
  await page.getByLabel("작업 위치").selectOption("existing");
  await page.locator('[data-testid="home-claude"]:enabled').waitFor({ timeout: 10_000 });
  check("a place that is chosen meanwhile keeps the draft", (await input.inputValue()) === "written before the choice" && (await attached.count()) === 1);
  const startsBefore = starts.length;
  // Git 이 아닌 폴더에서는 격리 공간을 고른 채로도 그 폴더에서 시작한다.
  await app.evaluate(({ ipcMain }) => {
    ipcMain.removeHandler("akra:git-status");
    ipcMain.handle("akra:git-status", () => ({ ok: false, message: "이 폴더는 Git 저장소가 아닙니다.", outsideRepository: true }));
  });
  await page.getByLabel("작업 위치").selectOption("isolated");
  await page.locator(".home-pickers .picker").first().locator(":scope > button").click();
  await page.locator(".home-pickers .picker").first().getByRole("option").nth(1).click();
  await page.getByTestId("home-space-skipped").waitFor({ timeout: 10_000 });
  const plainFolder = await page.locator(".home-pickers .picker-path").first().innerText();
  await homeClaude.click();
  await page.getByTestId("remote-banner").waitFor({ timeout: 10_000 });
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "written before the choice", null, { timeout: 10_000 });
  check("the draft goes with its picture to a new Claude conversation of the chosen folder", starts.length === startsBefore + 1 && starts.at(-1).cwd === plainFolder && plainFolder !== chosenFolder
    && (await attached.count()) === 1 && sentTurns() === sentBefore + 2);
  await page.keyboard.press("ControlOrMeta+n");
  await homeClaude.waitFor({ timeout: 10_000 });
  check("the new-thread screen is empty again", (await input.inputValue()) === "" && (await attached.count()) === 0);
  await page.keyboard.press("ControlOrMeta+k");
  await search.fill("claude로 대화");
  await palette.locator("li button").filter({ hasText: "Claude로 대화" }).click();
  await page.getByTestId("remote-banner").waitFor({ timeout: 10_000 });
  check("the palette starts a Claude conversation too", starts.length === startsBefore + 2);
  // Windows 의 Claude 는 sandbox 가 없어서 턴을 시작하지 못한다. 여기서 다시 보내도 같으므로 쓴 글을 들고 터미널로 간다.
  await input.fill("words that never ran");
  await input.press("Enter");
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "", null, { timeout: 10_000 });
  gateway.sendAppServerNotification("turn/completed", { threadId: thread.id, turn: { id: `turn-${turnInputs.length}`, status: "failed", error: { message: "Sent error", codexErrorInfo: "sandboxError", hostText: { code: "no_sandbox" } },
    items: [{ type: "userMessage", id: "u-sandbox", content: turnInputs.at(-1) }] } }, HOST);
  const ending = page.getByTestId("turn-ending");
  await ending.waitFor({ timeout: 10_000 });
  check("the error of the host is in the language of the screen", (await ending.innerText()).includes("이 컴퓨터의 Claude Code 가 sandbox 를 켤 수 없어서"));
  if (process.env.SHOT) await shoot("-no-sandbox");
  check("a turn that cannot run here offers only the terminal", (await ending.getByRole("button").allInnerTexts()).join() === "터미널에서 이어 가기");
  const typedBeforeMove = await typedCount();
  await page.evaluate(() => { for (const id of ["turn-terminal", "claude-terminal"]) document.querySelector(`[data-testid="${id}"]`).click(); });
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "words that never ran", null, { timeout: 10_000 });
  for (let tries = 0; (await typedCount()) === typedBeforeMove && tries < 50; tries += 1) await page.waitForTimeout(100);
  await page.waitForTimeout(1_000);
  check("the terminal opens the same conversation once, and the words are only back in the input", (await typedCount()) === typedBeforeMove + 1
    && (await app.evaluate(() => globalThis.typed.at(-1))).endsWith(` claude --session-id ${session}\r`));
} catch (error) {
  check(`flow finished without error (${String(error).split("\n")[0]})`, false);
} finally {
  // 창을 닫으면 앱이 끝난다. app.close() 는 쓰지 않는다 (P2 기록 참고).
  const exited = new Promise((resolve) => app.process().once("exit", resolve));
  for (const window of app.windows()) await window.close();
  await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 10_000))]);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(failures.length === 0 ? 0 : 1);
