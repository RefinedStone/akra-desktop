// 화면 시험: 긴 대화에서 지금 읽는 답의 질문이 위에 있고, 목록에서 앞의 질문으로 간다 (plan 59). 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-question-nav-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const turn = (number) => ({
  id: `turn-${number}`, status: "completed", error: null, startedAt: 1_000 * number, completedAt: 1_000 * number + 60, durationMs: 60_000,
  items: [
    { type: "userMessage", id: `q-${number}`, content: [{ type: "text", text: `질문 ${number}\n둘째 줄`, text_elements: [] }] },
    // 턴의 높이가 서로 다르다. 답은 모두 한 화면보다 길다.
    { type: "agentMessage", id: `a-${number}`, phase: "final_answer", text: Array.from({ length: 20 + (number % 4) * 12 }, (_, line) => `답 ${number} 줄 ${line}`).join("\n\n") },
  ],
});
const newestFirst = Array.from({ length: 24 }, (_, index) => turn(24 - index));
/** 한 줄의 답이다. 둘이 한 화면에 들어가서 스크롤이 없다. */
const brief = (number) => ({ ...turn(number), items: [turn(number).items[0], { type: "agentMessage", id: `a-${number}`, phase: "final_answer", text: `짧은 답 ${number}` }] });
/** 예약으로 시작한 턴이다. 사람의 글이 없다. */
const scheduled = { ...turn(2), items: [
  { type: "functionCallOutput", id: "s", name: "automation_run", namespace: "agent", output: "<heartbeat>\n<automation_id>check-1</automation_id>\n<instructions>\n배포를 확인하세요.\n</instructions>\n</heartbeat>" },
  { type: "agentMessage", id: "s-a", phase: "final_answer", text: "<heartbeat>\n<automation_id>check-1</automation_id>\n<decision>NOTIFY</decision>\n<message>**배포**가 끝났습니다.</message>\n</heartbeat>" }] };
const threads = { long: newestFirst, single: [turn(1)], brief: [brief(1)], timer: [scheduled, turn(1)] };
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : Object.keys(threads).map((id, index) => ({ ...listed, id, name: id, updatedAt: 100 - index })), nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, id: params.threadId, name: params.threadId, turns: [] } } };
    if (method !== "thread/turns/list") return undefined;
    const from = Number(params.cursor ?? 0), all = threads[params.threadId];
    return { result: { data: all.slice(from, from + 12), nextCursor: from + 12 < all.length ? String(from + 12) : null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(20_000);
  const open = (name) => page.getByTestId("thread-entry").filter({ hasText: name }).click({ timeout: 30_000 });
  const current = page.getByTestId("question-current");
  const reads = (number) => current.filter({ hasText: new RegExp(`^질문 ${number}$`) }).waitFor();
  const list = page.getByTestId("question-list");
  const question = (number) => page.getByTestId("question").filter({ has: page.getByText(`질문 ${number}`, { exact: true }) });
  /** 그 질문의 글이 대화의 맨 위 가까이에 멈출 때까지 기다린다. */
  const atTop = (number) => page.waitForFunction((text) => {
    const view = document.querySelector("[data-testid=conversation]").getBoundingClientRect();
    const asked = [...document.querySelectorAll(".user-message")].find((message) => message.innerText.startsWith(`${text}\n`))?.getBoundingClientRect();
    return asked && asked.top >= view.top && asked.top < view.top + 20;
  }, `질문 ${number}`);

  /** 옮긴 뒤의 일이 끝날 때까지 기다린다. 숨은 창은 프레임이 느리다. */
  const settled = () => page.evaluate(() => new Promise((done) => { let left = 8; const step = () => (left-- > 0 ? requestAnimationFrame(step) : done()); step(); }));

  await open("timer");
  const auto = page.locator('[data-turn-id="turn-2"]');
  assert.equal((await auto.getByTestId("item-user").innerText()).split("\n").filter(Boolean).slice(0, 2).join(" | "), "예약 작업이 보낸 글 | 배포를 확인하세요.");
  assert.equal(await auto.getByTestId("item-agent").locator(".markdown").innerText(), "배포가 끝났습니다.");
  assert.equal(await auto.getByTestId("item-activity").count(), 0);
  await list.click();
  await page.getByTestId("question").filter({ hasText: "배포를 확인하세요." }).waitFor();
  await page.keyboard.press("Escape");
  console.log("PASS a turn that a schedule started shows its request and a plain answer");

  await open("single");
  await page.getByText("답 1 줄 31", { exact: true }).waitFor();
  assert.equal(await page.getByTestId("question-bar").count(), 0, "one question is already the title of the thread");
  // 줄이 없어도 키는 긴 답의 처음과 끝으로 간다.
  await page.getByTestId("composer-input").press("Alt+ArrowUp");
  await atTop(1);
  await settled();
  await page.getByTestId("composer-input").press("Alt+ArrowDown");
  await page.waitForFunction(() => { const view = document.querySelector("[data-testid=conversation]"); return view.scrollHeight - view.scrollTop - view.clientHeight < 2; });

  await open("brief");
  await page.getByText("짧은 답 1", { exact: true }).waitFor();
  const { items, ...second } = brief(2);
  gateway.sendAppServerNotification("turn/started", { threadId: "brief", turn: { ...second, items: [], status: "inProgress", completedAt: null, durationMs: null } });
  for (const item of items) gateway.sendAppServerNotification("item/completed", { threadId: "brief", turnId: second.id, item, completedAtMs: Date.now() });
  gateway.sendAppServerNotification("turn/completed", { threadId: "brief", turn: { ...second, items: [] } });
  await page.getByText("짧은 답 2", { exact: true }).waitFor();
  await reads(1);
  console.log("PASS without a scroll bar the line shows the question at the top");

  // 이미 그 자리에 있어서 옮길 것이 없었으면, 진행 중인 답을 계속 따라간다.
  const third = { ...brief(3), items: [], status: "inProgress", completedAt: null, durationMs: null };
  gateway.sendAppServerNotification("turn/started", { threadId: "brief", turn: third });
  gateway.sendAppServerNotification("item/completed", { threadId: "brief", turnId: third.id, item: brief(3).items[0], completedAtMs: Date.now() });
  await list.click();
  await question(3).click();
  await page.waitForTimeout(500);
  await settled();
  for (let line = 0; line < 3; line += 1) {
    gateway.sendAppServerNotification("item/completed", { threadId: "brief", turnId: third.id, completedAtMs: Date.now(),
      item: { type: "agentMessage", id: `grow-${line}`, phase: "commentary", text: Array.from({ length: 20 }, (_, each) => `자라는 답 ${line}-${each}`).join("\n\n") } });
  }
  await page.getByText("자라는 답 2-19", { exact: true }).waitFor();
  await page.waitForFunction(() => {
    const view = document.querySelector("[data-testid=conversation]");
    return view.scrollHeight > view.clientHeight && view.scrollHeight - view.scrollTop - view.clientHeight < 2;
  });
  console.log("PASS a jump that moves nothing keeps following the new text");

  await open("long");
  await page.getByText("답 24 줄 19", { exact: true }).waitFor();
  await reads(24);
  console.log("PASS the question of the answer at the end is shown");

  // 입력창을 떠나지 않고 긴 답을 넘긴다. 쓰던 글이 입력창 안에서 스크롤되면 그 글의 키이다.
  const input = page.getByTestId("composer-input");
  const place = () => page.getByTestId("conversation").evaluate((view) => ({ top: Math.round(view.scrollTop), end: Math.round(view.scrollHeight - view.clientHeight), page: Math.round(view.clientHeight * 0.9) }));
  await input.fill("쓰던 글");
  const bottom = await place();
  await input.press("PageUp");
  await input.press("PageUp");
  const up = await place();
  assert.ok(Math.abs(up.end - up.top - 2 * bottom.page) <= 4, JSON.stringify({ bottom, up }));
  await input.press("PageDown");
  assert.ok(Math.abs((await place()).top - up.top - bottom.page) <= 4);
  await input.fill(Array.from({ length: 60 }, (_, line) => `줄 ${line}`).join("\n"));
  const kept = (await place()).top;
  await input.press("PageUp");
  assert.equal((await place()).top, kept, "a long draft keeps its own keys");
  await input.fill("ㅎ");
  assert.equal(await input.evaluate((element) => element.dispatchEvent(new KeyboardEvent("keydown", { key: "PageUp", isComposing: true, bubbles: true, cancelable: true }))), true, "a key of the input method stays its own");
  assert.equal((await place()).top, kept);
  await input.fill("");
  await input.press("PageDown");
  await input.press("PageDown");
  await page.waitForFunction(() => { const view = document.querySelector("[data-testid=conversation]"); return view.scrollHeight - view.scrollTop - view.clientHeight < 2; });
  assert.equal(await page.evaluate(() => document.activeElement?.getAttribute("data-testid")), "composer-input");
  console.log("PASS the page keys of the input move the conversation");

  // 앞의 답을 읽으면 줄이 그 답의 질문으로 바뀐다. 줄을 누르면 그 질문으로 간다.
  await list.click();
  await question(18).click();
  await atTop(18);
  await reads(18);
  await page.getByTestId("conversation").evaluate((element) => { element.scrollTop += 700; });
  await page.waitForFunction(() => [...document.querySelectorAll(".user-message")].every((message) => message.getBoundingClientRect().bottom < document.querySelector("[data-testid=conversation]").getBoundingClientRect().top || !message.innerText.startsWith("질문 18")));
  await reads(18);
  await current.click();
  await atTop(18);
  await reads(18);
  // 앞 답의 마지막 줄이 맨 위에 보이면 아직 그 답의 질문이다. 목록 앞에는 여백과 "이전 턴 더 보기" 가 있다.
  await page.getByTestId("conversation").evaluate((element) => { element.scrollTop -= 40; });
  await reads(17);
  await list.click();
  await question(18).click();
  await atTop(18);
  await reads(18);
  console.log("PASS the list and the line go to a question");

  // 글을 쓰던 자리에서 앞뒤 질문으로 간다. 답을 읽는 중이면 먼저 그 답의 질문으로 간다.
  // macOS 에서 글이 있으면 그 글의 문단을 옮기는 키이다.
  const written = process.platform === "darwin" ? "" : "쓰던 글";
  await input.fill(written);
  await input.press("Alt+ArrowUp");
  await atTop(17);
  // 화면이 옮겨지기 전에 이어서 눌러도 누른 만큼 간다.
  await input.evaluate((element) => { for (let each = 0; each < 3; each += 1) element.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", altKey: true, bubbles: true, cancelable: true })); });
  await atTop(14);
  await reads(14);
  await input.press("Alt+ArrowDown");
  await atTop(15);
  await settled();
  await page.getByTestId("conversation").evaluate((element) => { element.scrollTop += 700; });
  await settled();
  await reads(15);
  await input.press("Alt+ArrowUp");
  await atTop(15);
  await page.getByTitle("앞 질문 (").click();
  await atTop(14);
  await page.getByTitle("다음 질문 (").click();
  await atTop(15);
  assert.equal(await input.inputValue(), written);
  await input.fill("");
  await list.click();
  await question(18).click();
  await atTop(18);
  await reads(18);
  console.log("PASS keys and buttons step through the questions");

  // 목록은 지금 질문에서 열리고, Esc 로 닫으면 단추로 돌아온다.
  await list.click();
  await page.waitForFunction(() => document.activeElement?.getAttribute("aria-current") === "true");
  assert.match(await page.evaluate(() => document.activeElement.textContent), /^질문 18/);
  await page.keyboard.press("Escape");
  await page.getByTestId("question").first().waitFor({ state: "detached" });
  assert.equal(await page.evaluate(() => document.activeElement?.getAttribute("data-testid")), "question-list");
  // 찾기 막대가 열려 있으면 Esc 는 목록만 닫는다.
  await page.keyboard.press("ControlOrMeta+f");
  await page.getByTestId("find-bar").waitFor();
  await list.click();
  await page.waitForFunction(() => document.activeElement?.getAttribute("aria-current") === "true");
  await page.keyboard.press("Escape");
  await page.getByTestId("question").first().waitFor({ state: "detached" });
  assert.equal(await page.getByTestId("find-bar").count(), 1);
  await page.getByTestId("find-input").focus();
  await page.keyboard.press("Escape");
  await page.getByTestId("find-bar").waitFor({ state: "detached" });

  // 단추가 여는 메뉴는 그 단추의 배율을 따르고, 창 안에서 단추에 붙는다.
  const zoomTo = async (scope, area, direction, steps, factor) => {
    await page.evaluate(([scope, direction, steps]) => { for (let step = 0; step < steps; step += 1) window.akra.zoom.step(scope, direction); }, [scope, direction, steps]);
    await page.waitForFunction(([area, factor]) => document.querySelector(area).currentCSSZoom === factor, [area, factor]);
  };
  await zoomTo("thread", ".main-view", "in", 3, 1.5);
  await zoomTo("topbar", ".top-bar", "in", 5, 2);
  for (const [opener, factor] of [[list, 1.5], [page.getByTestId("tools-more"), 2]]) {
    await opener.click();
    const id = await opener.getAttribute("popovertarget");
    // 자리는 메뉴가 열린 뒤에 정해진다.
    await page.waitForFunction(([id, factor]) => document.getElementById(id).currentCSSZoom === factor, [id, factor]);
    const place = await opener.evaluate((button, id) => {
      const from = button.getBoundingClientRect(), box = document.getElementById(id).getBoundingClientRect();
      return { inside: box.left >= 0 && box.top >= 0 && box.right <= innerWidth && box.bottom <= innerHeight, side: Math.round(from.right - box.right), gap: Math.round(box.top - from.bottom) };
    }, id);
    assert.ok(place.inside && place.side === 0 && place.gap >= 0 && place.gap <= 8, JSON.stringify(place));
    await page.keyboard.press("Escape");
  }
  await zoomTo("thread", ".main-view", "reset", 1, 1);
  await zoomTo("topbar", ".top-bar", "reset", 1, 1);
  console.log("PASS a menu has the text size of the button that opens it, and stays in the window");

  // 아직 읽지 않은 질문은 목록에서 더 읽는다. 목록은 열린 채이다.
  await list.click();
  assert.equal(await page.getByTestId("question").count(), 12);
  await page.getByTestId("question-older").click();
  await question(1).waitFor();
  assert.equal(await page.getByTestId("question").count(), 24);
  assert.equal(await page.getByTestId("question-older").count(), 0);
  await question(3).click();
  await atTop(3);
  await reads(3);
  // 마지막 질문도 같은 방법으로 간다.
  await list.click();
  await question(24).click();
  await atTop(24);
  await reads(24);
  // 끝으로 간 뒤에 스크롤 이벤트를 기다리지 않고 위로 눌러도 마지막 질문에서 센다.
  await settled();
  await input.press("Alt+ArrowUp");
  await atTop(23);
  await settled();
  await input.evaluate((element) => { for (const key of ["ArrowDown", "ArrowDown", "ArrowUp"]) element.dispatchEvent(new KeyboardEvent("keydown", { key, altKey: true, bubbles: true, cancelable: true })); });
  await atTop(24);
  // 다음 질문이 없으면 답의 끝으로 간다. 마지막 질문으로 가는 중에 눌러도 끝에 머문다.
  await settled();
  await input.press("Alt+ArrowUp");
  await atTop(23);
  await settled();
  await input.evaluate((element) => { for (let each = 0; each < 2; each += 1) element.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", altKey: true, bubbles: true, cancelable: true })); });
  await settled();
  await page.waitForFunction(() => { const view = document.querySelector("[data-testid=conversation]"); return view.scrollHeight - view.scrollTop - view.clientHeight < 2; });
  console.log("PASS older questions are read from the list");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
