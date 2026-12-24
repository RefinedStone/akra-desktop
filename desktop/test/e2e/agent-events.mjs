// 화면 시험 (plan 36 AU7, #3170): 모델이 ui_wait 로 사용자의 화면 동작을 받는다. 시험이 MCP frame 을 직접 보낸다:
// 실제 broker(AKRA_GATEWAY_BIN) → Desktop main → 숨긴 창의 renderer. 턴은 가짜 Gateway 의 알림으로 시작하고 끝낸다.
// 사건은 그 턴이 도는 동안만 모이고, 턴을 시작하지 않는다. 실제 codex 와 모델 턴은 쓰지 않는다.
import { newTask } from "./fixtures/taskEditor.mjs";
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
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-agent-events-"));
const akraHome = mkdtempSync(join(tmpdir(), "akra-e2e-agent-events-home-"));
const fields = { direction_id: "dir-1", title: "Existing task", description: "Existing description", acceptance: [
  { id: "c1", scenario: "Observable result", channel: "screen", essential: true }], status: "awaiting_user" };
const kernel = {
  kernel: "agent-events-repository",
  queries: {
    thread_activity: { type: "thread_activity", threads: [] },
    auto_follow: { type: "auto_follow", max_turns: 0, paused: true },
    planning: { type: "planning", status: "ready_without_task", active_tasks: [], proposed_tasks: [], skipped_tasks: [] },
    parallel: { type: "parallel", enabled: false },
  },
  onRequest(method, params) {
    if (method === "akra/kernel/query" && params.query?.type === "list_tasks") {
      return { result: { type: "list_tasks", available: true, planning_revision: 1,
        tasks: [{ task_id: "task-existing", fields, acceptance_revision: 1, updated_at: "2026-12-03T00:00:00Z" }] } };
    }
    return undefined;
  },
};
const starts = [];
const turnStarts = [];
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  kernel,
  appServer(method, params) {
    if (method === "thread/start") {
      starts.push(params);
      return { result: { thread: { ...listed, name: null, preview: "", id: `new-${starts.length}`, turns: [] } } };
    }
    if (method === "turn/start") {
      turnStarts.push(params);
      return { result: { turn: { id: `turn-${turnStarts.length}`, status: "inProgress", items: [], error: null } } };
    }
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
  await page.getByTestId("composer-input").fill("첫 요청");
  await page.getByTestId("composer-send").click();
  await page.getByTestId("conversation").waitFor();
  const sessionFile = starts[0]?.config?.["mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE"];
  assert.ok(typeof sessionFile === "string", `the new thread registers the UI bundle: ${JSON.stringify(starts[0])}`);
  gateway.sendAppServerNotification("turn/started", turn("turn-1", "inProgress"));
  gateway.sendAppServerNotification("turn/completed", turn("turn-1", "completed"));
  helper = agentUiMcp(desktopDir, sessionFile);
  assert.ok((await helper.initialize()).result);
  const tools = (await helper.request("tools/list")).result.tools.map((tool) => tool.name);
  check("the MCP server lists ui_wait", tools.includes("ui_wait"), tools.join(","));
  const wait = async (args) => {
    const answer = await helper.tool("ui_wait", args, "new-1");
    return { ...answer, read: answer.status === "done" ? JSON.parse(answer.result) : null };
  };
  const watching = page.getByTestId("agent-ui-watching");

  // 턴 밖: 표시가 없고, 기다리지 않고, 모으지 않는다.
  await page.getByTestId("agent-ui-toggle").waitFor();
  await page.waitForTimeout(300);
  check("outside a turn the window shows no watching mark", await watching.count() === 0);
  await helper.tool("ui_open", { target: "akra:panel/kernel" }, "new-1");
  await page.getByTestId("kernel-panel").waitFor({ timeout: 10_000 });
  let started = Date.now();
  const idle = await wait({ timeout_ms: 5_000 });
  check("outside a turn ui_wait answers at once with no events", idle.status === "done" && idle.read.watching === false
    && idle.read.events.length === 0 && Date.now() - started < 2_000, JSON.stringify(idle));

  // 턴 안: 사용자가 보내는 메시지가 턴을 시작한다. 화면 사건은 턴을 시작하지 않는다.
  await page.getByTestId("composer-input").fill("둘째 요청");
  await page.getByTestId("composer-send").click();
  const deadline = Date.now() + 10_000;
  while (turnStarts.length < 2 && Date.now() < deadline) await page.waitForTimeout(50);
  gateway.sendAppServerNotification("turn/started", turn("turn-2", "inProgress"));
  await watching.waitFor({ timeout: 10_000 });
  check("during the turn the window shows the watching mark", (await watching.textContent())?.includes("AI 가 이 창을 보는 중") === true);

  let cursor = (await wait({ timeout_ms: 0 })).read.cursor;
  await helper.tool("ui_open", { target: "akra:panel/review" }, "new-1");
  const opened = await wait({ after: cursor, timeout_ms: 5_000 });
  check("a panel opened by the model is an agent event", opened.read?.events.some((event) => event.type === "panel"
    && event.actor === "agent" && event.name === "review") === true, JSON.stringify(opened));
  await helper.tool("ui_open", { target: "akra:panel/kernel" }, "new-1");
  await page.getByTestId("kernel-panel").waitFor({ timeout: 10_000 });

  await page.waitForFunction(() => document.querySelector('[data-testid="kernel-edit-tasks"]')?.disabled === false, null, { timeout: 15_000 });
  await page.getByTestId("kernel-edit-tasks").click();
  await newTask(page);
  await page.waitForTimeout(500);
  cursor = (await wait({ timeout_ms: 0 })).read.cursor;

  // 사용자의 값 변경이 1초 안에 온다.
  const title = page.locator("#task-editor-task-title");
  started = Date.now();
  await title.fill("로그인 실패 시 재시도");
  let changed = null;
  const seen = [];
  while (!changed && Date.now() - started < 5_000) {
    const next = await wait({ after: cursor, timeout_ms: 2_000 });
    cursor = next.read.cursor;
    seen.push(...next.read.events);
    changed = next.read.events.find((event) => event.type === "field_changed" && event.name === "task-editor/title");
  }
  const elapsed = Date.now() - started;
  check("a user value change reaches ui_wait within 1 second", changed?.actor === "user" && changed.value === "로그인 실패 시 재시도"
    && elapsed < 1_000, `${elapsed} ms ${JSON.stringify(seen)}`);
  check("focus on an allowed field is an event", seen.some((event) => event.type === "focus" && event.name === "task-editor/title"),
    JSON.stringify(seen));

  // 빠르게 친 글자는 칸마다 한 사건으로 묶인다.
  await title.pressSequentially("!!!", { delay: 30 });
  await page.waitForTimeout(800);
  const typed = await wait({ after: cursor, timeout_ms: 0 });
  cursor = typed.read.cursor;
  const titleChanges = typed.read.events.filter((event) => event.type === "field_changed" && event.name === "task-editor/title");
  check("typing is debounced into one field_changed with the final value", titleChanges.length === 1
    && titleChanges[0].value === "로그인 실패 시 재시도!!!", JSON.stringify(typed.read.events));

  await page.waitForTimeout(1_000);
  check("screen events started no turn", turnStarts.length === 2, `turn/start ${turnStarts.length}`);

  // 모델의 채우기(AU5 ui_fill)는 같은 칸의 사건이지만 actor 가 agent 이다.
  const filled = await helper.tool("ui_fill", { field: "task-editor/title", value: "AI 가 채운 제목" }, "new-1");
  check("ui_fill fills the title", filled.status === "done", JSON.stringify(filled));
  let agentChange = null;
  const fillStarted = Date.now();
  while (!agentChange && Date.now() - fillStarted < 5_000) {
    const next = await wait({ after: cursor, timeout_ms: 2_000 });
    cursor = next.read.cursor;
    agentChange = next.read.events.find((event) => event.type === "field_changed" && event.name === "task-editor/title");
  }
  check("a model fill is a field_changed event with actor agent", agentChange?.actor === "agent"
    && agentChange.value === "AI 가 채운 제목", JSON.stringify(agentChange));
  check("filling started no turn", turnStarts.length === 2, `turn/start ${turnStarts.length}`);

  // 턴이 끝나면 표시가 없어지고, 모은 사건을 버리고, 더 모으지 않는다.
  gateway.sendAppServerNotification("turn/completed", turn("turn-2", "completed"));
  await watching.waitFor({ state: "detached", timeout: 10_000 });
  check("the watching mark goes away when the turn ends", await watching.count() === 0);
  await title.fill("턴 밖의 값");
  await page.waitForTimeout(800);
  const after = await wait({ after: cursor, timeout_ms: 0 });
  check("after the turn nothing is collected", after.read?.watching === false && after.read.events.length === 0, JSON.stringify(after));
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
console.log("PASS agent events: ui_wait gets user changes within 1 s only during a turn, debounced, with actors, and starts no turn");
