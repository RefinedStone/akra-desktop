// Exercise the local composer against synthetic responses without calling a model.
import { openPop } from "./fixtures/composerBar.mjs";
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import {
  APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, loadReplayTable, startFakeGateway, uniqueTestEndpoint,
} from "../fake-gateway/fakeGateway.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-context-consent-"));
const template = loadReplayTable(APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const thread = { ...template, name: "Context fixture", turns: [], status: { type: "idle" } };
const contexts = [];
const sent = [];
let stale = true;
const documents = [{ kind: "github", key: "acme/repo#7", observedVersion: "version-1" }];
const gateway = await startFakeGateway(uniqueTestEndpoint(), [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: [thread], nextCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread } };
    if (method === "thread/turns/list" || method === "thread/items/list") {
      return { result: { data: [], nextCursor: null, backwardsCursor: null } };
    }
    if (method === "akra/context/turnProposal") {
      contexts.push(params);
      return { result: { proposalId: String(contexts.length).repeat(32), items: documents } };
    }
    if (method === "turn/start") {
      sent.push(params);
      if (params.akraContextProposal && stale) return { error: { code: -32000, message: "Gate rejected stale context" } };
      return { result: { turn: { id: "submitted-" + sent.length, status: "inProgress", items: [] } } };
    }
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
let app;
try {
  app = await electron.launch({
    executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
    args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env,
  });
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  const input = page.getByTestId("composer-input");
  const approve = page.getByRole("button", { name: "자료와 함께 보내기" });
  const review = page.getByRole("button", { name: "자료 확인" });
  await input.fill("Review the implementation");
  const contextReview = await openPop(page, "composer-add");
  await contextReview.getByTestId("add-documents").click();
  await contextReview.getByLabel("작업 ID").fill("T01");
  await contextReview.getByLabel("저장소 상대 경로").fill("src/lib.rs");
  await review.click();
  await page.getByText("acme/repo#7", { exact: true }).waitFor();
  assert.deepEqual(contexts[0], { threadId: thread.id, taskId: "T01", paths: ["src/lib.rs"] });
  assert.equal(sent.length, 0, "preview never starts a turn");

  await input.fill("Review the updated implementation");
  await approve.waitFor({ state: "hidden" });
  await review.click();
  await approve.click();
  await page.getByText("Gate rejected stale context").waitFor();
  assert.equal(await input.inputValue(), "Review the updated implementation");
  assert.equal(sent[0].akraContextProposal, "2".repeat(32));
  assert.equal(sent[0].input.length, 1, "Desktop can only send the original prompt and the opaque approval");
  assert.equal(sent[0].input[0].text, "Review the updated implementation");

  stale = false;
  await review.click();
  await approve.click();
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "");
  assert.equal(sent[1].akraContextProposal, "3".repeat(32));
  // 턴이 시작되면 문서 칸은 할 일이 끝나서 닫힌다.
  gateway.sendAppServerNotification("turn/started", { threadId: thread.id, turn: { id: "submitted-2", status: "inProgress", error: null, items: [] } });
  await contextReview.waitFor({ state: "detached" });
  gateway.sendAppServerNotification("turn/completed", {
    threadId: thread.id, turn: { id: "submitted-2", status: "completed", error: null, items: [] },
  });
  await input.fill("Ordinary follow-up");
  await page.getByRole("button", { name: "지금 보내기", exact: true }).click();
  await page.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "");
  assert.equal(sent[2].input[0].text, "Ordinary follow-up");
  assert.ok(!("akraContextProposal" in sent[2]));
  console.log("PASS approved document preview, stale rejection with draft preservation, and ordinary send");
} finally {
  if (app) await app.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
