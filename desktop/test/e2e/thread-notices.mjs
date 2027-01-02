// 화면 시험: Codex 가 알린 문제(시작하지 못한 MCP 서버, 무시한 설정)가 입력창 위에 보인다. 턴을 보내지 않는다 (가짜 Gateway).
// 알림의 모양은 로그인 정보가 없는 codex 0.177.1 app-server 에서 확인했다 (2026-12-24).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-thread-notices-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const now = Math.floor(Date.now() / 1000);
const data = ["one", "two"].map((id, index) => ({ ...listed, id, name: `스레드 ${id}`, cwd: "/work", updatedAt: now - index * 60, status: { type: "idle" } }));
let asked = false;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : data, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...data.find(({ id }) => id === params.threadId), turns: [] } } };
    if (method === "turn/start") asked = true;
    if (method === "turn/start") return { result: { turn: { id: "refused", status: "inProgress", items: [], itemsView: "full", error: null, startedAt: now, completedAt: null, durationMs: null } } };
    if (method === "thread/turns/list") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
const mcp = (threadId, name, status, error = null) => gateway.sendAppServerNotification("mcpServer/startupStatus/updated", { threadId, name, environmentId: null, status, error, failureReason: null });
const warn = (threadId, message) => gateway.sendAppServerNotification("warning", { threadId, message });

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  const open = (id) => page.getByTestId("thread-entry").filter({ hasText: `스레드 ${id}` }).click();
  const notices = page.getByTestId("thread-notices"), line = notices.getByRole("status");
  await page.getByTestId("thread-entry").first().waitFor({ timeout: 30_000 });
  await open("one");
  mcp("one", "docs", "starting");
  mcp("one", "docs", "failed", "MCP client for `docs` failed to start: MCP startup failed: program not found");
  mcp("one", "crash", "failed", "connection closed: initialize response");
  warn("one", "Codex is ignoring 1 unrecognized configuration setting.\n  user: `not_a_setting` is ignored.");
  await line.getByText("쓸 수 없는 MCP 서버: docs, crash · 경고 1개").waitFor();
  await notices.getByRole("button", { expanded: false }).click();
  await notices.getByText("program not found").waitFor();
  await notices.getByText("`not_a_setting` is ignored.").waitFor();
  console.log("PASS a thread says which tools it lacks and why");

  // 보지 않는 스레드의 알림은 그 스레드에 남고, 서버가 다시 시작되면 없어진다.
  warn("two", "Second thread warning");
  mcp("one", "crash", "ready");
  await line.getByText("쓸 수 없는 MCP 서버: docs · 경고 1개").waitFor();
  await open("two");
  await line.getByText("Second thread warning").waitFor();
  await open("one");
  await notices.getByRole("button", { name: "알림 닫기" }).click();
  await notices.waitFor({ state: "detached" });
  mcp("two", "docs", "failed", "MCP client for `docs` failed to start: MCP startup failed: program not found");
  await open("two");
  await line.getByText("Second thread warning", { exact: true }).waitFor();
  console.log("PASS a notice that the person closed does not come back in another thread");

  // hook 이 막은 말은 대화에 남지 않는다. 서버는 빈 턴을 끝내고 까닭을 hook 의 알림으로만 준다.
  const hook = (status, text) => gateway.sendAppServerNotification("hook/completed", { threadId: "two", turnId: "refused", run: { id: "user-prompt-submit:0:/work/hooks.json", eventName: "userPromptSubmit",
    handlerType: "command", executionMode: "sync", scope: "turn", sourcePath: "/work/hooks.json", source: "user", displayOrder: 0, status, statusMessage: null, startedAt: now, completedAt: now, durationMs: 200, entries: text ? [{ kind: "feedback", text }] : [] } });
  await page.getByTestId("composer-input").fill("비밀번호는 1234 입니다");
  await page.getByTestId("composer-input").press("Enter");
  for (let wait = 0; !asked; wait += 1) {
    assert.ok(wait < 200, "the message was not sent");
    await page.waitForTimeout(50);
  }
  const refused = { id: "refused", items: [], itemsView: "full", error: null, startedAt: now, completedAt: null, durationMs: null };
  gateway.sendAppServerNotification("turn/started", { threadId: "two", turn: { ...refused, status: "inProgress" } });
  await page.getByTestId("composer-interrupt").waitFor();
  hook("blocked", "비밀번호를 보내지 마세요");
  gateway.sendAppServerNotification("turn/completed", { threadId: "two", turn: { ...refused, status: "completed", completedAt: now, durationMs: 900 } });
  await page.getByTestId("composer-interrupt").waitFor({ state: "detached" });
  await notices.getByRole("button", { expanded: false }).click();
  await line.getByText("UserPromptSubmit hook 이 이 말을 막았습니다.").waitFor();
  await notices.getByText("비밀번호를 보내지 마세요").waitFor();
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "hook-refused.png") });
  await page.getByTestId("composer-input").press("ArrowUp");
  assert.equal(await page.getByTestId("composer-input").inputValue(), "비밀번호는 1234 입니다", "the text is not lost");
  console.log("PASS a message that a hook refused says why");

  await page.reload();
  await page.getByTestId("thread-entry").first().waitFor({ timeout: 30_000 });
  await open("one");
  mcp("one", "docs", "failed", "MCP client for `docs` failed to start: MCP startup failed: program not found");
  mcp("one", "docs-two", "failed", "timed out");
  await line.getByText("쓸 수 없는 MCP 서버: docs-two", { exact: true }).waitFor();
  console.log("PASS a closed notice stays closed after a restart of the window");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
