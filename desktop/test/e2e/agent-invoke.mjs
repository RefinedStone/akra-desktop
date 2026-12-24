// 화면 시험 (plan 36 AU6, #3169): 모델이 ui_invoke 로 버튼을 누른다. 시험이 MCP frame 을 직접 보낸다: 실제
// broker(AKRA_GATEWAY_BIN) → Desktop main → 숨긴 창의 renderer. local 버튼(커널 패널의 제외된 작업 펼치기)은 바로 실행되고
// 요청이 없다. commit 버튼(작업 확정)은 누르지 않고 "준비됨"이 된다: 그동안 요청이 없고, ui_fill 은 armed 이고, 사용자가
// 칸을 고치면 준비가 풀린다. 사용자가 누르면 보통의 누름과 같은 kernel 명령 하나가 나간다. 화면 사건(AU7)은 모델의
// 누름을 actor agent, 사람의 누름을 actor user 로 적는다. 모델 턴은 쓰지 않는다.
import { addCriterion, taskListReady } from "./fixtures/taskEditor.mjs";
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";
import { agentUiMcp } from "./fixtures/agentUiMcp.mjs";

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
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-agent-invoke-"));
const akraHome = mkdtempSync(join(tmpdir(), "akra-e2e-agent-invoke-home-"));
const commands = [];
const kernel = {
  kernel: "agent-invoke-repository",
  queries: {
    thread_activity: { type: "thread_activity", threads: [] },
    auto_follow: { type: "auto_follow", max_turns: 0, paused: true },
    planning: { type: "planning", status: "ready_without_task", active_tasks: [], proposed_tasks: [],
      skipped_tasks: [{ task_id: "task-skipped", title: "Skipped work", reason: "duplicate", status: "awaiting_user" }] },
    parallel: { type: "parallel", enabled: false },
  },
  onRequest(method, params) {
    if (method === "akra/kernel/query" && params.query?.type === "list_tasks") {
      return { result: { type: "list_tasks", available: true, planning_revision: 1, tasks: [{
        task_id: "existing-task", fields: { title: "기존 작업", status: "ready", acceptance: [] }, acceptance_revision: 1, updated_at: "2026-11-25T00:00:00Z" }] } };
    }
    if (method === "akra/kernel/command") commands.push(params);
    return undefined;
  },
};
const requests = [];
/** 모델의 누르기가 보내면 안 되는 요청이다. 조회 polling 은 시험과 무관하게 돈다. */
const WRITE_METHODS = new Set(["akra/kernel/command", "turn/start", "turn/steer", "thread/start"]);
const starts = [];
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  kernel,
  onRequest: (method) => requests.push(method),
  appServer(method, params) {
    if (method === "thread/start") {
      starts.push(params);
      return { result: { thread: { ...listed, name: null, preview: "", id: `new-${starts.length}`, turns: [] } } };
    }
    if (method === "turn/start") return { result: { turn: { id: "active-fixture", status: "inProgress", items: [] } } };
    return undefined;
  },
});
const turn = (id, status) => ({ threadId: "new-1", turn: { id, status, items: [], error: null } });
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_GATEWAY_BIN: gatewayBin, AKRA_HOME: akraHome,
  AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
let helper;
try {
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.evaluate(() => window.akra.settings.set({ agentUi: true }));
  await page.getByTestId("new-thread").first().click();
  await page.getByTestId("composer-input").fill("버튼 누르기");
  await page.getByTestId("composer-send").click();
  await page.getByTestId("conversation").waitFor();
  const sessionFile = starts[0]?.config?.["mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE"];
  assert.ok(typeof sessionFile === "string", `the new thread registers the UI bundle: ${JSON.stringify(starts[0])}`);
  // 화면 사건은 턴이 도는 동안만 모은다.
  gateway.sendAppServerNotification("turn/started", turn("active-fixture", "inProgress"));
  await page.getByTestId("agent-ui-watching").waitFor({ timeout: 10_000 });
  helper = agentUiMcp(desktopDir, sessionFile);
  assert.ok((await helper.initialize()).result);
  const tool = (name, args) => helper.tool(name, args, "new-1");
  const invoked = async (after, name) => {
    const answer = await tool("ui_wait", { after, timeout_ms: 3_000 });
    const read = answer.status === "done" ? JSON.parse(answer.result) : null;
    return { read, event: read?.events.find((event) => event.type === "action_invoked" && event.name === name) };
  };
  const cursorNow = async () => JSON.parse((await tool("ui_wait", { timeout_ms: 0 })).result).cursor;
  const listedTools = await helper.request("tools/list", {});
  check("the MCP server lists ui_invoke", JSON.stringify(listedTools).includes("\"ui_invoke\""));

  assert.equal((await tool("ui_open", { target: "akra:panel/kernel" })).status, "done");
  await page.getByTestId("kernel-panel").waitFor({ timeout: 10_000 });
  const skipped = page.locator("details", { has: page.getByText("제외된 작업 1건") });
  await skipped.waitFor({ timeout: 15_000 });

  // 조용한 창의 Gateway 요청을 모은다. 누르기와 준비 동안에는 그 밖의 요청이 없어야 한다.
  let mark = requests.length;
  await page.waitForTimeout(3_000);
  const quiet = new Set(requests.slice(mark));
  const onlyPolling = (from) => requests.slice(from).filter((method) => WRITE_METHODS.has(method) || !quiet.has(method));

  const tree = String((await tool("ui_snapshot", { surface: "kernel" })).result);
  check("the snapshot shows the local expand button", tree.includes("action skipped-tasks [local]"), tree);
  mark = requests.length;
  let cursor = await cursorNow();
  const local = await tool("ui_invoke", { action: "kernel/skipped-tasks" });
  await page.waitForFunction(() => [...document.querySelectorAll("details")].some((details) => details.open
    && details.textContent.includes("Skipped work")), null, { timeout: 5_000 }).catch(() => undefined);
  check("a local button runs at once and opens the list", local.status === "done" && !local.isError
    && await skipped.evaluate((details) => details.open), JSON.stringify(local));
  check("the local button sends no request", onlyPolling(mark).length === 0, onlyPolling(mark).join(","));
  const agentPress = await invoked(cursor, "kernel/skipped-tasks");
  check("the model's press is an action_invoked event with actor agent", agentPress.event?.actor === "agent", JSON.stringify(agentPress.read));

  await page.waitForFunction(() => document.querySelector('[data-testid="kernel-edit-tasks"]')?.disabled === false, null, { timeout: 15_000 });
  await page.getByTestId("kernel-edit-tasks").click();
  await page.getByTestId("task-editor").waitFor();
  await taskListReady(page);
  const title = page.locator("#task-editor-task-title");
  const opensExisting = await tool("ui_invoke", { action: "task-editor/open-existing" });
  check("the model prepares the task list but does not choose a task", opensExisting.status === "awaiting_user" && await title.count() === 0, JSON.stringify(opensExisting));
  await page.getByTestId("task-editor-row").click();
  await title.waitFor();
  check("the user's choice opens the task", await title.inputValue() === "기존 작업");
  await title.fill("고친 제목");
  const leavesExisting = await tool("ui_invoke", { action: "task-editor/new-task" });
  check("an edited task is not dropped by the model", leavesExisting.status === "awaiting_user" && await title.inputValue() === "고친 제목", JSON.stringify(leavesExisting));
  await title.fill("기존 작업"); // 되돌리면 버릴 내용이 없고, 입력이 준비를 푼다.
  const listMark = requests.length;
  const opensDraft = await tool("ui_invoke", { action: "task-editor/new-task" });
  await page.waitForFunction(() => document.querySelector("#task-editor-task-title")?.value === "", null, { timeout: 5_000 });
  check("opening an empty draft is a local button", opensDraft.status === "done" && onlyPolling(listMark).length === 0, JSON.stringify(opensDraft));
  await addCriterion(page, "screen", "재시도 결과가 화면에 보인다.");
  const discards = await tool("ui_invoke", { action: "task-editor/new-task" });
  check("a draft with unsaved input is not dropped by the model", discards.status === "awaiting_user"
    && await page.locator(".task-criterion textarea").inputValue() === "재시도 결과가 화면에 보인다.", JSON.stringify(discards));
  await page.locator(".task-criterion textarea").fill("재시도 결과가 화면에 보인다. 두 번."); // 사용자의 입력이 준비를 푼다. 같은 글을 다시 넣으면 입력 사건이 없다.

  const commandsBefore = commands.length;
  mark = requests.length;
  const filled = await tool("ui_fill", { field: "task-editor/title", value: "로그인 실패 시 재시도" });
  const prepared = await tool("ui_invoke", { action: "task-editor/save" });
  const armedMark = page.locator('[data-testid="agent-armed-mark"][data-name="task-editor/save"]');
  await armedMark.waitFor({ timeout: 5_000 }).catch(() => undefined);
  check("a commit button is prepared, not pressed", filled.status === "done" && prepared.status === "awaiting_user" && !prepared.isError
    && (await armedMark.textContent())?.includes("AI 입력 1칸") && await page.getByTestId("task-editor-save").evaluate((button) =>
      button.classList.contains("agent-armed")), JSON.stringify({ filled, prepared }));
  const blocked = await tool("ui_fill", { field: "task-editor/detail", value: "덮기" });
  check("ui_fill on the prepared surface answers armed and changes nothing", blocked.status === "armed"
    && await page.locator("#task-editor-description").inputValue() === "", JSON.stringify(blocked));
  await page.waitForTimeout(1_000);
  check("nothing is sent before the user presses", commands.length === commandsBefore && onlyPolling(mark).length === 0,
    JSON.stringify({ commands: commands.slice(commandsBefore), extra: onlyPolling(mark) }));

  await page.locator("#task-editor-description").fill("사용자가 쓴 설명");
  await armedMark.waitFor({ state: "detached", timeout: 5_000 }).catch(() => undefined);
  check("a user edit on the surface cancels the preparation", await armedMark.count() === 0
    && !(await page.getByTestId("task-editor-save").evaluate((button) => button.classList.contains("agent-armed"))));
  // 사용자가 방금 쓴 설명 칸은 user_editing 이다. 다른 칸은 다시 채울 수 있다.
  const after = await tool("ui_fill", { field: "task-editor/title", value: "AI 가 고친 제목" });
  check("after the cancel the model can fill again", after.status === "done", JSON.stringify(after));

  const again = await tool("ui_invoke", { action: "task-editor/save" });
  await armedMark.waitFor({ timeout: 5_000 });
  check("the model prepares the button again", again.status === "awaiting_user" && commands.length === commandsBefore);
  const pressMark = requests.length;
  cursor = await cursorNow();
  await page.getByTestId("task-editor-save").click();
  for (let at = Date.now(); commands.length === commandsBefore && Date.now() - at < 10_000;) await page.waitForTimeout(100);
  await page.waitForTimeout(500);
  const sent = commands.slice(commandsBefore);
  check("the user's press sends exactly one normal save with the values the user saw", sent.length === 1
    && JSON.stringify(sent).includes("AI 가 고친 제목") && JSON.stringify(sent).includes("사용자가 쓴 설명"),
    JSON.stringify({ sent, atPress: requests.slice(pressMark) }));
  check("the press ends the preparation", await armedMark.count() === 0);
  const userPress = await invoked(cursor, "task-editor/save");
  check("the user's press of the prepared button is an action_invoked event with actor user", userPress.event?.actor === "user",
    JSON.stringify(userPress.read));

  const unknown = await tool("ui_invoke", { action: "task-editor/nope" });
  check("an unknown button is denied", unknown.status === "denied" && unknown.isError, JSON.stringify(unknown));
  check("no button started a turn", starts.length === 1 && requests.filter((method) => method === "turn/start").length === 1);
} catch (error) {
  failures.push(String(error));
  console.error(error);
} finally {
  helper?.child.kill();
  await app.close().catch(() => undefined);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true });
  rmSync(akraHome, { recursive: true, force: true });
}
if (failures.length) {
  console.error(`FAILED: ${failures.join(", ")}`);
  process.exit(1);
}
console.log("PASS agent invoke: local runs with no request, commit is prepared, armed fill, user edit cancels, user press sends one save, actors");
