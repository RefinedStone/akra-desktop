// 화면 시험: 답이 나온 턴은 과정을 한 줄로 접는다 (plan 58). 찾기와 읽던 자리를 해치지 않는다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-finished-turn-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const ask = (id, text) => ({ type: "userMessage", id, content: [{ type: "text", text, text_elements: [] }] });
const say = (id, text, phase) => ({ type: "agentMessage", id, text, phase });
const run = (id, failed = false) => ({ type: "commandExecution", id, command: `npm test ${id}`, cwd: "/work", processId: null, source: "agent", commandActions: [],
  status: failed ? "failed" : "completed", aggregatedOutput: `output of ${id}`, exitCode: failed ? 1 : 0, durationMs: 10 });
/** 단계 스무 개를 거치는 턴이다. */
const work = (turn) => Array.from({ length: 20 }, (_, step) => [say(`${turn}-say-${step}`, `${turn} 단계 ${step} 을 살핍니다`, "commentary"), run(`${turn}-run-${step}`, step === 3)]).flat();
/** 명령이 아닌 과정이다. 묶음을 끊지 않고, 내부 이름으로 보이지 않는다. */
const agent = (name, kind) => ({ type: "subAgentActivity", id: `helper-${name}`, kind, agentThreadId: name, agentPath: `/root/${name}`, model: null, reasoningEffort: null });
const quiet = [{ type: "sleep", id: "nap", durationMs: 45_000 }, agent("explorer", "completed"), agent("writer", "started"), agent("silent", "completed"),
  { type: "collabAgentToolCall", id: "join", tool: "wait", status: "completed", senderThreadId: "finished", receiverThreadIds: [], prompt: null, model: null, reasoningEffort: null, agentsStates: {} },
  { type: "contextCompaction", id: "compact" }, say("browser", '::browser-complete{title="주문 확인"}', "commentary")];
const done = (id, items) => ({ id, status: "completed", error: null, startedAt: 1, completedAt: 61, durationMs: 60_000, items });
const picture = (id, result) => ({ type: "imageGeneration", id, status: "completed", revisedPrompt: null, failure: null, generationId: null, result });
const PIXEL = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
/** 하위 작업의 마지막 턴이다. `explorer` 의 첫 읽기는 실패한다. */
const agents = { explorer: done("e", [say("e-answer", "부르는 곳은 두 곳입니다", "final_answer")]), writer: { ...done("w", [say("w-note", "시험을 씁니다", "commentary")]), status: "inProgress" }, silent: done("s", []) };
const agentReads = [];
const running = { id: "live", status: "inProgress", error: null, startedAt: 1, completedAt: null, durationMs: null, items: [ask("live-ask", "셋째 부탁"), ...work("live"), picture("one", ""), run("between"), picture("two", PIXEL)] };
const threads = {
  // 둘째 턴은 이틀 뒤에 이어서 한 것이다.
  finished: [{ ...done("marked", [ask("marked-ask", "둘째 부탁"), ...work("marked"), ...quiet, say("marked-answer", "둘째 답입니다", "final_answer")]), startedAt: 172_801, completedAt: 172_861 },
    done("unmarked", [ask("unmarked-ask", "첫째 부탁"), say("unmarked-say", "표시 없는 글", null), run("unmarked-run"), say("unmarked-answer", "첫째 답입니다", null)])],
  bottom: [running],
  looking: [running],
  reading: [running],
};
const listing = Object.keys(threads).map((id, index) => ({ ...listed, id, name: id, updatedAt: 100 - index }));
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : listing, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listing.find(({ id }) => id === params.threadId), turns: [] } } };
    if (method === "thread/turns/list" && agents[params.threadId]) {
      agentReads.push(params);
      if (agentReads.length === 1) return { error: { code: -32603, message: "history is busy" } };
      return { result: { data: [agents[params.threadId]], nextCursor: null, backwardsCursor: null } };
    }
    if (method === "thread/turns/list") return { result: { data: threads[params.threadId], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  const open = (name) => page.getByTestId("thread-entry").filter({ hasText: name }).click({ timeout: 30_000 });
  // 숨긴 창은 1초에 한 번만 그릴 수 있다. 그래서 시간이 아니라 프레임을 기다린다.
  const frames = (count) => page.evaluate(async (wanted) => { for (let frame = 0; frame < wanted; frame += 1) await new Promise(requestAnimationFrame); }, count);
  const fold = page.getByTestId("turn-work");

  await open("finished");
  await page.getByText("둘째 답입니다", { exact: true }).waitFor();
  const day = (seconds) => new Date(seconds * 1000).toLocaleDateString("ko-KR", { year: "numeric", month: "long", day: "numeric", weekday: "long" });
  assert.deepEqual(await page.getByTestId("day-divider").allInnerTexts(), [day(1), day(172_801)], "a line shows where the day changes");
  assert.equal(await page.locator(".turn-footer").last().locator("span").innerText(), `1분 0초 · ${new Date(172_861_000).toLocaleTimeString("ko-KR", { hour: "numeric", minute: "2-digit" })}`);
  assert.equal(await fold.innerText(), "작업 과정 · 명령 20개 실행 · 하위 작업 3회 · 기다림 2회 · 실패 1");
  assert.equal(await page.getByText("marked 단계 0 을 살핍니다").count(), 0);
  assert.equal(await page.getByText("표시 없는 글").count(), 1, "a turn without a marked answer hides nothing");
  await fold.click();
  await page.getByText("marked 단계 0 을 살핍니다").waitFor();
  for (const text of ["문맥 압축", "브라우저 작업을 마쳤습니다 · 주문 확인"]) await page.getByText(text, { exact: true }).waitFor();
  assert.doesNotMatch(await page.getByTestId("conversation").innerText(), /contextCompaction|subAgentActivity|sleep|browser-complete|wait/);
  // 하위 작업의 줄을 펴면 그 작업의 마지막 글을 읽는다. 펴기 전에는 읽지 않는다.
  const helper = (name) => page.getByTestId("item-tool").filter({ hasText: name });
  const steps = page.getByTestId("item-activity").filter({ hasText: "하위 작업 3회" });
  await steps.locator(".activity-summary").click();
  await helper("explorer · 끝남").waitFor();
  assert.equal(agentReads.length, 0);
  await helper("explorer · 끝남").getByRole("button").click();
  await page.getByText("하위 작업의 답을 읽지 못했습니다: history is busy").waitFor();
  await helper("explorer · 끝남").getByTestId("agent-answer-again").click();
  await helper("explorer · 끝남").getByTestId("agent-answer").getByText("부르는 곳은 두 곳입니다").waitFor();
  await helper("explorer · 끝남").getByText("이 하위 작업이 가장 나중에 쓴 글입니다.").waitFor();
  assert.deepEqual(agentReads[1], { threadId: "explorer", limit: 1, sortDirection: "desc", itemsView: "summary" });
  await helper("writer · 시작함").getByRole("button").click();
  await helper("writer · 시작함").getByText("아직 일하는 중입니다. 지금까지의 마지막 글입니다.").waitFor();
  await helper("writer · 시작함").getByTestId("agent-answer").getByText("시험을 씁니다").waitFor();
  await helper("silent · 끝남").getByRole("button").click();
  await helper("silent · 끝남").getByText("하위 작업이 답을 남기지 않았습니다.").waitFor();
  assert.equal(await helper("하위 작업의 답").first().getByRole("button").first().isDisabled(), true, "a wait has nothing to open");
  // 자세히 보기는 모든 줄을 펴지만, 하위 작업에는 사람이 펼 때만 묻는다.
  const reads = agentReads.length;
  await page.evaluate(() => window.akra.settings.set({ conversationDetail: "detailed" }));
  await steps.getByText("output of marked-run-19").waitFor();
  await helper("explorer · 끝남").waitFor();
  assert.equal(agentReads.length, reads);
  await page.evaluate(() => window.akra.settings.set({ conversationDetail: "normal" }));
  await steps.getByText("output of marked-run-19").waitFor({ state: "detached" });
  await fold.click();
  await page.getByText("marked 단계 0 을 살핍니다").waitFor({ state: "detached" });
  // 접힌 과정 안의 브라우저 작업도 보이는 제목으로 찾는다.
  await page.getByTestId("composer-input").press("ControlOrMeta+f");
  await page.getByTestId("find-input").fill("주문 확인");
  await page.getByText("브라우저 작업을 마쳤습니다 · 주문 확인", { exact: true }).waitFor();
  await page.waitForFunction(() => [...CSS.highlights.values()].some((found) => [...found].some((range) => range.toString() === "주문 확인")));
  // 찾기를 닫아도 찾은 글은 사라지지 않는다. 사람이 접는다.
  await page.keyboard.press("Escape");
  await page.getByTestId("find-bar").waitFor({ state: "detached" });
  await page.getByText("브라우저 작업을 마쳤습니다 · 주문 확인", { exact: true }).waitFor();
  await fold.click();
  await page.getByText("marked 단계 0 을 살핍니다").waitFor({ state: "detached" });
  // 손으로 접은 뒤에도 "자세히" 로 바꾸면 펴지고, "보통" 으로 돌아오면 접힌 채이다.
  const detail = async (label) => {
    await page.getByTestId("settings-open").click();
    await page.getByTestId("settings-conversation-detail").getByRole("button", { name: label, exact: true }).click();
    await page.keyboard.press("Escape");
  };
  await detail("자세히");
  await page.getByText("marked 단계 0 을 살핍니다").waitFor();
  await detail("보통");
  await page.getByText("marked 단계 0 을 살핍니다").waitFor({ state: "detached" });
  console.log("PASS a finished turn shows the question and the answer");

  await page.keyboard.press("ControlOrMeta+f");
  await page.getByTestId("find-input").fill("marked 단계 7 ");
  await page.waitForFunction(() => [...CSS.highlights.get("akra-find-current") ?? []][0]?.toString() === "marked 단계 7");
  assert.equal(await fold.getAttribute("aria-expanded"), "true");
  await page.keyboard.press("Escape");
  await page.getByTestId("find-bar").waitFor({ state: "detached" });
  await fold.click();
  await page.getByText("marked 단계 7 을 살핍니다").waitFor({ state: "detached" });
  console.log("PASS a search opens the work that holds the text");

  const finish = (threadId) => {
    gateway.sendAppServerNotification("item/completed", { threadId, turnId: "live", completedAtMs: 1, item: say("live-answer", "셋째 답입니다", "final_answer") });
    gateway.sendAppServerNotification("turn/completed", { threadId, turn: { ...running, status: "completed", completedAt: 61, durationMs: 60_000, items: [] } });
  };
  await open("bottom");
  await page.getByText("live 단계 19 을 살핍니다").waitFor();
  await frames(4);
  assert.equal(await fold.count(), 0, "a running turn shows its work");
  assert.equal(await page.getByTestId("item-pictures").count(), 2, "a running turn shows each picture where it was made");
  finish("bottom");
  await page.getByText("셋째 답입니다", { exact: true }).waitFor();
  await page.waitForFunction(() => document.querySelector("[data-testid=turn-work]")?.getAttribute("aria-expanded") === "false");
  assert.equal(await page.getByTestId("item-pictures").count(), 1, "the pictures come together after the work");
  console.log("PASS a turn that ends while the person looks at the bottom folds its work");

  await open("looking");
  await page.getByText("live 단계 19 을 살핍니다").waitFor();
  await frames(4);
  await page.getByTestId("generated-image").evaluate((element) => element.click());
  await page.getByTestId("picture-view").waitFor();
  finish("looking");
  await page.getByText("셋째 답입니다", { exact: true }).waitFor();
  await frames(3);
  assert.equal(await page.getByTestId("picture-view").count(), 1, "the large view stays open");
  await page.keyboard.press("Escape");
  await page.getByTestId("picture-view").waitFor({ state: "detached" });
  console.log("PASS a turn that ends while the person looks at a large picture keeps it");

  await open("reading");
  const line = page.getByText("live 단계 2 을 살핍니다");
  await page.getByText("live 단계 19 을 살핍니다").waitFor();
  await frames(4);
  await page.getByTestId("conversation").evaluate((element) => { element.scrollTop = 0; });
  await frames(3);
  // 읽던 명령의 출력도 편 채로 남는다.
  const command = page.getByTestId("item-command").filter({ hasText: "npm test live-run-1" }).first();
  const activity = page.locator(".activity").nth(1).getByRole("button").first();
  if (await command.count() === 0) await activity.click();
  await command.getByRole("button").first().click();
  await page.getByText("output of live-run-1").waitFor();
  await frames(3);
  const top = () => line.evaluate((element) => element.getBoundingClientRect().top);
  const before = await top();
  finish("reading");
  await fold.waitFor();
  await frames(3);
  assert.equal(await fold.getAttribute("aria-expanded"), "true", "the text that the person reads does not disappear");
  assert.equal(await page.getByText("output of live-run-1").count(), 1, "the opened output stays open");
  assert.equal(await page.getByTestId("item-pictures").count(), 2, "the pictures stay in their places");
  // 접는 줄이 위에 생기므로 그 높이만큼은 밀릴 수 있다.
  assert.ok(Math.abs(await top() - before) <= 40, `the text stays near its place: moved ${await top() - before}px`);
  console.log("PASS a turn that ends while the person reads above stays open");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
