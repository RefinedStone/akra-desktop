// Plan 40. Test the UI against isolated synthetic responses, without any real model or publication.
import assert from "node:assert/strict";
import { readFileSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { setTimeout as delay } from "node:timers/promises";
import { _electron as electron } from "playwright-core";
import * as fake from "../fake-gateway/fakeGateway.ts";
import { closeApp } from "./fixtures/closeApp.mjs";
import { acceptConfirms } from "./fixtures/confirm.mjs";
import { closePop, openPop, option } from "./fixtures/composerBar.mjs";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const endpoint = fake.uniqueTestEndpoint();
const host = "chatgpt-poc";
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-goals-"));
const writes = [];
let listUnavailable = false;
let lists = 0;
let heldReadiness = null;
let editRefused = false;
let keepsVerified = false;
const waitingLists = [];
function holdGoalList() {
  const requested = Promise.withResolvers();
  const release = Promise.withResolvers();
  waitingLists.push({ requested, release });
  return {
    captured: () => Promise.race([
      requested.promise,
      delay(12_000, undefined, { ref: false }).then(() => { throw new Error("Goal list was not requested"); }),
    ]),
    release: release.resolve,
  };
}
/** 목표 탭은 도구 메뉴에 있다. */
async function toggleGoals(page) {
  await page.getByTestId("tools-more").click();
  await page.locator(".tool-menu:popover-open").getByTestId("goal-toggle").click();
}
/** "⋯" 메뉴는 창의 맨 위에 뜬다. 연 메뉴를 돌려준다. */
async function openMenu(page) {
  await page.getByTestId("goal-panel").getByTestId("goal-menu").click();
  const list = page.getByTestId("goal-menu-list");
  await list.getByRole("button").first().waitFor();
  return list;
}
async function pickMove(page, name) {
  await (await openMenu(page)).getByRole("button", { name, exact: true }).click();
}
/** 스크롤 영역과 지금 할 일이 옆으로 넘치지 않는다. */
const fitsAcross = panel => panel.evaluate(el => [el, ...el.querySelectorAll(".goal-scroll, .goal-next, .goal-head")].every(e => e.scrollWidth <= e.clientWidth));
/** 단추가 창 안에 있고 다른 것에 가려지지 않는다. */
const reachable = button => button.evaluate(el => {
  const box = el.getBoundingClientRect();
  return box.top >= 0 && box.bottom <= window.innerHeight
    && el.contains(document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2));
});
const publications = [];
const tasks = Array.from({ length: 8 }, (_, i) => ({
  id: "T" + (i + 1), title: ["Diff 구조 분석", "Diff 표시 개선", "회귀 시험"][i] ?? "작업 " + (i + 1),
  dependsOn: i ? ["T" + i] : [], scope: "Diff 화면과 관련 시험", deliverables: ["단계별 확인 기록"],
  acceptanceCriteria: [i === 3 ? "ci-check:17:Dev Gate" : i === 4 ? "changes-only:desktop/src, docs" : "회귀 검증"],
}));
let authState = "loginRequired";
// The first Gateway is an older one: Desktop has to read the goals on its own.
let announcesChanges = false;
// The first real preload/IPC round-trip uses the same synthetic list as the Rust service test.
// The Gateway is still fake; subsequent state transitions are scripted below.
const initial = JSON.parse(readFileSync(join(desktop, "../tests/fixtures/goal_contract_v1.json"), "utf8")).snapshot;
let goals = initial.goals;
function record(kind, message) {
  goals[0].events.push({ at: Date.now(), kind, message });
}
const userFileConfirmation = JSON.parse(readFileSync(join(desktop, "../tests/fixtures/goal_unavailable_confirmation_v1.json"), "utf8"));
let unavailableFilesScenario = false;
let manualAttempts = 0;
/** 이 약속이 있으면 그 뒤에 거절한다. 사람은 그 사이에 다른 대화로 간다. */
let refuseAfter = null;
const otherRoom = "other-room";
const starts = [];
let noThreads = false;
const gatewayOptions = {
  hosts: [host], dots: [], chats: [],
  appServer(method, params, _id, at) {
    if (method === "thread/list" && noThreads && at === "local") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
    if (method === "goal/readiness") return { result: { state: authState }, ...(heldReadiness && { replyAfter: heldReadiness.promise }) };
    if (method === "goal/capabilities") return announcesChanges
      ? { result: { version: 1, backendId: host, announcesChanges, verifiedGoals: keepsVerified } }
      : { error: { code: -32601, message: "모의 이전 Gateway" } };
    if (method === "thread/start") {
      starts.push(params);
      const lines = readFileSync(fake.THREAD_START_RECORDING, "utf8").trim().split("\n").map(line => JSON.parse(JSON.parse(line).text));
      const { result } = lines.find(line => line.result?.thread?.id);
      return { result: { ...result, thread: { ...result.thread, id: "another-thread", turns: [],
        akraExecution: { recorded: true, toolHost: { id: "win", label: "Windows", location: "local" } } } } };
    }
    if (method === "turn/start" && refuseAfter) return { replyAfter: refuseAfter, error: { code: -32043, message: "다른 목표 확인 필요", data: {} } };
    if (method === "turn/start") {
      manualAttempts++;
      const data = { goalId: "other", reason: "processUnconfirmed", global: true, canCheck: true, canRetryNotSent: false };
      goals = [{ ...goals[0], goal: "다른 대화에서 실행 중", threadId: otherRoom, id: "other", phase: "verify",
        approved: true, processUnconfirmed: true, turnBlock: data }];
      return { error: { code: -32043, message: "다른 목표 확인 필요", data } };
    }
    if (params.threadId === otherRoom) {
      if (method === "thread/turns/list") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
      if (method === "thread/read" || method === "thread/resume") {
        const lines = readFileSync(fake.THREAD_START_RECORDING, "utf8").trim().split("\n").map(line => JSON.parse(JSON.parse(line).text));
        const { result } = lines.find(line => line.result?.thread?.id);
        return { result: { ...result, thread: { ...result.thread, id: otherRoom, turns: [] } } };
      }
    }
    if (method === "model/list") return { result: { data: [{
      model: "gpt-6-luna", displayName: "ChatGPT Thinking", defaultReasoningEffort: "high",
      supportedReasoningEfforts: [{ reasoningEffort: "low", description: "낮음" }, { reasoningEffort: "high", description: "높음" }],
    }], nextCursor: null } };
    if (method === "toolHost/list") return { result: { data: [{ id: "win", label: "Windows", location: "local" }], defaultToolHost: "win" } };
    if (method === "goal/publish") {
      publications.push(params);
      return { result: { preview: "Sent preview", previewText: { head: "octo · example/app · public", issues: [{ title: "공개할 작업 목록", body: "본문", kept: null }, { title: "둘째", body: null, kept: { number: 7, title: "옛 제목" } }] }, urls: [],
        links: params.confirmed ? [
          { taskId: null, number: 11, url: "https://github.com/example/app/issues/11" },
          { taskId: "T2", number: 25, url: "https://github.com/example/app/issues/25" },
        ] : [] } };
    }
    if (method !== "goal/control" && method !== "goal/plan") return;
    assert.equal(method, params.action === "plan" ? "goal/plan" : "goal/control");
    if (params.action === "list") lists++;
    if (params.action === "list" && listUnavailable) return { error: { code: -32000, message: "모의 연결 끊김" } };
    if (params.action === "list" && waitingLists.length) {
      const { requested, release } = waitingLists.shift();
      const captured = structuredClone({ goals });
      requested.resolve(captured);
      return { result: captured, replyAfter: release.promise };
    }
    if (params.action === "edit" && editRefused) return { error: { code: -32000, message: "모의 저장 거절" } };
    if (params.action !== "list") writes.push(params);
    if (params.action === "answer") delete goals[0].decisionQuestion;
    if (params.action === "linkPr") goals[0].reason = "PR 연결 대기";
    if (params.action === "capacity") {
      const c = goals[0].capacity;
      assert.equal(params.hostRevision, c.revision);
      assert.equal(params.token, c.token);
      c.revision++;
      c.stopped = params.operation === "stop";
      c.reason = c.stopped ? "stopped" : "available";
      c.meterStale = c.stopped;
      c.external = 0;
      c.used = 1;
    }
    if (params.action === "plan") {
      goals = [{
        id: params.requestId, revision: 1, threadId: params.threadId, goal: params.goal, phase: "review", backend: host,
        host: "tunnel-win", reason: "계획 확인", tasks, index: 0, resumes: 0, calls: 0, available: false,
        startedAt: Date.now(), progressAt: Date.now(), events: [{ at: Date.now(), message: "등록" }],
        ...(params.verified && keepsVerified && { verified: true }),
      }];
    }
    if (params.action === "auto") Object.assign(goals[0], {
      revision: goals[0].revision + 1, auto: params.enabled,
      ...(params.enabled && goals[0].phase === "review" ? { phase: "queued", approved: true } : {}),
    });
    if (params.action === "edit") Object.assign(goals[0], {
      revision: 2, tasks: params.tasks, planBeforeEdit: tasks, planChangeReason: params.reason,
    });
    if (params.action === "approve") Object.assign(goals[0], {
      revision: 3, phase: "running", index: 3, reason: "진행 중", hasActive: true, planBeforeEdit: null, approved: true,
      available: true, calls: 1, toolAt: Date.now() - 1_500, toolRunning: true,
      toolReceipt: { state: "localAdvisory", observedAt: Date.now() - 500 },
      answerProgressAt: Date.now() - 1000, artifactChange: "changed",
      remaining: { probes: 256, reconnects: 12, resumes: 3, repairs: 3, requests: 9, until: Date.now() + 86_400_000 },
    });
    if (params.action === "approve") {
      record("send", "전송 시작 기록 확인");
      record("receipt", "같은 작업 대화에서 요청 수신 확인");
      record("progress", "같은 작업의 응답 진척 관측");
    }
    if (params.action === "pause") Object.assign(goals[0], { revision: 4, phase: "paused", hasActive: true, reason: "직접 중지" });
    if (params.action === "resume") Object.assign(goals[0], {
      revision: 5, phase: "uncertain", reason: "전송 여부 확인 중", available: false,
      toolReceipt: { state: "expired", expiresAt: Date.now() - 5 },
      recovery: { state: "pageDisconnected", nextAction: "observe", pageObservedAt: Date.now() - 2000,
        nextCheckAt: Date.now() - 500, canStop: true },
    });
    if (params.action === "confirmProcesses") {
      goals[0].processUnconfirmed = false;
      delete goals[0].turnBlock;
      if (unavailableFilesScenario) goals[0].verification = {
        planVersion: 3, taskId: "T1", attempt: 4, status: "unavailable",
        criteria: [0, 1, 2].map(index => ({ index, source: index === 2 ? "userReview" : "workspaceFile", status: "unavailable" })),
      };
    }
    if (params.action === "confirm" && unavailableFilesScenario) {
      assert.equal(params.unavailableConfirmed, true);
      assert.equal(params.confirmed, true);
      Object.assign(goals[0], userFileConfirmation, { phase: "done", index: 1, reason: "Akra 미검증 파일 조건의 사용자 직접 확인 포함 · 전체 완료" });
    }
    if (params.action === "stop") Object.assign(goals[0], {
      revision: goals[0].revision + 1, phase: "stopped", reason: "직접 중지한 작업", hasActive: false,
      recovery: { state: "stopped", nextAction: "none", canStop: false },
    });
    return { result: goals === initial.goals ? initial : { goals } };
  },
};
const startGateway = () => fake.startFakeGateway(endpoint,
  [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], gatewayOptions);
let gateway = await startGateway();

const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData, AKRA_HOME: userData, AKRA_TUNNEL_HOME: userData };
delete env.ELECTRON_RUN_AS_NODE;
const launch = () => electron.launch({ executablePath: createRequire(import.meta.url)("electron"),
  args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
let app = await launch();
try {
  const page = await app.firstWindow();
  await acceptConfirms(page);
  page.setDefaultTimeout(15_000);
  if (process.env.AKRA_QA_COMPACT_SCREENSHOT) {
    const windowHandle = await app.browserWindow(page);
    await windowHandle.evaluate(win => win.webContents.setBackgroundThrottling(false));
    await windowHandle.dispose();
  }
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().waitFor();
  assert.equal(await page.getByTestId("goal-panel").count(), 0);
  await page.getByTestId("settings-open").click();
  await page.getByTestId("settings-remote-write-" + host).check();
  await page.getByTestId("settings").getByTitle("닫기").click();
  await page.getByTestId("remote-thread-entry").first().click();
  const panel = page.getByTestId("goal-panel");
  const click = name => panel.getByRole("button", { name, exact: true }).click();
  // 5초마다 다시 읽는 상태가 단추를 먼저 없앨 수 있어 화면이 멎기를 기다리지 않고 누른다.
  const recheckAccount = () => panel.getByRole("button", { name: "로그인 다시 확인", exact: true }).evaluate(button => button.click());
  const createChat = page.getByTestId("remote-new-thread");
  assert.equal(await createChat.evaluate(el => getComputedStyle(el).opacity), "1");
  assert.equal(await createChat.innerText(), "새 대화");
  // 로컬 대화와 같은 단추이다. ChatGPT 에는 승인과 sandbox 정책이 없다.
  const effort = page.getByTestId("next-turn-effort");
  const efforts = await openPop(page, "next-turn-effort");
  await option(efforts, "high").click();
  assert.match(await effort.innerText(), /high/);
  assert.ok(await efforts.evaluate(panel => {
    const { left, top, right } = panel.getBoundingClientRect();
    return [left + 8, right - 8].every(x => panel.contains(document.elementFromPoint(x, top + 8)));
  }), "the choices are not cut off by the composer area");
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "chatgpt-effort.png"), animations: "disabled" });
  await page.getByRole("button", { name: "지금 설정으로 되돌리기", exact: true }).click();
  await closePop(page, "next-turn-effort");
  assert.doesNotMatch(await effort.innerText(), /high/);
  assert.equal(await page.getByTestId("next-turn-policy").count(), 0);
  {
    // 확대한 작은 창에서 긴 글을 쓰고 이미지를 붙여도 보내기 단추까지 갈 수 있다.
    const win = await app.browserWindow(page);
    const size = await win.evaluate(w => { const before = w.getContentSize(); w.setContentSize(800, 600); return before; });
    for (let i = 0; i < 3; i++) await page.evaluate(() => window.akra.zoom.step("remote", "in"));
    await page.waitForFunction(() => innerHeight === 600 && document.querySelector(".main-view").style.zoom === "1.5");
    const input = page.getByTestId("composer-input");
    await input.fill(Array.from({ length: 40 }, (_, i) => `줄 ${i}`).join("\n"));
    const image = { mimeType: "image/png", buffer: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==", "base64") };
    await page.getByTestId("image-picker").setInputFiles([1, 2, 3, 4].map(i => ({ ...image, name: `${i}.png` })));
    await page.waitForFunction(() => document.querySelectorAll(".composer img").length === 4);
    assert.ok(await page.getByTestId("composer-send").evaluate(send => send.getBoundingClientRect().bottom > innerHeight), "the composer is higher than the body");
    await page.locator(".composer img").first().hover();
    await page.mouse.wheel(0, 2_000);
    await page.waitForFunction(() => document.querySelector("[data-testid=composer-send]").getBoundingClientRect().bottom <= innerHeight);
    await input.fill("");
    for (let i = 4; i > 0; i--) await page.locator(".composer").getByRole("button", { name: /빼기|제거|삭제/ }).first().click();
    await page.waitForFunction(() => document.querySelectorAll(".composer img").length === 0);
    await page.evaluate(() => window.akra.zoom.step("remote", "reset"));
    await win.evaluate((w, before) => w.setContentSize(...before), size);
    await win.dispose();
  }
  await toggleGoals(page);
  await panel.getByTestId("goal-auth-readiness").getByText("ChatGPT 로그인 필요").waitFor();
  authState = "ready";
  await recheckAccount();
  await panel.getByTestId("goal-auth-readiness").waitFor({ state: "detached" });
  const directory = panel.locator(".goal-directory");
  await directory.locator("summary").click();
  const entries = directory.getByRole("listitem");
  assert.equal(await entries.count(), 2);
  for (const [i, key] of ["A", "B"].entries()) {
    const entry = entries.nth(i);
    assert.ok((await entry.innerText()).includes("device-" + key));
    assert.ok((await entry.innerText()).includes("conversation-" + key));
    assert.equal(await entry.getByRole("button").count(), 1);
    assert.equal(await entry.getByRole("button").innerText(), "작업 대화 열기");
  }
  assert.equal(await panel.getByTestId("goal-menu").count(), 0);
  assert.equal(await panel.getByText("계획 승인 및 실행").count(), 0);
  assert.equal(await panel.getByText("목표 취소").count(), 0);
  await toggleGoals(page);
  await panel.waitFor({ state: "detached" });
  assert.equal(await page.getByTestId("goal-line").count(), 0, "goals of other conversations have no line here");
  await toggleGoals(page);
  await panel.waitFor();
  const goalInput = page.getByTestId("goal-input");
  const mode = page.getByRole("group", { name: "입력 방식" });
  await click("이 대화에서 목표 시작");
  await goalInput.fill("폐기할 초안");
  await page.getByRole("button", { name: "초안 삭제" }).click();
  // 확인 창의 답은 비동기이다. 초안이 비면 이 단추가 사라진다.
  await page.getByRole("button", { name: "초안 삭제" }).waitFor({ state: "detached" });
  assert.equal(await goalInput.inputValue(), "");
  await goalInput.fill("Diff 가독성 개선");
  await mode.getByRole("button", { name: "대화", exact: true }).click();
  await page.getByTestId("composer-input").fill("일반 대화 초안");
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("goal-panel").waitFor({ state: "detached" });
  assert.notEqual(await page.getByTestId("composer-input").inputValue(), "일반 대화 초안");
  await page.getByTestId("remote-thread-entry").first().click();
  await mode.waitFor();
  assert.equal(await page.getByTestId("composer-input").inputValue(), "일반 대화 초안");
  await page.getByTestId("composer-input").fill("");
  await mode.getByRole("button", { name: "목표", exact: true }).click();
  assert.equal(await goalInput.inputValue(), "Diff 가독성 개선");
  const draftAutomation = page.getByTestId("goal-auto-input");
  await draftAutomation.click();
  const confirmAutomation = page.getByRole("dialog", { name: "이 목표의 자동 실행" });
  await confirmAutomation.waitFor();
  assert.match(await confirmAutomation.innerText(), /대기 중인 요청/);
  assert.equal(await confirmAutomation.getByRole("button", { name: "취소" }).evaluate(b => b === document.activeElement), true);
  await page.keyboard.press("Escape");
  await confirmAutomation.waitFor({ state: "hidden" });
  assert.equal(writes.length, 0);
  assert.equal(await page.getByTestId("goal-input").inputValue(), "Diff 가독성 개선");
  // 준비 상태를 확인하는 동안 목표 목록을 다시 읽어도 계획 요청은 나간다.
  heldReadiness = Promise.withResolvers();
  await page.getByTestId("goal-input").press("Control+Enter");
  for (const seen = lists, end = Date.now() + 15_000; lists < seen + 2; await delay(50)) assert.ok(Date.now() < end, "목표 목록을 다시 읽지 않았다");
  await delay(200);
  heldReadiness.resolve();
  heldReadiness = null;
  // 새 목표가 생기면 패널이 저절로 열리고 모든 단계가 바로 보인다.
  await panel.getByRole("button", { name: "계획 승인 및 실행" }).waitFor();
  assert.equal(await panel.locator(".goal-steps > li").count(), 8);
  assert.equal(writes[0].auto, false);
  const next = panel.getByTestId("goal-next");
  assert.match(await next.innerText(), /tunnel-win에서 8단계를 차례로 합니다. 완료 기준은 8개입니다/);
  assert.match(await panel.locator(".goal-steps > li").first().innerText(), /Diff 화면과 관련 시험/);
  const enable = (await openMenu(page)).getByTestId("goal-auto-toggle");
  assert.equal(await confirmAutomation.isVisible(), false);
  await enable.click();
  assert.match(await confirmAutomation.innerText(), /tunnel-win/);
  await confirmAutomation.getByRole("button", { name: "취소", exact: true }).click();
  assert.equal(writes.length, 1);
  assert.equal(await panel.locator(".goal-steps details[open]").count(), 0);
  await panel.locator(".goal-steps").getByText("Diff 구조 분석", { exact: false }).click();
  await panel.getByText("산출물", { exact: true }).first().waitFor();
  assert.equal(await page.getByTestId("goal-input").count(), 0);
  assert.equal(await panel.locator(".goal-steps details[open]").count(), 1);
  assert.ok(await fitsAcross(panel));
  await panel.evaluate(el => { el.style.width = "320px"; });
  assert.ok(await fitsAcross(panel), "narrow goals stay within the panel");
  await panel.evaluate(el => el.style.removeProperty("width"));
  assert.equal(await panel.getByRole("button", { name: "새 목표", exact: true }).count(), 0);
  await pickMove(page, "새 대화에서 목표 만들기");
  const newChat = page.getByRole("dialog", { name: "새 대화에서 목표 만들기" });
  await newChat.getByRole("button", { name: "취소" }).click();
  assert.equal(starts.length, 0);
  await mode.getByRole("button", { name: "목표", exact: true }).click();
  await page.getByTestId("goal-input").fill("보존할 초안");
  await mode.getByRole("button", { name: "대화", exact: true }).click();
  await mode.getByRole("button", { name: "목표", exact: true }).click();
  await goalInput.press("Control+Enter");
  assert.equal(writes.length, 1);
  assert.equal(await page.getByRole("button", { name: "계획 요청" }).count(), 0);
  assert.equal(await page.getByTestId("goal-input").inputValue(), "보존할 초안");
  await mode.getByRole("button", { name: "대화", exact: true }).click();
  await click("계획 수정");
  const pickStep = panel.getByLabel("편집할 단계");
  await pickStep.selectOption("T4");
  assert.equal(await panel.locator(".goal-fields").count(), 1);
  await panel.getByLabel("T4 · 작업명").fill("중간 검토");
  await pickStep.selectOption("T1");
  await panel.getByLabel("T1 · 작업명").fill("테스트 준비");
  await panel.getByLabel("T1 · 작업 범위").fill("한 줄\n".repeat(8));
  assert.ok(await panel.getByLabel("T1 · 작업 범위").evaluate((box) => box.scrollHeight - box.clientHeight <= 1), "the field grows with its text");
  await panel.getByLabel("T1 · 작업 범위").fill("Diff 렌더링 조사");
  await panel.getByLabel("계획 변경 이유").fill("조사 범위를 Diff 렌더링으로 좁힘");
  await click("수정 저장");
  await panel.getByText("테스트 준비", { exact: false }).first().waitFor();
  await panel.getByTestId("goal-plan-changes").getByText("조사 범위를 Diff 렌더링으로 좁힘", { exact: false }).waitFor();
  if (process.env.AKRA_QA_PLAN_SCREENSHOT) {
    await panel.getByTestId("goal-plan-changes").screenshot({ path: process.env.AKRA_QA_PLAN_SCREENSHOT });
  }
  assert.equal(publications.length, 0);
  authState = "accountMismatch";
  await pickMove(page, "ChatGPT 계정 확인됨 · 다시 확인");
  await panel.getByTestId("goal-auth-readiness").getByText("기존 실행 계정과 불일치").waitFor();
  assert.equal(await panel.getByRole("button", { name: "계획 승인 및 실행" }).isDisabled(), true);
  authState = "ready";
  await recheckAccount();
  await panel.getByTestId("goal-auth-readiness").waitFor({ state: "detached" });
  // 보내기 전의 계정 확인은 몇 초가 걸릴 수 있다. 그동안 버튼은 잠기고, 다시 눌러도 한 번만 보낸다.
  const approve = panel.getByRole("button", { name: "계획 승인 및 실행" });
  const beforeApproval = writes.length;
  heldReadiness = Promise.withResolvers();
  await approve.click();
  await page.waitForFunction(button => button.matches(":disabled"), await approve.elementHandle(), { timeout: 3_000 });
  await approve.evaluate(button => button.click());
  assert.equal(writes.length, beforeApproval, "nothing is sent before the account is checked");
  heldReadiness.resolve();
  heldReadiness = null;
  await panel.getByTestId("goal-progress").filter({ hasText: "37.5%" }).waitFor();
  assert.equal(writes.slice(beforeApproval).filter(({ action }) => action === "approve").length, 1);
  await panel.getByText("T4 · 중간 검토", { exact: true }).waitFor();
  assert.match(await panel.locator('.goal-steps [aria-current="step"]').innerText(), /T4 · 중간 검토/);
  assert.equal(await panel.locator(".goal-info, .goal-timeline").count(), 0);
  assert.ok(await next.evaluate(el => el.scrollHeight <= el.clientHeight), "the next move fits without scrolling");
  assert.equal(await next.locator("button.primary").count(), 0, "a running goal asks for nothing");
  if (process.env.AKRA_QA_COMPACT_SCREENSHOT) {
    const windowHandle = await app.browserWindow(page);
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    const png = await windowHandle.evaluate(async win => (await win.webContents.capturePage()).toPNG().toString("base64"));
    await windowHandle.dispose();
    writeFileSync(process.env.AKRA_QA_COMPACT_SCREENSHOT, Buffer.from(png, "base64"));
  }
  await click("실행 정보");
  await panel.getByTestId("goal-tool-policy").waitFor();
  await panel.getByTestId("goal-tool-receipt").filter({ hasText: "로컬 Tunnel 도구 기록 · 참고용" }).waitFor();
  await panel.getByText("이 PC Tunnel 연결 미확인").waitFor();
  await panel.getByText("외부 명령 실행 관측").waitFor();
  await panel.getByText("지정 파일 변경 확인").waitFor();
  await panel.getByTestId("goal-budget").filter({ hasText: "새 요청 9회 남음" }).waitFor();
  assert.match(await panel.locator(".goal-steps > li").nth(4).textContent(), /이 경로만 변경 · desktop\/src, docs/);
  await panel.getByText("마지막 의미 있는 진척", { exact: false }).waitFor();
  assert.equal(writes[2].revision, 2);
  assert.equal(writes[1].tasks[0].title, "테스트 준비");
  assert.equal(writes[1].tasks[3].title, "중간 검토");
  assert.deepEqual(writes[1].tasks[2], tasks[2]);
  assert.equal(writes[1].tasks[0].scope, "Diff 렌더링 조사");
  assert.ok(writes[0].requestId && writes[0].threadId);
  assert.ok(!gateway.receivedMethods.includes("goal/plan"));
  assert.equal(gateway.remoteReceivedMethods.filter(method => method === "goal/plan").length, 1);
  assert.equal(writes[0].backendId, host);
  if (process.env.AKRA_QA_SCREENSHOT) {
    await panel.evaluate(element => { element.scrollTop = 0; });
    await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT });
  }
  // Take an old listing while the goal is running, then deliver it AFTER Pause.
  // The following poll starts only after the old promise was processed; keep it
  // held too so it cannot hide a regression by immediately repainting Pause.
  const oldList = holdGoalList();
  assert.equal((await oldList.captured()).goals[0].phase, "running");
  const nextList = holdGoalList();
  await click("일시정지");
  const resumeAction = panel.getByRole("button", { name: "재개", exact: true });
  await resumeAction.waitFor();
  oldList.release();
  assert.equal((await nextList.captured()).goals[0].phase, "paused");
  assert.equal(await resumeAction.isVisible(), true, "late list cannot undo the pause response");
  assert.equal(await panel.getByRole("button", { name: "일시정지", exact: true }).count(), 0);
  nextList.release();
  await panel.getByRole("button", { name: "작업 중단", exact: true }).waitFor();
  const moves = await openMenu(page);
  assert.equal(await moves.getByRole("button", { name: "목표 취소", exact: true }).count(), 0);
  await moves.getByRole("button", { name: "GitHub 이슈 발행", exact: true }).click();
  await panel.getByLabel("GitHub 저장소").fill("example/app");
  await panel.getByRole("checkbox", { name: "T2 · Diff 표시 개선" }).check();
  assert.equal(await panel.getByRole("button", { name: "미리보기" }).isDisabled(), true);
  await panel.getByRole("checkbox", { name: "T1 · 테스트 준비" }).check();
  await panel.getByLabel("T2 기존 이슈 번호").fill("25");
  await click("미리보기");
  await panel.getByText("공개할 작업 목록").waitFor();
  const shownPreview = await panel.locator("pre").innerText();
  assert.ok(shownPreview.includes("이슈와 상하위·선행 관계를 등록합니다.") && shownPreview.includes("기존 #7 · 옛 제목 · 본문 유지") && !shownPreview.includes("Sent preview"));
  assert.deepEqual(publications.map(item => item.confirmed), [false]);
  assert.deepEqual(publications[0].selection, { tasks: [{ taskId: "T1" }, { taskId: "T2", issueNumber: 25 }] });
  await panel.getByLabel("GitHub 저장소").fill("new/app");
  assert.equal(await panel.getByText("이슈 발행 확인").count(), 0);
  await panel.getByLabel("GitHub 저장소").fill("example/app");
  await click("미리보기");
  await click("이슈 발행 확인");
  await panel.getByRole("button", { name: "T2 · #25" }).waitFor();
  assert.deepEqual(publications[2].selection, publications[0].selection);
  await click("재개");
  await panel.getByText("전송 여부 확인 중").waitFor();
  await click("실행 정보");
  await panel.getByTestId("goal-recovery-check").filter({ hasText: "다음 확인 지금" }).waitFor();
  await panel.getByRole("button", { name: "작업 중단", exact: true }).waitFor();
  await panel.getByTestId("goal-tool-receipt").filter({ hasText: "로컬 도구 기록 만료" }).waitFor();
  assert.equal(await panel.getByText("외부 명령 실행 관측").count(), 0);
  assert.equal(await panel.getByRole("button", { name: "재개", exact: true }).count(), 0);
  Object.assign(goals[0], {
    revision: 6, phase: "running", reason: "도구 승인 필요", recovery: { state: "awaitingApproval", nextAction: "wait", canStop: true },
    toolReceipt: { state: "remoteUnsupported" },
  });
  record("reconnected", "연결 복구 · 기존 요청 관측 재개");
  await panel.getByText("도구 승인 대기", { exact: true }).waitFor();
  // 읽던 실행 정보는 상태가 바뀌어도 열려 있다.
  await panel.getByText("원격 호스트의 도구 관측 미지원", { exact: true }).waitFor();
  record("followup", "미완료 조건 확인 · 이어가기 1회 예약");
  Object.assign(goals[0], {
    revision: 7, phase: "uncertain", reason: "이어가기 뒤 동일 요청 확인 중", resumes: 1,
    recovery: { state: "stalled", nextAction: "observe", canStop: true },
  });
  await panel.getByText("이어가기 후 진척 미확인", { exact: true }).waitFor();
  if (process.env.AKRA_QA_CAPACITY_DIR) await panel.screenshot({ path: join(process.env.AKRA_QA_CAPACITY_DIR, "unknown.png") });
  assert.match(await panel.getByTestId("goal-progress").innerText(), /37\.5%/);
  // 실행 기록의 경계는 UTC 가 아닌 화면의 로컬 날짜이다. 원래 이벤트 순서는 유지한다.
  const timelineDates = await page.evaluate(() => {
    const now = new Date();
    const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1, 23, 59);
    const today = new Date(now.getFullYear(), now.getMonth(), now.getDate(), 0, 1);
    return [yesterday, today].map(at => ({ at: at.getTime(), label: at.toLocaleDateString("ko-KR", {
      ...(at.getFullYear() !== now.getFullYear() && { year: "numeric" }), month: "long", day: "numeric", weekday: "long",
    }) }));
  });
  assert.ok(goals[0].events.length > 2);
  goals[0].events = goals[0].events.map((event, i) => ({ ...event, at: timelineDates[i === 0 ? 0 : 1].at + i * 1000 }));
  await panel.getByRole("button", { name: /^실행 기록/ }).click();
  const timeline = panel.getByTestId("goal-timeline");
  await timeline.getByLabel(timelineDates[0].label + " 실행 기록", { exact: true }).waitFor();
  assert.deepEqual(await timeline.locator(".goal-timeline-day").allTextContents(), timelineDates.map(date => date.label));
  assert.deepEqual(await timeline.locator("li > span:last-child").allTextContents(), goals[0].events.map(event => event.message));
  assert.ok(await timeline.locator(".goal-timeline-day").evaluateAll(days => days.every(day => {
    const label = day.getBoundingClientRect();
    const time = day.nextElementSibling.getBoundingClientRect();
    return label.bottom <= time.top && label.width >= time.width;
  })), "date labels sit above the existing time and event rows");
  await panel.getByTestId("goal-timeline").getByText("재연결", { exact: true }).waitFor();
  await panel.getByTestId("goal-timeline").getByText("후속 요청", { exact: true }).waitFor();
  await panel.getByTestId("goal-timeline").getByText("전송", { exact: true }).waitFor();
  const additional = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu()?.getMenuItemById("new-window")?.click());
  const second = await additional;
  await second.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor();
  await second.getByTestId("remote-thread-entry").first().click();
  const reopened = second.getByTestId("goal-panel");
  // 끝나지 않은 목표가 있는 대화는 패널을 저절로 연다. 사람이 닫으면 대화 위에 한 줄만 있다.
  await reopened.getByRole("heading", { name: "Diff 가독성 개선" }).waitFor();
  assert.match(await reopened.getByTestId("goal-progress").innerText(), /37\.5%/);
  const line = second.getByTestId("goal-line");
  assert.equal(await line.count(), 0);
  await toggleGoals(second);
  await line.filter({ hasText: "Diff 가독성 개선" }).waitFor();
  assert.match(await line.innerText(), /T4 중간 검토/);
  assert.match(await line.innerText(), /37\.5%/);
  await second.getByTestId("thread-entry").first().click();
  await line.waitFor({ state: "detached" });
  await second.getByTestId("remote-thread-entry").first().click();
  await line.waitFor();
  assert.equal(await reopened.count(), 0, "a goal the person closed does not open by itself again");
  listUnavailable = true;
  await line.filter({ hasText: "마지막 확인" }).waitFor();
  assert.match(await line.innerText(), /Diff 가독성 개선/);
  listUnavailable = false;
  await line.locator(".goal-offline").waitFor({ state: "detached" });
  await line.getByTestId("goal-open").click();
  await reopened.getByText("이어가기 후 진척 미확인", { exact: true }).waitFor();
  await reopened.getByRole("button", { name: /^실행 기록/ }).click();
  await reopened.getByTestId("goal-timeline").getByText("후속 요청", { exact: true }).waitFor();
  await acceptConfirms(second);
  Object.assign(goals[0], { revision: 7, phase: "verify", hasActive: false, processUnconfirmed: true });
  await toggleGoals(second);
  await line.waitFor();
  await second.getByRole("button", { name: /현황판/ }).click();
  const waiting = second.locator('[data-fleet-group="stopped"]').getByTestId("fleet-goal");
  await waiting.getByText("외부 실행 종료 확인 필요").waitFor();
  assert.match(await waiting.innerText(), /Diff 가독성 개선/);
  await waiting.getByRole("button", { name: "목표 열기" }).click();
  await second.locator('[data-testid="goal-panel"]:focus').waitFor();
  await reopened.getByRole("button", { name: "외부 실행 종료 확인" }).click();
  await reopened.getByRole("button", { name: "외부 실행 종료 확인" }).waitFor({ state: "hidden" });
  assert.deepEqual(writes.at(-1), { action: "confirmProcesses", id: writes[0].requestId, revision: 7, confirmed: true });
  Object.assign(goals[0], {
    revision: 8, phase: "verify", processUnconfirmed: false, reason: "검증 자료 대기", hasActive: false, pendingEvidence: true,
    report: "회귀 시험 결과 대기",
    verification: { taskId: "T4", attempt: 5, status: "pending", source: { githubRepository: "example/app" },
      nextCheckAt: Date.now() + 60_000, criteria: [{ index: 0, source: "githubCheck", status: "pending" }] },
  });
  record("verification", "검증 자료 대기");
  await reopened.locator(".goal-reason").getByText("검증 자료 대기", { exact: true }).waitFor();
  assert.equal(await reopened.getByText("회귀 시험 결과 대기").count(), 0);
  assert.equal(await reopened.getByRole("button", { name: "검증 통과 확인" }).isDisabled(), true);
  // 완료 기준별 결과는 처음부터 보인다. 긴 보고만 접혀 있다.
  const criteria = reopened.getByTestId("goal-next").getByRole("list", { name: "완료 기준별 결과" });
  await criteria.getByText("ci-check:17:Dev Gate").waitFor();
  assert.match(await criteria.innerText(), /GitHub CI · /);
  await criteria.getByRole("button", { name: "CI 검증 열기" }).waitFor();
  await reopened.getByRole("button", { name: "보고 보기" }).click();
  await reopened.getByText("회귀 시험 결과 대기").waitFor();
  if (process.env.AKRA_QA_TIMELINE_SCREENSHOT) {
    await reopened.getByRole("button", { name: /^실행 기록/ }).click();
    await reopened.getByTestId("goal-timeline").getByText("검증", { exact: true }).waitFor();
    await reopened.getByTestId("goal-timeline").screenshot({ path: process.env.AKRA_QA_TIMELINE_SCREENSHOT });
  }
  Object.assign(goals[0], { revision: 9, phase: "running", reason: "상태 확인 중", hasActive: true, pendingEvidence: false });
  await reopened.getByRole("button", { name: "작업 중단", exact: true }).click();
  await reopened.getByRole("status").filter({ hasText: "직접 중지한 작업" }).waitFor();
  await panel.getByRole("status").filter({ hasText: "직접 중지한 작업" }).waitFor();
  assert.deepEqual(writes.map(item => item.action), ["plan", "edit", "approve", "pause", "resume", "confirmProcesses", "stop"]);
  assert.ok(!gateway.receivedMethods.includes("goal/control") && !gateway.remoteReceivedMethods.includes("turn/start"));
  await app.close();
  app = null;
  await gateway.close();
  gateway = null;

  announcesChanges = true;
  gateway = await startGateway();
  const announce = () => gateway.sendAppServerNotification("goal/changed", {}, host);
  const change = fields => { Object.assign(goals[0], fields); announce(); };
  app = await launch();
  const restarted = await app.firstWindow();
  if (process.env.AKRA_QA_CAPACITY_DIR) {
    const windowHandle = await app.browserWindow(restarted);
    await windowHandle.evaluate(win => win.webContents.setBackgroundThrottling(false));
    await windowHandle.dispose();
  }
  await restarted.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await restarted.getByTestId("remote-thread-entry").first().click();
  const restored = restarted.getByTestId("goal-panel");
  await restored.getByRole("status").filter({ hasText: "직접 중지한 작업" }).waitFor();
  assert.match(await restored.getByTestId("goal-progress").innerText(), /37\.5%/);
  await restored.getByRole("button", { name: "실행 정보" }).click();
  await restored.getByText("자동 재개 1회", { exact: true }).waitFor();
  await restored.getByRole("button", { name: /^실행 기록/ }).click();
  await restored.getByTestId("goal-timeline").getByText("후속 요청", { exact: true }).waitFor();
  change({ phase: "blocked", projectGate: "broken", reason: "선행 목표가 취소되었거나 없습니다", verification: null });
  await restored.getByText(/프로젝트의 선행 목표를 확인하고/).waitFor();
  assert.equal(await restored.getByRole("button", { name: "재개", exact: true }).count(), 0);
  change({ phase: "verify", reason: "결과 확인 필요" });
  await restored.locator(".goal-reason").getByText("결과 확인 필요").waitFor();
  assert.equal(await restored.getByRole("button", { name: "검증 통과 확인" }).count(), 0);
  change({ projectGate: undefined });
  await restored.getByText(/현재 단계의 검증 근거가 부족합니다/).waitFor();
  assert.ok(await restored.getByRole("button", { name: "검증 통과 확인" }).isDisabled());
  change({
    revision: 11, phase: "blocked", reason: "인계 대상 대화 확인 필요",
    handoff: { stage: "unconfirmed", to: "synthetic-empty-room" },
  });
  await restored.getByText("대상 대화의 실행권 미확인", { exact: true }).waitFor();
  assert.equal(await restored.getByRole("button", { name: "재개", exact: true }).count(), 0);
  assert.equal(await restored.getByRole("button", { name: "인계 대상 대화 열기" }).count(), 1);
  assert.deepEqual(writes.map(item => item.action), ["plan", "edit", "approve", "pause", "resume", "confirmProcesses", "stop"]);
  assert.deepEqual(publications.map(item => item.confirmed), [false, false, true]);
  assert.ok(!gateway.receivedMethods.includes("goal/control") && !gateway.remoteReceivedMethods.includes("turn/start"));
  const captureHost = async name => {
    if (!process.env.AKRA_QA_CAPACITY_DIR) return;
    const bounds = await restored.boundingBox();
    assert.ok(bounds);
    const handle = await app.browserWindow(restarted);
    try {
      const rect = Object.fromEntries(Object.entries(bounds).map(([key, value]) => [key, Math.round(value)]));
      const png = await handle.evaluate(async (win, region) => {
        // A hidden window can still hold the previous frame after a DOM update.
        win.webContents.invalidate();
        await win.webContents.capturePage(region, { stayHidden: true });
        await new Promise(resolve => setTimeout(resolve, 200));
        const image = await win.webContents.capturePage(region, { stayHidden: true });
        return image.toPNG().toString("base64");
      }, rect);
      assert.ok(png.length);
      writeFileSync(join(process.env.AKRA_QA_CAPACITY_DIR, name + ".png"), Buffer.from(png, "base64"));
    } finally { await handle.dispose(); }
  };
  await captureHost("handoff");
  change({ capacity: { token: "host-token", revision: 0, stopped: false, reason: "external", room: 1, managed: 2,
    total: 3, local: 1, ade: 1, external: 5, used: 6, waiting: 2, meter: true } });
  // 배정이 막히면 상세를 열지 않아도 보이고, 풀리면 실행 정보 안에 있다.
  const capacity = restored.getByTestId("goal-capacity");
  await capacity.getByText(/외부 부하로 배정 대기/).waitFor();
  await restored.evaluate(el => { el.scrollTop = 0; });
  await captureHost("external");
  const restartedConfirms = await acceptConfirms(restarted);
  await capacity.getByRole("button", { name: "새 배정 전체 중지" }).click();
  await capacity.getByText(/새 배정 중지됨/).waitFor();
  assert.match(await capacity.innerText(), /ADE 1\/2/);
  assert.match(await capacity.innerText(), /외부 미확인/);
  assert.match(await capacity.innerText(), /전체 \?\/3/);
  await captureHost("stopped");
  await capacity.getByRole("button", { name: "새 배정 재개" }).click();
  await capacity.waitFor({ state: "detached" });
  await restored.getByRole("button", { name: "실행 정보" }).click();
  await capacity.getByText(/한도 여유/).waitFor();
  assert.deepEqual(writes.slice(-2).map(item => item.operation), ["stop", "resume"]);
  await captureHost("resumed");
  // A revised plan can pin both PR slots while this same panel stays mounted.
  const savedTasks = goals[0].tasks;
  const pinnedTasks = structuredClone(savedTasks);
  pinnedTasks[goals[0].index].acceptanceCriteria = ["file:result", "pr-review:17", "pr-merge:17", "looks right"];
  change({ capacity: null, handoff: null, tasks: pinnedTasks, reason: "PR 조건 확인", reasonText: undefined });
  await restored.locator(".goal-reason").getByText("PR 조건 확인", { exact: true }).waitFor();
  await pickMove(restarted, "기존 PR로 완료 조건 확인");
  const prNumber = restored.getByRole("spinbutton", { name: "PR 번호" });
  assert.equal(await prNumber.inputValue(), "17");
  assert.ok(!await prNumber.isEditable());
  for (const [label, index] of [["병합 조건", "2"], ["독립 승인 조건", "1"]]) {
    const select = restored.getByRole("combobox", { name: label });
    assert.equal(await select.inputValue(), index, label);
    assert.ok(await select.isDisabled());
    assert.equal(await select.locator("option").count(), 1);
  }
  await restored.getByRole("textbox", { name: "저장소", exact: true }).fill("example/app");
  await restored.getByRole("textbox", { name: "대상 브랜치" }).fill("dev");
  await restored.getByRole("textbox", { name: "검토한 head SHA" }).fill("a".repeat(40));
  const linkPr = restored.getByRole("button", { name: "PR 연결 확인" });
  assert.ok(await linkPr.isEnabled(), "pinned PR fields must enable submission");
  await linkPr.click();
  await restored.locator(".goal-reason").getByText("PR 연결 대기", { exact: true }).waitFor();
  assert.deepEqual(writes.at(-1), { action: "linkPr", id: goals[0].id, revision: goals[0].revision, confirmed: true,
    link: { repository: "example/app", number: 17, base: "dev", head: "a".repeat(40), mergeIndex: 2, reviewIndex: 1 } });
  change({ tasks: savedTasks, capacity: null, handoff: null, reason: "Sent reason", reasonText: { code: "pull_no_review" },
    pull: { taskId: "T4", link: { repository: "example/app", number: 17, base: "dev", head: "a".repeat(40), mergeIndex: 0, reviewIndex: 1 },
      nextCheckAt: Date.now() + 10000, receipt: { mergeCommit: "b".repeat(40), mergedBy: "tester", mergedAt: Date.now(), observedAt: Date.now() } } });
  await restored.getByText(/병합 확인 · bbbbbbbbbbbb/).waitFor();
  assert.equal(await restored.getByRole("button", { name: "재개", exact: true }).count(), 0);
  await restored.locator(".goal-reason").getByText("머지 확인 · 같은 변경의 독립 승인 미확인", { exact: true }).waitFor();
  await captureHost("missing-review");
  change({ pull: null, decisionQuestion: "어떤 배포 대상을 사용할까요?",
    decisions: [{ taskId: "T1", choice: "기존 PR 검증", reason: "중복 구현 방지" }] });
  const reply = restored.getByRole("textbox", { name: "목표 결정 답변" });
  await reply.waitFor();
  assert.equal(await restored.getByRole("button", { name: "재개", exact: true }).count(), 0);
  await restored.getByText("주요 결정사항 1").click();
  await restored.getByText("중복 구현 방지").waitFor();
  const proceed = restored.getByRole("button", { name: "답변하고 계속" });
  assert.ok(await proceed.isDisabled());
  await reply.fill("기존 대상만");
  await toggleGoals(restarted);
  await restored.waitFor({ state: "detached" });
  await toggleGoals(restarted);
  await reply.waitFor();
  assert.equal(await reply.inputValue(), "기존 대상만", "closing the panel keeps the answer");
  await proceed.click();
  await reply.waitFor({ state: "detached" });
  assert.deepEqual(writes.at(-1), { action: "answer", id: goals[0].id, revision: goals[0].revision, answer: "기존 대상만", confirmed: true });
  change({ pull: null, phase: "review", revision: 12, approved: false, handoff: null, index: 0 });
  await restored.getByRole("button", { name: "계획 승인 및 실행" }).waitFor();
  await (await openMenu(restarted)).getByTestId("goal-auto-toggle").click();
  const permission = restarted.getByRole("dialog", { name: "이 목표의 자동 실행" });
  // 확인 창이 열린 동안 계획이 바뀌면 그 동의를 새 계획에 쓰지 않는다.
  const agreed = writes.length;
  change({ revision: 13, reason: "다른 창에서 계획 수정", reasonText: undefined });
  await permission.waitFor({ state: "hidden" });
  assert.equal(writes.length, agreed);
  await (await openMenu(restarted)).getByTestId("goal-auto-toggle").click();
  await permission.waitFor();
  await permission.getByRole("button", { name: "자동 승인하고 시작" }).click();
  const automatic = restored.locator(".goal-head").getByText("자동", { exact: true });
  await automatic.waitFor();
  assert.deepEqual(writes.at(-1), { action: "auto", id: writes[0].requestId, revision: 13, enabled: true });
  await pickMove(restarted, "자동 실행 끄기");
  await automatic.waitFor({ state: "detached" });
  assert.deepEqual(writes.at(-1), { action: "auto", id: writes[0].requestId, revision: 14, enabled: false });
  // 화면은 호스트가 보낸 예산만 보인다. 예산이 없는 목표에 한도를 약속하지 않는다.
  await restored.getByRole("button", { name: "실행 정보" }).click();
  const limits = { probes: 0, reconnects: 1, resumes: 1, repairs: 1 };
  const budget = { requests: 4, until: Date.now() + 86_400_000 };
  for (const [revision, extra] of [[15, budget], [16, {}]]) {
    change({ revision, remaining: { ...limits, ...extra, probes: revision } });
    await restored.getByText(`남은 횟수 · 조회 ${revision} `, { exact: false }).waitFor();
    assert.equal(await restored.getByTestId("goal-budget").count(), revision === 15 ? 1 : 0);
    await (await openMenu(restarted)).getByTestId("goal-auto-toggle").click();
    await permission.waitFor();
    assert.equal((await permission.innerText()).includes("승인한 예산 · 새 요청 4회 남음"), revision === 15);
    await permission.getByRole("button", { name: "취소" }).click();
  }
  change({ phase: "done", revision: 17, index: tasks.length, remaining: { ...limits, ...budget, probes: 17 } });
  await restored.getByText("남은 횟수 · 조회 17 ", { exact: false }).waitFor();
  assert.equal(await restored.getByTestId("goal-budget").count(), 0);
  await restored.getByRole("button", { name: "초안 계속", exact: true }).waitFor();
  // 취소한 목표는 같은 글로 다시 시작할 수 있다. 끝낸 목표에는 없고, 쓰던 목표가 있으면 덮지 않는다.
  const again = restored.getByRole("button", { name: "같은 목표로 다시", exact: true });
  const againElsewhere = restored.getByRole("button", { name: "새 대화에서 같은 목표로", exact: true });
  assert.equal(await againElsewhere.count(), 0);
  const longGoal = "취소한 뒤 다시 시작할 긴 목표 ".repeat(90).trim();
  change({ phase: "cancelled", revision: 18, goal: longGoal, host: "win" });
  await againElsewhere.waitFor();
  assert.equal(await again.count(), 0);
  // 아무것도 더 고르지 않고 만들어도 글과 기기가 따라간다. 계획은 요청하지 않는다.
  const beforeAgain = writes.length;
  await againElsewhere.click();
  const sameGoal = restarted.getByRole("dialog", { name: "새 대화에서 목표 만들기" });
  await sameGoal.getByText("샌드박스 없이").waitFor();
  const makeSame = sameGoal.getByRole("button", { name: "새 대화 만들기" });
  for (const part of [makeSame, sameGoal.getByRole("combobox")]) assert.ok(await reachable(part), "a long goal leaves the device and the buttons in the window");
  await makeSame.click();
  await sameGoal.waitFor({ state: "detached" });
  await restarted.getByRole("button", { name: "계획 요청" }).waitFor();
  assert.equal(await restarted.getByTestId("goal-input").inputValue(), longGoal);
  await restarted.getByTestId("goal-input").fill("");
  assert.deepEqual(starts.splice(0), [{ akraToolHost: "win" }]);
  assert.equal(writes.length, beforeAgain);
  await restarted.getByTestId("remote-thread-entry").filter({ hasText: "Run node" }).last().click();
  assert.equal(await (await openMenu(restarted)).getByTestId("goal-auto-toggle").count(), 0);
  await restarted.keyboard.press("Escape");
  await restored.getByRole("button", { name: "초안 계속", exact: true }).click();
  assert.equal(await restarted.getByTestId("goal-input").inputValue(), "보존할 초안");
  assert.equal(await permission.isVisible(), false);
  await restarted.getByTestId("goal-input").fill("");
  await restarted.getByRole("group", { name: "입력 방식" }).getByRole("button", { name: "대화", exact: true }).click();
  await again.click();
  assert.equal(await restarted.getByTestId("goal-input").inputValue(), goals[0].goal);
  assert.equal(await againElsewhere.count(), 0, "the goal is being written here already");
  // 이 선택을 모르는 이전 Gateway 에는 목표를 만들지 않고 초안을 남긴다.
  for (keepsVerified of [false, true]) {
    await restarted.getByTestId("goal-input").fill("새 목표 자동 실행");
    await restarted.getByTestId("goal-auto-input").click();
    if (!keepsVerified) assert.match(await permission.innerText(), /직접 확인 항목을 통과 처리합니다/);
    await permission.getByRole("checkbox", { name: "직접 확인할 기준은 제가 확인합니다" }).check();
    assert.match(await permission.innerText(), /직접 확인할 기준은 통과 처리하지 않고 기다립니다/);
    const before = writes.length;
    await permission.getByRole("button", { name: "자동 승인하고 시작" }).click();
    if (keepsVerified) break;
    await restarted.getByRole("alert").filter({ hasText: "목표를 만들지 않았습니다" }).waitFor();
    assert.equal(writes.length, before);
    assert.equal(await restarted.getByTestId("goal-input").inputValue(), "새 목표 자동 실행");
  }
  await restarted.getByTestId("goal-input").waitFor({ state: "detached" });
  assert.deepEqual([writes.at(-1).action, writes.at(-1).auto, writes.at(-1).verified], ["plan", true, true]);
  const composer = restarted.getByTestId("composer-input");
  await composer.evaluate(el => {
    const clipboardData = new DataTransfer();
    const png = atob("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=");
    clipboardData.items.add(new File([Uint8Array.from(png, c => c.charCodeAt(0))], "draft.png", { type: "image/png" }));
    el.dispatchEvent(new ClipboardEvent("paste", { bubbles: true, clipboardData }));
  });
  const image = restarted.getByTestId("attachments").getByAltText("draft.png");
  const original = await image.getAttribute("src");
  assert.match(original, /^data:image\/png;base64,/);
  await composer.fill("차단 해제 후 직접 전송할 초안");
  // 거절이 오기 전에 떠나면 이 입력창의 카드는 볼 수 없다. 알림이 대화와 까닭을 말하고 초안은 남는다.
  let refuse;
  refuseAfter = new Promise(resolve => { refuse = resolve; });
  await restarted.getByTestId("composer-send").click();
  await restarted.getByTestId("remote-thread-entry").first().click();
  await restarted.waitForFunction(() => document.querySelector("[data-testid=composer-input]")?.value === "");
  refuse();
  await restarted.locator(".toast").filter({ hasText: "대화의 요청이 실패했습니다. 다른 목표 확인 필요" }).waitFor();
  refuseAfter = null;
  await restarted.getByTestId("nav-back").click();
  assert.equal(await composer.inputValue(), "차단 해제 후 직접 전송할 초안");
  await restarted.getByTestId("composer-send").click();
  const notice = restarted.getByTestId("blocked-send");
  await notice.filter({ hasText: "다른 대화에서 실행 중" }).waitFor();
  assert.match(await notice.innerText(), /외부 실행 종료 확인 필요/);
  assert.ok(await restarted.getByTestId("composer-send").isDisabled());
  await composer.press("Enter");
  await notice.getByRole("button", { name: "해당 작업 열기" }).click();
  const end = restored.getByRole("button", { name: "외부 실행 종료 확인" });
  await end.waitFor();
  assert.equal(await image.count(), 0);
  assert.ok(await restored.getByRole("button", { name: "검증 통과 확인" }).isDisabled());
  await end.click();
  await end.waitFor({ state: "detached" });
  assert.equal(writes.at(-1).id, "other");
  await restored.getByRole("button", { name: "작성하던 대화로 돌아가기" }).click();
  await restarted.locator('[data-testid="composer-send"]:enabled').waitFor();
  assert.equal(await composer.inputValue(), "차단 해제 후 직접 전송할 초안");
  assert.equal(await image.getAttribute("src"), original);
  assert.equal(manualAttempts, 1);

  const longPlan = Array.from({ length: 32 }, (_, i) => ({
    ...tasks[0], id: "T" + (i + 1), title: "세부 작업 " + (i + 1),
  }));
  goals = [{ ...goals[0], threadId: writes[0].threadId, id: "long", approved: false,
    revision: 1, phase: "review", tasks: longPlan, goal: "긴 계획 편집" }];
  announce();
  await restored.getByRole("heading", { name: "긴 계획 편집" }).waitFor();
  assert.equal(await restored.locator(".goal-steps > li").count(), 32);
  assert.ok(await restored.getByRole("button", { name: "계획 승인 및 실행" }).evaluate(el => el.getBoundingClientRect().bottom <= window.innerHeight), "a long plan does not push the next move away");
  await restored.getByRole("button", { name: "계획 수정", exact: true }).click();
  await restored.evaluate(el => { el.style.height = "360px"; });
  assert.ok(await reachable(restored.getByRole("button", { name: "수정 저장" })), "saving stays in view while the fields scroll");
  await restored.evaluate(el => el.style.removeProperty("height"));
  await restored.getByLabel("편집할 단계").selectOption("T16");
  assert.equal(await restored.locator(".goal-fields").count(), 1);
  await restored.getByLabel("T16 · 작업명").fill("검수");
  await restored.getByLabel("계획 변경 이유").fill("검수 범위 구체화");
  await toggleGoals(restarted);
  await restored.waitFor({ state: "detached" });
  await toggleGoals(restarted);
  await restored.getByLabel("편집할 단계").selectOption("T16");
  assert.equal(await restored.getByLabel("T16 · 작업명").inputValue(), "검수", "closing the panel keeps the plan edit");
  assert.equal(await restored.getByLabel("계획 변경 이유").inputValue(), "검수 범위 구체화");
  gateway.disconnectClients();
  await restored.getByRole("alert").filter({ hasText: "연결 끊김" }).waitFor();
  assert.ok(await restored.getByRole("button", { name: "수정 저장" }).isDisabled(), "a lost connection locks the plan editor");
  await restored.getByRole("alert").waitFor({ state: "detached" });
  await restored.locator("fieldset:enabled").first().waitFor();
  assert.equal(await restored.getByLabel("T16 · 작업명").inputValue(), "검수", "a reconnect keeps the plan edit");
  editRefused = true;
  await restored.getByRole("button", { name: "수정 저장" }).click();
  await restored.getByRole("alert").filter({ hasText: "모의 저장 거절" }).waitFor();
  assert.equal(await restored.getByLabel("T16 · 작업명").inputValue(), "검수", "a refused edit keeps what the person wrote");
  editRefused = false;
  await restored.getByRole("button", { name: "수정 저장" }).click();
  await restored.getByTestId("goal-plan-changes").waitFor();
  const edited = writes.at(-1).tasks;
  assert.deepEqual(edited, longPlan.map(task => task.id === "T16" ? { ...task, title: "검수" } : task));
  // 고치는 동안 목표가 바뀌면 쓰던 글은 남고 저장만 막힌다. 고친 것이 없으면 새 계획으로 돌아간다.
  const saved = writes.length;
  await restored.getByRole("button", { name: "계획 수정", exact: true }).click();
  await restored.getByLabel("T1 · 작업명").fill("쓰던 작업명");
  change({ revision: 3 });
  await restored.getByRole("alert").filter({ hasText: "그사이에 목표가 바뀌어" }).waitFor();
  assert.equal(await restored.getByLabel("T1 · 작업명").inputValue(), "쓰던 작업명");
  assert.ok(await restored.getByRole("button", { name: "수정 저장" }).isDisabled());
  await restored.getByRole("button", { name: "수정 취소" }).click();
  await restored.getByRole("button", { name: "계획 수정", exact: true }).click();
  await restored.getByLabel("T1 · 작업명").waitFor();
  change({ revision: 4 });
  await restored.getByLabel("T1 · 작업명").waitFor({ state: "detached" });
  assert.equal(writes.length, saved);
  assert.equal(await composer.inputValue(), "차단 해제 후 직접 전송할 초안");
  // 근거, 보고, 질문이 길어도 단추 줄은 보인다.
  const many = Array.from({ length: 24 }, (_, i) => `긴 완료 기준 ${i + 1} · ` + "확인할 내용 ".repeat(12));
  const reviewed = structuredClone(goals);
  await restored.evaluate(el => { el.style.height = "420px"; });
  goals = [{ ...reviewed[0], revision: 20, phase: "verify", approved: true, processUnconfirmed: false, pendingEvidence: false, turnBlock: undefined,
    reason: "긴 근거 확인", report: "긴 보고\n".repeat(200), tasks: [{ ...longPlan[0], acceptanceCriteria: many }, ...longPlan.slice(1)] }];
  announce();
  await restored.locator(".goal-reason").getByText("긴 근거 확인").waitFor();
  assert.ok(await restored.getByTestId("goal-next").evaluate(el => el.scrollHeight > el.clientHeight), "the evidence itself scrolls");
  assert.ok(await reachable(restored.getByRole("button", { name: "검증 통과 확인" })));
  await restored.getByRole("button", { name: "보고 보기" }).click();
  for (const name of ["검증 통과 확인", "보완 요청", "보고 접기"]) assert.ok(await reachable(restored.getByRole("button", { name })), name);
  goals = [{ ...goals[0], revision: 21, phase: "blocked", reason: "결정 대기", decisionQuestion: "긴 질문 ".repeat(200) }];
  announce();
  await restored.getByRole("button", { name: "답변하고 계속" }).waitFor();
  assert.ok(await reachable(restored.getByRole("button", { name: "답변하고 계속" })));
  await restored.evaluate(el => el.style.removeProperty("height"));
  // #4465: original done → unknown process end → explicit termination → unavailable file evidence.
  unavailableFilesScenario = true;
  goals = [{ ...reviewed[0], revision: 30, phase: "verify", approved: true, auto: false, planVersion: 3, sequence: 4,
    index: 0, hasActive: false, processUnconfirmed: true, pendingEvidence: false, verification: null,
    decisionQuestion: undefined, reason: "외부 실행 종료 확인 필요",
    tasks: [{ ...longPlan[0], id: "T1", acceptanceCriteria: [...userFileConfirmation.userConfirmedFiles[0].criteria, "직접 결과 검토"] }] }];
  announce();
  await restored.getByRole("button", { name: "외부 실행 종료 확인", exact: true }).click();
  const manualFiles = restored.getByRole("button", { name: "미검증 파일 직접 확인", exact: true });
  await manualFiles.waitFor();
  assert.equal(await manualFiles.isEnabled(), true);
  assert.equal(await restored.getByRole("button", { name: "검증 통과 확인", exact: true }).count(), 0);
  const machine = structuredClone(goals[0].verification);
  await manualFiles.click();
  await restored.getByTestId("goal-user-file-confirmation").waitFor();
  assert.match(restartedConfirms.at(-1), /기계 검증은 ‘확인 불가’로 남고/);
  assert.match(restartedConfirms.at(-1), /나머지 완료 기준도 모두 충족/);
  assert.deepEqual(goals[0].verification, machine);
  assert.deepEqual(writes.at(-1), { action: "confirm", id: goals[0].id, revision: 30, confirmed: true, unavailableConfirmed: true });
  assert.equal(await restored.getByRole("progressbar").getAttribute("aria-label"), "사용자 직접 확인을 포함한 완료");
  await restored.getByTestId("goal-user-file-confirmation").getByText(/사용자 직접 확인한 파일 조건/).click();
  assert.match(await restored.getByTestId("goal-user-file-confirmation").innerText(), /file:result.txt/);
  unavailableFilesScenario = false;
  goals = reviewed;
  announce();
  await restored.getByRole("button", { name: "계획 승인 및 실행" }).waitFor();
  await restarted.getByRole("group", { name: "입력 방식" }).getByRole("button", { name: "목표", exact: true }).click();
  const copyDraft = restarted.getByTestId("goal-input");
  await copyDraft.fill("선택한 목표만");
  const beforeCopy = writes.length;
  await copyDraft.press("Control+Enter");
  await restarted.getByRole("button", { name: "새 대화에서 목표 만들기" }).click();
  const create = restarted.getByRole("dialog", { name: "새 대화에서 목표 만들기" });
  const choice = create.getByRole("checkbox");
  assert.ok(!await choice.isChecked());
  await choice.check();
  await create.getByRole("combobox").selectOption("win");
  assert.match(await create.innerText(), /샌드박스 없이/);
  await create.getByRole("button", { name: "새 대화 만들기" }).click();
  await create.waitFor({ state: "detached" });
  await restarted.getByRole("button", { name: "계획 요청" }).waitFor();
  assert.equal(starts.length, 1);
  assert.deepEqual(starts[0], { akraToolHost: "win" });
  assert.equal(await copyDraft.inputValue(), "선택한 목표만");
  await restarted.getByRole("group", { name: "입력 방식" }).getByRole("button", { name: "대화", exact: true }).click();
  assert.equal(await composer.inputValue(), "");
  assert.equal(writes.length, beforeCopy);
  assert.equal(manualAttempts, 1);
  // 이 PC 의 스레드 없이 목표만 있는 사람에게 맡긴 일이 없다고 말하지 않는다.
  noThreads = true;
  await gateway.disconnectClients();
  await restarted.getByText("아직 대화가 없습니다.", { exact: false }).waitFor();
  await restarted.getByRole("button", { name: /현황판/ }).click();
  await restarted.getByTestId("fleet-total").getByText(/할 일/).waitFor();
  assert.equal(await restarted.getByTestId("fleet-unused").count(), 0);
  console.log("PASS Plan 40 restores verified progress, recovery history and stop after Desktop and fake Gateway restart");
} finally {
  if (app) await closeApp(app);
  if (gateway) await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
