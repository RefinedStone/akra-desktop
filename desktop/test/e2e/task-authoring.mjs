// 합성 Gateway + 실제 Electron. 모델 호출 없이 대화 선택, 확정, 원 task 복구와 CAS 편집을 검증한다.
import { addCriterion, chosenTask, discardEdits, openTask, taskListReady } from "./fixtures/taskEditor.mjs";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { _electron as electron } from "playwright-core";

import { exitAsk } from "./fixtures/exitAsk.mjs";
import { clickTool } from "./fixtures/toolMenu.mjs";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);
const userData = await mkdtemp(join(tmpdir(), "akra-task-authoring-"));
const requests = [];
const attempts = new Map();
let revision = 7;
let createdCount = 0;
let dropNextCreate = true;
let rejectNextUpdate = true;
let lockNextUpdate = false;
let heldByWorker = false;
const workerSession = { session_key: "run-1", agent_id: "agent-1", thread_id: null, branch: "akra-agent/slot-1", state: "awaiting_user", completion_state: "awaiting_user",
  worker_validation_summary: "", delivery_outcome: null, updated_at: "2026-11-25T00:00:00Z" };
const fields = {
  direction_id: "dir-1", title: "Existing completed task", description: "Preserve description",
  acceptance: [{ id: "existing-criterion", scenario: "Old observable result", channel: "screen", essential: true }],
  status: "done", base_priority: 23, dynamic_priority_delta: 2, priority_reason: "keep priority reason",
  depends_on: ["dependency"], blocked_by: ["blocker"],
};
const tasks = [
  { task_id: "task-existing", fields: structuredClone(fields), acceptance_revision: 3, updated_at: "2026-11-25T00:00:00Z" },
  { task_id: "task-active", fields: { ...structuredClone(fields), title: "Running task", status: "in_progress" }, acceptance_revision: 3, updated_at: "2026-11-25T00:00:00Z" },
];
const snapshot = () => ({ type: "list_tasks", available: true, planning_revision: revision, tasks: structuredClone(tasks) });
let gateway;
const kernel = {
  kernel: "authoring-test-repository",
  queries: {
    thread_activity: { type: "thread_activity", threads: [] },
    auto_follow: { type: "auto_follow", max_turns: 0, paused: true },
    planning: { type: "planning", status: "ready_without_task", active_tasks: [], proposed_tasks: [], skipped_tasks: [] },
    parallel: { type: "parallel", enabled: false },
  },
  onRequest(method, params) {
    if (method === "akra/kernel/query" && params.query?.type === "list_tasks") return { result: snapshot() };
    if (method === "akra/kernel/query" && params.query?.type === "task_result") {
      const task = tasks.find(candidate => candidate.task_id === params.query.task_id);
      if (!task) return;
      return {result: {type:"task_result", task_id:task.task_id, task, status:"available", planning_revision:revision,
        runtime_available:true, lineage_available:true, pr_lineage_complete:true, deliveries:[], dispatch_blocks:[], pull_requests:[], sessions:heldByWorker ? [workerSession] : [],
        evidence:{planning_revision:revision, evidence_revision:1, truncated:false, tasks:[{
          scope:{task_id:task.task_id, acceptance_revision:task.acceptance_revision, criteria_sha256:"a".repeat(64), scope_id:"b".repeat(64)},
          criteria:task.fields.acceptance.map(criterion => ({criterion,state:"pending"})),
        }]}}};
    }
    if (method === "akra/kernel/query" && params.query?.type === "history") {
      const records = [...attempts.values()].flatMap((item) => item.records).filter((record) => record.sequence > (params.query.after ?? 0));
      return { result: { type: "history", records, next_after: records.at(-1)?.sequence ?? params.query.after ?? 0 } };
    }
    if (method === "akra/kernel/query" && params.query?.type === "operation") {
      const attempt = [...attempts.values()].find((item) => item.opId === params.query.op_id);
      return { result: attempt ? { type: "operation", op_id: attempt.opId, state: "done", records: attempt.records } : { type: "operation", op_id: params.query.op_id, state: "unknown", records: [] } };
    }
    const command = params.command;
    if (method !== "akra/kernel/command" || !["create_task", "update_task"].includes(command?.type)) return undefined;
    const prior = attempts.get(params.idempotency_key);
    if (prior) {
      assert.deepEqual(command, prior.command, "same logical request keeps the identical command");
      return { result: { processed: true, operation: { op_id: prior.opId, state: "accepted", replayed: true, next: { query: "history", after: prior.opId } } } };
    }
    if (command.type === "update_task" && rejectNextUpdate) {
      rejectNextUpdate = false;
      revision++;
      return { result: { processed: true, rejection: { reason: "planning_revision_stale", message: "다른 곳에서 작업을 수정했습니다. 최신 작업을 다시 읽으세요.", next: [] } } };
    }
    if (command.type === "update_task") assert.equal(command.expected_planning_revision, revision);
    if (command.type === "update_task" && lockNextUpdate) {
      lockNextUpdate = false;
      return { result: { processed: true, rejection: { reason: "planning_locked", message: "planning task cannot be edited while slot `slot-1` is running", next: [] } } };
    }
    revision++;
    const id = command.type === "create_task" ? "created-task-" + (++createdCount) : command.task_id;
    const task = { task_id: id, fields: structuredClone(command.task), acceptance_revision: 4, updated_at: "2026-11-25T00:01:00Z" };
    const at = tasks.findIndex((item) => item.task_id === id);
    if (at < 0) tasks.push(task); else tasks[at] = task;
    const opId = attempts.size * 2 + 1;
    const records = [
      { sequence: opId, recorded_at: "2026-11-25T00:01:00Z", event: { kind: "command_received", op_id: opId, command: command.type, idempotency_key: params.idempotency_key } },
      { sequence: opId + 1, recorded_at: "2026-11-25T00:01:00Z", event: { kind: "command_completed", op_id: opId, result: "done", task_mutation: { task_id: id, planning_revision: revision } } },
    ];
    attempts.set(params.idempotency_key, { command: structuredClone(command), opId, records });
    const result = { processed: true, result: { type: command.type === "create_task" ? "task_created" : "task_updated", task_id: id, planning_revision: revision } };
    if (command.type === "create_task" && dropNextCreate) {
      dropNextCreate = false;
      setTimeout(() => gateway.disconnectClients(), 20);
      return { result, replyAfter: new Promise(() => {}) };
    }
    return { result };
  },
};
const endpoint = fake.uniqueTestEndpoint();
const recordedList = JSON.parse(JSON.parse((await readFile(fake.APPROVAL_THREAD_LIST_RECORDING, "utf8")).trim().split("\n").at(-1)).text).result;
const otherThread = { ...recordedList.data[0], id: "other-repository-thread", name: "Other repository", cwd: "/work/other-app", updatedAt: 1 };
gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer: (method) => method === "thread/list" ? { result: { ...recordedList, data: [...recordedList.data, otherThread] } } : undefined,
  kernel, onRequest: (method, params) => requests.push({ method, params: structuredClone(params) }),
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").filter({ hasText: "Other repository" }).click();
  await page.getByTestId("thread-entry").filter({ hasText: "Run node --version" }).click();
  const selectionButton = page.getByTestId("draft-task-from-selection");
  const conversation = page.getByTestId("conversation");
  await conversation.waitFor();
  assert.equal(await selectionButton.count(), 0, "unselected conversation has no task action");
  const before = await conversation.boundingBox();
  const message = page.locator(".user-message").first();
  const selectMessage = () => message.evaluate((element) => {
    const body = element.querySelector("p");
    const range = document.createRange();
    range.selectNodeContents(element); // deliberately spans the copy control
    const selection = window.getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
    return { text: body.textContent.trim(), turnId: element.closest("[data-turn-id]").dataset.turnId };
  });
  let selected = await selectMessage();
  assert.equal(await selectionButton.count(), 0, "selection alone reserves no space");
  assert.deepEqual(await conversation.boundingBox(), before);
  await message.click({ button: "right" });
  await selectionButton.waitFor();
  const attaches = requests.filter(r => r.method === "akra/kernel/attach").length;
  gateway.disconnectClients();
  await selectionButton.waitFor({ state: "detached" });
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  const attachDeadline = Date.now() + 10_000;
  while (requests.filter(r => r.method === "akra/kernel/attach").length <= attaches && Date.now() < attachDeadline) {
    await new Promise(resolve => setTimeout(resolve, 50));
  }
  assert.ok(requests.filter(r => r.method === "akra/kernel/attach").length > attaches, "kernel reattached");
  await message.waitFor();
  assert.equal(await selectionButton.count(), 0, "an old menu must not reactivate after reconnect");
  assert.equal(await page.getByTestId("task-editor").count(), 0);
  await conversation.focus();
  selected = await selectMessage();
  await page.keyboard.press("Shift+F10");
  await selectionButton.waitFor({ timeout: 10_000 });
  await page.keyboard.press("Escape");
  await selectionButton.waitFor({ state: "detached" });
  selected = await selectMessage();
  await message.click({ button: "right" });
  await selectionButton.waitFor();
  await selectionButton.click();
  await page.getByTestId("task-editor").waitFor();
  assert.equal(await page.locator("#task-editor-description").inputValue(), selected.text, "only message body, not UI controls");
  await page.locator(".task-editor-source summary").click();
  assert.ok((await page.locator(".task-editor-source .muted").textContent()).includes(selected.turnId), "source turn is preserved");
  assert.equal(requests.filter((r) => r.params.command?.type === "create_task").length, 0, "opening a draft does not mutate");
  await page.locator("#task-editor-task-title").fill("User reviewed title");
  await addCriterion(page, "screen", "The user can see the saved task.");
  const commandCriterion = await addCriterion(page, "command", "README contains the release marker.");
  await page.getByTestId("task-criterion").nth(1).getByLabel("호스트 검증").selectOption("repo_git_grep_v1");
  const snapshotCriterion = await addCriterion(page, "command", "Saved output matches the expected file.");
  await snapshotCriterion.getByLabel("호스트 검증").selectOption("repo_snapshot_test_v1");
  await page.getByTestId("task-editor-save").click();
  await page.getByTestId("task-editor-recover").waitFor({ timeout: 30_000 });
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  assert.match(await exitAsk(app, "close"), /결과를 확인하지 못한 작업 저장/, "the request to check lives only in this window");
  // The recovery button is explicit; reconnect itself must not replay a mutation.
  assert.equal(requests.filter((r) => r.params.command?.type === "create_task").length, 1);
  await page.getByTestId("task-editor-recover").click();
  await page.getByTestId("task-editor-notice").filter({ hasText: "저장했습니다." }).waitFor();
  assert.equal(createdCount, 1, "lost reply recovery does not duplicate a task");
  assert.equal(tasks.at(-1).fields.status, "awaiting_user");
  assert.equal(tasks.at(-1).fields.acceptance[0].channel, "screen");
  assert.ok(tasks.at(-1).fields.acceptance.some(({ verification_recipe }) => verification_recipe === "repo_git_grep_v1"));
  assert.ok(tasks.at(-1).fields.acceptance.some(({ verification_recipe }) => verification_recipe === "repo_snapshot_test_v1"));
  await chosenTask(page, "created-task-1").waitFor();

  await openTask(page, "task-existing");
  await page.locator("#task-editor-task-title").fill("Edited existing task");
  await page.getByTestId("task-editor-save").click();
  await page.getByTestId("task-editor-error").filter({ hasText: "최신 작업" }).waitFor();
  await page.getByRole("button", { name: "새로 고침", exact: true }).last().click();
  await discardEdits(page);
  await taskListReady(page);
  await page.locator("#task-editor-task-title").fill("Edited existing task");
  await page.getByTestId("task-editor-save").click();
  await page.getByTestId("task-editor-notice").filter({ hasText: "저장했습니다." }).waitFor();
  assert.deepEqual(tasks.find((t) => t.task_id === "task-existing").fields, { ...fields, title: "Edited existing task" });
  assert.equal(await page.locator("#task-editor-state").isDisabled(), true, "a finished task cannot be opened again");
  // 만든 작업을 실행 대기로 넘긴다. 끝내는 상태는 저장하기 전에 다시 열 수 없다고 말한다.
  const state = page.locator("#task-editor-state"), note = page.getByTestId("task-editor-state-note");
  await openTask(page, "created-task-1");
  assert.equal(await state.inputValue(), "awaiting_user");
  await state.selectOption({ label: "실행 대기" });
  await note.filter({ hasText: "차례가 될 때 시작합니다" }).waitFor();
  await page.getByTestId("task-editor-save").click();
  await page.getByTestId("task-editor-notice").filter({ hasText: "저장했습니다." }).waitFor();
  assert.equal(tasks.find((t) => t.task_id === "created-task-1").fields.status, "ready");
  await state.selectOption({ label: "취소" });
  await note.filter({ hasText: "다시 열 수 없습니다" }).waitFor();
  await state.selectOption({ label: "실행 대기" });
  assert.equal(await page.getByTestId("task-editor-save").isDisabled(), true, "the saved state again leaves nothing to save");
  // 고치던 내용은 묻지 않고 사라지지 않는다. Escape 를 거듭 눌러도 같다.
  await openTask(page, "task-existing");
  const editorDialog = page.getByTestId("task-editor");
  await page.locator("#task-editor-task-title").fill("Unsaved title");
  for (let press = 0; press < 3; press++) {
    await page.locator("#task-editor-task-title").focus();
    await page.keyboard.press("Escape");
    await page.getByTestId("confirm").getByRole("button", { name: "취소", exact: true }).click();
    await page.getByTestId("confirm").waitFor({ state: "detached" });
  }
  assert.equal(await editorDialog.isVisible(), true);
  assert.equal(await page.locator("#task-editor-task-title").inputValue(), "Unsaved title");
  assert.match(await exitAsk(app, "close"), /쓰던 작업 내용/);
  assert.match(await exitAsk(app, "reload"), /쓰던 작업 내용/);
  assert.equal(await page.locator("#task-editor-task-title").inputValue(), "Unsaved title", "a cancelled exit keeps the text");
  // 창 뒤에서 다른 저장소의 대화가 열려도 쓰던 글과 저장할 저장소가 남는다.
  const attached = () => requests.filter((r) => r.method === "akra/kernel/attach").at(-1).params.workspace;
  const editedWorkspace = attached();
  const mouseNavigation = (button) => page.evaluate((button) => window.dispatchEvent(new MouseEvent("mouseup", { button, cancelable: true })), button);
  await mouseNavigation(3);
  await page.locator(".thread.selected").filter({ hasText: "Other repository" }).waitFor();
  assert.equal(await editorDialog.isVisible(), true);
  assert.equal(await page.locator("#task-editor-task-title").inputValue(), "Unsaved title");
  assert.equal(attached(), editedWorkspace);
  await mouseNavigation(4);
  await page.locator(".thread.selected").filter({ hasText: "Run node --version" }).waitFor();
  await openTask(page, "task-active");
  await discardEdits(page);
  assert.equal(await page.getByTestId("task-editor-save").isDisabled(), true);
  assert.equal(await page.locator("#task-editor-task-title").isDisabled(), true);
  assert.equal(requests.some((r) => ["turn/start", "turn/steer"].includes(r.method)), false);

  if (process.env.AKRA_TASK_AUTHORING_SCREENSHOT) {
    await openTask(page, "task-existing");
    const png = await app.evaluate(async ({ BrowserWindow }) =>
      (await BrowserWindow.getAllWindows()[0].webContents.capturePage(undefined, { stayHidden: true })).toPNG().toString("base64"));
    await writeFile(process.env.AKRA_TASK_AUTHORING_SCREENSHOT, Buffer.from(png, "base64"));
  }
  await page.getByRole("button",{name:"작업 편집 닫기"}).click();
  await page.getByTestId("review-toggle").click();
  await page.getByTestId("delivery-verification").waitFor();
  const composer = page.getByTestId("composer-input");
  await composer.fill("Existing verification draft");
  await page.getByRole("button",{name:"검증 맡기기"}).click();
  await page.getByText("검증 기준을 스레드 초안에 추가했습니다.",{exact:true}).waitFor();
  assert.match(await composer.inputValue(),/^Existing verification draft\n\n> 작업 created-task-1 /);
  assert.match(await composer.inputValue(),/The user can see the saved task\./);
  assert.doesNotMatch(await composer.inputValue(),/README contains the release marker/);
  assert.equal(requests.some(r => ["turn/start","turn/steer"].includes(r.method)),false);
  console.log("PASS persisted thread link and first current missing criterion are handed to the right draft");

  // 새 대화 화면에 쓰던 글이 있다.
  await page.getByTestId("new-folder-thread").click();
  await composer.fill("Earlier words");
  await page.getByTestId("thread-entry").filter({ hasText: "Run node --version" }).click();
  await clickTool(page, "kernel-toggle");
  await page.getByRole("button", { name: "작업 편집", exact: true }).click();
  await taskListReady(page);
  // 작업자가 가진 작업의 저장은 커널이 거절한다. 고른 상태는 남고, 이유를 사람의 말로 보인다.
  await page.getByTestId("task-editor-new").click();
  await page.locator("#task-editor-task-title").fill("Dropped task");
  assert.deepEqual(await state.locator("option").allInnerTexts(), ["답 필요", "실행 대기"]);
  await page.getByTestId("task-editor-save").click();
  await page.getByTestId("task-editor-notice").filter({ hasText: "저장했습니다." }).waitFor();
  await state.selectOption({ label: "취소" });
  lockNextUpdate = true;
  await page.getByTestId("task-editor-save").click();
  await page.getByTestId("task-editor-error").filter({ hasText: "작업자가 이 작업을 가지고" }).waitFor();
  assert.equal(await state.inputValue(), "cancelled");
  await page.getByTestId("task-editor-save").click();
  await page.waitForFunction(() => document.querySelector("#task-editor-state")?.disabled === true);
  assert.equal(tasks.find((t) => t.fields.title === "Dropped task").fields.status, "cancelled");
  await page.getByTestId("task-editor-closed").filter({ hasText: "끝난 작업 2" }).waitFor();
  console.log("PASS a task is cancelled, and a task that a worker holds says why it was not saved");

  // 답이 필요한 작업은 새 대화의 입력창에 넣는다. 쓰던 글은 남고, 보내지 않는다.
  const start = page.getByTestId("task-editor-start");
  assert.equal(await start.count(), 0, "a finished task cannot start again");
  await page.getByTestId("task-editor-new").click();
  await page.locator("#task-editor-task-title").fill("Task for a person");
  await page.locator("#task-editor-description").fill("Explain the release steps.");
  await addCriterion(page, "command", "The steps are in the document.");
  assert.equal(await start.count(), 0, "a new task is saved first");
  await page.getByTestId("task-editor-save").click();
  await page.getByTestId("task-editor-notice").filter({ hasText: "저장했습니다." }).waitFor();
  await page.locator("#task-editor-description").fill("Explain the release steps again.");
  assert.equal(await start.isDisabled(), true, "unsaved text is saved first");
  await page.getByTestId("task-editor-save").click();
  await page.waitForFunction(() => document.querySelector("[data-testid=task-editor-start]")?.disabled === false);
  heldByWorker = true;
  await start.click();
  await page.getByTestId("task-editor-error").filter({ hasText: "작업자가 이 작업을 가지고 있습니다" }).waitFor();
  heldByWorker = false;
  await start.click();
  await page.getByTestId("task-editor").waitFor({ state: "detached" });
  await page.waitForFunction(() => document.querySelector("[data-testid=composer-input]")?.value === "Earlier words\n\nTask for a person\n\nExplain the release steps again.\n\n완료 기준:\n- The steps are in the document.");
  await page.locator(".home-pickers").filter({ hasText: attached().split(/[\\/]/).at(-1) }).waitFor();
  assert.equal(requests.some((r) => ["thread/start", "turn/start", "turn/steer"].includes(r.method)), false);
  console.log("PASS a task that waits for a person fills the draft of a new conversation in its folder");
  console.log("PASS task authoring: selection, explicit confirmation, reply-loss recovery, CAS, preservation, active lock, no model turns");
} finally {
  await app.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true });
}
