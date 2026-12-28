// 화면 시험 (plan 18 K3-6): 빌드한 앱을 가짜 Gateway 와 가짜 저장소 커널에 붙여 커널 패널을 확인한다. 실제 codex 와
// 턴은 쓰지 않는다. 패널을 열면 저장소 커널의 상세를 읽고, 닫으면 결정 알림용 구독만 유지한다.
// 창은 숨긴 채로 돌리고 패널의 글을 출력한다 (숨긴 창 텍스트 캡처).
import { clickTool } from "./fixtures/toolMenu.mjs";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { closeApp } from "./fixtures/closeApp.mjs";
import { writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);

const { taskEvidenceFixture } = await import("../fixtures/taskEvidence.ts");
const { taskVerificationFixture } = await import("../fixtures/taskVerification.ts");

function evidenceSnapshot() {
  const snapshot = taskEvidenceFixture();
  const first = snapshot.tasks[0];
  first.criteria.push({
    criterion: { id: "visual-review", scenario: "A person reviews the visible result.", channel: "screen", essential: false },
    state: "waived",
    waiver: {
      event_id: "criterion-waiver:fixture", evidence_revision: 4,
      waiver: {
        scope: { ...first.scope }, criterion_id: "visual-review", reason_digest: "1".repeat(64),
        by: "human", recorded_at: "2026-11-23T00:00:02Z",
      },
    },
  });
  snapshot.tasks.push({
    scope: { task_id: "task-2", scope_id: "2".repeat(64), acceptance_revision: 0, criteria_sha256: "0".repeat(64) },
    criteria: [],
  });
  return snapshot;
}

// Native planning notifications omit the query-only evidence enrichment.
function planningNotification(planning) {
  const { task_evidence: _evidence, ...notification } = planning;
  return notification;
}

function evidenceRecorded(receipt, sequence) {
  return {
    type: "recorded", sequence, recorded_at: "2026-11-23T00:00:03Z",
    event: { kind: "criterion_evidence_recorded", ...structuredClone(receipt) },
  };
}

const THREAD_ID = "01a1abfb-8f0a-7581-a8e4-c2953347f470";
const task = (rank, id, title, status) => ({ rank, task_id: id, direction_title: "Desktop", title, status, priority: 10 });
let releaseParallelReply = null;
let parallelCommandReceived = null;
let rejectNextParallel = false;
let nextHostAttempt = null;
const waitForParallelCommand = () => new Promise((resolve, reject) => {
  const timeout = setTimeout(() => reject(new Error("the parallel command did not reach the fake kernel")), 10_000);
  parallelCommandReceived = () => { clearTimeout(timeout); parallelCommandReceived = null; resolve(); };
});
const kernel = {
  kernel: "sample-repo-0123abcd",
  queries: {
    thread_activity: { type: "thread_activity", threads: [] },
    auto_follow: { type: "auto_follow", max_turns: 3, paused: false },
    planning: {
      type: "planning",
      status: "ready_with_task",
      queue_summary: "2 tasks",
      task_evidence: evidenceSnapshot(),
      next_task: task(1, "task-1", "Show kernel events", "in_progress"),
      active_tasks: [task(1, "task-1", "Show kernel events", "in_progress"), task(2, "task-2", "Write the e2e", "ready")],
      proposed_tasks: [],
      skipped_tasks: [{ task_id: "task-3", title: "Claude backend", status: "blocked", reason: "waits for R7" }],
    },
    list_tasks: { type: "list_tasks", available: true, planning_revision: 1, tasks: ["task-1", "task-2"].map((task_id, index) => ({
      task_id, acceptance_revision: 1, updated_at: "2026-12-03T00:00:00Z",
      fields: { title: ["Show kernel events", "Write the e2e"][index], description: "", status: "ready", direction_id: "direction-1", acceptance: [] },
    })) },
    parallel: {
      type: "parallel",
      enabled: true,
      supervisor: {
        state: "supervise",
        pool: { configured: 2, idle: 1, leased: 1, running: 1, awaiting_cleanup: 0, blocked: 0, missing: 0, unavailable: 0, exhausted: false },
        agents: [
          {
            agent_id: "agent-1",
            task_title: "Write the e2e",
            slot_id: "slot-1",
            branch: "akra/task-2",
            state: "running",
            duration: "2m",
            summary: "editing tests",
          },
          {
            agent_id: "agent-2",
            thread_id: THREAD_ID,
            task_title: "Show kernel events",
            slot_id: "slot-2",
            branch: "akra/task-1",
            state: "failed",
            duration: "5m",
            summary: "tests failed",
          },
        ],
        merge_head: "head: task-2",
        merge_queue: [{ task_title: "Write the e2e", state: "pr_pending", branch: "akra/task-2", commit: "abc1234" }],
      },
    },
  },
  onRequest(method, params) {
    const type = params.command?.type;
    if (method === "akra/kernel/command" && type === "refresh_planning") {
      return { result: { processed: true }, events: [planningNotification(kernel.queries.planning)] };
    }
    if (method === "akra/kernel/command" && type === "request_task_verification") {
      if (!nextHostAttempt) throw new Error("host attempt was not prepared");
      kernel.queries.planning.task_evidence.tasks[0].criteria[0].host_verification = {
        phase: "running", state: "running", attempt: nextHostAttempt,
      };
      return { result: { processed: true, result: { type: "task_verification_requested", attempt_id: nextHostAttempt.attempt_id, changed: true } } };
    }
    if (method !== "akra/kernel/command" || !["enable_parallel", "disable_parallel"].includes(type)) return undefined;
    if (rejectNextParallel) {
      rejectNextParallel = false;
      return { result: { processed: false, rejection: { reason: "kernel_unreachable", message: "synthetic control failure", next: [] } } };
    }
    return {
      result: { processed: true },
      replyAfter: new Promise((resolve) => {
        releaseParallelReply = (enabled, status) => {
          kernel.queries.parallel = { type: "parallel", enabled, status };
          releaseParallelReply = null;
          resolve();
        };
        parallelCommandReceived?.();
      }),
    };
  },
  eventsAfterAttach: [
    {
      type: "thread_activity",
      threads: [
        {
          thread_id: THREAD_ID,
          running: true,
          active_turn_id: "turn-1",
          auto_follow_active: false,
          approval: { approval_id: "approval-1", server_request_id: "0", summary: "run tests", details: [] },
        },
      ],
    },
  ],
};

const endpoint = fake.uniqueTestEndpoint();
const requests = [];
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  kernel, onRequest: (method, params) => requests.push({ method, params: structuredClone(params) }),
});
const userData = mkdtempSync(join(tmpdir(), "akra-kernel-panel-"));
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

const failures = [];
const check = (name, ok) => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}`);
  if (!ok) failures.push(name);
};

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });

  await clickTool(page, "kernel-toggle");
  await page.getByTestId("kernel-panel").waitFor({ timeout: 10_000 });
  check("without an open thread the panel does not attach", !gateway.receivedMethods.includes("akra/kernel/attach"));

  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("kernel-identity").waitFor({ timeout: 15_000 });
  check("the panel shows the repository kernel", (await page.getByTestId("kernel-identity").getAttribute("data-kernel")) === kernel.kernel);
  await page.getByTestId("kernel-task").first().waitFor({ timeout: 10_000 });
  check("the planning queue renders", (await page.getByTestId("kernel-task").count()) === 2);
  check("parallel mode and agents render", (await page.getByTestId("kernel-parallel-mode").textContent())?.includes("켜짐") === true);
  // 멈춘 작업자는 "확인할 것" 에, 도는 작업자는 "하는 중" 에 있다 (plan 61).
  const look = (source) => page.locator(`[data-testid="akra-look"][data-source="${source}"]`);
  check("the running agent and the merge queue render", (await page.getByTestId("kernel-agent").count()) === 1 && (await page.getByTestId("kernel-merge-item").count()) === 1);
  check("the merge queue names its step in words", (await page.getByTestId("kernel-merge-item").textContent())?.includes("PR 대기") === true);
  check("the panel asks the kernel to read the planning queue", gateway.receivedMethods.includes("akra/kernel/command"));

  await look("thread").waitFor({ timeout: 10_000 });
  const threadRow = (await look("thread").textContent()) ?? "";
  check("the thread that waits for an answer comes first and opens by its title and its button",
    (await page.getByTestId("akra-look").first().getAttribute("data-source")) === "thread" && (await look("thread").getByRole("button").count()) === 2);
  check("the same thread is not listed again as running", (await page.getByTestId("kernel-thread").count()) === 0);
  await page.getByTestId("akra-unknown").filter({ hasText: "확인할 것을 읽지 못했습니다" }).waitFor();
  check("a failed attention read is not shown as nothing to check", (await page.getByTestId("akra-calm").count()) === 0);
  check("a thread_activity event shows the running thread with its approval", threadRow.includes("승인 대기: run tests"));

  const taskRow = page.locator('[data-testid="kernel-task"][data-task-id="task-1"]');
  const evidenceToggle = taskRow.getByTestId("task-criteria-toggle");
  const evidenceCard = page.locator('[data-testid="task-evidence"][data-task-id="task-1"]');
  const evidenceStatus = evidenceCard.getByTestId("task-evidence-status").first();
  const criterion = evidenceCard.getByTestId("task-evidence-criterion").first();
  const openCriterion = async () => {
    const summary = criterion.locator("summary").first();
    if (!(await summary.evaluate((element) => element.parentElement.open))) await summary.click();
  };
  await evidenceToggle.focus();
  await evidenceToggle.press("Enter");
  await evidenceStatus.filter({ hasText: /^작업자 보고: 통과$/ }).waitFor();
  await openCriterion();
  check("the evidence card opens by keyboard and shows the agreed criterion",
    (await evidenceCard.innerText()).includes("The expected output exists."));
  check("worker reports and human waivers have distinct labels",
    (await evidenceCard.innerText()).includes("fixture-worker")
    && (await evidenceCard.innerText()).includes("사람이 면제"));
  check("ids and hashes stay folded until the record is opened", !(await evidenceCard.innerText()).includes("f".repeat(64)));
  check("the task line counts confirmed and waived criteria, not worker reports", (await evidenceToggle.innerText()) === "기준 1/2");
  check("a task without criteria has nothing to open",
    (await page.locator('[data-testid="kernel-task"][data-task-id="task-2"]').getByTestId("task-criteria-toggle").count()) === 0);
  if (process.env.AKRA_EVIDENCE_SCREENSHOT) {
    // Hidden Windows windows use Electron capturePage, as in the other screen fixtures.
    await evidenceCard.evaluate((element) => element.scrollIntoView({ block: "start" }));
    const capture = () => app.evaluate(async ({ BrowserWindow }) =>
      (await BrowserWindow.getAllWindows()[0].webContents.capturePage(undefined, { stayHidden: true })).toPNG().toString("base64"));
    await capture();
    await writeFile(process.env.AKRA_EVIDENCE_SCREENSHOT, Buffer.from(await capture(), "base64"));
  }

  const oldReceipt = structuredClone(kernel.queries.planning.task_evidence.tasks[0].criteria[0].evidence);
  const staleSnapshot = evidenceSnapshot();
  staleSnapshot.tasks[0].criteria[0].state = "stale";
  staleSnapshot.tasks[0].source.tree.tree_sha = "9".repeat(40);
  kernel.queries.planning = { ...kernel.queries.planning, task_evidence: staleSnapshot };
  gateway.sendKernelEvent(planningNotification(kernel.queries.planning));
  await evidenceStatus.filter({ hasText: "이전 기준의 보고" }).waitFor();
  check("a changed source removes the current worker pass badge",
    !(await evidenceStatus.innerText()).includes("작업자 보고: 통과"));

  kernel.queries.planning = {
    ...kernel.queries.planning,
    task_evidence: { unavailable: "unavailable", tasks: [], truncated: false },
  };
  gateway.sendKernelEvent(planningNotification(kernel.queries.planning));
  await evidenceCard.getByText("현재 상태를 확인할 수 없습니다.", { exact: false }).waitFor();
  check("unavailable evidence cannot retain the previous pass state",
    (await evidenceCard.getByTestId("task-evidence-status").count()) === 0);

  const refreshedSnapshot = evidenceSnapshot();
  refreshedSnapshot.evidence_revision = 5;
  const refreshedCriterion = refreshedSnapshot.tasks[0].criteria[0];
  refreshedCriterion.state = "fail";
  refreshedCriterion.evidence.evidence_revision = 5;
  refreshedCriterion.evidence.evidence.status = "fail";
  refreshedCriterion.evidence.evidence.by = "query-worker";
  kernel.queries.planning = { ...kernel.queries.planning, task_evidence: refreshedSnapshot };
  const planningReads = () => requests.filter(({ method, params }) =>
    method === "akra/kernel/query" && params.query?.type === "planning").length;
  const planningRefreshes = () => requests.filter(({ method, params }) =>
    method === "akra/kernel/command" && params.command?.type === "refresh_planning").length;
  const readsBeforeEvidence = planningReads();
  const commandsBeforeEvidence = planningRefreshes();
  gateway.sendKernelEvent(evidenceRecorded(oldReceipt, 50));
  await evidenceStatus.filter({ hasText: /^작업자 보고: 실패$/ }).waitFor();
  check("a failed criterion is named on the task line", (await evidenceToggle.innerText()).includes("1개 실패"));
  await openCriterion();
  check("recorded evidence triggers a query instead of projecting its older pass receipt",
    planningReads() > readsBeforeEvidence && (await evidenceCard.innerText()).includes("query-worker"));
  check("the passive evidence update does not send a planning mutation",
    planningRefreshes() === commandsBeforeEvidence);
  check("the evidence view sends no recording, waiver, or model commands",
    !requests.some(({ method, params }) =>
      method === "turn/start" || method === "turn/steer" ||
      (method === "akra/kernel/command"
        && ["prepare_evidence", "record_evidence", "waive_criterion"].includes(params.command?.type))));



  // #2718: request admission is separate from the observed host result.
  const hostFinished = taskVerificationFixture();
  const hostEntry = hostFinished.tasks[0].criteria[0];
  hostEntry.state = "fail";
  hostEntry.evidence.evidence.status = "fail";
  const beforeHost = structuredClone(hostFinished);
  beforeHost.tasks[0].criteria[0].host_verification = { phase: "pending", state: "pending" };
  kernel.queries.planning = { ...kernel.queries.planning, task_evidence: beforeHost };
  gateway.sendKernelEvent(planningNotification(kernel.queries.planning));
  const hostStatus = evidenceCard.getByTestId("task-host-status").first();
  const hostButton = evidenceCard.getByTestId("task-host-request").first();
  await hostStatus.filter({ hasText: /^Akra 의 확인 대기$/ }).waitFor();
  check("worker failure does not invent a host failure", (await evidenceStatus.innerText()).includes("작업자 보고: 실패"));
  nextHostAttempt = structuredClone(hostEntry.host_verification.attempt);
  await hostButton.click();
  await hostStatus.filter({ hasText: /^Akra 가 확인하는 중$/ }).waitFor();
  check("accepted verification is not shown as passed", await hostButton.isDisabled()
    && (await evidenceCard.getByTestId("task-host-request-status").innerText()).includes("접수")
    && await hostStatus.getAttribute("data-state") === "running");
  const requestedHost = requests.filter(({ method, params }) => method === "akra/kernel/command"
    && params.command?.type === "request_task_verification");
  check("the click sends exact scope and a stable logical request ID", requestedHost.length === 1
    && requestedHost[0].params.command.scope_id === hostFinished.tasks[0].scope.scope_id
    && requestedHost[0].params.command.expected_acceptance_revision === hostFinished.tasks[0].scope.acceptance_revision
    && requestedHost[0].params.command.request_id === requestedHost[0].params.idempotency_key);
  const readsBeforeHost = planningReads();
  kernel.queries.planning = { ...kernel.queries.planning, task_evidence: hostFinished };
  gateway.sendKernelEvent({ type: "recorded", sequence: 60, recorded_at: "2026-11-23T00:00:04Z",
    event: { kind: "task_verification_finished", ...structuredClone(hostEntry.host_verification.receipt) } });
  await hostStatus.filter({ hasText: /^Akra 가 확인$/ }).waitFor();
  check("finished host events reread the current snapshot", planningReads() > readsBeforeHost
    && (await evidenceStatus.innerText()).includes("작업자 보고: 실패"));
  await criterion.getByTestId("task-evidence-record").locator("summary").click();
  check("host metadata names the fixed check and preserves empty output", (await evidenceCard.innerText()).includes("종료 코드 0")
    && (await evidenceCard.innerText()).includes("0 바이트")
    && (await evidenceCard.innerText()).includes("빌드와 시험의 통과는 따로 확인해야 합니다"));
  for (const [state, result, label] of [
    ["not_run", { kind: "not_run", reason: "lease_changed" }, "Akra 가 확인하지 못함"],
    ["not_run", { kind: "interrupted" }, "Akra 의 확인 중단"],
  ]) {
    const snapshot = structuredClone(hostFinished);
    const host = snapshot.tasks[0].criteria[0].host_verification;
    host.state = state;
    host.receipt.verification.result = result;
    delete host.receipt.verification.manifest;
    delete host.receipt.verification.artifact;
    kernel.queries.planning = { ...kernel.queries.planning, task_evidence: snapshot };
    gateway.sendKernelEvent(planningNotification(kernel.queries.planning));
    await hostStatus.filter({ hasText: label }).waitFor();
    check(label + " is not a pass", await criterion.getAttribute("data-tone") !== "confirmed");
  }
  const failedHost = structuredClone(hostFinished);
  failedHost.tasks[0].criteria[0].host_verification.state = "failed";
  failedHost.tasks[0].criteria[0].host_verification.receipt.verification.result.observation.outcome.exit_code = 1;
  kernel.queries.planning = { ...kernel.queries.planning, task_evidence: failedHost };
  gateway.sendKernelEvent(planningNotification(kernel.queries.planning));
  await hostStatus.filter({ hasText: /^Akra 의 확인 실패$/ }).waitFor();
  const staleHost = structuredClone(hostFinished);
  staleHost.tasks[0].scope.scope_id = "9".repeat(64);
  staleHost.tasks[0].criteria[0].state = "stale";
  staleHost.tasks[0].criteria[0].host_verification.state = "stale";
  kernel.queries.planning = { ...kernel.queries.planning, task_evidence: staleHost };
  gateway.sendKernelEvent(planningNotification(kernel.queries.planning));
  await hostStatus.filter({ hasText: "이전 기준의 Akra 확인" }).waitFor();
  check("a changed scope never retains a current host pass", await hostStatus.getAttribute("data-current") === "false");
  const unavailableHost = structuredClone(hostFinished);
  unavailableHost.tasks[0].criteria[0].host_verification.state = "unavailable";
  unavailableHost.tasks[0].criteria[0].host_verification.unavailable = "artifact_missing";
  delete unavailableHost.tasks[0].criteria[0].host_verification.receipt.verification.artifact;
  kernel.queries.planning = { ...kernel.queries.planning, task_evidence: unavailableHost };
  gateway.sendKernelEvent(planningNotification(kernel.queries.planning));
  await hostStatus.filter({ hasText: "Akra 의 확인 결과를 읽을 수 없음" }).waitFor();
  check("unavailable artifacts do not present a current pass", await hostStatus.getAttribute("data-current") === "false");
  check("the panel says why the result cannot be read", (await page.getByTestId("task-host-unavailable").innerText()) === "증거 파일을 찾지 못했습니다.");

  // 작업자 (#2378): 실패한 작업자는 확인할 것이고, 거기에서 실패 카드와 로그로 간다. 도는 작업자는 자리와 브랜치를 안다.
  const failedWorker = look("worker"), runningWorker = page.getByTestId("kernel-agent");
  check("the failed worker says why it stopped", (await failedWorker.innerText()).includes("작업자가 멈춤 · tests failed"));
  check("the running worker says what it does and names its worktree", (await runningWorker.innerText()).includes("editing tests")
    && (await runningWorker.getAttribute("title")) === "slot-1 · akra/task-2");
  check("a worker without a thread has no link", (await runningWorker.getByRole("button").count()) === 0);
  // 작업의 제목은 그 작업의 내용과 결과를 연다.
  await page.locator('[data-testid="kernel-task"][data-task-id="task-2"]').getByRole("button").first().click();
  await page.getByTestId("task-editor").waitFor();
  await page.locator('[data-testid="task-editor-row"][data-task-id="task-2"][aria-current="true"]').waitFor();
  check("the task title opens that task in the editor", (await page.locator("#task-editor-task-title").inputValue()) === "Write the e2e");
  await page.keyboard.press("Escape");
  await page.getByTestId("task-editor").waitFor({ state: "detached" });
  await failedWorker.getByRole("button", { name: "대화 열기" }).click();
  const failedCard = page.locator('[data-testid="item-command"][data-status="failed"]');
  await failedCard.waitFor({ timeout: 10_000 });
  check("the failed card starts folded", (await failedCard.locator(".step-output").count()) === 0);
  await failedCard.locator(".step-line").click();
  check("the open failed card shows the stored log", ((await failedCard.locator(".step-output").first().innerText()) ?? "").startsWith("$ "));
  console.log("--- failed tool card text ---");
  console.log(await failedCard.innerText());

  const parallelControl = page.getByTestId("kernel-parallel-control");
  check("opening the panel never enables the pool", !requests.some(({ method, params }) =>
    method === "akra/kernel/command" && ["enable_parallel", "disable_parallel"].includes(params.command?.type)));
  const stopReceived = waitForParallelCommand();
  await parallelControl.click();
  await stopReceived;
  await parallelControl.filter({ hasText: "중단 요청 중" }).waitFor();
  check("pending stop retains the last confirmed state", (await page.getByTestId("kernel-parallel-mode").innerText()).includes("켜짐")
    && (await page.getByTestId("kernel-parallel-mode").innerText()).includes("마지막 확인"));
  await page.waitForFunction(() => document.querySelector('[data-testid="kernel-parallel-control"]')?.disabled === true);
  if (!releaseParallelReply) throw new Error("the explicit stop command did not reach the fake kernel");
  releaseParallelReply(false, "parallel mode disabled");
  await parallelControl.filter({ hasText: /^시작$/ }).waitFor();
  check("stop is confirmed by the kernel query", (await page.getByTestId("kernel-parallel-mode").innerText()).includes("꺼짐"));

  rejectNextParallel = true;
  await parallelControl.click();
  await page.getByTestId("kernel-parallel-error").filter({ hasText: "synthetic control failure" }).waitFor();
  check("failed start shows uncertainty without enabling the pool", await parallelControl.isDisabled()
    && (await page.getByTestId("kernel-parallel-mode").innerText()).includes("꺼짐 (마지막 확인)"));
  await page.getByTestId("kernel-panel").getByRole("button", { name: "새로 고침" }).click();
  await page.waitForFunction(() => document.querySelector('[data-testid="kernel-parallel-control"]')?.disabled === false);
  const startReceived = waitForParallelCommand();
  await parallelControl.click();
  await startReceived;
  await parallelControl.filter({ hasText: "시작 요청 중" }).waitFor();
  if (!releaseParallelReply) throw new Error("the explicit start command did not reach the fake kernel");
  releaseParallelReply(false, "parallel readiness blocked: public repository requires parent opt-in");
  await parallelControl.filter({ hasText: /^시작$/ }).waitFor();
  await page.getByTestId("kernel-parallel-reason").filter({ hasText: "병렬 실행이 막혔습니다." }).waitFor();
  await page.getByText("커널이 알린 이유", { exact: true }).click();
  await page.getByText("public repository requires parent opt-in").waitFor();
  check("accepted start does not hide a readiness failure", (await page.getByTestId("kernel-parallel-mode").innerText()).includes("꺼짐"));
  kernel.queries.parallel = { type: "parallel", enabled: true, status: "parallel ready" };
  gateway.sendKernelEvent(kernel.queries.parallel);
  await parallelControl.filter({ hasText: /^중단$/ }).waitFor();
  check("the applied parallel state follows kernel events", (await page.getByTestId("kernel-parallel-mode").innerText()).includes("켜짐"));
  const blocked = (notice) => ({ type: "parallel", enabled: false, supervisor: { state: "prepare", agents: [], merge_head: "", merge_queue: [], notice,
    pool: { configured: 3, idle: 0, leased: 0, running: 0, awaiting_cleanup: 0, blocked: 0, missing: 0, unavailable: 0, exhausted: false } } });
  gateway.sendKernelEvent(blocked("akra branch: blocked / cause: git remote get-url --push origin failed: error: No such remote 'origin' / next action: repair the frozen GitHub delivery target"));
  await page.getByTestId("kernel-parallel-reason").filter({ hasText: "이 저장소에는 원격이 없습니다" }).waitFor();
  check("a blocked parallel run says the reason and keeps the start button", (await parallelControl.innerText()) === "시작");
  gateway.sendKernelEvent(blocked("git repo: blocked / cause: parallel mode only runs inside a git repository / next action: open a git-backed workspace before enabling parallel mode"));
  await page.getByTestId("kernel-parallel-outside").waitFor();
  check("a folder without Git does not offer a parallel run", (await parallelControl.count()) === 0);
  gateway.sendKernelEvent({ ...blocked("git repo: blocked / cause: parallel mode only runs inside a git repository / next action: open a git-backed workspace before enabling parallel mode"), enabled: true });
  await parallelControl.filter({ hasText: /^중단$/ }).waitFor();
  check("a parallel run that is on can be stopped in a folder without Git", await parallelControl.isEnabled());
  // 작업자가 맡은 작업의 id 를 알면 그 작업은 한 줄이다. 확인 항목이 오면 작업의 줄은 "확인할 것" 으로 옮겨 간다.
  const agent = { agent_id: "agent-1", task_id: "task-2", task_title: "Write the e2e", slot_id: "slot-1", branch: "akra/task-2", state: "running", duration: "2m", summary: "editing tests" };
  const running = (agents) => gateway.sendKernelEvent({ type: "parallel", enabled: true, supervisor: { state: "supervise", agents, merge_head: "", merge_queue: [],
    pool: { configured: 2, idle: 1, leased: 1, running: 1, awaiting_cleanup: 0, blocked: 0, missing: 0, unavailable: 0, exhausted: false } } });
  running([agent]);
  await page.locator('[data-testid="kernel-agent"][data-task-id="task-2"]').waitFor();
  check("a task that a worker does is not listed again", (await page.locator('[data-testid="kernel-task"][data-task-id="task-2"]').count()) === 0);
  // 승인을 기다리는 작업자의 작업은 승인 줄에 있다. 펼친 기준과 쓰던 면제 사유는 줄이 바뀌어도 남는다.
  const reason = page.getByTestId("kernel-panel").getByTestId("task-waiver-reason"), openReason = async () => {
    await openCriterion();
    const form = page.getByTestId("kernel-panel").getByTestId("task-criterion-waiver").first();
    if (!(await reason.isVisible())) await form.locator("summary").first().click();
  };
  await openReason();
  await reason.fill("쓰던 면제 사유");
  running([agent, { ...agent, agent_id: "agent-2", slot_id: "slot-2", task_id: "task-1", task_title: "Show kernel events", thread_id: THREAD_ID }]);
  const activity = { thread_id: THREAD_ID, running: true, active_turn_id: "turn-1", auto_follow_active: false };
  gateway.sendKernelEvent({ type: "thread_activity", threads: [{ ...activity, approval: { approval_id: "approval-2", server_request_id: "1", summary: "run tests", details: [] } }] });
  await look("thread").getByTestId("task-evidence").waitFor();
  check("the approval row keeps the criteria of the worker's task", (await taskRow.count()) === 0 && (await evidenceCard.count()) === 1);
  gateway.sendKernelEvent({ type: "thread_activity", threads: [activity] });
  await page.locator('[data-testid="kernel-agent"][data-task-id="task-1"]').getByTestId("task-evidence").waitFor();
  check("an answered approval returns the task to its worker", (await look("thread").count()) === 0);
  await openReason();
  check("a waiver reason survives when the task moves between rows", (await reason.inputValue()) === "쓰던 면제 사유");
  kernel.queries.attention = { type: "attention", items: [{ id: "task:task-1:1", revision: "1", cause: "criteria_not_met", subject: { kind: "task", id: "task-1" }, summary: "Delivery is waiting for unmet criteria.", next: [] }] };
  await page.getByTestId("kernel-panel").getByRole("button", { name: "새로 고침" }).click();
  await look("task").waitFor();
  check("the refresh button reads what to check, and the task moves there with its criteria open",
    (await taskRow.count()) === 0 && (await evidenceCard.count()) === 1 && (await look("task").getByTestId("task-evidence").count()) === 1 && (await page.getByTestId("akra-unknown").count()) === 0);
  check("the row names the task, not the kernel's fixed summary", (await look("task").innerText()).startsWith("Show kernel events"));
  await look("task").getByRole("button", { name: "작업 열기" }).click();
  await page.locator('[data-testid="task-editor-row"][data-task-id="task-1"][aria-current="true"]').waitFor();
  await page.keyboard.press("Escape");
  await page.getByTestId("task-editor").waitFor({ state: "detached" });
  check("parallel commands never send model requests from the renderer", !requests.some(({ method }) =>
    method === "turn/start" || method === "turn/steer"));

  console.log("--- kernel panel text ---");
  console.log(await page.getByTestId("kernel-panel").innerText());
  console.log("-------------------------");

  const beforeClose = requests.length;
  await clickTool(page, "kernel-toggle");
  await page.getByTestId("kernel-panel").waitFor({ state: "detached", timeout: 10_000 });
  check("closing the kernel panel removes its view", (await page.getByTestId("kernel-panel").count()) === 0);

  // 실제 구독으로 resync를 받은 뒤 같은 연결의 응답까지 기다려, 단순 지연 없이 후속 요청을 확인한다.
  await page.evaluate(() => {
    globalThis.kernelPanelClosedResync = new Promise((resolve, reject) => {
      const id = "kernel-panel-closed-resync";
      const timer = setTimeout(() => {
        unsubscribe();
        reject(new Error("the closed kernel subscription did not complete its resync barrier"));
      }, 5_000);
      const unsubscribe = window.akra.onMessage((text) => {
        const message = JSON.parse(text);
        if (message.method === "akra/kernel/event" && message.params?.event?.type === "resync") {
          window.akra.send(JSON.stringify({ jsonrpc: "2.0", id, method: "akra/gateway/info" }));
        } else if (message.id === id) {
          clearTimeout(timer);
          unsubscribe();
          if (message.error) reject(new Error("the closed kernel resync barrier failed"));
          else resolve(true);
        }
      });
    });
  });
  gateway.sendKernelEvent(evidenceRecorded(oldReceipt, 51));
  gateway.sendKernelEvent({ type: "resync" });
  check("the closed panel retains its live metadata-only kernel subscription", await page.evaluate(() => globalThis.kernelPanelClosedResync));
  await page.evaluate(() => { delete globalThis.kernelPanelClosedResync; });

  const closedRequests = requests.slice(beforeClose);
  check("closing the panel keeps the existing kernel attachment", !closedRequests.some(({ method }) => method === "akra/kernel/detach" || method === "akra/kernel/attach"));
  check("the closed panel stops overview and planning reads after evidence and resync", !closedRequests.some(({ method, params }) =>
    (method === "akra/kernel/query" && ["thread_activity", "auto_follow", "planning", "parallel"].includes(params.query?.type)) ||
    (method === "akra/kernel/command" && params.command?.type === "refresh_planning")));
  check("the closed panel does not read issue content after resync", !closedRequests.some(({ method, params }) =>
    method === "akra/kernel/query" && ["issues", "issue", "issue_automation", "issue_automation_policy"].includes(params.query?.type)));
} catch (error) {
  check(`flow finished without error (${String(error).split("\n")[0]})`, false);
} finally {
  if (!(await closeApp(app))) failures.push("the app exits after closing its windows");
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(failures.length === 0 ? 0 : 1);
