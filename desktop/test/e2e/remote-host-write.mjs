// 화면 시험 (plan 37 A2): 원격 호스트 하나에 제한된 쓰기를 허용한다. 실제 ChatGPT, 클라우드, 모델 턴은 쓰지 않는다.
// 가짜 Gateway 의 원격 호스트가 shim host 를 대신한다. 설정은 기본이 꺼짐이고 Dots 와 따로 켠다. 켜면 그 호스트의
// 보기에 출처 배너, 입력창, 새 대화가 있고 thread/start, turn/start, turn/interrupt 가 원격 호스트로 간다. steer 는
// 보내지 않는다. Dots 클라우드 호스트는 그대로 읽기 전용이다. 창은 숨긴 채로 돌린다.
// C3: PoC 호스트만 ChatGPT 도구 승인 카드(elicitation)에 답한다. 다른 원격 호스트와 Dots 클라우드는 거절한다.
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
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
const SECOND_HOST = "chatgpt-poc-second";
const THREAD_ID = "01a1abfb-8f0a-7581-a8e4-c2953347f470";
// shim 이 보내는 모양이다 (crates/outbound/src/adapter/outbound/chatgpt_shim/wire.rs `tool_approval_request`).
const toolApproval = (id) => ({ id, method: "mcpServer/elicitation/request", params: {
  threadId: THREAD_ID, turnId: "turn-c3", serverName: "Akra Tunnel", environmentId: null, mode: "form", _meta: null,
  message: "Sent lead\n\nls -la\n\nSent note", akraMessage: { lead: { code: "call_tool", values: ["Akra Tunnel", "Run command"] }, details: "ls -la", note: { code: "card_answer" } },
  requestedSchema: { type: "object", properties: {} } } });
const repliesTo = (id) => gateway.serverRequestReplies.filter((reply) => reply.requestId === id);
async function waitForReply(id) {
  const deadline = performance.now() + 10_000;
  while (repliesTo(id).length === 0 && performance.now() < deadline) await new Promise(resolve => setTimeout(resolve, 25));
  return repliesTo(id);
}
// Plan 38: the PoC host lists tool hosts and binds the chosen one at thread/start. The reply adds the shim's
// `akraExecution` to the recorded thread/start answer.
const TOOL_HOSTS = { data: [{ id: "win", label: "Windows", location: "local" }, { id: "mac", label: "Mac", location: "remote" }], defaultToolHost: "win" };
// The answer the recording gave to the first request of `method`.
function recordedResult(recording, method) {
  const lines = readFileSync(recording, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(JSON.parse(line).text));
  const request = lines.find((message) => message.method === method);
  return lines.find((message) => message.id === request.id && message.method === undefined).result;
}
const recordedStart = recordedResult(fake.THREAD_START_RECORDING, "thread/start");
const recordedList = recordedResult(fake.APPROVAL_THREAD_LIST_RECORDING, "thread/list");
const toolHostStarts = [];
const turnStarts = [];
// The list can change across a reconnect (Gateway restart) and its answer can be held.
let toolHostList = TOOL_HOSTS;
let holdToolHostList = null;
const createdThreads = new Map();
const appServer = (method, params) => {
  if ((method === "thread/read" || method === "thread/resume") && createdThreads.has(params.threadId)) {
    return { result: { ...recordedStart, thread: createdThreads.get(params.threadId) } };
  }
  if (method === "thread/list" && createdThreads.size > 0 && params.archived !== true) {
    return { result: { ...recordedList, data: [...createdThreads.values(), ...recordedList.data] } };
  }
  if (method === "thread/turns/list" && createdThreads.has(params.threadId)) {
    const turns = createdThreads.get(params.threadId).turns;
    const data = params.sortDirection === "desc" ? turns.toReversed() : turns;
    return { result: { data, nextCursor: null, backwardsCursor: null } };
  }
  if (method === "turn/start" && createdThreads.has(params.threadId)) {
    const id = `${params.threadId}-turn-${createdThreads.get(params.threadId).turns.length + 1}`;
    return { result: { turn: { id, status: "inProgress", error: null, items: [] } } };
  }
  if (method === "toolHost/list") return { result: toolHostList, ...(holdToolHostList ? { replyAfter: holdToolHostList.promise } : {}) };
  if (method !== "thread/start" || !("akraToolHost" in params)) return undefined;
  toolHostStarts.push(params);
  const toolHost = TOOL_HOSTS.data.find((host) => host.id === params.akraToolHost) ?? null;
  const thread = { ...recordedStart.thread, id: `chatgpt-thread-e2e-${toolHostStarts.length}`, turns: [],
    akraExecution: { recorded: true, toolHost, workspace: toolHost?.location === "remote" ? null : "/work/example-app" } };
  createdThreads.set(thread.id, thread);
  return { result: { ...recordedStart, thread } };
};
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING, fake.THREAD_START_RECORDING], {
  hosts: ["cloud", POC_HOST, SECOND_HOST],
  dots: [],
  chats: [],
  appServer,
  onRequest(method, params, host) {
    if (method === "turn/start") turnStarts.push({ host, threadId: params.threadId, input: params.input });
  },
});
// 설정을 사용자의 실제 앱 데이터 폴더와 `~/.akra` 에 쓰지 않는다.
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-remote-write-"));
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData, AKRA_HOME: userData };
delete env.ELECTRON_RUN_AS_NODE;

const failures = [];
const check = (name, ok) => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}`);
  if (!ok) failures.push(name);
};
const sentToLocal = (method) => gateway.receivedMethods.includes(method);
const sentToRemote = (method) => gateway.remoteReceivedMethods.includes(method);

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  await acceptConfirms(page);
  const pocSection = page.locator(`[data-testid="remote-host"][data-host="${POC_HOST}"]`);

  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().waitFor({ timeout: 15_000 });
  check("no remote section is shown by default", (await page.getByTestId("remote-host").count()) === 0);
  check("no remote connection is opened while it is off", gateway.remoteReceivedMethods.length === 0);

  const mod = process.platform === "darwin" ? "Meta" : "Control";
  await page.keyboard.press(mod + "+n");
  const home = page.getByTestId("home");
  await home.getByRole("button", { name: "ChatGPT로 대화" }).waitFor();
  await home.getByRole("button", { name: "목표 시작" }).click();
  const setup = page.getByTestId("settings");
  const write = page.getByTestId(`settings-remote-write-${POC_HOST}`);
  await write.waitFor();
  check("home opens the exact permission without enabling it", !(await write.isChecked()));
  check("the setup does not include similarly named hosts",
    await setup.getByTestId(`settings-remote-write-${SECOND_HOST}`).count() === 0);
  // 내부 이름을 찾는 칸에 적지 않는다. 묶음도 누를 수 있다.
  check("the setup leaves the search empty and the groups usable", (await setup.getByTestId("settings-search").inputValue()) === ""
    && await setup.getByTestId("settings-nav-screen").isEnabled());
  check("the setup starts at the permission", await write.evaluate(el => document.activeElement === el));
  await page.keyboard.press("Tab");
  check("the next tab returns to the dialog close button",
    await setup.getByTitle("닫기").evaluate(el => document.activeElement === el));
  await page.keyboard.press("Shift+Tab");
  check("reverse tab returns to the permission", await write.evaluate(el => document.activeElement === el));
  await setup.getByTestId("settings-nav-notify").click();
  check("a group leaves the setup and goes there", (await setup.locator(".chat-setup").count()) === 0
    && (await setup.locator(".settings-nav [aria-current]").innerText()) === "알림과 전원"
    && await setup.locator('[data-group="notify"]').evaluate((node) => node.getBoundingClientRect().bottom <= node.closest(".settings-body").getBoundingClientRect().bottom + 1));
  await setup.getByTitle("닫기").click();
  for (const name of ["목표", "ChatGPT"]) {
    await page.keyboard.press(mod + "+k");
    const palette = page.getByTestId("palette");
    await palette.locator("input").fill(name);
    await palette.getByRole("button", { name: /목표 시작/ }).waitFor();
    if (name === "ChatGPT") await palette.getByRole("button", { name: /ChatGPT로 대화/ }).waitFor();
    await palette.getByRole("button", { name: /목표 시작/ }).click();
    await write.waitFor();
    check(name + " keeps writing off", !(await write.isChecked()) && gateway.remoteReceivedMethods.length === 0);
    await setup.getByTitle("닫기").click();
  }

  // 설정에는 PoC 호스트의 쓰기 허용만 있다. Dots 클라우드 호스트는 고를 수 없다.
  await page.getByTestId("settings-open").click();
  const pocSwitch = page.getByTestId(`settings-remote-write-${POC_HOST}`);
  await pocSwitch.waitFor({ timeout: 10_000 });
  check("the write switch is off by default", !(await pocSwitch.isChecked()));
  check("the Dots cloud host has no write switch", (await page.getByTestId("settings-remote-write-cloud").count()) === 0);
  await pocSwitch.check();
  await page.getByTestId("settings").getByTitle("닫기").click();

  // Dots 를 켜지 않아도 쓰기를 허용한 호스트만 보인다. 클라우드 호스트와 Dots 구역은 보이지 않는다.
  await pocSection.getByTestId("remote-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 15_000 });
  check("only the allowed host is shown while Dots is off", (await page.getByTestId("remote-host").count()) === 1 && (await page.getByTestId("dots-section").count()) === 0);
  check("the allowed host is marked as limited writes", (await pocSection.innerText()).includes("제한된 쓰기"));

  await home.getByRole("button", { name: "목표 시작" }).click();
  const startGoal = page.getByRole("dialog", { name: "새 대화에서 목표 만들기" });
  await startGoal.getByRole("button", { name: "취소" }).click();
  check("opening the start dialog never submits", !sentToRemote("thread/start") && !sentToRemote("turn/start"));

  // A local transcript is still cached after switching to ChatGPT.
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("review-toggle").click();
  await page.locator('[data-testid="review-location"][title^="이 PC · "][title$="example-app"]').waitFor({ timeout: 10_000 });
  await page.getByTestId("review-toggle").click();

  // 기존 대화를 열면 thread/resume 으로 구독하고 출처 배너와 입력창이 보인다.
  await pocSection.getByTestId("remote-thread-entry").first().click();
  await page.getByTestId("remote-source").waitFor({ timeout: 10_000 });
  const source = await page.getByTestId("remote-source").innerText();
  check("the banner names the host and says Akra approval and sandbox do not apply", source.includes(POC_HOST) && source.includes("sandbox 없이") && source.includes("Akra 자체의 권한 승인이 아닙니다"));
  check("the remote thread is subscribed over the remote connection", sentToRemote("thread/resume") && !sentToRemote("thread/read"));

  // ChatGPT 도구 승인 카드는 thread 의 승인 카드로 보인다. 세션 단위 허용은 없다. 허용은 한 번만 간다.
  gateway.sendServerRequest(POC_HOST, toolApproval("chatgpt-approval-e2e-1"));
  const approvalCard = page.getByTestId("approval");
  await approvalCard.waitFor({ timeout: 10_000 });
  check("the PoC host shows the ChatGPT tool approval card", (await approvalCard.innerText()).includes("Akra Tunnel 의 Run command"));
  check("a tool approval of ChatGPT is an approval, not a question", (await approvalCard.getAttribute("class")) === "approval-card"
    && await page.getByRole("button", { name: "승인으로 이동" }).count() === 1);
  check("the tool approval card has no session-wide allow", (await page.getByTestId("approval-acceptForSession").count()) === 0);
  await page.getByTestId("elicitation-accept").click();
  await approvalCard.waitFor({ state: "detached", timeout: 10_000 });
  await page.waitForTimeout(300);
  const allowed = repliesTo("chatgpt-approval-e2e-1");
  check("Allow once goes to the PoC host exactly once", allowed.length === 1 && allowed[0].host === POC_HOST && allowed[0].result?.action === "accept");

  // Both windows receive a real renderer approval card, using only the fake provider.
  const secondPromise = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu()?.getMenuItemById("new-window")?.click());
  const second = await secondPromise;
  const secondPoc = second.locator(`[data-testid="remote-host"][data-host="${POC_HOST}"]`);
  await second.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await secondPoc.getByTestId("remote-thread-entry").first().click({ timeout: 15_000 });
  await second.getByTestId("remote-source").filter({ hasText: POC_HOST }).waitFor({ timeout: 10_000 });

  const deniedId = "chatgpt-approval-e2e-deny";
  gateway.sendServerRequest(POC_HOST, toolApproval(deniedId));
  await approvalCard.waitFor({ timeout: 10_000 });
  await second.getByTestId("approval").waitFor({ timeout: 10_000 });
  await second.getByTestId("elicitation-decline").click();
  await approvalCard.waitFor({ state: "detached", timeout: 10_000 });
  await second.getByTestId("approval").waitFor({ state: "detached", timeout: 10_000 });
  const denied = await waitForReply(deniedId);
  check("Deny answers the PoC host once and removes the other window's card",
    denied.length === 1 && denied[0].host === POC_HOST && denied[0].result?.action === "decline");

  const resolvedId = "chatgpt-approval-e2e-provider-resolved";
  gateway.sendServerRequest(POC_HOST, toolApproval(resolvedId));
  await approvalCard.waitFor({ timeout: 10_000 });
  await second.getByTestId("approval").waitFor({ timeout: 10_000 });
  gateway.resolveServerRequest(resolvedId);
  await approvalCard.waitFor({ state: "detached", timeout: 10_000 });
  await second.getByTestId("approval").waitFor({ state: "detached", timeout: 10_000 });
  check("provider-side resolution removes both cards without answering", repliesTo(resolvedId).length === 0);
  await second.close();
  check("the retired card never produced a late answer", repliesTo(resolvedId).length === 0 && repliesTo(deniedId).length === 1);
  await page.getByTestId("composer-input").waitFor({ timeout: 10_000 });
  check("there is no fork or compaction control in the remote view", (await page.getByTestId("thread-fork").count()) === 0 && (await page.getByTestId("thread-compaction").count()) === 0);

  // The same recording gives both writable hosts the same thread IDs.
  const composer = page.getByTestId("composer-input");
  await composer.fill("private draft A");
  const initialized = gateway.remoteReceivedMethods.filter(method => method === "initialize").length;
  await page.getByTestId("settings-open").click();
  await page.getByTestId("settings-remote-write-" + SECOND_HOST).check();
  await page.getByTestId("settings").getByTitle("닫기").click();
  const secondSection = page.locator('[data-testid="remote-host"][data-host="' + SECOND_HOST + '"]');
  await secondSection.getByTestId("remote-thread-entry").first().waitFor({ timeout: 15_000 });
  check("enabling another host does not reconnect the existing writable host",
    gateway.remoteReceivedMethods.filter(method => method === "initialize").length === initialized + 1);
  check("host A retains its unsent draft after enabling B", await composer.inputValue() === "private draft A");
  await secondSection.getByTestId("remote-thread-entry").first().click();
  await page.getByTestId("remote-source").filter({ hasText: SECOND_HOST }).waitFor({ timeout: 10_000 });
  check("another writable host still says it does not answer approvals", (await page.getByTestId("remote-source").innerText()).includes("승인 요청에는 답하지 않습니다"));
  gateway.sendServerRequest(SECOND_HOST, toolApproval("chatgpt-approval-e2e-2"));
  await waitForReply("chatgpt-approval-e2e-2");
  await page.waitForTimeout(500);
  check("another writable host refuses the tool approval card", repliesTo("chatgpt-approval-e2e-2").every((reply) => reply.error !== undefined)
    && repliesTo("chatgpt-approval-e2e-2").length === 1 && (await page.getByTestId("approval").count()) === 0);
  await page.waitForFunction(() => !document.querySelector('[data-testid="composer-input"]')?.disabled);
  check("another writable host offers no next-turn model settings", (await page.getByTestId("next-turn-settings").count()) === 0);
  check("same thread ID on B does not display A's draft", await composer.inputValue() === "");
  await composer.fill("private draft B");
  await pocSection.getByTestId("remote-thread-entry").first().click();
  await page.getByTestId("remote-source").filter({ hasText: POC_HOST }).waitFor({ timeout: 10_000 });
  check("A and B drafts are isolated on navigation", await composer.inputValue() === "private draft A");
  // The PoC host picks ChatGPT's model and thinking level for the next turn. ChatGPT has no approval or sandbox policy.
  check("the PoC composer offers the model and thinking level only", (await page.getByTestId("next-turn-settings").count()) === 1
    && (await page.getByTestId("next-turn-effort").count()) === 1 && (await page.getByTestId("next-turn-policy").count()) === 0);
  // 보낸 글은 원격 호스트로 간다. 가짜 호스트가 알린 턴과 항목이 보통 대화처럼 그려진다.
  await page.getByTestId("composer-input").fill("hello from Akra");
  await page.getByTestId("composer-send").click();
  await page.getByTestId("composer-interrupt").waitFor({ timeout: 15_000 });
  check("turn/start goes to the remote host only", sentToRemote("turn/start") && !sentToLocal("turn/start"));
  check("the turn of the remote host is drawn", (await page.getByTestId("turn").count()) >= 1);

  // 진행 중인 턴에는 steer 를 보내지 않는다. 중단은 보낸다.
  await page.getByTestId("composer-input").fill("steer attempt");
  check("the send button is off while the turn runs", await page.getByTestId("composer-send").isDisabled());
  await page.getByTestId("composer-interrupt").click();
  await page.getByTestId("composer-interrupt").waitFor({ state: "detached", timeout: 15_000 });
  check("turn/interrupt goes to the remote host", sentToRemote("turn/interrupt") && !sentToLocal("turn/interrupt"));
  check("turn/steer is never sent", !sentToRemote("turn/steer") && !sentToLocal("turn/steer"));
  if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT, animations: "disabled" });

  // 새 대화는 로컬 폴더 없이 원격 호스트에 만든다. 실행 위치는 PoC host 의 tool host 목록에서 고른다 (plan 38).
  const picker = pocSection.getByTestId("remote-tool-host");
  await picker.waitFor({ timeout: 10_000 });
  check("the PoC host offers its tool hosts and no tools, the default first chosen",
    await picker.inputValue() === "win" && (await picker.locator("option").allInnerTexts()).join("|") === "도구 없음|Windows (이 PC)|Mac (원격)");
  check("another writable host offers no tool host choice", (await page.locator(`[data-testid="remote-host"][data-host="${SECOND_HOST}"]`).getByTestId("remote-tool-host").count()) === 0);
  await picker.selectOption("mac");
  await pocSection.getByTestId("remote-new-thread").click();
  await page.getByTestId("remote-execution").filter({ hasText: "Mac (원격)" }).waitFor({ timeout: 10_000 });
  check("thread/start goes to the remote host only", sentToRemote("thread/start") && !sentToLocal("thread/start"));
  check("thread/start binds the chosen tool host and sends no local folder",
    toolHostStarts.length === 1 && toolHostStarts[0].akraToolHost === "mac" && !("cwd" in toolHostStarts[0]));
  check("the new remote thread has a composer", (await page.getByTestId("composer-input").count()) === 1);
  check("the banner and the composer say where tools run",
    (await page.getByTestId("remote-execution").innerText()).includes("실행 위치: Mac (원격)")
    && (await page.getByTestId("composer-execution").innerText()) === "실행 위치: Mac (원격)");
  check("the sidebar puts the remote thread under its remote group",
    (await pocSection.locator('[data-testid="remote-execution-group"] > p').allInnerTexts()).includes("원격 · Mac"));
  if (process.env.AKRA_QA_TOOL_HOST_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_TOOL_HOST_SCREENSHOT, animations: "disabled" });

  await page.getByTestId("review-toggle").click();
  await page.getByTestId("review-no-workspace").filter({ hasText: "이 대화" }).waitFor({ timeout: 10_000 });
  check("Mac does not inherit local changes or delivery controls", await page.getByTestId("working-tree").count() === 0);
  await page.getByTestId("review-toggle").click();

  // Finish two distinct turns on the same thread, then check the saved history after opening it again.
  const macThread = [...createdThreads.values()][0];
  const startIndex = turnStarts.length;
  const exchanges = [["Remember the word pine", "I will remember it."], ["Which word did I give you?", "You gave me pine."]];
  for (const [index, [text, answer]] of exchanges.entries()) {
    const id = `${macThread.id}-turn-${index + 1}`;
    await composer.fill(text);
    await page.getByTestId("composer-send").click();
    await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "", null, { timeout: 10_000 });
    gateway.sendAppServerNotification("turn/started", {
      threadId: macThread.id, turn: { id, status: "inProgress", error: null, items: [] },
    }, POC_HOST);
    await page.getByTestId("composer-interrupt").waitFor({ timeout: 10_000 });
    const turn = {
      id, status: "completed", error: null,
      items: [
        { type: "userMessage", id: `${id}-user`, content: [{ type: "text", text, text_elements: [] }] },
        { type: "agentMessage", id: `${id}-answer`, text: answer },
      ],
    };
    macThread.turns.push(turn);
    gateway.sendAppServerNotification("turn/completed", { threadId: macThread.id, turn }, POC_HOST);
    const completed = page.locator(`[data-turn-id="${id}"][data-status="completed"]`);
    await completed.getByText(text, { exact: true }).waitFor({ timeout: 10_000 });
    await completed.getByText(answer, { exact: true }).waitFor({ timeout: 10_000 });
    await page.getByTestId("composer-interrupt").waitFor({ state: "detached", timeout: 10_000 });
  }
  const continuationStarts = turnStarts.slice(startIndex);
  check("each submitted prompt reached the same PoC host and thread exactly once",
    continuationStarts.length === exchanges.length
    && continuationStarts.every(({ host, threadId, input }, index) =>
      host === POC_HOST && threadId === macThread.id && input?.[0]?.text === exchanges[index][0])
    && toolHostStarts.length === 1);

  await picker.selectOption("");
  await pocSection.getByTestId("remote-new-thread").click();
  await page.getByTestId("remote-execution").filter({ hasText: "도구 없음" }).waitFor({ timeout: 10_000 });
  check("no tools sends akraToolHost null", toolHostStarts.length === 2 && toolHostStarts[1].akraToolHost === null);
  const macGroup = pocSection.locator('[data-testid="remote-execution-group"][data-tool-host="mac"]');
  check("only the Mac thread is in the Mac group",
    (await macGroup.getByTestId("remote-thread-entry").count()) === 1
    && (await macGroup.getByTestId("remote-thread-execution").innerText()) === "실행 위치: Mac (원격)");

  // Keep the Mac thread open across the reconnects below.
  await macGroup.getByTestId("remote-thread-entry").click();
  await page.getByTestId("remote-execution").filter({ hasText: "Mac (원격)" }).waitFor({ timeout: 10_000 });
  const savedTurnIds = macThread.turns.map(({ id }) => id);
  for (const id of savedTurnIds) {
    await page.locator(`[data-turn-id="${id}"][data-status="completed"]`).waitFor({ timeout: 10_000 });
  }
  const reopenedTurns = await page.getByTestId("turn").evaluateAll(turns => turns.map(turn => turn.dataset.turnId));
  check("reopening the same thread renders its two completed turns in order, once each",
    reopenedTurns.length === 2 && reopenedTurns.every((id, index) => id === savedTurnIds[index]));
  // Reconnect: until this connection's list arrives, no new thread. The choice survives while it is listed.
  await picker.selectOption("mac");
  holdToolHostList = Promise.withResolvers();
  gateway.disconnectClients();
  await pocSection.getByTestId("remote-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 15_000 });
  check("no new thread while the reconnected list is pending", await pocSection.getByTestId("remote-new-thread").isDisabled());
  holdToolHostList.resolve();
  holdToolHostList = null;
  await page.waitForFunction(() => !document.querySelector('[data-host="chatgpt-poc"] [data-testid="remote-new-thread"]')?.disabled, null, { timeout: 10_000 });
  check("the chosen tool host survives a reconnect", await picker.inputValue() === "mac");
  // The Gateway restarted without Mac: the choice falls back to the default.
  toolHostList = { data: [TOOL_HOSTS.data[0]], defaultToolHost: "win" };
  gateway.disconnectClients();
  await page.waitForFunction(() => document.querySelector('[data-testid="remote-tool-host"]')?.value === "win", null, { timeout: 15_000 });
  check("a removed tool host falls back to the default", await picker.inputValue() === "win");
  toolHostList = TOOL_HOSTS;

  // Dots 를 켜면 클라우드 호스트도 보인다. 클라우드 대화는 읽기 전용이고 입력창이 없다.
  await page.getByRole("button", { name: "검색과 명령" }).click();
  await page.getByTestId("palette").getByText("Dots 켜기 / 끄기").click();
  const cloudSection = page.locator('[data-testid="remote-host"][data-host="cloud"]');
  await cloudSection.getByTestId("remote-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 15_000 });
  check("the Dots cloud host stays read-only", (await cloudSection.innerText()).includes("읽기 전용") && (await cloudSection.getByTestId("remote-new-thread").count()) === 0);
  await cloudSection.getByTestId("remote-thread-entry").first().click();
  await page.getByTestId("remote-banner").filter({ hasText: "읽기 전용" }).waitFor({ timeout: 10_000 });
  check("the cloud conversation has no composer", (await page.getByTestId("composer-input").count()) === 0 && (await page.getByTestId("remote-source").count()) === 0);
  gateway.sendServerRequest("cloud", toolApproval("chatgpt-approval-e2e-3"));
  await waitForReply("chatgpt-approval-e2e-3");
  await page.waitForTimeout(500);
  check("the Dots cloud host refuses the tool approval card", repliesTo("chatgpt-approval-e2e-3").length === 1 && repliesTo("chatgpt-approval-e2e-3")[0].error !== undefined);

  // 쓰기 허용을 끄면 Dots 가 켜져 있어도 그 호스트는 읽기 전용으로 돌아간다.
  await page.getByTestId("settings-open").click();
  await page.getByTestId(`settings-remote-write-${POC_HOST}`).uncheck();
  await page.getByTestId("settings").getByTitle("닫기").click();
  await pocSection.getByTestId("remote-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 15_000 });
  check("turning it off makes the host read-only again", (await pocSection.innerText()).includes("읽기 전용") && (await pocSection.getByTestId("remote-new-thread").count()) === 0);
  await macGroup.getByTestId("remote-thread-entry").click();
  await page.getByTestId("remote-banner").filter({ hasText: "읽기 전용" }).waitFor({ timeout: 10_000 });
  await page.getByTestId("remote-execution").waitFor({ timeout: 10_000 });
  check("the read-only banner still says where tools run, without a composer",
    (await page.getByTestId("remote-execution").innerText()) === "실행 위치: Mac (원격)" && (await page.getByTestId("composer-input").count()) === 0);
  const disabledId = "chatgpt-approval-e2e-disabled";
  gateway.sendServerRequest(POC_HOST, toolApproval(disabledId));
  const disabled = await waitForReply(disabledId);
  check("the disabled PoC host refuses approval requests without rendering a card",
    disabled.length === 1 && disabled[0].host === POC_HOST && disabled[0].error !== undefined && (await approvalCard.count()) === 0);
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
