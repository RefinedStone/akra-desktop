// 위로 올려 읽은 이전 쪽이 비어 있어도, 그 뒤에 맨 아래에서 새 출력을 따라간다. 합성 기록만 쓰고 모델 턴은 보내지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { BASIC_RECORDING, startFakeGateway, THREAD_START_RECORDING, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const userData = await mkdtemp(join(tmpdir(), "akra-older-turns-"));
const template = (await readFile(THREAD_START_RECORDING, "utf8")).trim().split(/\r?\n/)
  .map((line) => JSON.parse(JSON.parse(line).text)).find((frame) => frame.result?.thread).result.thread;
const thread = { ...template, id: "older-turns", name: "Older turns", cwd: "/fixture/repo" };
const paragraphs = (label) => Array.from({ length: 40 }, (_, line) => `${label} ${line}`).join("\n\n");
const turn = (id, status = "completed") => ({ id, status, itemsView: "full", error: null, startedAt: null, completedAt: null, durationMs: null,
  items: status === "completed" ? [{ type: "agentMessage", id: `${id}-answer`, text: paragraphs(id) }] : [] });
const olderReads = [];
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: [thread], nextCursor: null } };
    if (method === "thread/resume") return { result: { thread } };
    if (method === "thread/turns/list" && params.cursor) {
      olderReads.push(params.cursor);
      return { result: { data: [], nextCursor: null } };
    }
    if (method === "thread/turns/list") return { result: { data: [turn("turn-2"), turn("turn-1")], nextCursor: "older" } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env, timeout: 30_000 });
  const page = await app.firstWindow({ timeout: 30_000 });
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").filter({ hasText: thread.name }).click();
  const conversation = page.getByTestId("conversation");
  await conversation.getByText("turn-2 39", { exact: true }).waitFor({ timeout: 15_000 });
  const gap = () => conversation.evaluate((element) => element.scrollHeight - element.scrollTop - element.clientHeight);
  const atBottom = () => page.waitForFunction(() => {
    const element = document.querySelector('[data-testid="conversation"]');
    return element.scrollHeight - element.scrollTop - element.clientHeight < 40;
  }, null, { timeout: 5_000 });

  // 숨긴 창은 1초에 한 번만 그릴 수 있다 (예: 화면이 꺼진 PC). 스크롤 이벤트는 그릴 때 오므로 시간이 아니라 프레임을 기다린다.
  const frames = (count) => page.evaluate(async (wanted) => { for (let frame = 0; frame < wanted; frame += 1) await new Promise(requestAnimationFrame); }, count);
  await frames(4);
  await conversation.evaluate((element) => { element.scrollTop = 300; });
  await frames(2);
  await conversation.evaluate((element) => { element.scrollTop = 0; });
  await page.getByTestId("load-older").waitFor({ state: "detached" });
  assert.deepEqual(olderReads, ["older"]);
  // 높이를 재며 목록이 자라므로 맨 아래에 머물 때까지 내린다.
  for (let previous = -1, height = 0; previous !== height;) {
    previous = height;
    height = await conversation.evaluate((element) => { element.scrollTop = element.scrollHeight; return element.scrollHeight; });
    await frames(2);
  }
  await atBottom();

  gateway.sendAppServerNotification("turn/started", { threadId: thread.id, turn: turn("turn-3", "inProgress") });
  gateway.sendAppServerNotification("item/completed", { threadId: thread.id, turnId: "turn-3", item: { type: "agentMessage", id: "live", text: paragraphs("live") } });
  await conversation.getByText("live 39", { exact: true }).waitFor({ state: "attached", timeout: 5_000 });
  await atBottom().catch(async () => assert.fail(`new output is ${await gap()}px below the view`));
  assert(!gateway.receivedMethods.some((method) => method.startsWith("turn/")));
  console.log("PASS the conversation follows new output after an empty older page");
} finally {
  try {
    await app?.close();
  } finally {
    await gateway.close();
    await rm(userData, { recursive: true, force: true, maxRetries: 5 });
  }
}
