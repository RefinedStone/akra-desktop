// Real Electron IPC with a synthetic native-helper outcome and a fake Gateway.
import { openTask } from "./fixtures/taskEditor.mjs";
import { clickTool } from "./fixtures/toolMenu.mjs";
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { taskEvidenceFixture } from "../fixtures/taskEvidence.ts";
import { APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const desktop = dirname(fileURLToPath(new URL("../../package.json", import.meta.url)));
const root = await mkdtemp(join(tmpdir(), "akra-human-evidence-"));
const request = join(root, "review.json");
const reply = join(root, "reply");
const snapshot = taskEvidenceFixture();
const [task] = snapshot.tasks;
const [entry] = task.criteria;
entry.criterion.channel = "data";
const summary = { rank: 1, task_id: task.scope.task_id, direction_title: "Fixture", title: "Evidence", status: "in_progress", priority: 1 };
const editable = { task_id: summary.task_id, acceptance_revision: task.scope.acceptance_revision,
  updated_at: "2026-11-23T00:00:01Z", fields: { title: summary.title, status: summary.status, acceptance: [entry.criterion] } };
const planning = { type: "planning", status: "ready_with_task", revision: snapshot.planning_revision,
  next_task: summary, active_tasks: [summary], proposed_tasks: [], skipped_tasks: [], task_evidence: snapshot };
let heldPlanning;
let holdPlanning = false;
let releasePlanning;
const kernel = { kernel: "human-evidence-fixture", queries: { planning,
  thread_activity: { type: "thread_activity", threads: [] },
  auto_follow: { type: "auto_follow", max_turns: 0, paused: false },
  parallel: { type: "parallel", enabled: false },
}, onRequest(method, params) {
  if (method !== "akra/kernel/query") return undefined;
  if (params.query?.type === "list_tasks") {
    return { result: { type: "list_tasks", available: true, planning_revision: snapshot.planning_revision, tasks: [editable] } };
  }
  if (params.query?.type === "task_result") {
    assert.equal(params.query.task_id, editable.task_id);
    return { result: { type: "task_result", task_id: editable.task_id, status: "available", planning_revision: snapshot.planning_revision,
      task: editable, runtime_available: true, lineage_available: true, pr_lineage_complete: true, work_order: null,
      sessions: [], dispatch_blocks: [], deliveries: [], pull_requests: [], evidence: snapshot } };
  }
  if (params.query?.type !== "planning" || !holdPlanning) return undefined;
  holdPlanning = false;
  heldPlanning = structuredClone(planning);
  return { result: heldPlanning, replyAfter: new Promise((resolve) => { releasePlanning = resolve; }) };
} };
let reads = 0;
let resultReads = 0;
let gateway;
let app;
try {
  const recordings = await Promise.all([APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING].map(async (path, index) => {
    const file = join(root, `${index}.jsonl`);
    const lines = (await readFile(path, "utf8")).trim().split(/\r?\n/).map((line) => {
      const row = JSON.parse(line);
      row.text = row.text.replaceAll("/work/example-app", JSON.stringify(root).slice(1, -1));
      // row.text is JSON, so replace literal paths before serializing the outer recording.
      return JSON.stringify(row);
    });
    await writeFile(file, lines.join("\n"));
    return file;
  }));
  await writeFile(join(root, "desktop-evidence-review"), `
    const fs = require("node:fs");
    const request = { cwd: process.cwd(), decision: process.argv[2], target: JSON.parse(fs.readFileSync(0, "utf8")) };
    fs.writeFileSync("request.tmp", JSON.stringify(request));
    fs.renameSync("request.tmp", "review.json");
    const deadline = Date.now() + 10000;
    const timer = setInterval(() => {
      if (fs.existsSync("reply")) {
        clearInterval(timer);
        process.exit(fs.readFileSync("reply", "utf8") === "recorded" ? 0 : 1);
      } else if (Date.now() >= deadline) {
        process.exit(1);
      }
    }, 25);
  `);
  const endpoint = uniqueTestEndpoint();
  gateway = await startFakeGateway(endpoint, recordings, { kernel, onRequest(method, params) {
    if (method === "akra/kernel/query" && params.query?.type === "planning") reads++;
    if (method === "akra/kernel/query" && params.query?.type === "task_result") resultReads++;
  } });
  const { ELECTRON_RUN_AS_NODE: _unset, ...baseEnv } = process.env;
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"),
    args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], timeout: 15000,
    env: { ...baseEnv, AKRA_GATEWAY_BIN: process.execPath, AKRA_GATEWAY_ENDPOINT: endpoint,
      AKRA_HOME: join(root, "home"), AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile") }, cwd: root });
  const page = await app.firstWindow();
  page.setDefaultTimeout(8000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await clickTool(page, "kernel-toggle");
  const evidence = page.getByTestId("kernel-panel").locator('[data-testid="task-evidence"][data-task-id="task-1"]');
  await page.locator('[data-testid="kernel-panel"] [data-task-id="task-1"]').getByTestId("task-criteria-toggle").click();
  await evidence.getByTestId("task-evidence-criterion").locator("summary").first().click();
  const writes = () => gateway.receivedMethods.filter((method) => ["akra/kernel/command", "akra/kernel/command_confirmed"].includes(method));
  const writesBefore = writes();
  const status = evidence.getByTestId("task-evidence-status");
  const expectedTarget = { task_id: task.scope.task_id, criterion_id: entry.criterion.id, scope_id: task.scope.scope_id,
    revision: task.scope.acceptance_revision, event_id: entry.evidence.event_id, sha256: entry.evidence.evidence.artifact.sha256, kind: "worker" };
  async function choose(surface, decision, { outcome, beforeReply }) {
    await rm(request, { force: true });
    await rm(reply, { force: true });
    const button = surface.getByRole("button", { name: decision === "pass" ? "증거 보고 통과로 확인" : "증거 보고 실패로 확인" });
    await button.click();
    const deadline = Date.now() + 5000;
    let seen;
    while (Date.now() < deadline && !seen) {
      try { seen = JSON.parse(await readFile(request, "utf8")); }
      catch (error) {
        if (error.code !== "ENOENT") throw error;
        await new Promise((resolve) => setTimeout(resolve, 20));
      }
    }
    assert.deepEqual(seen, { cwd: root, decision, target: expectedTarget });
    await beforeReply?.();
    const before = reads;
    if (outcome === "recorded") {
      entry.state = decision === "pass" ? "human_passed" : "human_failed";
      snapshot.evidence_revision++;
    }
    await writeFile(reply, outcome);
    return { before, button };
  }

  const cancelled = await choose(evidence, "fail", { outcome: "cancelled" });
  await evidence.getByRole("status").filter({ hasText: "증거를 열 수 없습니다" }).waitFor();
  assert.equal(await status.getAttribute("data-state"), "pass");
  assert.equal(reads, cancelled.before, "cancellation must not trigger a read");
  console.log("PASS cancelled synthetic confirmation did not record or requery");

  const stale = [];
  for (const decision of ["pass", "fail"]) {
    const { before, button } = await choose(evidence, decision, { outcome: "recorded", beforeReply: decision === "fail" ? async () => {
      holdPlanning = true;
      gateway.sendKernelEvent({ type: "resync" });
      await evidence.locator('[data-testid="task-evidence-status"][data-current="false"]').waitFor();
      assert.equal(heldPlanning.task_evidence.tasks[0].criteria[0].state, entry.state);
    } : undefined });
    const expected = entry.state;
    try {
      await evidence.locator(`[data-testid="task-evidence-status"][data-state="${expected}"]`).waitFor({ timeout: 4000 });
      assert.ok(reads > before, "rendered verdict must come from the Gateway");
      console.log(`PASS ${expected} rendered after an automatic read of the exact task/revision`);
    } catch (error) {
      if (error.name !== "TimeoutError") throw error;
      await button.waitFor();
      stale.push({ expected, rendered: await status.getAttribute("data-state"), reads: reads - before });
    }
  }
  releasePlanning();
  assert.deepEqual(stale, [], "recorded verdicts must appear without manual refresh");
  // A later Gateway event gives the renderer an ordering fence after the held response.
  const sync = page.getByTestId("kernel-auto-follow").filter({ hasText: "자동 후속 최대 3턴" }).waitFor();
  await Promise.resolve();
  gateway.sendKernelEvent({ type: "auto_follow", max_turns: 3, paused: false });
  await sync;
  assert.equal(await status.getAttribute("data-state"), "human_failed");
  assert.equal(await status.getAttribute("data-current"), "true");
  assert.deepEqual(writes(), writesBefore);
  console.log("PASS delayed planning response did not overwrite the new verdict; renderer sent no command");

  await page.getByTestId("kernel-edit-tasks").click();
  await openTask(page, editable.task_id);
  await page.getByTestId("task-editor-tab-result").click();
  const result = page.getByTestId("task-result");
  const resultEvidence = result.getByTestId("task-evidence-criteria");
  await resultEvidence.getByTestId("task-evidence-criterion").locator("summary").first().click();
  const resultReadsBefore = resultReads;
  await choose(resultEvidence, "pass", { outcome: "recorded" });
  await resultEvidence.locator('[data-testid="task-evidence-status"][data-state="human_passed"][data-current="true"]').waitFor();
  assert.ok(resultReads > resultReadsBefore);
  assert.deepEqual(writes(), writesBefore);
  assert.equal(gateway.receivedMethods.some((method) => ["turn/start", "turn/steer", "akra/kernel/command_confirmed"].includes(method)), false);
  console.log("PASS open task result reread the exact task after the recorded verdict");
} finally {
  await app?.close();
  await gateway?.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
