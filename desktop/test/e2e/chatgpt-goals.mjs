// Plan 40. Test the UI against isolated synthetic responses, without any real model or publication.
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import * as fake from "../fake-gateway/fakeGateway.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const endpoint = fake.uniqueTestEndpoint();
const host = "chatgpt-poc";
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-goals-"));
const writes = [];
const publications = [];
const tasks = Array.from({ length: 8 }, (_, i) => ({
  id: "T" + (i + 1), title: ["Diff 구조 분석", "Diff 표시 개선", "회귀 시험"][i] ?? "작업 " + (i + 1),
  dependsOn: i ? ["T" + i] : [], scope: "Diff 화면과 관련 시험", deliverables: ["단계별 확인 기록"],
  acceptanceCriteria: [i === 3 ? "ci-check:17:Dev Gate" : "회귀 검증"],
}));
let goals = [];
let authState = "loginRequired";
function record(kind, message) {
  goals[0].events.push({ at: Date.now(), kind, message });
}
const gatewayOptions = {
  hosts: [host], dots: [], chats: [],
  appServer(method, params) {
    if (method === "goal/readiness") return { result: { state: authState } };
    if (method === "toolHost/list") return { result: { data: [{ id: "win", label: "Windows", location: "local" }], defaultToolHost: "win" } };
    if (method === "goal/publish") {
      publications.push(params);
      return { result: { preview: "공개할 작업 목록", urls: [],
        links: params.confirmed ? [
          { taskId: null, number: 11, url: "https://github.com/example/app/issues/11" },
          { taskId: "T2", number: 25, url: "https://github.com/example/app/issues/25" },
        ] : [] } };
    }
    if (method !== "goal/control") return;
    if (params.action !== "list") writes.push(params);
    if (params.action === "plan") {
      goals = [{
        id: "g", revision: 1, threadId: params.threadId, goal: params.goal, phase: "review", backend: host,
        host: "tunnel-win", reason: "계획 확인", tasks, index: 0, resumes: 0, calls: 0, available: false,
        startedAt: Date.now(), progressAt: Date.now(), events: [{ at: Date.now(), message: "등록" }],
      }];
    }
    if (params.action === "edit") Object.assign(goals[0], {
      revision: 2, tasks: params.tasks, planBeforeEdit: tasks, planChangeReason: params.reason,
    });
    if (params.action === "approve") Object.assign(goals[0], {
      revision: 3, phase: "running", index: 3, reason: "진행 중", hasActive: true, planBeforeEdit: null, approved: true,
      available: true, calls: 1, toolAt: Date.now() - 1_500, toolRunning: true,
      toolReceipt: { state: "localAdvisory", observedAt: Date.now() - 500 },
      answerProgressAt: Date.now() - 1000, artifactChange: "changed",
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
    if (params.action === "stop") Object.assign(goals[0], {
      revision: goals[0].revision + 1, phase: "stopped", reason: "직접 중지한 작업", hasActive: false,
      recovery: { state: "stopped", nextAction: "none", canStop: false },
    });
    return { result: { goals } };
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
  page.on("dialog", dialog => void dialog.accept());
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().waitFor();
  assert.equal(await page.getByTestId("goal-panel").count(), 0);
  await page.getByTestId("settings-open").click();
  await page.getByTestId("settings-remote-write-" + host).check();
  await page.getByTestId("settings").getByTitle("닫기").click();
  await page.getByTestId("remote-thread-entry").first().click();
  const panel = page.getByTestId("goal-panel");
  const click = name => panel.getByRole("button", { name, exact: true }).click();
  await panel.locator(".goal-toggle").click();
  await panel.getByTestId("goal-input").fill("Diff 가독성 개선");
  await panel.getByTestId("goal-auth-readiness").getByText("ChatGPT 로그인 필요").waitFor();
  assert.equal(await panel.getByRole("button", { name: "계획 요청", exact: true }).isDisabled(), true);
  assert.equal(writes.length, 0);
  authState = "ready";
  await click("인증 상태 재확인");
  await click("계획 요청");
  await panel.getByText("Diff 구조 분석", { exact: false }).waitFor();
  await panel.getByText("산출물", { exact: true }).first().waitFor();
  await click("계획 수정");
  await panel.getByLabel("T1 · 작업명").fill("테스트 준비");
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
  await click("인증 상태 재확인");
  await panel.getByTestId("goal-auth-readiness").getByText("기존 실행 계정과 불일치").waitFor();
  assert.equal(await panel.getByRole("button", { name: "계획 승인 및 실행" }).isDisabled(), true);
  authState = "ready";
  await click("인증 상태 재확인");
  await panel.getByTestId("goal-auth-readiness").getByText("ChatGPT 계정 확인 완료").waitFor();
  await panel.getByRole("button", { name: "계획 승인 및 실행" }).evaluate(button => {
    button.click();
    button.click();
  });
  await panel.getByTestId("goal-progress").filter({ hasText: "37.5%" }).waitFor();
  await panel.getByTestId("goal-tool-receipt").filter({ hasText: "로컬 Tunnel 도구 기록 · 참고용" }).waitFor();
  await panel.getByText("이 PC Tunnel 연결 미확인").waitFor();
  await panel.getByText("외부 명령 실행 관측").waitFor();
  await panel.getByText("지정 파일 변경 확인").waitFor();
  await panel.getByText("마지막 의미 있는 진척", { exact: false }).waitFor();
  assert.equal(writes[2].revision, 2);
  assert.equal(writes[1].tasks[0].title, "테스트 준비");
  assert.equal(writes[1].tasks[0].scope, "Diff 렌더링 조사");
  assert.ok(writes[0].requestId && writes[0].threadId);
  assert.equal(writes[0].backendId, host);
  if (process.env.AKRA_QA_SCREENSHOT) {
    await panel.evaluate(element => { element.scrollTop = 0; });
    await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT });
  }
  await click("일시정지");
  await panel.getByRole("button", { name: "작업 중단", exact: true }).waitFor();
  assert.equal(await panel.getByRole("button", { name: "목표 취소", exact: true }).count(), 0);
  await panel.getByText("GitHub 이슈 발행 · 선택 사항").click();
  await panel.getByLabel("GitHub 저장소").fill("example/app");
  await panel.getByRole("checkbox", { name: "T2 · Diff 표시 개선" }).check();
  assert.equal(await panel.getByRole("button", { name: "미리 보기" }).isDisabled(), true);
  await panel.getByRole("checkbox", { name: "T1 · 테스트 준비" }).check();
  await panel.getByLabel("T2 기존 이슈 번호").fill("25");
  await click("미리 보기");
  await panel.getByText("공개할 작업 목록").waitFor();
  assert.deepEqual(publications.map(item => item.confirmed), [false]);
  assert.deepEqual(publications[0].selection, { tasks: [{ taskId: "T1" }, { taskId: "T2", issueNumber: 25 }] });
  await panel.getByLabel("GitHub 저장소").fill("new/app");
  assert.equal(await panel.getByText("이슈 발행 확인").count(), 0);
  await panel.getByLabel("GitHub 저장소").fill("example/app");
  await click("미리 보기");
  await click("이슈 발행 확인");
  await panel.getByRole("button", { name: "T2 · #25" }).waitFor();
  assert.deepEqual(publications[2].selection, publications[0].selection);
  await click("재개");
  await panel.getByText("전송 여부 확인 중").waitFor();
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
  await panel.getByText("원격 호스트의 도구 관측 미지원", { exact: true }).waitFor();
  record("followup", "미완료 조건 확인 · 이어가기 1회 예약");
  Object.assign(goals[0], {
    revision: 7, phase: "uncertain", reason: "이어가기 뒤 동일 요청 확인 중", resumes: 1,
    recovery: { state: "stalled", nextAction: "observe", canStop: true },
  });
  await panel.getByText("이어가기 후 진척 미확인", { exact: true }).waitFor();
  assert.match(await panel.getByTestId("goal-progress").innerText(), /37\.5%/);
  await panel.getByTestId("goal-timeline").locator("summary").click();
  await panel.getByTestId("goal-timeline").getByText("재연결", { exact: true }).waitFor();
  await panel.getByTestId("goal-timeline").getByText("후속 요청", { exact: true }).waitFor();
  await panel.getByTestId("goal-timeline").getByText("전송", { exact: true }).waitFor();
  const additional = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu()?.getMenuItemById("new-window")?.click());
  const second = await additional;
  await second.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor();
  await second.getByTestId("remote-thread-entry").first().click();
  const reopened = second.getByTestId("goal-panel");
  await reopened.locator(".goal-toggle").click();
  await reopened.getByText("이어가기 후 진척 미확인", { exact: true }).waitFor();
  await reopened.getByTestId("goal-timeline").locator("summary").click();
  await reopened.getByTestId("goal-timeline").getByText("후속 요청", { exact: true }).waitFor();
  Object.assign(goals[0], {
    revision: 8, phase: "verify", reason: "검증 자료 대기", hasActive: false, pendingEvidence: true,
    report: "회귀 시험 결과 대기",
    verification: { taskId: "T4", attempt: 5, status: "pending", source: { githubRepository: "example/app" },
      nextCheckAt: Date.now() + 60_000, criteria: [{ index: 0, source: "githubCheck", status: "pending" }] },
  });
  record("verification", "검증 자료 대기");
  await reopened.getByText("GitHub CI · ci-check:17:Dev Gate", { exact: false }).waitFor();
  assert.equal(await reopened.getByRole("button", { name: "검증 통과 확인" }).isDisabled(), true);
  await reopened.getByRole("button", { name: "검증 근거 보기" }).click();
  await reopened.getByRole("button", { name: "CI 검증 열기" }).waitFor();
  if (process.env.AKRA_QA_TIMELINE_SCREENSHOT) {
    await reopened.getByTestId("goal-timeline").getByText("검증", { exact: true }).waitFor();
    await reopened.getByTestId("goal-timeline").screenshot({ path: process.env.AKRA_QA_TIMELINE_SCREENSHOT });
  }
  Object.assign(goals[0], { revision: 9, phase: "running", reason: "상태 확인 중", hasActive: true, pendingEvidence: false });
  second.on("dialog", dialog => void dialog.accept());
  await reopened.getByRole("button", { name: "작업 중단", exact: true }).click();
  await reopened.getByRole("status").filter({ hasText: "직접 중지한 작업" }).waitFor();
  await panel.getByRole("status").filter({ hasText: "직접 중지한 작업" }).waitFor();
  assert.deepEqual(writes.map(item => item.action), ["plan", "edit", "approve", "pause", "resume", "stop"]);
  assert.ok(!gateway.receivedMethods.includes("goal/control") && !gateway.remoteReceivedMethods.includes("turn/start"));
  await app.close();
  app = null;
  await gateway.close();
  gateway = null;

  gateway = await startGateway();
  app = await launch();
  const restarted = await app.firstWindow();
  await restarted.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await restarted.getByTestId("remote-thread-entry").first().click();
  const restored = restarted.getByTestId("goal-panel");
  await restored.locator(".goal-toggle").click();
  await restored.getByRole("status").filter({ hasText: "직접 중지한 작업" }).waitFor();
  assert.match(await restored.getByTestId("goal-progress").innerText(), /37\.5%/);
  await restored.getByText("자동 재개 1회", { exact: true }).waitFor();
  await restored.getByTestId("goal-timeline").locator("summary").click();
  await restored.getByTestId("goal-timeline").getByText("후속 요청", { exact: true }).waitFor();
  Object.assign(goals[0], {
    revision: 11, phase: "blocked", reason: "인계 대상 대화 확인 필요",
    handoff: { stage: "unconfirmed", to: "synthetic-empty-room" },
  });
  await restored.getByText("대상 대화의 실행권 미확인", { exact: true }).waitFor();
  assert.equal(await restored.getByRole("button", { name: "재개", exact: true }).count(), 0);
  assert.equal(await restored.getByRole("button", { name: "인계 대상 대화 열기" }).count(), 1);
  assert.deepEqual(writes.map(item => item.action), ["plan", "edit", "approve", "pause", "resume", "stop"]);
  assert.deepEqual(publications.map(item => item.confirmed), [false, false, true]);
  assert.ok(!gateway.receivedMethods.includes("goal/control") && !gateway.remoteReceivedMethods.includes("turn/start"));
  console.log("PASS Plan 40 restores verified progress, recovery history and stop after Desktop and fake Gateway restart");
} finally {
  if (app) {
    const exited = new Promise(resolve => app.process().once("exit", resolve));
    for (const win of app.windows()) await win.close();
    await Promise.race([exited, new Promise(resolve => setTimeout(resolve, 10_000))]);
  }
  if (gateway) await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
