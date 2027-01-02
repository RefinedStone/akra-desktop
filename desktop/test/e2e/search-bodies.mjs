// 화면 시험: 명령 창이 대화 내용에서도 찾고, 고르면 그 대화의 찾은 자리로 간다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-search-bodies-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
// 사이드바의 목록에 없는 오래된 대화이다. 찾는 글은 최근 10턴 밖에 있다.
const old = { ...listed, id: "old-thread", name: "지난달 배포", cwd: "/work/billing", updatedAt: Math.floor(Date.now() / 1000) - 31 * 86_400 };
// 오늘 열기만 한 옛 대화와 어제 일한 대화이다. 서버의 `updatedAt` 은 열기만 해도 지금이 된다.
const opened = { ...old, id: "opened-thread", name: "열기만 한 대화", recencyAt: old.updatedAt, updatedAt: Math.floor(Date.now() / 1000) };
const worked = { ...old, id: "worked-thread", name: "어제 일한 대화", recencyAt: opened.updatedAt - 86_400, updatedAt: opened.updatedAt - 86_400 };
const turns = Array.from({ length: 25 }, (_, index) => 25 - index).map((number) => ({
  id: `turn-${number}`, status: "completed", error: null, startedAt: null, completedAt: null, durationMs: null,
  items: [{ type: "agentMessage", id: `a-${number}`, phase: null, text: `${"앞의 글\n\n".repeat(20)}${number === 9 ? "결제 재시도 간격은 30초입니다." : number === 2 ? "마감 알림을 보냅니다." : `answer ${number}`}` }],
}));
const searches = [];
const experimental = [];
let fail = false;
let held;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "initialize") experimental.push(params.capabilities.experimentalApi);
    if (method === "thread/search") {
      searches.push(params.searchTerm);
      if (fail) return { error: { code: -32600, message: "thread/search requires experimentalApi capability" } };
      const hits = params.searchTerm === "결제 재시도" ? [{ thread: old, snippet: "... 앞의 글 결제 재시도 간격은 30초입니다." }]
        : params.searchTerm === "릴리스 노트" ? [worked, opened].map((thread) => ({ thread, snippet: "... 릴리스 노트를 씁니다." }))
        : params.searchTerm === "마감 알림" ? [{ thread: old, snippet: "... 마감 알림을 보냅니다." }]
        : params.searchTerm === "Run node" ? [{ thread: { ...listed, preview: "Run node --version" }, snippet: "Run node --version" }]
        : params.searchTerm === "--version" ? [{ thread: { ...listed, preview: "Run node" }, snippet: "... the --version flag prints it" }] : [];
      return { result: { data: hits, nextCursor: null, backwardsCursor: null } };
    }
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...(params.threadId === old.id ? old : listed), turns: [] } } };
    if (method !== "thread/turns/list") return undefined;
    const from = Number(params.cursor ?? 0);
    return { replyAfter: from > 0 ? held?.promise : undefined, result: { data: turns.slice(from, from + 10), nextCursor: from + 10 < turns.length ? String(from + 10) : null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().waitFor();
  const palette = page.getByTestId("palette");
  const input = palette.locator("input");

  await page.keyboard.press("ControlOrMeta+k");
  await input.pressSequentially("결제 재시도");
  // 답을 기다리는 동안 아래 화살표를 눌러도 찾은 줄을 고를 수 있다.
  await input.press("ArrowDown");
  const hit = palette.getByRole("button", { name: /지난달 배포/ });
  await hit.filter({ hasText: "간격은 30초입니다" }).waitFor();
  assert.deepEqual(searches, ["결제 재시도"], "typing asks once, after it stops");
  assert.deepEqual(experimental, [false, true], "only the second connection of the window turns the experimental API on");
  assert.equal(await hit.locator("mark").innerText(), "결제 재시도");
  assert.equal(await hit.locator(".palette-age").innerText(), "31일");
  if (process.env.SHOT) for (let shot = 0; shot < 3; shot += 1) {
    await page.waitForTimeout(150);
    writeFileSync(process.env.SHOT, Buffer.from(await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64")), "base64"));
  }
  await input.press("Enter");
  await page.getByTestId("find-count").filter({ hasText: "턴 1/1" }).waitFor();
  assert.equal(await page.getByTestId("find-input").inputValue(), "결제 재시도");
  const shown = (wanted) => page.waitForFunction((text) => {
    const [range] = CSS.highlights.get("akra-find-current") ?? [];
    if (range?.toString() !== text) return false;
    const view = document.querySelector("[data-testid=conversation]").getBoundingClientRect(), box = range.getBoundingClientRect();
    return box.height > 0 && box.top >= view.top && box.bottom <= view.bottom;
  }, wanted);
  await shown("결제 재시도");
  assert.equal(await page.getByTestId("thread-entry").filter({ hasText: "지난달 배포" }).count(), 1);
  console.log("PASS a word in an old conversation opens it at that word");

  // 이전 턴을 읽는 동안 같은 대화의 다른 결과를 고르면, 그 글로 이어서 찾는다.
  await page.reload();
  await page.getByTestId("thread-entry").first().waitFor();
  held = Promise.withResolvers();
  await page.keyboard.press("ControlOrMeta+k");
  await input.fill("결제 재시도");
  await hit.click();
  await page.getByTestId("find-older").filter({ hasText: "찾는 중" }).waitFor();
  await page.keyboard.press("ControlOrMeta+k");
  await input.fill("마감 알림");
  await hit.click();
  assert.equal(await page.getByTestId("find-input").inputValue(), "마감 알림");
  held.resolve();
  await shown("마감 알림");
  console.log("PASS a newer request continues the running search");

  await page.keyboard.press("ControlOrMeta+k");
  await input.fill("--version");
  await palette.getByText("the --version flag prints it").waitFor();
  assert.equal(await palette.getByRole("button", { name: /Run node/ }).count(), 2, "a match after the first message keeps its own line");
  await input.fill("Run node");
  await palette.getByText("대화 내용에서 찾는 중…").waitFor({ state: "detached" });
  assert.equal(await palette.getByRole("button", { name: /Run node/ }).count(), 1, "a thread found by its name is shown once");
  await input.fill("릴리스 노트");
  await palette.getByRole("button", { name: /어제 일한 대화/ }).waitFor();
  assert.deepEqual(await palette.locator(".palette-age").allInnerTexts(), ["1일", "31일"], "opening an old conversation does not make it a recent result");
  await input.fill("no such words");
  await palette.getByText("결과가 없습니다").waitFor();
  fail = true;
  await input.fill("no such word");
  await palette.getByText("대화 내용은 찾지 못했습니다").waitFor();
  assert.equal(await palette.getByText("결과가 없습니다").count(), 0, "a failed search does not say that nothing exists");
  assert.deepEqual(experimental, [false, true, false, true], "one second connection serves the window");
  await page.keyboard.press("Escape");
  assert.equal(await page.getByTestId("connection-phase").innerText(), "연결됨", "closing the search leaves the window connected");
  console.log("PASS a failed search is not shown as no result");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
