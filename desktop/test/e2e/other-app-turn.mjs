// 화면 시험: 다른 Codex 앱이 쓰는 대화는 알림이 오지 않고, 도는 턴이 `interrupted` 로 온다. 도는 것으로 그리고 끝까지 따라간다.
// 보기만 하면 대화를 잠그지 않는다. 글을 쓰기 시작할 때 연결한다.
// 실제 codex 와 턴은 쓰지 않는다 (가짜 Gateway). userData 는 임시 폴더를 쓴다.
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-other-turn-"));
// 이 접속의 app-server 가 열지 않은 대화는 `notLoaded` 이다.
const listed = { ...fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0], status: { type: "notLoaded" } };
const seconds = () => Math.floor(Date.now() / 1000);
const ask = { type: "userMessage", id: "ask", content: [{ type: "text", text: "배포 스크립트를 고쳐 줘", text_elements: [] }] };
const say = (id, text, phase) => ({ type: "agentMessage", id, text, phase });
let updatedAt = seconds() - 60;
let turn = { id: "live", status: "interrupted", error: null, startedAt: updatedAt, completedAt: null, durationMs: null, items: [ask, say("one", "파일을 읽습니다", "commentary")] };
let earlier = [];
let turnReads = 0;
let locked = true;
const serverHome = join(userData, "codex");
/** Codex 앱의 링크는 스레드의 UUID 만 받는다. */
const HELD = "01a2b3c4-d5e6-7f80-9a1b-2c3d4e5f6071";
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "initialize") return { result: { userAgent: "codex_cli_rs/0.171.0", codexHome: serverHome, platformFamily: "windows", platformOs: "windows" } };
    if (method === "thread/list") return { result: { data: params.archived ? [] : [{ ...listed, id: HELD, name: "held", updatedAt }], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume") return locked ? { error: { code: -32603, message: "thread held already has an active writer" } }
      : { result: { thread: { ...listed, id: HELD, name: "held", updatedAt, turns: [], status: { type: "idle" } }, approvalPolicy: "never", sandbox: { type: "dangerFullAccess" } } };
    if (method === "thread/fork") return { result: { thread: { ...listed, id: "fork", name: "fork", forkedFromId: HELD, updatedAt, turns: [], status: { type: "idle" } }, cwd: listed.cwd, approvalPolicy: "never", sandbox: { type: "dangerFullAccess" } } };
    if (method === "thread/read") return { result: { thread: { ...listed, id: params.threadId, name: params.threadId === HELD ? "held" : params.threadId, updatedAt, turns: [] } } };
    if (method === "thread/turns/list") { turnReads += 1; return { result: { data: [turn, ...earlier], nextCursor: null, backwardsCursor: null } }; }
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData, CODEX_HOME: serverHome };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(20_000);
  // 진짜 Codex 앱을 열지 않는다. 앱이 있는지는 화면이 뜰 때 한 번 묻는다.
  await app.evaluate(({ app: main, ipcMain, shell }) => {
    globalThis.opened = [];
    // 그 턴이 파일을 바꾼다. 화면은 턴이 끝난 뒤에 다시 읽어야 안다.
    globalThis.added = 1;
    ipcMain.removeHandler("akra:git-status");
    ipcMain.handle("akra:git-status", () => ({ ok: true, branch: "feat/deploy", truncated: false, files: [{ path: "deploy.sh", originalPath: null, status: " M", untracked: false, directory: false, added: globalThis.added, removed: 0 }] }));
    main.getApplicationNameForProtocol = (url) => (url === "codex://" ? "Codex" : "");
    shell.openExternal = async (url) => { globalThis.opened.push(url); };
  });
  // 앞서 줄에 단 의견이 있다. 의견은 이 대화에 묶여 있다.
  await page.evaluate(({ hostId, worktree, threadId }) => {
    const origin = { hostId, worktree, threadId }, key = JSON.stringify(["file-draft-v1", hostId, worktree, threadId]);
    const note = { schemaVersion: 1, attachmentId: "note", createdAt: "2026-12-28T00:00:00Z", draftRevision: 1, origin, turnId: null, repositoryId: "r", worktreeId: "w", headOid: null,
      sourceKind: "index_worktree", snapshotId: "s", filePath: "deploy.sh", oldPath: null, manifestId: "m", fingerprint: "f", side: "new", startLine: 3, endLine: 3, selected: "set -e", before: "", after: "",
      diffExcerpt: "+set -e", feedback: "주석을 달아 주세요.", staleReason: null, partial: true, truncated: false, included: true, useOriginal: false };
    localStorage.setItem("akra.draft-record:note", JSON.stringify({ schemaVersion: 1, key, text: "", attachments: [note], revision: 1 }));
  }, { hostId: gateway.endpoint, worktree: listed.cwd, threadId: HELD });
  await page.reload();
  await page.evaluate(() => { window.copied = []; navigator.clipboard.writeText = async (text) => { window.copied.push(text); }; });
  await page.getByTestId("thread-entry").filter({ hasText: "held" }).click({ timeout: 30_000 });
  await page.getByTestId("writer-elsewhere-card").waitFor();
  await page.getByText("파일을 읽습니다").waitFor();
  const status = () => page.getByTestId("turn").getAttribute("data-status");
  assert.equal(await page.getByTestId("turn-ending").count(), 0, "a turn that runs in another app has not stopped");
  assert.equal(await status(), "inProgress");
  // 목록도 도는 것으로 보인다. 열지 않아도 안다.
  const running = page.getByTestId("thread-entry").filter({ hasText: "held" }).getByLabel("진행 중");
  await running.waitFor();

  // 기록이 바뀌지 않으면 다시 읽지 않는다.
  const reads = turnReads;
  await page.waitForTimeout(6_000);
  assert.equal(turnReads, reads);

  turn = { ...turn, items: [...turn.items, say("two", "시험을 돌립니다", "commentary")] };
  updatedAt = seconds();
  await page.getByText("시험을 돌립니다").waitFor();
  assert.equal(await page.getByTestId("turn-ending").count(), 0);

  const added = page.locator(".counts .count-add");
  await added.getByText("+1", { exact: true }).waitFor();
  await app.evaluate(() => { globalThis.added = 7; });
  turn = { ...turn, status: "completed", completedAt: seconds(), durationMs: 61_000, items: [...turn.items, say("done", "두 곳을 고쳤습니다", "final_answer")] };
  updatedAt = seconds();
  await page.getByText("두 곳을 고쳤습니다").waitFor();
  assert.equal(await status(), "completed");
  await running.waitFor({ state: "detached" });
  await added.getByText("+7", { exact: true }).waitFor();
  console.log("PASS a turn of another app shows as running and is followed to its end");

  // 그 앱에서 사람이 멈춘 턴에는 걸린 시간이 있다.
  turn = { ...turn, status: "interrupted" };
  updatedAt = seconds() + 1;
  await page.getByTestId("turn-ending").waitFor();
  console.log("PASS a turn that the person stopped there shows as stopped");

  // 짧은 턴은 두 번 읽는 사이에 시작하고 끝난다. 도는 것을 보지 못했어도 변경을 다시 읽는다.
  await app.evaluate(() => { globalThis.added = 9; });
  earlier = [turn];
  turn = { ...turn, id: "quick", status: "completed", startedAt: updatedAt, completedAt: updatedAt + 2, durationMs: 2_000, items: [{ ...ask, id: "ask-2" }, say("quick-done", "이름을 바꿨습니다", "final_answer")] };
  updatedAt += 2;
  await page.getByText("이름을 바꿨습니다").waitFor();
  await added.getByText("+9", { exact: true }).waitFor();
  console.log("PASS a short turn that nobody saw running also refreshes the changes");

  // 턴이 끝났으니 입력창이 있다. 여기까지 보기만 했으므로 그 앱의 잠금을 건드리지 않았다.
  const input = page.getByTestId("composer-input"), card = page.getByTestId("writer-elsewhere-card"), policy = page.getByTestId("next-turn-policy");
  const resumes = () => gateway.receivedMethods.filter((method) => method === "thread/resume").length;
  await input.waitFor();
  assert.equal(await policy.innerText(), "권한");
  assert.equal(resumes(), 0, "looking at a conversation does not lock it");

  // 첫 글자에 연결한다. 그 앱이 아직 잠그고 있으면 카드가 입력창 위에 나온다. 치던 글은 끊기지 않는다.
  await input.pressSequentially("이어서");
  await card.waitFor();
  await input.pressSequentially(" 해 줘");
  assert.equal(await input.inputValue(), "이어서 해 줘");
  assert.equal(resumes(), 1, "a locked conversation is not asked for each letter");
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "locked-elsewhere.png") });
  const handedOff = "이어서 해 줘\n\ndeploy.sh 3번째 줄 (변경 후)\n```\nset -e\n```\n\n주석을 달아 주세요.";
  // 같은 대화를 이어 쓸 곳은 그 앱이다. 링크는 글을 받지 않으므로 써 둔 글을 복사한다.
  await card.getByTestId("writer-elsewhere-codex-app").click();
  await page.getByText("써 둔 글을 복사했습니다. Codex 앱의 입력창에 붙여 넣으세요.").first().waitFor();
  assert.deepEqual([await app.evaluate(() => globalThis.opened), await page.evaluate(() => window.copied)], [[`codex://threads/${HELD}`], [handedOff]]);
  assert.equal(await input.inputValue(), "이어서 해 줘", "the text also stays here");
  await page.getByTestId("thread-entry").filter({ hasText: "held" }).click({ button: "right" });
  await page.getByTestId("thread-menu-codex-app").click();
  for (let waited = 0; (await app.evaluate(() => globalThis.opened.length)) < 2 && waited < 5_000; waited += 50) await page.waitForTimeout(50);
  assert.deepEqual(await app.evaluate(() => globalThis.opened), Array(2).fill(`codex://threads/${HELD}`));
  assert.equal(await page.evaluate(() => window.copied.length), 1, "the menu copies nothing");
  assert.equal(await page.evaluate(() => window.akra.openCodexThread("../settings")), false);
  // WSL 이나 다른 폴더의 대화는 이 PC 의 앱이 모른다.
  assert.deepEqual(await page.evaluate(async (home) => [await window.akra.codexAppKnows(home), await window.akra.codexAppKnows("/home/me/.codex")], serverHome), [true, false]);
  console.log("PASS a conversation of the Codex app opens there with the written text on the clipboard");
  // 의견을 보내려면 실제 폴더가 있어야 한다. 보내는 동안만 뺀다.
  const included = page.locator(".file-attachments input[type=checkbox]");
  await included.uncheck();
  await page.getByTestId("composer-send").click();
  await page.getByText("다른 Codex 앱이 이 대화를 열고 있어서 보내지 못했습니다.").first().waitFor();
  assert.equal(await input.inputValue(), "이어서 해 줘", "the text stays when it is not sent");
  assert.equal(resumes(), 2);
  assert.ok(!gateway.receivedMethods.includes("turn/start"));
  await included.check();

  // 갈래로 이어 가면 써 둔 글과 이미지가 따라간다. 아직 읽는 이미지는 기다린다. 원본에는 남지 않는다.
  const images = page.getByTestId("attachments").locator("li");
  await page.evaluate(() => {
    const read = FileReader.prototype.readAsDataURL;
    FileReader.prototype.readAsDataURL = function (file) { setTimeout(() => read.call(this, file), 6000); };
    const data = new DataTransfer();
    data.items.add(new File([new Uint8Array(64)], "shot.png", { type: "image/png" }));
    document.querySelector("[data-testid=composer-input]").dispatchEvent(new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: data }));
  });
  assert.equal(await images.count(), 0, "the image is still being read");
  await page.getByTestId("writer-elsewhere-fork").click();
  await page.getByTestId("forked-from-banner").waitFor();
  assert.equal(await input.inputValue(), handedOff, "the text and the line comment go to the fork");
  await images.waitFor();
  await page.getByTestId("forked-from-open").click();
  await page.getByTestId("forked-from-banner").waitFor({ state: "detached" });
  await page.getByText("두 곳을 고쳤습니다").waitFor();
  assert.equal(await input.inputValue(), "");
  assert.equal(await images.count(), 0);
  assert.equal(await page.getByText("주석을 달아 주세요.").count(), 0, "the comment is not in two places");
  const before = resumes();
  await input.pressSequentially("이어서 해 줘");
  await card.waitFor();
  assert.equal(resumes(), before + 1);
  console.log("PASS a fork of a locked conversation takes the text along");

  await card.getByRole("button", { name: "다시 시도" }).click();
  await card.getByText("아직 다른 앱에서 열려 있습니다").waitFor();
  locked = false;
  await card.getByRole("button", { name: "다시 시도" }).click();
  await card.waitFor({ state: "detached" });
  assert.equal(resumes(), before + 3);
  assert.equal(await policy.innerText(), "전체 접근 · 승인 없음");
  await input.press("End");
  await input.pressSequentially("요");
  assert.equal(await input.inputValue(), "이어서 해 줘요");
  assert.equal(resumes(), before + 3, "a connected conversation is not connected again");
  console.log("PASS a conversation is connected when the person starts to write");
} finally {
  await app?.close().catch(() => undefined);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 3 });
}
