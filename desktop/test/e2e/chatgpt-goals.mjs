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
  acceptanceCriteria: ["회귀 검증"],
}));
let goals = [];
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  hosts: [host], dots: [], chats: [],
  appServer(method, params) {
    if (method === "toolHost/list") return { result: { data: [{ id: "win", label: "Windows", location: "local" }], defaultToolHost: "win" } };
    if (method === "goal/publish") {
      publications.push(params);
      return { result: { preview: "공개할 작업 목록", urls: [] } };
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
      revision: 3, phase: "running", index: 3, reason: "진행 중", hasActive: true, planBeforeEdit: null,
      available: true, calls: 1, toolAt: Date.now() - 1_500, toolRunning: true,
      toolReceipt: { state: "localAdvisory", observedAt: Date.now() - 500 },
      answerProgressAt: Date.now() - 1000, artifactChange: "changed",
    });
    if (params.action === "pause") Object.assign(goals[0], { revision: 4, phase: "paused", hasActive: true, reason: "직접 중지" });
    if (params.action === "resume") Object.assign(goals[0], {
      revision: 5, phase: "uncertain", reason: "전송 여부 확인 중", available: false,
      toolReceipt: { state: "expired", expiresAt: Date.now() - 5 },
      recovery: { state: "pageDisconnected", nextAction: "observe", pageObservedAt: Date.now() - 2000,
        nextCheckAt: Date.now() - 500, canStop: true },
    });
    return { result: { goals } };
  },
});

const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData, AKRA_HOME: userData, AKRA_TUNNEL_HOME: userData };
delete env.ELECTRON_RUN_AS_NODE;
const app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"),
  args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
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
  await click("계획 승인 및 실행");
  await panel.getByTestId("goal-progress").filter({ hasText: "37.5%" }).waitFor();
  await panel.getByTestId("goal-tool-receipt").filter({ hasText: "로컬 Tunnel 도구 기록 · 참고용" }).waitFor();
  await panel.getByText("이 PC Tunnel 연결 미확인").waitFor();
  await panel.getByText("외부 명령 실행 관측").waitFor();
  await panel.getByText("지정 파일 변경 확인").waitFor();
  assert.equal(writes[2].revision, 2);
  assert.equal(writes[1].tasks[0].title, "테스트 준비");
  assert.equal(writes[1].tasks[0].scope, "Diff 렌더링 조사");
  assert.ok(writes[0].requestId && writes[0].threadId);
  if (process.env.AKRA_QA_SCREENSHOT) {
    await panel.evaluate(element => { element.scrollTop = 0; });
    await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT });
  }
  await click("일시정지");
  await panel.getByRole("button", { name: "작업 중단", exact: true }).waitFor();
  assert.equal(await panel.getByRole("button", { name: "목표 취소", exact: true }).count(), 0);
  await panel.getByText("GitHub 이슈 발행 · 선택 사항").click();
  await panel.getByLabel("GitHub 저장소").fill("example/app");
  await click("미리 보기");
  await panel.getByText("공개할 작업 목록").waitFor();
  assert.deepEqual(publications.map(item => item.confirmed), [false]);
  await panel.getByLabel("GitHub 저장소").fill("new/app");
  assert.equal(await panel.getByText("이슈 발행 확인").count(), 0);
  await click("재개");
  await panel.getByText("전송 여부 확인 중").waitFor();
  await panel.getByTestId("goal-recovery-check").filter({ hasText: "다음 확인 지금" }).waitFor();
  await panel.getByRole("button", { name: "작업 중단", exact: true }).waitFor();
  await panel.getByTestId("goal-tool-receipt").filter({ hasText: "로컬 도구 기록 만료" }).waitFor();
  assert.equal(await panel.getByText("외부 명령 실행 관측").count(), 0);
  assert.equal(await panel.getByRole("button", { name: "재개", exact: true }).count(), 0);
  assert.deepEqual(writes.map(item => item.action), ["plan", "edit", "approve", "pause", "resume"]);
  assert.ok(!gateway.receivedMethods.includes("goal/control") && !gateway.remoteReceivedMethods.includes("turn/start"));
  console.log("PASS Plan 40 review, progress, pause, publication preview and uncertain delivery");
} finally {
  const exited = new Promise(resolve => app.process().once("exit", resolve));
  for (const win of app.windows()) await win.close();
  await Promise.race([exited, new Promise(resolve => setTimeout(resolve, 10_000))]);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
