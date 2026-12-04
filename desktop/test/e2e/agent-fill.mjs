// 화면 시험 (plan 36 AU5, #3168): 모델이 ui_fill 로 작업 편집기의 글 칸, select, checkbox 를 채운다. 시험이 MCP frame 을
// 직접 보낸다: 실제 broker(AKRA_GATEWAY_BIN) → Desktop main → 숨긴 창의 renderer. React 상태가 바뀌어 사용자가 누른 저장이
// 채운 값을 보낸다. 채우는 동안 Gateway 쓰기 요청과 새 IPC 는 없다. stale, user_editing, password 거절, 되돌리기를 본다.
// 실제 codex 와 모델 턴은 쓰지 않는다 (가짜 Gateway).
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
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-agent-fill-"));
const akraHome = mkdtempSync(join(tmpdir(), "akra-e2e-agent-fill-home-"));
const commands = [];
const kernel = {
  kernel: "agent-fill-repository",
  queries: {
    thread_activity: { type: "thread_activity", threads: [] },
    auto_follow: { type: "auto_follow", max_turns: 0, paused: true },
    planning: { type: "planning", status: "ready_without_task", active_tasks: [], proposed_tasks: [], skipped_tasks: [] },
    parallel: { type: "parallel", enabled: false },
  },
  onRequest(method, params) {
    if (method === "akra/kernel/query" && params.query?.type === "list_tasks") {
      return { result: { type: "list_tasks", available: true, planning_revision: 1, tasks: [{ task_id: "task-existing", fields: {
        direction_id: "dir-1", title: "Existing task", description: "Existing description", status: "awaiting_user",
        acceptance: [{ id: "c1", scenario: "Observable result", channel: "screen", essential: true }],
      }, acceptance_revision: 1, updated_at: "2026-12-03T00:00:00Z" }] } };
    }
    if (method === "akra/kernel/command") commands.push(params);
    return undefined;
  },
};
const requests = [];
/** 채우기가 보내면 안 되는 요청이다. 조회 polling 은 시험과 무관하게 돈다. */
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
  await page.getByTestId("composer-input").fill("작업 편집기 채우기");
  await page.getByTestId("composer-send").click();
  await page.getByTestId("conversation").waitFor();
  const sessionFile = starts[0]?.config?.["mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE"];
  assert.ok(typeof sessionFile === "string", `the new thread registers the UI bundle: ${JSON.stringify(starts[0])}`);
  helper = agentUiMcp(desktopDir, sessionFile);
  assert.ok((await helper.initialize()).result);
  const tool = (name, args) => helper.tool(name, args, "new-1");

  assert.equal((await tool("ui_open", { target: "akra:panel/kernel" })).status, "done");
  await page.getByTestId("kernel-panel").waitFor({ timeout: 10_000 });
  await page.waitForFunction(() => document.querySelector('[data-testid="kernel-edit-tasks"]')?.disabled === false, null, { timeout: 15_000 });
  await page.getByTestId("kernel-edit-tasks").click();
  const editor = page.getByTestId("task-editor");
  await editor.waitFor();
  await page.waitForFunction(() => document.querySelector('[data-testid="task-editor-select"]')?.disabled === false, null, { timeout: 15_000 });
  // 초안의 제목을 채운 뒤 사용자가 기존 작업을 열면 표시와 되돌리기가 사라진다. 되돌리기가 다른 작업의 값을 덮지 않는다.
  const draftFill = await tool("ui_fill", { field: "task-editor/title", value: "초안의 AI 제목" });
  await page.locator('[data-testid="agent-fill-mark"][data-name="task-editor/title"]').waitFor();
  await page.getByTestId("task-editor-select").selectOption("task-existing");
  await page.waitForFunction(() => document.querySelector("#task-editor-task-title")?.value === "Existing task");
  check("opening another task drops the AI marks of the draft", draftFill.status === "done"
    && await page.getByTestId("agent-fill-mark").count() === 0, JSON.stringify(draftFill));
  await page.getByTestId("task-editor-select").selectOption("");
  await page.waitForFunction(() => document.querySelector("#task-editor-task-title")?.value === "");
  // 사용자가 기준을 하나 더한다. 검증 채널은 호스트 검증 값을 지우므로 모델에게 보이지 않는다.
  await page.getByLabel("완료 기준 추가").selectOption("command");
  const tree = String((await tool("ui_snapshot", { surface: "task-editor" })).result);
  const key = /field essential\[([^\]]+)\] \[checkbox\]/.exec(tree)?.[1];
  check("the snapshot shows the criterion fields by key", !!key && tree.includes(`field scenario[${key}] [textarea]`)
    && tree.includes(`field recipe[${key}] [select]`) && !tree.includes("검증 채널"), tree);
  const detailBefore = await page.locator("#task-editor-description").inputValue();

  // 채우기 전과 같은 시간 동안 조용한 창의 IPC 와 Gateway 요청을 모은다. 채우는 동안에는 그 밖의 것이 없어야 한다.
  const wrapped = await app.evaluate(({ BrowserWindow, ipcMain }) => {
    const log = (globalThis.__agentFillIpc = []);
    const handlers = ipcMain._invokeHandlers;
    for (const [channel, handler] of handlers ?? []) handlers.set(channel, (...args) => { log.push(channel); return handler(...args); });
    for (const window of BrowserWindow.getAllWindows()) window.webContents.on("ipc-message", (_event, channel) => log.push(channel));
    return handlers?.size ?? 0;
  });
  check("the main IPC handlers are observed", wrapped > 0, String(wrapped));
  const drain = () => app.evaluate(() => globalThis.__agentFillIpc.splice(0));
  await drain();
  let mark = requests.length;
  const QUIET_MS = 4_000;
  await page.waitForTimeout(QUIET_MS);
  const quietIpc = new Set(await drain());
  const quietRequests = new Set(requests.slice(mark));

  mark = requests.length;
  const commandsBefore = commands.length;
  const started = Date.now();
  const rtts = [];
  const timed = async (args) => {
    const at = performance.now();
    const answer = await tool("ui_fill", args);
    rtts.push(performance.now() - at);
    return answer;
  };
  const title = await timed({ field: "task-editor/title", value: "로그인 실패 시 재시도" });
  const detail = await timed({ field: "task-editor/detail", value: "재시도 횟수는 3번이다." });
  const appended = await timed({ field: "task-editor/detail", value: "\n간격은 2초이다.", mode: "append" });
  const scenario = await timed({ field: `task-editor/scenario[${key}]`, value: "실패한 로그인이 3번 재시도된다." });
  const essential = await timed({ field: `task-editor/essential[${key}]`, value: "unchecked" });
  const recipe = await timed({ field: `task-editor/recipe[${key}]`, value: "git_diff_check_v1" });
  const fillMs = Date.now() - started;
  check("every fill answers done", [title, detail, appended, scenario, essential, recipe].every((answer) => answer.status === "done"),
    JSON.stringify([title, detail, appended, scenario, essential, recipe]));
  check("the text, select and checkbox show the filled values",
    await page.locator("#task-editor-task-title").inputValue() === "로그인 실패 시 재시도"
    && await page.locator("#task-editor-description").inputValue() === "재시도 횟수는 3번이다.\n간격은 2초이다."
    && await page.locator(`[data-agent-key="${key}"] textarea`).inputValue() === "실패한 로그인이 3번 재시도된다."
    && !(await page.locator(`[data-agent-key="${key}"] input[type=checkbox]`).isChecked())
    && await page.locator(`[data-agent-key="${key}"] [data-agent-field="recipe"]`).inputValue() === "git_diff_check_v1");
  check("each filled field shows the AI input mark", await page.getByTestId("agent-fill-mark").count() === 5,
    String(await page.getByTestId("agent-fill-mark").count()));
  const fillRequests = requests.slice(mark);
  check("filling sends no write request", !fillRequests.some((method) => WRITE_METHODS.has(method)), fillRequests.join(","));
  check("filling sends no Gateway request beyond the idle polling", fillRequests.every((method) => quietRequests.has(method)),
    fillRequests.filter((method) => !quietRequests.has(method)).join(","));
  const fillIpc = (await drain()).filter((channel) => channel !== "akra:agent-ui-answer");
  check("filling writes no main IPC beyond the idle polling and the answers", fillIpc.every((channel) => quietIpc.has(channel)),
    fillIpc.filter((channel) => !quietIpc.has(channel)).join(","));
  const sorted = [...rtts].sort((a, b) => a - b);
  console.log(`MEASURE ui_fill round trip (MCP server → broker → main → renderer → answer): median ${sorted[3].toFixed(1)} ms, max ${sorted[5].toFixed(1)} ms, 6 fills in ${fillMs} ms`);

  const stale = await tool("ui_fill", { field: "task-editor/title", value: "덮기", expected: "옛 제목" });
  check("a wrong expected value answers stale with the current value", stale.status === "stale"
    && stale.result.includes('"로그인 실패 시 재시도"') && await page.locator("#task-editor-task-title").inputValue() === "로그인 실패 시 재시도",
  JSON.stringify(stale));

  // 실행 중 검사의 증거: 허용한 파일 밖에서 붙은 것처럼 password 칸을 편집기 안에 넣는다.
  await editor.evaluate((dialog) => {
    const secret = document.createElement("input");
    secret.type = "password";
    secret.value = "hunter2";
    secret.setAttribute("data-agent-field", "secret");
    dialog.append(secret);
  });
  const secret = await tool("ui_fill", { field: "task-editor/secret", value: "x" });
  check("a password field is refused and keeps its value", secret.status === "denied"
    && await editor.locator('[data-agent-field="secret"]').inputValue() === "hunter2", JSON.stringify(secret));

  const titleInput = page.locator("#task-editor-task-title");
  await titleInput.focus();
  await page.keyboard.press("End");
  await page.keyboard.type("!");
  const editing = await tool("ui_fill", { field: "task-editor/title", value: "덮기" });
  check("the field the user types in answers user_editing", editing.status === "user_editing"
    && await titleInput.inputValue() === "로그인 실패 시 재시도!", JSON.stringify(editing));
  check("the user edit drops the AI mark of that field", await page.locator('[data-testid="agent-fill-mark"][data-name="task-editor/title"]').count() === 0
    && await page.getByTestId("agent-fill-mark").count() === 4);

  await page.getByRole("button", { name: "AI 입력 되돌리기: task-editor/detail" }).click();
  const undone = await page.locator("#task-editor-description").inputValue();
  check("undo restores the value before the first fill and drops the mark", undone === detailBefore
    && await page.locator('[data-testid="agent-fill-mark"][data-name="task-editor/detail"]').count() === 0,
  JSON.stringify({ undone, detailBefore, marks: await page.getByTestId("agent-fill-mark").evaluateAll((list) => list.map((mark) => mark.dataset.name)) }));

  // Real controlled React checkbox: undo restores the original state and invalidates the old revision.
  const checkboxName = `task-editor/essential[${key}]`;
  const checkbox = page.locator(`[data-agent-key="${key}"] input[type=checkbox]`);
  const checkboxRevision = /revision=(\S+)$/.exec(essential.result)?.[1];
  assert.ok(checkboxRevision);
  await page.getByRole("button", { name: `AI 입력 되돌리기: ${checkboxName}` }).click();
  check("checkbox undo restores the original checked state",
    await checkbox.isChecked() && await page.locator(`[data-testid="agent-fill-mark"][data-name="${checkboxName}"]`).count() === 0);
  const staleToggle = await tool("ui_fill", { field: checkboxName, value: "unchecked", expected_revision: checkboxRevision });
  check("checkbox undo invalidates the previous fill revision", staleToggle.status === "stale" && await checkbox.isChecked(), JSON.stringify(staleToggle));
  assert.equal((await tool("ui_fill", { field: checkboxName, value: "unchecked" })).status, "done");
  await checkbox.evaluate((element) => { element.disabled = true; });
  await page.getByRole("button", { name: `AI 입력 되돌리기: ${checkboxName}` }).click();
  check("undo refuses a checkbox that became disabled", !(await checkbox.isChecked()));
  await checkbox.evaluate((element) => { element.disabled = false; });

  const detailInput = page.locator("#task-editor-description");
  assert.equal((await tool("ui_fill", { field: "task-editor/detail", value: "잠긴 입력" })).status, "done");
  await detailInput.evaluate((element) => { element.readOnly = true; });
  await page.getByRole("button", { name: "AI 입력 되돌리기: task-editor/detail" }).click();
  check("undo refuses a controlled textarea that became readonly", await detailInput.inputValue() === "잠긴 입력");
  await detailInput.evaluate((element) => { element.readOnly = false; });
  await detailInput.fill(detailBefore);

  check("no kernel command between the first fill and the user's save", commands.length === commandsBefore,
    JSON.stringify(commands.slice(commandsBefore)));
  await page.getByTestId("task-editor-save").click();
  for (let at = Date.now(); commands.length === commandsBefore && Date.now() - at < 10_000;) await page.waitForTimeout(100);
  const sent = JSON.stringify(commands.slice(commandsBefore));
  check("the user's save sends the values the user saw", sent.includes("로그인 실패 시 재시도!") && sent.includes("실패한 로그인이 3번 재시도된다.")
    && sent.includes("git_diff_check_v1") && sent.includes('"essential":false') && !sent.includes("간격은 2초이다."), sent);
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
console.log("PASS agent fill: text, select and checkbox filled through React, no request, stale, user_editing, password refused, undo, user save");
