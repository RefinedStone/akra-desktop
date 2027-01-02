// 화면 시험 (plan 37 C2/D2): 미확인 요청을 종류별 카드로 표시하되 실행·변경 결과는 주장하지 않는다.
// 가짜 Gateway 의 원격 호스트가 shim host 를 대신하고, 항목은 shim 이 만드는 모양(`chatgpt_shim/tools.rs`)이다.
// 실제 ChatGPT, 감사 로그, 모델 턴은 쓰지 않는다. 창은 숨긴 채로 돌린다.
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";
import { acceptConfirms } from "./fixtures/confirm.mjs";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);

const POC_HOST = "chatgpt-poc";
const items = [
  { type: "userMessage", id: "chatgpt-item-user", content: [{ type: "text", text: "Run the tests", text_elements: [] }] },
  {
    type: "mcpToolCall", id: "chatgpt-tool-request-1", server: "Akra Tunnel", tool: "exec_command", status: "inProgress",
    arguments: { cmd: "cargo test" }, result: null, error: null, durationMs: null,
    akraExecution: "chatgptExecutionUnverified", akraNotice: "Sent notice", akraNoticeText: [{ code: "tool_request" }], akraAudit: null, akraRequestKind: "command",
    // plan 37 D1 decision A: the Tunnel's local advisory record of this request.
    akraObservation: { trust: "localAdvisory", outcome: "process_failed", exitCode: 2, durationMs: 3200 },
  },
  {
    type: "mcpToolCall", id: "chatgpt-tool-request-2", server: "connector_other", tool: "exec_command", status: "inProgress",
    arguments: { q: "flaky" }, result: null, error: null, durationMs: null,
    akraExecution: "chatgptExecutionUnverified", akraNotice: "Sent notice", akraNoticeText: [{ code: "tool_request" }], akraAudit: null, akraRequestKind: null,
  },
  {
    type: "mcpToolCall", id: "chatgpt-tool-request-3", server: "Akra Tunnel", tool: "write_file", status: "inProgress",
    arguments: { path: "src/lib.rs", content: "fixture-private-content" }, result: null, error: null, durationMs: null,
    akraExecution: "chatgptExecutionUnverified", akraNotice: "Sent notice", akraNoticeText: [{ code: "tool_request" }], akraAudit: null, akraRequestKind: "fileChange",
  },
  {
    type: "mcpToolCall", id: "chatgpt-tool-request-legacy", server: "Akra Tunnel", tool: "write_file", status: "inProgress",
    arguments: null, result: null, error: null, durationMs: null,
    akraExecution: "chatgptExecutionUnverified", akraNotice: "옛 Gateway 가 저장한 안내입니다.", akraAudit: null,
  },
  { type: "agentMessage", id: "chatgpt-item-answer", text: "One test failed." },
];
const readThread = ({ threadId }) => ({
  thread: {
    id: threadId, sessionId: threadId, preview: "Run the tests", ephemeral: false, modelProvider: "chatgpt",
    createdAt: 1764896400, updatedAt: 1764896410, status: { type: "idle" }, cwd: "/", cliVersion: "akra-chatgpt-shim/0",
    source: "appServer", name: null,
    turns: [{ id: "chatgpt-turn-1", items, status: "completed", startedAt: 1764896400, completedAt: 1764896410, durationMs: 10000, error: null }],
  },
  model: "chatgpt-thinking", modelProvider: "chatgpt", cwd: "/", approvalPolicy: "never", approvalsReviewer: "user",
  sandbox: { type: "externalSandbox" },
});

const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  hosts: [POC_HOST], dots: [], chats: [], readThread,
});
// 설정을 사용자의 실제 앱 데이터 폴더와 `~/.akra` 에 쓰지 않는다.
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-shim-tool-"));
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData, AKRA_HOME: userData };
delete env.ELECTRON_RUN_AS_NODE;

const failures = [];
const check = (name, ok) => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}`);
  if (!ok) failures.push(name);
};

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  await acceptConfirms(page);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().waitFor({ timeout: 15_000 });
  await page.getByTestId("settings-open").click();
  const pocSwitch = page.getByTestId(`settings-remote-write-${POC_HOST}`);
  await pocSwitch.waitFor({ timeout: 10_000 });
  await pocSwitch.check();
  await page.getByTestId("settings").getByTitle("닫기").click();

  const pocSection = page.locator(`[data-testid="remote-host"][data-host="${POC_HOST}"]`);
  await pocSection.getByTestId("remote-thread-entry").first().click();
  await page.getByTestId("remote-source").waitFor({ timeout: 10_000 });
  const tools = page.getByTestId("item-tool");
  // The activity may be collapsed because no failed execution is asserted.
  if (!await tools.count()) {
    const activity = page.getByTestId("item-activity").first();
    await activity.waitFor({ timeout: 10000 });
    await activity.locator(".activity-summary").click();
  }
  await tools.first().waitFor({ timeout: 10_000 });
  const command = page.getByTestId("item-command");
  const file = page.getByTestId("item-file-change");
  check("command, file change, foreign same-name and legacy requests have correct cards", (await command.count()) === 1 && (await file.count()) === 1 && (await tools.count()) === 2);
  const cards = [command, file, tools.nth(0), tools.nth(1)];
  check("all requests stay unverified", (await Promise.all(cards.map(async card =>
    (await card.getAttribute("data-status")) === "unknown"))).every(Boolean));
  check("only the observed request shows a reference result instead of the unverified badge",
    (await command.getByTestId("step-advisory").innerText()) === "참고: 실패"
    && !(await command.innerText()).includes("실행 미확인")
    && (await Promise.all(cards.slice(1).map(async card => (await card.innerText()).includes("실행 미확인")
      && await card.getByTestId("step-advisory").count() === 0))).every(Boolean));
  check("request card labels are distinct", (await command.locator(".step-verb").innerText()) === "명령"
    && (await file.locator(".step-verb").innerText()) === "파일 변경");
  // Exercise the actual CSS in a narrower conversation viewport; no one-line label
  // should overlap the ellipsized tool name or the unverified badge.
  await page.setViewportSize({ width: 900, height: 800 });
  const fits = await file.locator(".step-line").evaluate(el => {
    const verb = el.querySelector(".step-verb");
    const code = el.querySelector("code");
    const badge = el.querySelector(".badge");
    const range = document.createRange();
    range.selectNodeContents(verb);
    const rects = [...range.getClientRects()];
    const v = verb.getBoundingClientRect(), c = code.getBoundingClientRect(), b = badge.getBoundingClientRect();
    return rects.length === 1 && rects[0].right <= v.right + 1 && v.right <= c.left + 1
      && c.right <= b.left + 1 && b.right <= el.getBoundingClientRect().right + 1;
  });
  check("file change label remains on one line without overlap in narrow view", fits);
  const activitySummary = await page.getByTestId("item-activity").first().locator(".activity-summary").innerText();
  check("collapsed activity counts requests rather than executions", activitySummary.includes("명령 요청 1개")
    && activitySummary.includes("파일 변경 요청 1회") && activitySummary.includes("실행 미확인") && !activitySummary.includes("개 실행"));
  for (const card of cards) await card.locator(".step-line").click();
  const detail = await page.getByTestId("item-activity").first().innerText();
  check("request notice does not assert execution", detail.includes("실행 여부와 결과는 확인되지 않았습니다") && !detail.includes("Sent notice"));
  check("the stored notice of an older Gateway stays as it is", detail.includes("옛 Gateway 가 저장한 안내입니다."));
  check("the reference result is labeled as an unverified Tunnel record", detail.includes("Tunnel 기록 (참고용, 검증 안 됨): 실패 · 종료 코드 2"));
  check("no fake output, file patch or review action", !detail.includes("종료 코드 7") && !detail.includes("src/lib.rs")
    && !detail.includes("fixture-private-content") && await file.locator(".step-review").count() === 0);
  const requestedArguments = page.getByTestId("step-request-arguments");
  check("details do not render arguments before the user reveals them", await requestedArguments.count() === 0);
  check("a request without recorded arguments has no reveal button",
    await tools.nth(1).getByRole("button", { name: "요청 인자 보기", exact: true }).count() === 0);
  await command.getByRole("button", { name: "요청 인자 보기", exact: true }).click();
  check("the command shows only its recorded request arguments and keeps its execution state",
    await requestedArguments.count() === 1 && JSON.parse(await command.getByTestId("step-request-arguments").innerText()).cmd === "cargo test"
    && await command.getAttribute("data-status") === "unknown");
  await command.getByRole("button", { name: "요청 인자 숨기기", exact: true }).click();
  check("hiding removes the rendered request values", await requestedArguments.count() === 0);
  await file.getByRole("button", { name: "요청 인자 보기", exact: true }).click();
  const fileArguments = JSON.parse(await file.getByTestId("step-request-arguments").innerText());
  check("the file request exposes its recorded input without a review action",
    fileArguments.path === "src/lib.rs" && fileArguments.content === "fixture-private-content"
    && await file.locator(".step-review").count() === 0);
  await file.locator(".step-line").click();
  await file.locator(".step-line").click();
  check("reopening a card leaves its arguments hidden", await requestedArguments.count() === 0);
  check("the answer follows the tool calls", (await page.getByTestId("turn").last().innerText()).includes("One test failed."));
  const group = page.getByTestId("item-activity").first().locator(".activity-summary");
  const setDetail = async label => {
    await page.getByTestId("settings-open").click();
    await page.getByTestId("settings-conversation-detail").getByRole("button",{name:label,exact:true}).click();
    await page.getByTestId("settings").getByTitle("닫기").click();
  };
  await setDetail("자세히");
  await command.getByText("Tunnel 기록 (참고용, 검증 안 됨): 실패 · 종료 코드 2",{exact:false}).waitFor();
  check("detailed view opens tool results while keeping protected request arguments hidden",
    (await group.getAttribute("aria-expanded")) === "true"
    && (await command.locator(".step-line").getAttribute("aria-expanded")) === "true"
    && await requestedArguments.count() === 0 && !(await file.innerText()).includes("fixture-private-content"));
  await file.locator(".step-line").click();
  check("a detailed tool card can still be collapsed", (await file.locator(".step-line").getAttribute("aria-expanded")) === "false");
  await group.click();
  await setDetail("보통");
  check("normal view collapses the completed group", (await group.getAttribute("aria-expanded")) === "false");
  check("view switches send no model requests", ![...gateway.receivedMethods, ...gateway.remoteReceivedMethods].some(method => method === "turn/start" || method === "turn/steer"));
  if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT, animations: "disabled" });
} catch (error) {
  check(`flow finished without error (${String(error).split("\n")[0]})`, false);
} finally {
  // 창을 닫으면 앱이 끝난다. app.close() 는 쓰지 않는다 (P2 기록 참고).
  const exited = new Promise((resolve) => app.process().once("exit", resolve));
  for (const window of app.windows()) await window.close();
  await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 10_000))]);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(failures.length === 0 ? 0 : 1);
