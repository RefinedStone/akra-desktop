// 화면 시험: 모델이 일을 계속하면서 물은 질문(`request_user_input_async`)은 입력창 위에 카드로 남는다. 고른 답은 Codex CLI 와
// 같은 모양의 추가 지시로 간다. 가짜 Gateway 가 모든 요청에 답하고, 진짜 모델을 부르지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-async-questions-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const listing = ["asking", "answered", "finished"].map((id, index) => ({ ...listed, id, name: id, updatedAt: 100 - index }));
const user = (id, text, clientId = null) => ({ type: "userMessage", id, clientId, content: [{ type: "text", text, text_elements: [] }] });
/** app-server 는 질문의 글을 제목과 선택지의 목록으로 만든다. */
const ask = (id, ...questions) => ({ type: "agentMessage", id, phase: "final_answer", delivery: "async", moderation: null, memoryCitation: null, questions,
  text: questions.map(({ title, options }) => [title, ...(options ?? []).map((option) => `- ${option}`)].join("\n")).join("\n\n") });
const command = (id) => ({ type: "commandExecution", id, command: `npm test ${id}`, cwd: "C:/dev/shop", processId: null, status: "completed", commandActions: [], aggregatedOutput: "ok", exitCode: 0, durationMs: 100 });
const turn = (id, status, items) => ({ id, status, error: null, startedAt: 1, completedAt: status === "completed" ? 2 : null, durationMs: null, items });
const color = { title: "주문 단추의 색을 **어느 것**으로 할까요? 지금은 회색이라 눈에 띄지 않습니다.", options: ["파란색 (추천)", "초록색"] };
const reply = (itemId, title, answer) => `<send_user_message_question_reply>\n${JSON.stringify([{ questionItemId: JSON.stringify(["request_user_input_async", itemId, 0]), question: title, answer }])}\n</send_user_message_question_reply>`;
const turns = {
  asking: [turn("run", "inProgress", [user("u1", "주문 화면을 고치세요"), command("c1")])],
  answered: [turn("old", "completed", [user("u2", "주문 화면을 고치세요"), ask("old-ask", color), user("u3", reply("old-ask", color.title, "초록색")), { type: "agentMessage", id: "a3", text: "초록색으로 바꿨습니다.", phase: "final_answer", questions: null }])],
};
turns.finished = [turn("done", "completed", [user("u4", "주문 화면을 고치세요"), ask("late-ask", color)])];
/** 창이 보낸 추가 지시와 새 턴이다. */
const steers = [], starts = [];
/** 거절의 답을 늦게 준다: 그사이에 대화를 옮길 수 있다. */
let refusal = null;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : listing, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listing.find(({ id }) => id === params.threadId), turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: turns[params.threadId], nextCursor: null, backwardsCursor: null } };
    if (method === "turn/start") {
      starts.push(params);
      return { result: { turn: turn("second", "inProgress", []) } };
    }
    if (method !== "turn/steer") return undefined;
    if (refusal) return { error: { code: -32600, message: "보낼 수 없습니다" }, replyAfter: refusal };
    steers.push(params);
    return { result: { turnId: params.expectedTurnId } };
  },
});
const notify = (item, turnId = "run") => {
  turns.asking[0].items.push(item);
  gateway.sendAppServerNotification("item/completed", { threadId: "asking", turnId, item });
};
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  const open = (name) => page.getByTestId("thread-entry").filter({ hasText: name }).click();
  const picture = async (name) => {
    if (!process.env.AKRA_QA_SCREENSHOT_DIR) return;
    // 숨은 창은 늦게 그린다. 두 프레임을 그린 뒤에 찍는다.
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(join(process.env.AKRA_QA_SCREENSHOT_DIR, `${name}.png`), Buffer.from(png, "base64"));
  };
  const card = page.getByTestId("async-question");
  const composer = page.getByTestId("composer-input");

  await open("asking");
  await page.locator(".user-message").filter({ hasText: "주문 화면을 고치세요" }).waitFor();
  await composer.fill("쓰던 글");
  notify(ask("ask-1", color));
  await card.waitFor();
  assert.equal(await composer.evaluate((input) => document.activeElement === input), true, "the card does not take the focus");
  // 모델이 일을 계속해서 질문이 밀려 올라가도 카드는 보인다.
  for (let index = 2; index < 30; index += 1) notify({ type: "agentMessage", id: `m${index}`, text: `단계 ${index} 를 진행합니다.`, phase: "final_answer", questions: null });
  await page.getByText("단계 29 를 진행합니다.").waitFor();
  assert.equal(await card.getByRole("radio", { name: "파란색 (추천)" }).isChecked(), true, "the recommended answer comes first");
  await picture("question-running");
  console.log("PASS a question stays above the composer while the model works on");

  // 다른 대화에 다녀와도 고른 답이 남는다. 이미 답한 옛 질문에는 카드가 없고, 답은 사람의 말로 보인다.
  await card.getByRole("radio", { name: "초록색" }).check();
  // 키보드로 단추에 갈 때 직접 쓰는 칸을 지난다. 고른 답은 그대로이다.
  await card.getByRole("radio", { name: "초록색" }).press("Tab");
  assert.equal(await card.getByTestId("async-question-text").evaluate((field) => document.activeElement === field), true);
  await card.getByTestId("async-question-text").press("Tab");
  assert.equal(await card.getByRole("radio", { name: "초록색" }).isChecked(), true, "passing the text field keeps the chosen answer");
  assert.equal(await card.getByTestId("async-question-send").evaluate((button) => document.activeElement === button), true);
  // 칸을 누르면 직접 쓰기를 고른 것이다.
  await card.getByTestId("async-question-text").click();
  assert.equal(await card.getByRole("radio", { name: "직접 쓰기" }).isChecked(), true);
  await card.getByRole("radio", { name: "초록색" }).check();
  await open("answered");
  const old = page.locator(".user-message").filter({ hasText: "초록색" });
  await old.waitFor();
  assert.equal((await old.innerText()).includes("send_user_message_question_reply"), false);
  assert.match(await old.innerText(), /초록색\n+질문: 주문 단추의 색을 어느 것으로 할까요\?/);
  assert.equal(await card.count(), 0);
  await picture("question-answered");
  await open("asking");
  await card.waitFor();
  assert.equal(await card.getByRole("radio", { name: "초록색" }).isChecked(), true);

  // 보내는 중에 다른 대화에 다녀와도 늦게 온 거절이 카드에 보이고, 고른 답이 남아 다시 보낼 수 있다.
  let refuse;
  refusal = new Promise((resolve) => { refuse = resolve; });
  await card.getByTestId("async-question-send").click();
  await open("answered");
  await old.waitFor();
  await open("asking");
  await card.getByText("보내는 중…").waitFor();
  refuse();
  await card.getByRole("alert").filter({ hasText: "보낼 수 없습니다" }).waitFor();
  refusal = null;
  await card.getByTestId("async-question-send").click();
  await card.waitFor({ state: "detached" });
  assert.equal(steers.length, 1);
  assert.equal(steers[0].input[0].text, reply("ask-1", color.title, "초록색"));
  assert.equal(steers[0].expectedTurnId, "run");
  assert.equal(await composer.inputValue(), "쓰던 글");
  console.log("PASS the chosen answer goes to the running turn in the form of the Codex CLI");

  // 선택지가 없는 질문과 여러 질문. 모두 답해야 보낼 수 있다.
  notify(user("u9", steers[0].input[0].text, steers[0].clientUserMessageId));
  notify(ask("ask-2", { title: "배송비는 얼마입니까?", options: null }, color));
  await card.waitFor();
  const send = card.getByTestId("async-question-send"), text = card.getByTestId("async-question-text");
  assert.equal(await send.isDisabled(), true);
  await text.nth(1).fill("보라색");
  assert.equal(await card.getByRole("radio", { name: "직접 쓰기" }).isChecked(), true);
  await text.nth(0).fill("3,000원");
  await picture("question-two");
  await card.getByRole("button", { name: "나중에" }).click();
  await text.first().waitFor({ state: "detached" });
  await card.getByRole("button", { name: "답하기" }).click();
  await text.nth(0).press("Enter");
  await card.waitFor({ state: "detached" });
  assert.deepEqual(JSON.parse(steers[1].input[0].text.split("\n")[1]).map(({ questionItemId, answer }) => [JSON.parse(questionItemId).slice(1), answer]), [[["ask-2", 0], "3,000원"], [["ask-2", 1], "보라색"]]);
  console.log("PASS written answers to two questions go together");

  // 답하지 않은 질문은 새 턴이 시작되면 지나간 것이다.
  notify(ask("ask-3", color));
  await card.waitFor();
  gateway.sendAppServerNotification("turn/completed", { threadId: "asking", turn: turn("run", "completed", []) });
  await page.waitForTimeout(300);
  assert.equal(await card.count(), 1, "the question waits after the end of its turn");
  gateway.sendAppServerNotification("turn/started", { threadId: "asking", turn: turn("next", "inProgress", []) });
  await card.waitFor({ state: "detached" });
  console.log("PASS a question waits after its turn and leaves when a new turn starts");

  await open("finished");
  await card.waitFor();
  // 키보드로 칸에 들어가서 아무것도 쓰지 않고 Enter 를 누르면 고른 답이 간다.
  await card.getByTestId("async-question-text").press("Enter");
  await card.waitFor({ state: "detached" });
  assert.deepEqual(starts.map(({ threadId, input }) => [threadId, input[0].text]), [["finished", reply("late-ask", color.title, color.options[0])]]);
  assert.equal(steers.length, 2);
  console.log("PASS an answer after the end of the turn starts a new turn");

  // 다른 대화를 보는 동안 온 질문은 알림과 목록의 표시로 안다. 표시는 대화를 열어도 답할 때까지 남는다.
  await page.evaluate(() => {
    window.notices = [];
    window.Notification = class { static permission = "granted"; constructor(title, { body }) { this.text = [title, body]; window.notices.push(this); } close() {} };
  });
  const asked = page.getByTestId("thread-entry").filter({ hasText: "asking" }).getByRole("img", { name: "AI 가 물음" });
  assert.equal(await asked.count(), 0);
  turns.asking = [turn("next", "inProgress", [user("u5", "이어서 하세요")])];
  notify(ask("ask-4", color), "next");
  await asked.waitFor();
  await page.waitForFunction(() => window.notices.length > 0);
  assert.deepEqual(await page.evaluate(() => window.notices.map(({ text }) => text)), [["asking", "모델이 물었습니다."]]);
  assert.equal(await card.count(), 0, "the question belongs to the other conversation");
  await picture("question-elsewhere");
  await page.evaluate(() => window.notices[0].onclick());
  await card.waitFor();
  assert.equal(await asked.count(), 1, "the mark stays until there is an answer");
  await card.getByTestId("async-question-send").click();
  await card.waitFor({ state: "detached" });
  // 모델이 답을 읽어 기록에 넣기 전에도 표시가 없다.
  await asked.waitFor({ state: "detached" });
  // 다른 앱에서 새 턴을 시작하면 상태만 알 수 있다.
  gateway.sendAppServerNotification("thread/status/changed", { threadId: "answered", status: { type: "active", activeFlags: [] } });
  gateway.sendAppServerNotification("item/completed", { threadId: "answered", turnId: "x", item: ask("ask-5", color) });
  const elsewhere = page.getByTestId("thread-entry").filter({ hasText: "answered" }).getByRole("img", { name: "AI 가 물음" });
  await elsewhere.waitFor();
  gateway.sendAppServerNotification("thread/status/changed", { threadId: "answered", status: { type: "idle" } });
  gateway.sendAppServerNotification("thread/status/changed", { threadId: "answered", status: { type: "active", activeFlags: [] } });
  await elsewhere.waitFor({ state: "detached" });
  console.log("PASS a question in another conversation gives a notice and a mark until it is answered");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
