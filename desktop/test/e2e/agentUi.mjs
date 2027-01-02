// 화면 시험 (plan 36 AU3, #3166): "AI 화면 조작"을 켜고 새 대화를 시작하면 UI 도구 묶음이 등록된다. 시험이 MCP frame 을
// 직접 보낸다: 실제 broker(AKRA_GATEWAY_BIN) → Desktop main → 숨긴 창의 renderer 를 거쳐 ui_snapshot 과 ui_open 이 답한다.
// 실제 codex 와 모델 턴은 쓰지 않는다 (가짜 Gateway). userData 와 AKRA_HOME 은 임시 폴더를 쓴다.
import { clickTool } from "./fixtures/toolMenu.mjs";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";

const gatewayBin = process.env.AKRA_GATEWAY_BIN;
assert.ok(gatewayBin, "AKRA_GATEWAY_BIN must point to the built native gateway (the broker)");
const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);

const failures = [];
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${!ok && detail ? ` | ${detail}` : ""}`);
  if (!ok) failures.push(name);
};

const listed = readFileSync(fake.APPROVAL_THREAD_LIST_RECORDING, "utf8").split(/\r?\n/).filter(Boolean)
  .map((line) => JSON.parse(JSON.parse(line).text)).find((message) => message.result?.data)?.result.data[0];
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-agent-ui-"));
const akraHome = mkdtempSync(join(tmpdir(), "akra-e2e-agent-ui-home-"));
const endpoint = fake.uniqueTestEndpoint();
const starts = [];
const resumes = [];
// 새 이슈 초안을 연 채로 모델이 다른 패널을 열려고 할 때를 본다. 초안의 글은 패널 상태에만 있다.
const openedIssue = {
  repository: { provider: "github", serverId: "github.com", repositoryId: "R_widgets", projectScope: { workspaceDir: "/work/example-app" } },
  intent: { intentId: "create-1", state: "prepared", created: null, sharedCopy: null, restoreLinkRequired: false, restoreLinkFinalized: false, predecessorIntentId: null },
  title: "", body: "", template: { status: "resolved", path: null, reason: null, requiredInputs: [], unsupportedInputs: [] }, requiredSections: [],
  spanActions: { secret: "remove", name: "restorable_mask", path: "restorable_mask", log: "restorable_mask" },
};
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  issue(method) {
    if (method === "akra/issue/create/open") return structuredClone(openedIssue);
    if (method === "akra/issue/readinessBarrier") return { ok: true };
    throw new Error("this test does not preview or publish");
  },
  appServer(method, params) {
    if (method === "thread/resume") {
      resumes.push(params);
      if (/^new-\d+$/.test(params.threadId)) {
        return { result: { thread: { ...listed, name: null, preview: "", id: params.threadId, turns: [] } } };
      }
    }
    if (method === "thread/start") {
      starts.push(params);
      return { result: { thread: { ...listed, name: null, preview: "", id: `new-${starts.length}`, turns: [] } } };
    }
    if (method === "turn/start") return { result: { turn: { id: "active-fixture", status: "inProgress", items: [] } } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_GATEWAY_BIN: gatewayBin, AKRA_HOME: akraHome,
  AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

/** 등록의 MCP 서버(번들된 browserMcp.js)를 codex 대신 띄워 frame 을 주고받는다. */
function mcpHelper(sessionFile) {
  const child = spawn(process.execPath, [join(desktopDir, "out/main/browserMcp.js")], {
    env: { ...process.env, AKRA_AGENT_SESSION_FILE: sessionFile }, stdio: "pipe", windowsHide: true,
  });
  const waiting = new Map();
  createInterface({ input: child.stdout }).on("line", (line) => {
    const frame = JSON.parse(line);
    waiting.get(frame.id)?.(frame);
  });
  let id = 0;
  const request = (method, params) => new Promise((resolve, reject) => {
    const current = ++id;
    const timer = setTimeout(() => reject(new Error(`MCP ${method} timed out`)), 20_000);
    waiting.set(current, (frame) => { clearTimeout(timer); resolve(frame); });
    child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: current, method, params })}\n`);
  });
  const tool = async (name, args, threadId) => {
    const frame = await request("tools/call", { name, arguments: args, _meta: { threadId } });
    const text = frame.result?.content?.[0]?.text;
    return { ...(text ? JSON.parse(text) : { error: frame.error }), isError: frame.result?.isError === true };
  };
  return { child, request, tool };
}

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
let helper;
let resumedHelper;
try {
  await app.evaluate(({ ipcMain }) => {
    for (const channel of ["akra:github-summary", "akra:github-project", "akra:github-repository"]) ipcMain.removeHandler(channel);
    ipcMain.handle("akra:github-summary", () => ({ login: "sample", myPullRequests: [], reviewRequests: [] }));
    ipcMain.handle("akra:github-repository", (_event, cwd) => cwd === "/work/example-app" ? "sample/widgets" : null);
    ipcMain.handle("akra:github-project", () => ({ title: "Sample board", url: "https://github.com/users/sample/projects/1", items: [], closedCount: 0, truncated: false }));
  });
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  const startThread = async (text) => {
    await page.getByTestId("new-thread").first().click();
    await page.getByTestId("composer-input").fill(text);
    await page.getByTestId("composer-send").click();
    await page.getByTestId("conversation").waitFor();
  };

  await startThread("설정이 꺼진 대화");
  check("the setting is off by default and a new thread gets no UI tools", starts.length === 1 && starts[0].config === undefined,
    JSON.stringify(starts[0]));

  await page.evaluate(() => window.akra.settings.set({ agentUi: true }));
  await startThread("AI 화면 조작 대화");
  const config = starts[1]?.config ?? {};
  const sessionFile = config["mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE"];
  check("a new thread registers the akra_desktop server with a private session file", typeof sessionFile === "string"
    && config["mcp_servers.akra_desktop.env.ELECTRON_RUN_AS_NODE"] === "1" && !JSON.stringify(config).includes("token"), JSON.stringify(config));
  const session = JSON.parse(readFileSync(sessionFile, "utf8"));
  check("the broker session lists only the UI bundle", JSON.stringify(session.bundles) === JSON.stringify(["ui"]) && session.version === 2);

  helper = mcpHelper(sessionFile);
  assert.ok((await helper.request("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "agent-ui-e2e", version: "1" } })).result);
  const tools = (await helper.request("tools/list")).result.tools.map((tool) => tool.name);
  check("the MCP server lists exactly the UI bundle tools", JSON.stringify(tools) === JSON.stringify(["ui_snapshot", "ui_open", "ui_ask", "ui_present", "ui_fill", "ui_invoke", "ui_wait"]), tools.join(","));

  const snapshot = await helper.tool("ui_snapshot", {}, "new-2");
  // 창 한 줄 뒤에는 늘 보이는 입력창 표면(AU10)이 온다.
  check("ui_snapshot returns the window line", snapshot.status === "done" && snapshot.result.split("\n")[0] === "window view=thread thread=new-2 panel=none",
    JSON.stringify(snapshot));
  const browser = await helper.tool("browser_status", {}, "new-2");
  check("a UI-only registration refuses browser tools", Boolean(browser.error), JSON.stringify(browser));

  const opened = await helper.tool("ui_open", { target: "akra:panel/review" }, "new-2");
  await page.getByTestId("right-panel").waitFor({ timeout: 5_000 });
  check("ui_open opens a side panel and marks it", opened.status === "done" && opened.result.endsWith("panel=review")
    && await page.getByTestId("agent-ui-opened").isVisible(), JSON.stringify(opened));

  const pointed = await helper.tool("ui_open", { target: `akra:thread/${listed.id}` }, "new-2");
  await page.getByTestId("agent-ui-pointer").waitFor({ timeout: 5_000 });
  const stillThere = await helper.tool("ui_snapshot", {}, "new-2");
  check("a thread reference answers needs_user, shows the chip, and keeps the body view", pointed.status === "needs_user"
    && !pointed.isError && stillThere.status === "done", JSON.stringify({ pointed, stillThere }));

  const invalid = await helper.tool("ui_open", { target: "https://example.com" }, "new-2");
  check("a non-akra target is denied", invalid.status === "denied" && invalid.isError, JSON.stringify(invalid));

  await page.locator('.panel-tab-items button[aria-pressed="false"]').first().click();
  check("the opened mark goes away when the user changes the panel", await page.getByTestId("agent-ui-opened").count() === 0);

  // 사용자가 새 이슈 초안을 쓰는 중이면 모델의 패널 열기는 사람에게 넘긴다. 초안은 그대로 남는다 (plan 36 §4.2).
  const draftTitle = page.getByTestId("issue-create-panel").getByTestId("issue-draft-title");
  const writeDraft = async () => {
    await clickTool(page, "work-toggle");
    await page.getByTestId("github-toggle").click();
    const createEntry = page.getByTestId("github-create-issue");
    await createEntry.waitFor({ timeout: 10_000 });
    for (let tries = 0; tries < 50 && !await createEntry.isEnabled(); tries += 1) await page.waitForTimeout(100);
    await createEntry.click();
    await draftTitle.fill("저장하지 않은 제목");
  };
  await writeDraft();
  const guarded = await helper.tool("ui_open", { target: "akra:panel/review" }, "new-2");
  await page.getByTestId("agent-ui-pointer").waitFor({ timeout: 5_000 });
  check("ui_open answers needs_user while an issue draft is open, and the draft survives", guarded.status === "needs_user"
    && await draftTitle.inputValue() === "저장하지 않은 제목" && await page.getByTestId("agent-ui-opened").count() === 0,
    JSON.stringify(guarded));
  // 칩은 목적지와 기다린 이유를 보이고, 편집이 열려 있으면 한 번 더 묻는다. 취소하면 초안이 남는다.
  const pointerChip = page.getByTestId("agent-ui-pointer");
  const chipText = await pointerChip.innerText();
  check("the held chip names the destination and why it waited", chipText.includes("패널 review") && chipText.includes("편집 중이라 열지 않음"), chipText);
  await pointerChip.getByRole("button", { name: /^AI 가 가리킴/ }).click();
  check("opening with an unsaved draft asks first", await page.getByTestId("agent-ui-pointer-confirm").isVisible()
    && await draftTitle.inputValue() === "저장하지 않은 제목");
  await pointerChip.getByRole("button", { name: "취소" }).click();
  check("cancel keeps the draft and the chip", await page.getByTestId("agent-ui-pointer-confirm").count() === 0
    && await draftTitle.inputValue() === "저장하지 않은 제목" && await pointerChip.isVisible());
  await pointerChip.getByRole("button", { name: /^AI 가 가리킴/ }).click();
  await pointerChip.getByRole("button", { name: "그래도 열기" }).click();
  await draftTitle.waitFor({ state: "detached", timeout: 5_000 });
  check("confirming on the chip opens the panel and does not ask twice", await page.getByTestId("confirm").count() === 0
    && await page.getByTestId("right-panel").getAttribute("data-panel") === "review");
  await writeDraft();
  // 다음 단계의 칩은 스레드를 가리킨다.
  await helper.tool("ui_open", { target: `akra:thread/${listed.id}` }, "new-2");

  await page.getByTestId("agent-ui-toggle").click();
  const off = await helper.tool("ui_snapshot", {}, "new-2");
  check("turning it off for this conversation answers disabled", off.status === "disabled" && off.isError, JSON.stringify(off));
  await page.getByTestId("agent-ui-toggle").click();

  await page.getByTestId("agent-ui-pointer").getByRole("button", { name: /^AI 가 가리킴 · 대화 / }).click();
  // 초안이 아직 열려 있으므로 확인을 거쳐 연다.
  await page.getByTestId("agent-ui-pointer").getByRole("button", { name: "그래도 열기" }).click();
  await page.getByTestId("conversation").waitFor();
  const away = await helper.tool("ui_snapshot", {}, "new-2");
  check("after the user opens another thread, the call answers not_visible", away.status === "not_visible" && away.isError,
    JSON.stringify(away));
  // Global opt-out must fence the already registered conversation even without a visible window.
  const askArgs = { message: "어느 쪽?", schema: { type: "object", properties: { pick: { type: "boolean" } } } };
  const viewArgs = { view: { parts: [{ type: "text", markdown: "ok" }] } };
  const askedBefore = await page.getByRole("img", { name: "AI 가 물음" }).count();
  await page.evaluate(() => window.akra.settings.set({ agentUi: false }));
  const blockedAsk = await helper.tool("ui_ask", askArgs, "new-2");
  const blockedView = await helper.tool("ui_present", viewArgs, "new-2");
  const blockedSnapshot = await helper.tool("ui_snapshot", {}, "new-2");
  check("global opt-out blocks ask, present and snapshot on an existing hidden conversation",
    [blockedAsk, blockedView, blockedSnapshot].every(result => result.status === "disabled" && result.isError)
      && !JSON.stringify([blockedAsk, blockedView]).match(/ask_id=|view_id=/), JSON.stringify({ blockedAsk, blockedView, blockedSnapshot }));
  check("global opt-out does not mark a new question", (await page.getByRole("img", { name: "AI 가 물음" }).count()) === askedBefore);
  await page.evaluate(() => window.akra.settings.set({ agentUi: true }));
  // #3171: 묻기는 창을 기다리지 않는다. 보이는 창이 없으면 사이드바가 그 대화를 응답 필요로 표시한다.
  const asked = await helper.tool("ui_ask", { message: "어느 쪽?", schema: { type: "object", properties: { pick: { type: "boolean" } } } }, "new-2");
  check("ui_ask answers at once with an ask_id", asked.status === "done" && !asked.isError && /^ask_id=[0-9a-f-]{36}. /.test(asked.result),
    JSON.stringify(asked));
  await page.getByRole("img", { name: "AI 가 물음" }).first().waitFor({ timeout: 5_000 }).catch(() => undefined);
  check("the sidebar marks the conversation the model asked in while no window showed it",
    await page.getByRole("img", { name: "AI 가 물음" }).count() > 0);
  const badAsk = await helper.tool("ui_ask", { message: "x", schema: { type: "object", properties: { file: { type: "object" } } } }, "new-2");
  check("ui_ask with a schema the card cannot draw is refused by the MCP server", Boolean(badAsk.error), JSON.stringify(badAsk));
  // #3172: view 도 창을 기다리지 않고 view_id 로 바로 답한다. 그릴 수 없는 view 는 MCP 서버가 거절한다.
  const shown = await helper.tool("ui_present", { view: { parts: [{ type: "text", markdown: "ok" }] } }, "new-2");
  check("ui_present answers at once with a view_id", shown.status === "done" && !shown.isError && /^view_id=[0-9a-f-]{36}. /.test(shown.result),
    JSON.stringify(shown));
  const badView = await helper.tool("ui_present", { view: { parts: [{ type: "html", html: "<b>x</b>" }] } }, "new-2");
  check("ui_present with a view the conversation cannot draw is refused by the MCP server", Boolean(badView.error), JSON.stringify(badView));
  const foreign = await helper.tool("ui_snapshot", {}, "other-thread");
  check("a thread that the registration does not own is refused", Boolean(foreign.error), JSON.stringify(foreign));

  // 다시 연 기존 대화도 resume의 config로 MCP를 받는다. 두 창이 같은 등록을 쓰고 첫 창이 닫혀도 유지된다.
  await page.getByTestId("agent-ui-toggle").waitFor({ timeout: 5_000 });
  const resumed = resumes.filter(request => request.threadId === listed.id).at(-1);
  const resumedFile = resumed?.config?.["mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE"];
  check("an existing local thread receives UI tools through thread/resume", typeof resumedFile === "string");
  assert.equal(typeof resumedFile, "string");
  const oldThreadTitle = await page.locator('[data-testid="thread-entry"].selected .thread-title').innerText();
  resumedHelper = mcpHelper(resumedFile);
  assert.ok((await resumedHelper.request("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "resumed-ui-e2e", version: "1" } })).result);
  const resumedAsk = await resumedHelper.tool("ui_ask", { message: "again?", schema: { type: "object", properties: {} } }, listed.id);
  const resumedView = await resumedHelper.tool("ui_present", { view: { parts: [{ type: "text", markdown: "resumed" }] } }, listed.id);
  check("the reopened conversation answers ui_ask and ui_present", resumedAsk.status === "done" && /^ask_id=/.test(resumedAsk.result)
    && resumedView.status === "done" && /^view_id=/.test(resumedView.result), JSON.stringify({ resumedAsk, resumedView }));

  const nextWindow = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu()?.getMenuItemById("new-window")?.click());
  const second = await nextWindow;
  await second.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await second.getByTestId("thread-entry").filter({ hasText: oldThreadTitle }).first().click();
  await second.getByTestId("conversation").waitFor({ timeout: 10_000 });
  await second.getByTestId("agent-ui-toggle").waitFor({ timeout: 5_000 });
  const secondResume = resumes.filter(request => request.threadId === listed.id).at(-1);
  check("a second window resumes with the exact same registration", secondResume !== resumed
    && secondResume?.config?.["mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE"] === resumedFile);
  await page.close();
  const afterClose = await resumedHelper.tool("ui_snapshot", {}, listed.id);
  const afterCloseAsk = await resumedHelper.tool("ui_ask", { message: "still here?", schema: { type: "object", properties: {} } }, listed.id);
  check("closing the original window preserves UI tools for the remaining window", afterClose.status === "done"
    && afterClose.result.includes("thread=" + listed.id) && afterCloseAsk.status === "done", JSON.stringify({ afterClose, afterCloseAsk }));
  // OFF로 연 새 창은 등록이 이미 있어도 자기 claim이 없다. ON에서 확보한 뒤 원래 창을 닫는다.
  await second.getByTestId("agent-ui-toggle").click();
  await second.waitForFunction(threadId => window.akra.agentUi.state(threadId).then(state => !state.enabled), listed.id);
  const optedOutWindow = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu()?.getMenuItemById("new-window")?.click());
  const optedOut = await optedOutWindow;
  await optedOut.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await optedOut.getByTestId("thread-entry").filter({ hasText: oldThreadTitle }).first().click();
  await optedOut.getByTestId("conversation").waitFor({ timeout: 10_000 });
  await optedOut.locator('[data-testid="agent-ui-toggle"][aria-pressed="false"]').waitFor({ timeout: 5_000 });
  const registeredOffResume = resumes.filter(request => request.threadId === listed.id).at(-1);
  check("opening an existing off registration does not configure UI tools", registeredOffResume?.config === undefined);
  await optedOut.getByTestId("agent-ui-toggle").click();
  for (let tries = 0; tries < 100 && resumes.filter(request => request.threadId === listed.id).at(-1) === registeredOffResume; tries += 1) {
    await optedOut.waitForTimeout(50);
  }
  const registeredOnResume = resumes.filter(request => request.threadId === listed.id).at(-1);
  check("turning on a reused registration acquires this window's claim and config",
    registeredOnResume !== registeredOffResume && registeredOnResume?.config?.["mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE"] === resumedFile);
  await second.close();
  const afterEnable = await resumedHelper.tool("ui_snapshot", {}, listed.id);
  check("the window that enabled UI keeps its registration when the prior owner closes",
    afterEnable.status === "done" && afterEnable.result.includes("thread=" + listed.id), JSON.stringify(afterEnable));

  // 대화별 OFF는 마지막 보유 창이 닫혀도 남는다. 남은 창에서 다시 켜면 새 등록을 받는다.
  await optedOut.getByTestId("agent-ui-toggle").click();
  await optedOut.waitForFunction(threadId => window.akra.agentUi.state(threadId).then(state => !state.enabled), listed.id);
  const recoveryWindow = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu()?.getMenuItemById("new-window")?.click());
  const recovery = await recoveryWindow;
  await recovery.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await optedOut.close();
  await recovery.waitForFunction(threadId => window.akra.agentUi.state(threadId).then(state => !state.registered && state.optedOut), listed.id);
  await recovery.getByTestId("thread-entry").filter({ hasText: oldThreadTitle }).first().click();
  await recovery.getByTestId("conversation").waitFor({ timeout: 10_000 });
  await recovery.locator('[data-testid="agent-ui-toggle"][aria-pressed="false"]').waitFor({ timeout: 5_000 });
  const offResume = resumes.filter(request => request.threadId === listed.id).at(-1);
  check("the reopened off conversation keeps its body and its toggle after the last registration is released",
    offResume !== registeredOnResume && offResume?.config === undefined && await recovery.getByTestId("conversation").isVisible());
  await recovery.getByTestId("agent-ui-toggle").click();
  for (let tries = 0; tries < 100 && resumes.filter(request => request.threadId === listed.id).at(-1) === offResume; tries += 1) {
    await recovery.waitForTimeout(50);
  }
  const recovered = resumes.filter(request => request.threadId === listed.id).at(-1);
  const recoveredFile = recovered?.config?.["mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE"];
  await recovery.locator('[data-testid="agent-ui-toggle"][aria-pressed="true"]').waitFor({ timeout: 5_000 });
  check("turning the unregistered conversation on resumes it with a fresh UI registration",
    recovered !== offResume && typeof recoveredFile === "string" && recoveredFile !== resumedFile);
  assert.equal(typeof recoveredFile, "string");
  resumedHelper.child.kill();
  resumedHelper = mcpHelper(recoveredFile);
  assert.ok((await resumedHelper.request("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "reenabled-ui-e2e", version: "1" } })).result);
  const recoveredAsk = await resumedHelper.tool("ui_ask", { message: "enabled again?", schema: { type: "object", properties: {} } }, listed.id);
  check("the explicitly re-enabled conversation answers UI tools again", recoveredAsk.status === "done", JSON.stringify(recoveredAsk));
  await recovery.close();
} catch (error) {
  failures.push(String(error));
  console.error(error);
} finally {
  helper?.child.kill();
  resumedHelper?.child.kill();
  await app.close().catch(() => undefined);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true });
  rmSync(akraHome, { recursive: true, force: true });
}
if (failures.length) {
  console.error(`FAILED: ${failures.join(", ")}`);
  process.exit(1);
}
console.log("PASS agent UI bundle: registration, MCP frames through the native broker, ui_snapshot, ui_open, ui_ask, ui_present, needs_user, disabled, not_visible");
