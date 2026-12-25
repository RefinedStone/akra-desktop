// 화면 시험: 대화에서 찾기는 한 턴 안의 모든 자리를 차례로 보인다. 넓은 표와 긴 코드 줄의 옆에 숨은 글도 보인다.
// 가짜 Gateway 만 쓰고 턴을 보내지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-find-every-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const paragraphs = (count) => Array.from({ length: count }, (_, index) => `${index + 1}번째 문단입니다. 창보다 긴 답을 만들려고 넣은 글입니다.`).join("\n\n");
const turn = (id, answer) => ({ id, status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [
  { type: "userMessage", id: `${id}-u`, content: [{ type: "text", text: `${id} 부탁`, text_elements: [] }] }, { type: "agentMessage", id: `${id}-a`, text: answer, phase: "final_answer" }] });
const wideTable = `|${Array.from({ length: 14 }, (_, i) => ` 열이름${i} |`).join("")}\n|${" --- |".repeat(14)}\n|${Array.from({ length: 13 }, (_, i) => ` value_number_${i} |`).join("")} 바늘 |`;
const turns = [
  turn("첫째", `바늘 하나\n\n${paragraphs(30)}\n\n바늘 둘\n\n${paragraphs(30)}\n\n바늘 셋`),
  // 멀리 올리면 둘째 턴이 화면에서 빠지게 하는 턴들이다.
  ...Array.from({ length: 8 }, (_, index) => turn(`사이${index}`, paragraphs(20))),
  turn("둘째", `${wideTable}\n\n${paragraphs(20)}\n\n\`\`\`\n${"x".repeat(200)} ${"긴글".repeat(15)} ${"x".repeat(200)} 바늘\n\`\`\``),
  { ...turn("과정", "끝났습니다."), items: [turn("과정", "").items[0],
    { type: "agentMessage", id: "과정-w", text: "먼저 `접힌()` **작업** 글을 봅니다.", phase: "commentary" },
    { type: "commandExecution", id: "과정-c", command: "rg x", cwd: "/work", processId: null, source: "agent", status: "completed", commandActions: [], aggregatedOutput: "x", exitCode: 0, durationMs: 1 },
    { type: "agentMessage", id: "과정-a", text: "끝났습니다.", phase: "final_answer" }] },
  turn("셋째", `바늘 끝\n\n${paragraphs(30)}\n\n- 먼저 **굵은 글**과 \`code()\` 를\n  [링크](https://example.com) 다음에 둔다.`),
];
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [{ ...listed, id: "find", name: "찾을 대화" }], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, id: "find", name: "찾을 대화", turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: [...turns].reverse(), nextCursor: null, backwardsCursor: null } };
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
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").filter({ hasText: "찾을 대화" }).click();
  await page.locator(".user-message").filter({ hasText: "셋째 부탁" }).waitFor();
  const input = page.getByTestId("composer-input");
  await input.press("ControlOrMeta+f");
  const find = page.getByTestId("find-input");

  /** 지금 자리가 하나이고, 대화와 그 안의 스크롤 상자에서 모두 보일 때까지 기다린다. 둘레의 글을 준다. */
  const seen = async (count) => {
    await page.getByTestId("find-count").filter({ hasText: new RegExp(`^${count}$`) }).waitFor();
    return (await page.waitForFunction(() => {
      const ranges = [...CSS.highlights.get("akra-find-current") ?? []];
      if (ranges.length !== 1) return false;
      const found = ranges[0].getBoundingClientRect();
      for (let box = ranges[0].startContainer.parentElement; box; box = box.parentElement) {
        if (!["auto", "scroll"].includes(getComputedStyle(box).overflowX)) continue;
        const view = box.getBoundingClientRect();
        if (found.left < view.left - 1 || found.right > view.right + 1 || found.top < view.top - 1 || found.bottom > view.bottom + 1) return false;
      }
      return ranges[0].startContainer.textContent.trim().slice(-5);
    })).jsonValue();
  };
  await find.fill("바늘");
  assert.equal(await seen("턴 1/3 · 1/3"), "바늘 하나");
  await find.press("Enter");
  assert.equal(await seen("턴 1/3 · 2/3"), "바늘 둘");
  await find.press("Enter");
  assert.equal(await seen("턴 1/3 · 3/3"), "바늘 셋");
  console.log("PASS Enter goes to each place in one turn");

  await find.press("Enter");
  assert.equal(await seen("턴 2/3 · 1/2"), "바늘");
  await find.press("Enter");
  assert.match(await seen("턴 2/3 · 2/2"), /바늘$/);
  console.log("PASS a place at the side of a wide table and of a long line of code comes into view");

  // 화면에 보이는 대로 넣으면, 문법 글자와 줄바꿈이 사이에 있어도 찾아서 모두 표시한다.
  await find.fill("굵은 글과 code() 를 링크 다음에");
  await seen("턴 1/1");
  assert.equal(await page.evaluate(() => [...CSS.highlights.get("akra-find-current")][0].toString().replace(/\s/g, " ")), "굵은 글과 code() 를 링크 다음에");
  // 접힌 작업 과정에만 있으면 그것을 편다.
  await find.fill("접힌() 작업 글");
  await seen("턴 1/1");
  assert.equal(await page.evaluate(() => [...CSS.highlights.get("akra-find-current")][0].toString()), "접힌() 작업 글");
  await find.fill("바늘");
  assert.equal(await seen("턴 1/3 · 1/3"), "바늘 하나");
  console.log("PASS a phrase over bold text, code, a line break, and a link is found and marked");

  // 상자의 절반보다 긴 글도 잘리지 않는다.
  await find.fill("긴글".repeat(15));
  await seen("턴 1/1");
  await find.fill("바늘");
  assert.equal(await seen("턴 1/3 · 1/3"), "바늘 하나");
  await find.press("Enter");
  await find.press("Enter");
  assert.equal(await seen("턴 1/3 · 3/3"), "바늘 셋");
  // 멀리 있는 턴을 그리기 전에 또 눌러도 그 턴을 건너뛰지 않는다.
  await find.press("Enter");
  await find.press("Enter");
  await seen("턴 2/3 · [12]/2");
  if (await page.getByTestId("find-count").innerText() === "턴 2/3 · 1/2") await find.press("Enter");
  await seen("턴 2/3 · 2/2");
  console.log("PASS a long found text is not cut");

  await find.press("Enter");
  assert.equal(await seen("턴 3/3"), "바늘 끝");
  await find.press("Enter");
  assert.equal(await seen("턴 1/3 · 1/3"), "바늘 하나");
  await find.press("Shift+Enter");
  assert.equal(await seen("턴 3/3"), "바늘 끝");
  await find.press("Shift+Enter");
  assert.match(await seen("턴 2/3 · 2/2"), /바늘$/);
  await page.getByRole("button", { name: "이전", exact: true }).click();
  assert.equal(await seen("턴 2/3 · 1/2"), "바늘");
  // 손으로 멀리 올려 그 턴이 화면에서 사라져도 다음 자리로 돌아온다.
  await page.getByTestId("conversation").evaluate((element) => { element.scrollTop = 0; });
  await page.locator('[data-turn-id="둘째"]').waitFor({ state: "detached" });
  await page.getByRole("button", { name: "다음", exact: true }).click();
  assert.match(await seen("턴 2/3 · 2/2"), /바늘$/);
  console.log("PASS Shift+Enter goes back, and the ends join");

  // 거꾸로 가서 마지막 자리를 고른 뒤에 답이 자라도 보던 자리에 남는다.
  await find.press("Enter");
  await seen("턴 3/3");
  await find.press("Shift+Enter");
  await seen("턴 2/3 · 2/2");
  gateway.sendAppServerNotification("item/agentMessage/delta", { threadId: "find", turnId: "둘째", itemId: "둘째-a", delta: "\n\n바늘" });
  assert.match(await seen("턴 2/3 · 2/3"), /바늘$/);
  console.log("PASS a growing answer does not move the chosen place");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
