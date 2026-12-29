// 화면 시험: 턴이 끝난 뒤에도 도는 명령을 입력창 위에 알리고, 여기서 멈춘다. 그 명령의 단계도 "확인 못 함" 이 아니다.
// 가짜 Gateway 가 모든 요청에 답하고, 진짜 모델을 부르지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-running-commands-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const ask = { type: "userMessage", id: "ask", clientId: null, content: [{ type: "text", text: "서버를 켜세요", text_elements: [] }] };
const server = (status) => ({ type: "commandExecution", id: "serve", command: "npm run dev", cwd: listed.cwd, processId: "4101", status, commandActions: [], aggregatedOutput: null, exitCode: null, durationMs: null });
const answer = { type: "agentMessage", id: "answer", text: "서버를 켰습니다.", phase: "final_answer", memoryCitation: null };
const live = { id: "live", status: "inProgress", error: null, startedAt: 1, completedAt: null, durationMs: null, items: [ask, server("inProgress")] };
const old = { id: "old", status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [ask, answer] };
const threads = { live: [live], old: [old], elsewhere: [old], away: [{ ...live, id: "away", items: [ask, { ...server("inProgress"), id: "api" }] }] };
const listing = Object.keys(threads).map((id, index) => ({ ...listed, id, name: id, updatedAt: 100 - index }));
const terminal = (processId, itemId, command) => ({ itemId, processId, command, cwd: listed.cwd, osPid: null, cpuPercent: null, rssKb: null });
const running = {
  live: [terminal("4101", "serve", "npm run dev")],
  old: [terminal("4102", "older", "python -m http.server 8000 --bind 127.0.0.1 --directory C:/work/example-app/build/output/storybook-static/with-a-long-name"), terminal("4103", "watch", "npm run watch")],
};
const stops = [];
/** 구독을 끝낸 대화이다. 아무도 구독하지 않으면 Codex 가 1분 뒤에 그 대화의 명령도 끝낸다. */
const left = [];
/** 참이면 목록의 요청에 답하지 않는다. */
let silent = false, asked = 0;
/** 참이면 목록을 읽다가 서버의 안에서 오류가 난다. */
let broken = false;
/** 멈추지 못하는 명령이다. */
let stubborn = "4103";
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : listing, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listing.find(({ id }) => id === params.threadId), turns: [] } } };
    if (method === "thread/unsubscribe") { left.push(params.threadId); return { result: { status: "unsubscribed" } }; }
    if (method === "thread/turns/list") return { result: { data: threads[params.threadId], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/backgroundTerminals/list" && silent) { asked += 1; return null; }
    if (method === "thread/backgroundTerminals/list" && broken) return { error: { code: -32603, message: "internal error" } };
    if (method === "thread/backgroundTerminals/list") return running[params.threadId] ? { result: { data: running[params.threadId], nextCursor: null } } : { error: { code: -32600, message: `thread not found: ${params.threadId}` } };
    if (method === "thread/backgroundTerminals/terminate") {
      stops.push(params);
      if (params.processId === stubborn) return { result: { terminated: false } };
      running[params.threadId] = running[params.threadId].filter(({ processId }) => processId !== params.processId);
      return { result: { terminated: true } };
    }
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  const open = (name) => page.getByTestId("thread-entry").filter({ hasText: name }).click({ timeout: 30_000 });
  const line = page.getByTestId("running-commands");
  const button = page.getByTestId("running-commands-open");
  const list = page.getByTestId("running-commands-open-pop");

  /** 창을 닫으려 할 때 묻는 글이다. "취소" 로 답한다. */
  const exitQuestion = () => app.evaluate(({ BrowserWindow, dialog }) => {
    const show = dialog.showMessageBoxSync, asked = [];
    dialog.showMessageBoxSync = (...args) => { asked.push(args.at(-1).detail); return 0; };
    BrowserWindow.getAllWindows()[0].close();
    dialog.showMessageBoxSync = show;
    return asked.join();
  });

  // 진행 중인 턴이 켠 명령은 그 턴의 단계에 보인다. 턴이 끝나도 돌면 줄이 생긴다.
  await app.evaluate(({ ipcMain }) => { globalThis.counted = []; ipcMain.on("akra:report-reservations", (_event, _reservations, commands) => globalThis.counted.push(commands)); });
  await open("live");
  await page.getByTestId("item-command").waitFor();
  assert.equal(await line.count(), 0, "a running turn shows its command itself");
  for (let tries = 0; tries < 200 && await app.evaluate(() => globalThis.counted.length) === 0; tries += 1) await page.waitForTimeout(50);
  assert.deepEqual(await app.evaluate(() => [...new Set(globalThis.counted)]), [0], "closing the window during a turn asks nothing new");
  broken = true;
  gateway.sendAppServerNotification("item/completed", { threadId: "live", turnId: "live", completedAtMs: 1, item: answer });
  gateway.sendAppServerNotification("turn/completed", { threadId: "live", turn: { ...live, status: "completed", completedAt: 61, durationMs: 60_000, items: [] } });
  await line.waitFor();
  const warns = /에이전트가 켜 둔 명령 1개 \(창을 닫고 1분 뒤에 종료될 수 있음\)/;
  await page.waitForTimeout(300);
  assert.match(await exitQuestion(), warns, "the end of the turn counts its command, also when the list cannot be read again");
  broken = false;
  assert.match(await button.innerText(), /실행 중인 명령 1개\s*npm run dev/);
  const step = page.getByTestId("item-command");
  if (await step.count() === 0) await page.locator(".activity-summary").first().click();
  await step.getByText("아직 실행 중", { exact: true }).waitFor();
  assert.equal(await page.getByText("확인 못 함").count(), 0);
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "running-commands.png") });

  // 다른 대화를 보고 와도 서버는 돈다. 떠난 대화의 구독을 끝내지 않는다.
  threads.live = [{ ...live, status: "completed", completedAt: 61, durationMs: 60_000, items: [...live.items, answer] }];
  await page.getByTestId("fleet-open").click();
  await line.waitFor({ state: "detached" });
  assert.match(await exitQuestion(), warns, "the board hides the line, not the command");
  broken = true;
  await open("elsewhere");
  await page.getByTestId("composer-input").waitFor();
  await page.waitForTimeout(500);
  assert.deepEqual(left, [], "a conversation whose command runs keeps its subscription");
  assert.match(await exitQuestion(), warns, "a failed read does not hide a known command");
  await open("live");
  await line.waitFor();
  await page.waitForTimeout(300);
  assert.match(await exitQuestion(), warns, "a command that the person sees again counts once");
  broken = false;

  await button.click();
  await list.getByRole("button", { name: "멈추기" }).click();
  await line.waitFor({ state: "detached" });
  assert.deepEqual(stops, [{ threadId: "live", processId: "4101" }]);
  console.log("PASS a command that outlives its turn is named and can be stopped");

  // 다시 연 대화의 기록에는 이 명령이 없다. 줄은 서버가 아는 것으로 보인다.
  await open("old");
  await button.filter({ hasText: "실행 중인 명령 2개" }).waitFor();
  assert.ok(left.includes("live"), "a conversation without a running command lets other apps go on with it");
  await button.click();
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "running-commands-list.png") });
  await list.getByRole("listitem").filter({ hasText: "npm run watch" }).getByRole("button").click();
  const fits = await line.evaluate((element) => element.scrollWidth <= element.clientWidth && element.querySelector("button span").getBoundingClientRect().height < 24);
  assert.ok(fits, "a long command keeps the line on one line in the message box");
  await page.getByText("명령을 멈추지 못했습니다: 명령이 아직 돌고 있습니다.").waitFor();
  assert.equal(await list.getByRole("listitem").count(), 2, "a command that did not stop stays in the list");
  // 그 사이에 스스로 끝난 명령이면 오류가 아니다.
  running.old = running.old.filter(({ processId }) => processId !== stubborn);
  await list.getByRole("listitem").filter({ hasText: "npm run watch" }).getByRole("button").click();
  await list.getByRole("listitem").nth(1).waitFor({ state: "detached" });
  assert.equal(await list.getByRole("listitem").count(), 1);

  // 답을 받기 전에 접속이 끊기면 줄을 그대로 두고 다시 묻는다. 멈춘 명령은 그때 빠진다.
  silent = true;
  await list.getByRole("button", { name: "멈추기" }).click();
  for (let tries = 0; tries < 200 && asked === 0; tries += 1) await page.waitForTimeout(50);
  gateway.disconnectClients("experimental");
  await page.waitForTimeout(500);
  assert.equal(await line.count(), 1, "a lost connection does not hide the line");
  silent = false;
  await line.waitFor({ state: "detached", timeout: 30_000 });
  running.old = [terminal("4104", "again", "npm run dev")];

  // 다른 앱에 열린 스레드는 이 서버에 없다. 앞 스레드의 줄도 남지 않는다.
  await open("live");
  await open("old");
  await button.filter({ hasText: "npm run dev" }).waitFor();
  await open("elsewhere");
  await line.waitFor({ state: "detached" });
  console.log("PASS the list tells the truth about a command that did not stop");

  // 도는 턴을 두고 떠나면 그 턴의 명령은 턴이 끝난 뒤부터 센다. 그때 목록을 읽지 못해도 센다.
  const counted = () => app.evaluate(() => globalThis.counted.at(-1));
  assert.equal(await counted(), 1, "the command of the conversation before");
  running.away = [terminal("4105", "api", "npm run api")];
  gateway.sendAppServerNotification("thread/status/changed", { threadId: "away", status: { type: "active", activeFlags: [] } });
  await open("away");
  await page.getByTestId("item-command").waitFor();
  await page.waitForTimeout(300);
  await open("elsewhere");
  await page.getByTestId("item-command").waitFor({ state: "detached" });
  await page.waitForTimeout(300);
  assert.equal(await counted(), 1, "a running turn that the person left asks nothing new");
  broken = true;
  gateway.sendAppServerNotification("turn/completed", { threadId: "away", turn: { ...threads.away[0], status: "completed", completedAt: 61, durationMs: 60_000, items: [] } });
  gateway.sendAppServerNotification("thread/status/changed", { threadId: "away", status: { type: "idle" } });
  for (let tries = 0; tries < 100 && await counted() !== 2; tries += 1) await page.waitForTimeout(50);
  assert.equal(await counted(), 2, "its end counts the command, also when the list cannot be read");
  console.log("PASS a command of a turn that the person left is counted from the end of the turn");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
