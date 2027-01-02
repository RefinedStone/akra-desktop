// 화면 시험: 패널을 열고 닫거나, 너비를 끌거나, 다른 대화에 갔다 와도 읽던 문단이 있던 자리에 있다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { drawAlways } from "./fixtures/hiddenWindow.mjs";
import { clickTool } from "./fixtures/toolMenu.mjs";
import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-reading-place-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
/** 너비에 따라 줄의 수가 달라지는 문단이다. 모든 문단의 글이 서로 다르다. */
const paragraph = (turn, index) => Array.from({ length: 1 + (turn * 7 + index * 3) % 5 }, (_, part) => `문단 ${turn}-${index}-${part}. 대화의 너비가 바뀌면 이 글이 접히는 줄의 수가 달라진다.`).join(" ");
const turns = Array.from({ length: 13 }, (_, index) => 13 - index).map((number) => ({
  id: `turn-${number}`, status: "completed", error: null, startedAt: null, completedAt: null, durationMs: null,
  items: [...(number === 8 ? [1, 2, 3].map((step) => ({ type: "commandExecution", id: `c-${step}`, command: `npm run step-${step}`, cwd: listed.cwd, processId: null, source: "agent",
    status: "completed", commandActions: [{ type: "unknown", command: "npm" }], aggregatedOutput: "ok", exitCode: 0, durationMs: 100 })) : []), { type: "agentMessage", id: `a-${number}`, phase: null, text: Array.from({ length: number === 13 ? 20 : 6 + number % 5 }, (_, index) => paragraph(number, index)).join("\n\n") }],
}));
/** 가장 최근의 턴은 다른 대화를 보는 동안 온다. */
let unseen = 1;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    const other = { ...listed, id: "other", name: "다른 대화", updatedAt: 90 }, long = { ...listed, id: "long", name: "긴 대화", updatedAt: 100 };
    if (method === "thread/list") return { result: { data: params.archived ? [] : [long, other], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...(params.threadId === "long" ? long : other), turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: params.threadId === "long" ? turns.slice(unseen) : [{ ...turns[0], items: [{ type: "agentMessage", id: "o", phase: null, text: "짧은 답" }] }], nextCursor: null, backwardsCursor: null } };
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
  // 이 너비에서는 변경 패널이 대화를 가리고, 다른 패널은 대화를 좁힌다.
  const resize = async (width) => {
    await app.evaluate(({ BrowserWindow }, next) => BrowserWindow.getAllWindows()[0].setContentSize(next, 900), width);
    await page.waitForFunction((wanted) => Math.abs(window.innerWidth - wanted) <= 1, width);
  };
  await resize(1152);
  await drawAlways(app);
  const long = page.getByTestId("thread-entry").filter({ hasText: "긴 대화" }), other = page.getByTestId("thread-entry").filter({ hasText: "다른 대화" });
  await long.click({ timeout: 30_000 });
  await page.getByText("문단 12-0-0.", { exact: false }).waitFor({ state: "attached" });
  const conversation = page.getByTestId("conversation");
  const rest = () => page.waitForTimeout(400);
  const scrollUp = async (distance) => {
    await conversation.evaluate((box, up) => { box.scrollTop = box.scrollHeight; box.scrollTop -= up; }, distance);
    await rest();
  };
  /** 화면에 처음이 보이는 첫 문단과 그 자리이다. */
  const reading = () => conversation.evaluate((box) => {
    const view = box.getBoundingClientRect().top;
    const found = [...box.querySelectorAll(".turn-row p")].map((each) => ({ text: each.textContent, top: each.getBoundingClientRect().top - view })).find(({ top }) => top >= 0);
    return { ...found, width: box.clientWidth };
  });
  const topOf = (text) => conversation.evaluate((box, wanted) => {
    const found = [...box.querySelectorAll(".turn-row p")].find((each) => each.textContent === wanted);
    return found ? found.getBoundingClientRect().top - box.getBoundingClientRect().top : null;
  }, text);
  const stays = async ({ text, top }, when) => {
    await rest();
    const now = await topOf(text);
    assert.ok(now !== null && Math.abs(now - top) <= 2, `${when}: the paragraph was at ${top}px and is at ${now}px`);
  };
  const close = () => page.getByTestId("right-panel").getByTitle("닫기").first().click();
  const left = () => conversation.evaluate((box) => box.scrollHeight - box.scrollTop - box.clientHeight);

  for (const distance of [700, 2_000]) {
    await scrollUp(distance);
    const place = await reading();
    await page.getByTestId("review-toggle").click();
    await conversation.waitFor({ state: "hidden" });
    await close();
    await conversation.waitFor();
    await stays(place, "after a panel covered the conversation");
    await clickTool(page, "documents-toggle");
    await page.getByTestId("right-panel").waitFor();
    await stays(place, "beside a panel");
    assert.ok((await reading()).width < place.width);
    await close();
    await stays(place, "after the panel closed");
  }
  console.log("PASS the paragraph that the person reads stays when a panel opens and closes");

  // 설정에서 과정을 펴면 스크롤도 누름도 없이 위의 높이가 바뀐다.
  const summary = page.locator('[data-turn-id="turn-8"] .activity-summary');
  await summary.scrollIntoViewIfNeeded();
  await summary.evaluate((line) => line.scrollIntoView({ block: "start" }));
  await rest();
  const before = await reading();
  await page.evaluate(() => window.akra.settings.set({ conversationDetail: "detailed" }));
  await page.locator('[data-turn-id="turn-8"] .step').first().waitFor();
  await rest();
  await stays(before, "after the steps above opened");
  // 사람이 접은 줄을 누르면 누른 줄이 제자리에 있고 그 아래가 밀린다.
  await page.evaluate(() => window.akra.settings.set({ conversationDetail: "normal" }));
  await page.locator('[data-turn-id="turn-8"] .step').first().waitFor({ state: "detached" });
  await rest();
  await conversation.evaluate((box) => { box.scrollTop -= 40; });
  await rest();
  const line = () => summary.evaluate((element) => element.getBoundingClientRect().top);
  const pressed = await line();
  await summary.click();
  await page.locator('[data-turn-id="turn-8"] .step').first().waitFor();
  await rest();
  assert.ok(Math.abs(await line() - pressed) <= 2, `the pressed line stays: ${pressed}px to ${await line()}px`);
  await clickTool(page, "documents-toggle");
  await page.getByTestId("right-panel").waitFor();
  const opened = await reading();
  await close();
  await stays(opened, "after the steps opened by hand and the panel closed");
  console.log("PASS the text stays when the steps above it open, and the pressed line stays");

  await clickTool(page, "documents-toggle");
  await page.getByTestId("right-panel").waitFor();
  await scrollUp(1_200);
  const place = await reading();
  // 창의 너비를 여러 번 조금씩 바꾼다. 너비를 끄는 것과 같다.
  for (let width = 1_152; width >= 1_000; width -= 8) {
    await app.evaluate(({ BrowserWindow }, next) => BrowserWindow.getAllWindows()[0].setContentSize(next, 900), width);
    await page.waitForTimeout(30);
  }
  assert.ok((await reading()).width < place.width);
  await stays(place, "after the width changed little by little");
  await close();
  await resize(1152);
  await rest();
  console.log("PASS the paragraph stays while the width is dragged");

  await conversation.evaluate((box) => { box.scrollTop = box.scrollHeight; });
  await rest();
  for (const open of [() => page.getByTestId("review-toggle").click(), () => clickTool(page, "documents-toggle")]) {
    await open();
    await page.getByTestId("right-panel").waitFor();
    await rest();
    await close();
    await rest();
    assert.ok(await left() < 2, `the end of the conversation stays in view: ${await left()}px left`);
  }
  // 답이 써지는 동안에는 프레임마다 스크롤 이벤트가 온다. 그 프레임에 입력창이 자라도 맨 아래를 따라간다.
  const input = page.getByTestId("composer-input");
  await input.click();
  await page.evaluate(() => {
    document.querySelector("[data-testid=conversation]").scrollTop -= 1;
    document.execCommand("insertText", false, "줄\n".repeat(8));
  });
  await rest();
  assert.ok(await left() < 2, `the end stays when the input grows in the frame of a scroll: ${await left()}px left`);
  await input.fill("");
  console.log("PASS the end of the conversation stays in view");

  /** 긴 대화로 돌아온다. 처음 그린 프레임부터 문단이 있던 자리에 있다. */
  const comeBack = async (text) => {
    await page.evaluate((wanted) => {
      window.tops = [];
      window.sampling = true;
      const step = () => {
        const box = document.querySelector("[data-testid=conversation]");
        const drawn = [...box?.querySelectorAll(".turn-row p") ?? []];
        if (drawn.some((each) => each.textContent.startsWith("문단"))) {
          const found = drawn.find((each) => each.textContent === wanted);
          window.tops.push(found ? found.getBoundingClientRect().top - box.getBoundingClientRect().top : null);
        }
        if (window.sampling) requestAnimationFrame(step);
      };
      requestAnimationFrame(step);
    }, text);
    await long.click();
    await page.waitForFunction(() => window.tops.length > 20);
    return page.evaluate(() => { window.sampling = false; return window.tops; });
  };
  const leave = async () => { await other.click(); await page.getByText("짧은 답", { exact: true }).waitFor(); };
  for (const distance of [700, 2_000]) {
    await scrollUp(distance);
    const left = await reading();
    await leave();
    const tops = await comeBack(left.text);
    assert.ok(tops.every((top) => top !== null && Math.abs(top - left.top) <= 2), `the paragraph was at ${left.top}px and is drawn at ${[...new Set(tops)]}`);
    // 다른 대화를 보는 동안 대화의 너비가 바뀌었다.
    await leave();
    await resize(1000);
    await comeBack(left.text);
    assert.ok((await reading()).width < left.width);
    await stays(left, "in a narrower conversation that opens again");
    await resize(1152);
    await stays(left, "after the window became wide again");
  }
  console.log("PASS a conversation opens again at the paragraph that the person read");

  await conversation.evaluate((box) => { box.scrollTop = box.scrollHeight; });
  await rest();
  await leave();
  unseen = 0;
  await long.click();
  const divider = page.getByTestId("new-content-divider");
  await divider.waitFor();
  await rest();
  const dividerTop = await divider.evaluate((element) => element.getBoundingClientRect().top - document.querySelector("[data-testid=conversation]").getBoundingClientRect().top);
  assert.ok(dividerTop >= 0 && dividerTop < 40, `the new content starts at the top of the view: ${dividerTop}px`);
  console.log("PASS a conversation with a new turn opens at its start");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
