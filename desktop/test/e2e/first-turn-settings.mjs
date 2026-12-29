// 화면 시험: 새 스레드 화면에서 고른 모델, 추론 수준, 권한이 첫 메시지에 실린다. 모델은 부르지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";
import { closePop, openPop, option } from "./fixtures/composerBar.mjs";
import { everyFolderExists } from "./fixtures/folders.mjs";

const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const userData = await mkdtemp(join(tmpdir(), "akra-first-turn-"));
const template = (await readFile(new URL("../fake-gateway/fixtures/thread-start.jsonl", import.meta.url), "utf8"))
  .trim().split(/\r?\n/).map((line) => JSON.parse(JSON.parse(line).text)).find((frame) => frame.result?.thread).result.thread;
const thread = (id, cwd) => ({ ...template, id, name: id, cwd, turns: [] });
const model = (id, efforts, isDefault = false) => ({ model: id, displayName: id, hidden: false, isDefault, defaultReasoningEffort: efforts[0],
  supportedReasoningEfforts: efforts.map((reasoningEffort) => ({ reasoningEffort, description: reasoningEffort })) });
const starts = [], turns = [], reads = [];
let sandboxMode = "workspace-write";
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [thread("listed", "/w/app"), thread("other", "/w/other")], nextCursor: null } };
    if (method === "model/list") return { result: { data: [model("model-a", ["low", "high"], true), model("model-b", ["medium", "high"])], nextCursor: null } };
    if (method === "config/read") {
      reads.push(params.cwd);
      return { result: { origins: {}, layers: null, config: params.cwd === "/w/other" ? { model: "model-b", model_reasoning_effort: "high", approval_policy: null, sandbox_mode: null }
        : { model: null, model_reasoning_effort: null, approval_policy: "on-request", sandbox_mode: sandboxMode } } };
    }
    if (method === "thread/start") {
      starts.push(params);
      return { result: { thread: thread(`started-${starts.length}`, params.cwd), model: "model-a", reasoningEffort: "low", approvalPolicy: "on-request",
        sandbox: { type: "workspaceWrite", writableRoots: [], networkAccess: false, excludeTmpdirEnvVar: false, excludeSlashTmp: false } } };
    }
    if (method === "turn/start") {
      turns.push(params);
      return { result: { turn: { id: `turn-${turns.length}`, status: "inProgress", items: [], error: null } } };
    }
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").nth(1).waitFor();
  await everyFolderExists(app, page);
  const chip = (name) => page.getByTestId(`next-turn-${name}`);
  const pickFolder = async (cwd) => {
    const picker = page.getByTestId("home").locator(".home-pickers .picker").first();
    await picker.locator(":scope > button").click();
    await picker.getByRole("option").filter({ hasText: cwd }).click();
  };

  // 폴더를 고르지 않고 넓은 권한을 골랐다. 보내면 폴더부터 고르고, 그 폴더의 기본값으로 확인한다.
  await app.evaluate(({ dialog }) => { dialog.showOpenDialog = async () => ({ canceled: false, filePaths: ["/w/picked"] }); });
  await option(await openPop(page, "next-turn-policy"), "dangerFullAccess").click();
  await closePop(page, "next-turn-policy");
  await page.getByRole("button", { name: "넓은 권한 적용 확인" }).click();
  await page.getByTestId("composer-input").fill("폴더 없이 보낸 글");
  await page.getByTestId("composer-send").click();
  await page.locator(".home-pickers").getByText("/w/picked").waitFor();
  await page.getByRole("button", { name: "넓은 권한 적용 확인" }).waitFor();
  assert.equal(starts.length, 0, "a permission that was confirmed without a folder does not start a thread");
  assert.equal(await page.getByTestId("composer-input").inputValue(), "폴더 없이 보낸 글");
  await page.getByRole("button", { name: "기본값으로 되돌리기" }).click();
  await page.getByTestId("composer-input").fill("");
  console.log("PASS a permission is confirmed for the folder of the thread");

  await pickFolder("/w/other");
  await chip("model").filter({ hasText: "model-b" }).waitFor();
  await chip("effort").filter({ hasText: "high" }).waitFor();
  assert.match(await chip("policy").innerText(), /기본 권한/, "a default that Codex decides by folder trust is not guessed");
  await pickFolder("/w/app");
  await chip("model").filter({ hasText: "model-a" }).waitFor();
  await chip("effort").filter({ hasText: "low" }).waitFor();
  await chip("policy").filter({ hasText: "작업 폴더 쓰기" }).waitFor();
  assert.deepEqual(reads.slice(-2), ["/w/other", "/w/app"]);
  // 화면을 켜 둔 채 Codex 앱에서 기본 권한을 바꾸고 돌아왔다.
  sandboxMode = "read-only";
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await chip("policy").filter({ hasText: "읽기 전용" }).waitFor();
  sandboxMode = "workspace-write";
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await chip("policy").filter({ hasText: "작업 폴더 쓰기" }).waitFor();
  console.log("PASS the new-thread screen shows the Codex defaults of the folder");

  await option(await openPop(page, "next-turn-model"), "model-b").click();
  await closePop(page, "next-turn-model");
  await option(await openPop(page, "next-turn-effort"), "high").click();
  await closePop(page, "next-turn-effort");
  await option(await openPop(page, "next-turn-policy"), "dangerFullAccess").click();
  await closePop(page, "next-turn-policy");
  // 기본값이 바뀌고 돌아와도 고른 값은 남는다. 보낼 때의 값은 아래에서 본다.
  sandboxMode = "read-only";
  const before = reads.length;
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  for (let i = 0; reads.length === before; i += 1) { assert.ok(i < 100, "the defaults were not read again"); await page.waitForTimeout(50); }
  await chip("model").filter({ hasText: "model-b" }).waitFor();
  await chip("effort").filter({ hasText: "high" }).waitFor();
  await chip("policy").filter({ hasText: "전체 접근" }).waitFor();
  await page.getByTestId("composer-input").fill("첫 메시지");
  await page.getByTestId("composer-send").click();
  await page.locator(".composer-area .error").waitFor();
  assert.equal(starts.length, 0, "no empty thread is made before the wider permission is confirmed");
  assert.equal(await page.getByTestId("composer-input").inputValue(), "첫 메시지");
  await page.getByRole("button", { name: "넓은 권한 적용 확인" }).click();
  await page.getByTestId("composer-send").click();
  await page.getByTestId("gateway-info").getByText("started-1", { exact: true }).waitFor();
  while (turns.length === 0) await page.waitForTimeout(50);
  assert.equal(turns[0].threadId, "started-1");
  assert.deepEqual([turns[0].model, turns[0].effort, turns[0].sandboxPolicy, turns[0].approvalPolicy], ["model-b", "high", { type: "dangerFullAccess" }, undefined]);
  console.log("PASS the first message carries the chosen model, effort, and permission");

  await page.getByTestId("new-folder-thread").click();
  await chip("model").filter({ hasText: "model-a" }).waitFor();
  assert.equal(await page.locator('[data-testid="next-turn-settings"] .chip-pending, [data-testid="next-turn-settings"] .chip-policy').count(), 0);
  await page.getByTestId("composer-input").fill("둘째 스레드");
  await page.getByTestId("composer-send").click();
  while (turns.length === 1) await page.waitForTimeout(50);
  assert.deepEqual(Object.keys(turns[1]).sort(), ["input", "threadId"], "the next new thread starts from the defaults again");
  console.log("PASS a wide permission does not stay for the next new thread");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
