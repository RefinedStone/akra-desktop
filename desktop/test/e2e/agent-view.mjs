// #3172 (plan 36 §5.7): the model's ui_present view is drawn from the conversation history in place of its tool call.
// Raw HTML, scripts and remote images do not render. A wrong view stays an ordinary tool step. Only the latest view's
// reply buttons are live; a reply sends exactly one turn/start with {"akra_answer":{"view_id",...}}. After the thread is
// reopened the view is still drawn and the answer in the history keeps it closed. An open action opens a side panel.
// Fake Gateway, hidden window, no model turn.
import { clickTool } from "./fixtures/toolMenu.mjs";
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import * as fake from "../fake-gateway/fakeGateway.ts";
import { isolatedGitEnvironment } from "./fixtures/isolatedGit.ts";
import { acceptConfirms } from "./fixtures/confirm.mjs";

const root = await mkdtemp(join(tmpdir(), "akra-agent-view-"));
const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const cwd = "/work/example-app";
const threadA = "01a1abfb-8f0a-7581-a8e4-c2953347f470", threadB = "01a1abfb-8f0a-7581-a8e4-c2953347f471";
const oldId = "1f8e2a4c-1111-4222-8333-944455556666", newId = "2f8e2a4c-1111-4222-8333-944455556666";
const presented = (id, viewId, view) => ({
  type: "mcpToolCall", id, server: "akra_desktop", environmentId: null, tool: "ui_present", status: "completed",
  arguments: { view }, appContext: null, mcpAppUi: null, pluginId: null, readOnlyHint: null,
  result: { content: [{ type: "text", text: JSON.stringify({ status: "done", result: `view_id=${viewId}. The view is shown.` }) }], structuredContent: null, _meta: null },
  error: null, durationMs: 2,
});
const oldView = presented("old-call", oldId, { title: "지난 보기", parts: [{ type: "actions", items: [{ type: "reply", id: "old", label: "지난 답" }] }] });
const wrongView = presented("wrong-call", "3f8e2a4c-1111-4222-8333-944455556666", { parts: [{ type: "html", html: "<b>x</b>" }] });
const newView = presented("new-call", newId, { title: "배포 확인", parts: [
  { type: "text", markdown: "**dev** 에 올릴까요? <b id=\"raw-html\">raw</b> <script>window.__agentViewScript = 1</script> ![logo](https://example.invalid/a.png) [변경](akra:review?path=a.txt)" },
  { type: "table", columns: ["파일", "줄"], rows: [["a.ts", "+3"], ["b.ts", "-1"]] },
  { type: "list", items: ["첫째", "둘째"], ordered: true },
  { type: "fields", items: [{ label: "브랜치", value: "dev" }] },
  { type: "actions", items: [{ type: "reply", id: "approve", label: "올리기" }, { type: "open", label: "변경 보기", target: "akra:panel/review" }] },
  { type: "actions", items: [{ type: "reply", id: "later", label: "나중에" }] },
] });
const turn = (id, items) => ({ id, status: "completed", itemsView: "full", startedAt: 1, completedAt: 2, durationMs: 1, error: null, items });
const user = (id, text) => ({ type: "userMessage", id, clientId: null, content: [{ type: "text", text, text_elements: [] }] });

try {
  const recordings = [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING];
  const resumeA = structuredClone(fake.loadReplayTable(recordings[1]).get("thread/resume").result);
  resumeA.thread.turns = [turn("old-turn", [user("old-user", "정리해 줘"), oldView, wrongView]), turn("new-turn", [user("new-user", "다시"), newView])];
  const resumeB = JSON.parse(JSON.stringify(resumeA).replaceAll(threadA, threadB));
  resumeB.thread.turns = [];
  const starts = [];
  const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), recordings, {
    hosts: ["cloud"],
    readThread: (params) => structuredClone(params.threadId === threadB ? resumeB : resumeA),
    appServer(method, params) {
      if (method === "thread/list") return { result: { data: [
        { id: threadA, name: "View A", preview: "View A", cwd, updatedAt: 1762350899 },
        { id: threadB, name: "View B", preview: "View B", cwd, updatedAt: 1762350898 },
      ], nextCursor: null, backwardsCursor: null } };
      if (method === "akra/context/manifest") return { result: { manifest: { id: "a".repeat(64), entries: [] }, changed: false, unverifiedCount: 0 } };
      if (method !== "turn/start" && method !== "turn/steer") return undefined;
      starts.push({ method, params });
      // A successful acknowledgement is required to mark a view answered.
      // Unknown-dispatch replay is covered by the ask screen and shared claim tests.
      const text = params.input?.find((input) => input.type === "text")?.text ?? "";
      resumeA.thread.turns.push(turn("answer-turn", [user("answer-user", text)]));
      return { result: { turn: { id: "answer-turn", status: "completed", items: [], error: null } } };
    },
  });
  const env = { ...isolatedGitEnvironment(), AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile"), AKRA_HOME: root };
  delete env.ELECTRON_RUN_AS_NODE;
  const app = await electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
    args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  try {
    const page = await app.firstWindow();
    await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
    const open = (name) => page.getByTestId("thread-entry").filter({ hasText: name }).click();
    const latest = page.locator(`[data-testid="agent-view"][data-view-id="${newId}"]`);
    // Open the remote copy first, without ever opening a local thread. Both hosts reuse the same IDs.
    await acceptConfirms(page);
    await page.getByRole("button", { name: "검색과 명령" }).click();
    await page.getByTestId("palette").getByText("Dots 켜기 / 끄기").click();
    await page.getByTestId("remote-thread-entry").filter({ hasText: "View A" }).click({ timeout: 15_000 });
    await latest.waitFor({ timeout: 15_000 });
    assert.equal(await latest.getByTestId("agent-view-save").count(), 1, "a remote view can be saved before any local thread is opened");
    assert.equal(await latest.getByTestId("agent-view-open").isDisabled(), true);
    assert.equal(await latest.getByTestId("akra-reference-link").count(), 0);
    await latest.getByTestId("agent-view-save").click();
    const stored = await page.evaluate(() => JSON.parse(localStorage.getItem("akra.savedViews")));
    assert.equal(stored[0].threadId, threadA);
    assert.equal(stored[0].sourceHost, "cloud");
    await open("View B");
    // 대화를 바꾸면 입력창을 새로 만든다. 앞 대화의 것이 남으면 안 된다. View B 는 기록을 읽지 못해 압축할 것이 없다.
    for (const [name, compaction] of [["View A", 1], ["View B", 0]]) {
      await open(name);
      await page.waitForFunction((count) => document.querySelector('[data-testid="composer-input"]')
        && document.querySelectorAll('[data-testid="thread-compaction"]').length === count, compaction);
      await page.waitForTimeout(300);
      assert.deepEqual([await page.getByTestId("thread-compaction").count(), await page.getByTestId("composer-input").count()], [compaction, 1], `one composer in ${name}`);
    }
    await latest.waitFor({ state: "detached", timeout: 10_000 });
    await page.getByTestId("remote-thread-entry").filter({ hasText: "View A" }).click();
    await latest.getByTestId("agent-view-save").filter({ hasText: "패널에 저장함" }).click({ timeout: 10_000 });
    const resaved = await page.evaluate(() => JSON.parse(localStorage.getItem("akra.savedViews")));
    assert.deepEqual(resaved.map(({ threadId, sourceHost }) => [threadId, sourceHost]), [[threadA, "cloud"]]);
    await open("View A");
    await latest.getByTestId("agent-view-save").filter({ hasText: /^패널에 저장$/ }).waitFor({ timeout: 10_000 });
    const older = page.locator(`[data-testid="agent-view"][data-view-id="${oldId}"]`);
    await latest.waitFor({ timeout: 15_000 });
    await older.waitFor();
    assert.equal(await page.getByTestId("agent-view").count(), 2, "the wrong view is not drawn as a view");
    assert.equal(await latest.getAttribute("role"), "group");

    // 글은 Markdown 이다. 원시 HTML, 스크립트, 원격 이미지는 그리지 않는다.
    assert.equal(await latest.locator("strong").first().innerText(), "dev");
    assert.equal(await latest.locator("#raw-html, b, script, img").count(), 0);
    assert.equal(await page.evaluate(() => window.__agentViewScript), undefined);
    assert.equal(await latest.locator("table th").count(), 2);
    assert.equal(await latest.locator("table tbody tr").count(), 2);
    assert.equal(await latest.locator("ol li").count(), 2);
    assert.match(await latest.locator("dl").innerText(), /브랜치\s*dev/);

    // 가장 나중의 view 만 답을 받는다.
    assert.equal(await older.getByTestId("agent-view-reply").isDisabled(), true, "an older view cannot be answered");
    const reply = latest.getByTestId("agent-view-reply").first();
    const otherReply = latest.getByTestId("agent-view-reply").nth(1);
    assert.equal(await reply.isDisabled(), false);
    assert.equal(await otherReply.isDisabled(), false);

    await latest.getByTestId("agent-view-open").click();
    await page.getByTestId("right-panel").waitFor({ timeout: 5_000 });
    assert.equal(starts.length, 0, "an open action sends nothing");

    // 다른 창이 같은 답을 잡고 있으면 보내지 않고 까닭을 보인다. 놓은 뒤에 다시 누르면 그 오류는 사라진다.
    const claim = await page.evaluate(([thread, id]) => window.akra.agentUi.claimReply(thread, { kind: "view", id }), [threadA, newId]);
    await reply.click();
    await latest.getByRole("alert").filter({ hasText: "다른 창" }).waitFor({ timeout: 10_000 });
    await page.evaluate((token) => window.akra.agentUi.finishReply(token, false), claim);
    await reply.click();
    await latest.getByTestId("agent-view-answered").waitFor({ timeout: 10_000 });
    assert.equal(await latest.getByRole("alert").count(), 0, "a sent reply clears the error of the try before it");
    assert.equal(await reply.isDisabled(), true, "the answered view cannot send again");
    assert.equal(await otherReply.isDisabled(), true, "every actions part of the view shares one answer");
    await otherReply.click({ force: true }).catch(() => undefined);
    assert.equal(starts.length, 1, "exactly one reply is dispatched");
    const sent = starts[0].params.input.find((input) => input.type === "text").text;
    assert.deepEqual(JSON.parse(sent), { akra_answer: { view_id: newId, values: { action: "approve" } } });

    await open("View B");
    await page.waitForFunction(() => !document.querySelector('[data-testid="agent-view"]'), null, { timeout: 10_000 });
    await open("View A");
    await latest.waitFor({ timeout: 15_000 });
    await latest.getByTestId("agent-view-answered").waitFor({ timeout: 10_000 });
    assert.equal(await latest.getByTestId("agent-view-reply").first().isDisabled(), true, "after reopening, the history keeps the view answered");
    assert.equal(await latest.getByTestId("agent-view-reply").nth(1).isDisabled(), true);
    assert.equal(starts.length, 1);

    // AU11: 사람이 view 를 "보기" 패널에 저장한다. 패널은 같은 부품으로 그리고 답 버튼은 꺼져 있다.
    await latest.getByTestId("agent-view-save").click();
    await latest.getByTestId("agent-view-save").filter({ hasText: "패널에 저장함" }).waitFor({ timeout: 5_000 });
    await clickTool(page, "saved-views-toggle");
    const saved = page.getByTestId("saved-view");
    await saved.first().waitFor({ timeout: 10_000 });
    assert.equal(await saved.count(), 2, "matching IDs on different hosts do not overwrite one another");
    const remote = saved.filter({ hasText: "cloud" });
    assert.equal(await remote.getByTestId("agent-view-open").isDisabled(), true);
    assert.equal(await remote.getByTestId("akra-reference-link").count(), 0);
    await remote.getByTestId("saved-view-remove").click();
    await remote.waitFor({ state: "detached", timeout: 5_000 });
    assert.equal(await saved.count(), 1);
    await page.getByTestId("toast-action").click();
    await remote.waitFor({ timeout: 5_000 });
    await remote.getByTestId("saved-view-remove").click();
    await remote.waitFor({ state: "detached", timeout: 5_000 });
    assert.equal(await saved.getAttribute("data-view-id"), newId);
    assert.equal(await saved.locator("table tbody tr").count(), 2);
    assert.equal(await saved.locator("#raw-html, b, script, img").count(), 0);
    assert.equal(await saved.getByTestId("agent-view-reply").first().isDisabled(), true, "a saved view cannot answer");
    assert.equal(await saved.getByTestId("agent-view-open").isDisabled(), false, "the source thread can open the saved view's reference");
    await open("View B");
    await page.waitForFunction(() => document.querySelector('[data-testid="saved-view"] [data-testid="agent-view-open"]')?.disabled === true, null, { timeout: 10_000 });
    assert.equal(await saved.getByTestId("akra-reference-link").count(), 0, "another thread cannot open the saved view's Markdown reference");
    assert.match(await saved.innerText(), /변경/, "the Markdown reference stays as text");
    await open("View A");
    await page.waitForFunction(() => document.querySelector('[data-testid="saved-view"] [data-testid="agent-view-open"]')?.disabled === false, null, { timeout: 10_000 });
    assert.equal(await saved.getByTestId("akra-reference-link").count(), 1, "the source thread can open the saved view's Markdown reference");
    await saved.getByTestId("saved-view-remove").click();
    await page.waitForFunction(() => !document.querySelector('[data-testid="saved-view"]'), null, { timeout: 5_000 });
    await latest.getByTestId("agent-view-save").filter({ hasText: /^패널에 저장$/ }).waitFor({ timeout: 5_000 });
    // Previous versions did not record the host. A matching local thread cannot establish ownership.
    await page.evaluate(({ id, threadId, view, savedAt }) => {
      localStorage.setItem("akra.savedViews", JSON.stringify([{ id, threadId, view, savedAt }]));
      window.dispatchEvent(new StorageEvent("storage", { key: "akra.savedViews" }));
    }, stored[0]);
    await saved.waitFor({ timeout: 5_000 });
    assert.equal(await saved.getByTestId("agent-view-open").isDisabled(), true);
    assert.equal(await saved.getByTestId("akra-reference-link").count(), 0);
    await saved.getByTestId("saved-view-remove").click();
    await saved.waitFor({ state: "detached", timeout: 5_000 });
    assert.equal(starts.length, 1, "saving and removing send nothing");
    console.log("PASS Electron ui_present view: drawn from history without HTML or images, only the latest view answers once with view_id, kept after reopen, saved to and removed from the views panel, opened only from the source thread (buttons and Markdown links), save mark follows the stored list");
  } finally {
    await app.close();
    await gateway.close();
  }
} finally {
  await rm(root, { recursive: true, force: true });
}
