// 화면 시험: 다른 Codex 앱이 턴을 돌리는 동안 Akra 에서 변경을 읽고 줄에 의견을 단다. 의견은 그 앱으로 복사해 가거나, 턴이 끝난 뒤에
// 여기서 보낸다. 실제 codex, 턴, 클립보드, 앱 열기는 쓰지 않는다. 저장소와 userData 는 임시 폴더이다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";
import { closeApp } from "./fixtures/closeApp.mjs";
import { isolatedGitEnvironment } from "./fixtures/isolatedGit.ts";
import { compare } from "./fixtures/reviewMenu.mjs";

const root = await mkdtemp(join(tmpdir(), "akra-e2e-other-comment-"));
const repo = join(root, "repo"), cwd = repo.replaceAll("\\", "/"), codexHome = join(root, "codex");
const git = (...args) => execFileSync("git", ["-c", "core.autocrlf=false", "-c", "user.name=Fixture", "-c", "user.email=fixture@localhost.invalid", "-c", "commit.gpgsign=false", ...args],
  { cwd: repo, windowsHide: true, env: isolatedGitEnvironment() });
await mkdir(repo);
git("init", "-q");
await writeFile(join(repo, "review.txt"), "one\nbase\nend\n");
git("add", "--", "review.txt");
git("commit", "-qm", "base");
await writeFile(join(repo, "review.txt"), "one\ncandidate\nend\n");

const ID = "01a2b3c4-d5e6-7f80-9a1b-2c3d4e5f6072";
const recorded = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const now = Math.floor(Date.now() / 1000);
let updatedAt = now - 60;
let turn = { id: "live", status: "interrupted", error: null, startedAt: updatedAt, completedAt: null, durationMs: null,
  items: [{ type: "userMessage", id: "ask", content: [{ type: "text", text: "고쳐 줘", text_elements: [] }] }] };
const turns = () => ({ data: [turn, ...earlier], nextCursor: null, backwardsCursor: null });
let earlier = [];
const thread = (id = ID) => ({ ...recorded, id, name: id === ID ? "held" : id, cwd, updatedAt, turns: [], status: { type: "notLoaded" } });
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "initialize") return { result: { userAgent: "codex_cli_rs/0.171.0", codexHome, platformFamily: "windows", platformOs: "windows" } };
    if (method === "thread/list") return { result: { data: params.archived ? [] : [thread()], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume") return { error: { code: -32600, message: `thread ${ID} already has an active writer` } };
    if (method === "thread/read") return { result: { thread: thread(params.threadId) } };
    if (method === "thread/turns/list") return { result: turns() };
    if (method === "thread/fork") return { result: { thread: { ...thread("fork"), forkedFromId: ID, status: { type: "idle" } }, cwd, approvalPolicy: "never", sandbox: { type: "dangerFullAccess" } } };
    if (method === "akra/context/manifest") return { result: { manifest: { id: "a".repeat(64), entries: [] }, changed: false, unverifiedCount: 0 } };
  },
});
const env = { ...isolatedGitEnvironment(), AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile"), CODEX_HOME: codexHome };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [join(dirname(fileURLToPath(import.meta.url)), "../.."), ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(20_000);
  await app.evaluate(({ app: main, shell }) => {
    main.getApplicationNameForProtocol = () => "Codex";
    shell.openExternal = async () => undefined;
  });
  await page.reload();
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.evaluate(() => { window.copied = []; navigator.clipboard.writeText = async (text) => { window.copied.push(text); }; });
  await page.getByTestId("thread-entry").filter({ hasText: "held" }).click({ timeout: 30_000 });
  const input = page.getByTestId("composer-input"), cards = page.getByTestId("file-attachment-card");
  await page.getByTestId("writer-elsewhere-card").waitFor();
  assert.equal(await input.count(), 0, "the other app runs the turn");

  await page.getByTestId("review-toggle").click();
  await compare(page, "index_worktree");
  const file = page.getByTestId("git-file").filter({ has: page.locator('summary > code[title="review.txt"]') });
  await file.locator("summary").first().click();
  await file.locator('[data-additions] [data-column-number="2"]').click();
  await file.getByRole("button", { name: "AI에게 피드백" }).click();
  // 고대비 모드에서 diff 의 코드는 앱의 색으로 그리지만, 의견 칸은 사용자의 색을 따른다.
  await page.emulateMedia({ forcedColors: "active" });
  const adjusts = (target) => target.evaluate((element) => getComputedStyle(element).forcedColorAdjust);
  assert.deepEqual([await adjusts(file.locator("[data-line]").first()), await adjusts(page.getByLabel("AI에게 보낼 의견"))], ["none", "auto"]);
  await page.emulateMedia({ forcedColors: "none" });
  await page.getByLabel("AI에게 보낼 의견").fill("이름을 바꿔 주세요");
  // 좁은 창에서는 변경 패널이 대화를 덮는다. 입력창이 없어도 담은 의견으로 가는 길이 있다.
  await page.setViewportSize({ width: 1000, height: 900 });
  await page.getByRole("button", { name: "초안에 담기" }).click();
  await file.getByTestId("pending-comment").filter({ hasText: "이름을 바꿔 주세요" }).waitFor();
  await page.locator(".toast").filter({ hasText: "의견을 초안에 담았습니다." }).getByRole("button", { name: "대화로" }).click();
  // 담은 의견은 잠금 카드 위에 있고 고칠 수 있다.
  await cards.getByLabel("담은 의견").fill("이름을 더 짧게 바꿔 주세요");
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "other-app-comment.png") });
  await page.getByTestId("writer-elsewhere-codex-app").click();
  await page.waitForFunction(() => window.copied.length === 1);
  assert.equal(await page.evaluate(() => window.copied[0]), "review.txt 2번째 줄 (변경 후)\n```\ncandidate\n```\n\n이름을 더 짧게 바꿔 주세요");
  console.log("PASS a line comment is collected while another app works, and goes to that app as text");

  // 그 앱에 붙여 넣고 돌아왔다. 알림에서 여기의 초안을 지운다. 그 사이에 고친 초안은 지우지 않는다.
  const note = cards.getByLabel("담은 의견"), forget = page.locator(".toast").getByRole("button", { name: "여기서 지우기" });
  await note.fill("이름을 줄여 주세요");
  await forget.click();
  await page.locator(".toast").filter({ hasText: "복사한 뒤에 바뀐 초안이라 지우지 않았습니다." }).waitFor();
  assert.equal(await note.inputValue(), "이름을 줄여 주세요");
  // 복사하지 못했으면 지울 단추가 없다.
  await page.evaluate(() => { const copy = navigator.clipboard.writeText; navigator.clipboard.writeText = async () => { navigator.clipboard.writeText = copy; throw new Error("no clipboard"); }; });
  await page.getByTestId("writer-elsewhere-codex-app").click();
  await page.locator(".toast").filter({ hasText: "써 둔 글을 복사하지 못했습니다." }).waitFor();
  assert.equal(await forget.count(), 0);
  await page.getByTestId("writer-elsewhere-codex-app").click();
  await forget.click();
  await cards.waitFor({ state: "detached" });
  await file.getByTestId("pending-comment").waitFor({ state: "detached" });
  console.log("PASS the copied comment is cleared here on request, but not one that changed after the copy");
  await file.getByRole("button", { name: "AI에게 피드백" }).click();
  await page.getByLabel("AI에게 보낼 의견").fill("이름을 더 짧게 바꿔 주세요");
  await page.getByRole("button", { name: "초안에 담기" }).click();
  await note.waitFor();

  turn = { ...turn, status: "completed", completedAt: now, durationMs: 60_000 };
  updatedAt = now;
  await input.waitFor();
  assert.equal(await cards.getByLabel("담은 의견").inputValue(), "이름을 더 짧게 바꿔 주세요");
  assert.ok(!gateway.receivedMethods.some((method) => method === "turn/start" || method === "turn/steer"));
  console.log("PASS the comment stays in the draft when that turn ends");

  // 그 앱이 다음 턴을 시작했다. 글과 이미지 없이 의견만 있어도 갈래로 따라간다.
  earlier = [turn];
  turn = { ...turn, id: "next", status: "interrupted", startedAt: now + 1, completedAt: null, durationMs: null };
  updatedAt = now + 1;
  await page.getByTestId("writer-elsewhere-fork").click();
  await page.getByTestId("forked-from-banner").waitFor();
  assert.equal(await input.inputValue(), "review.txt 2번째 줄 (변경 후)\n```\ncandidate\n```\n\n이름을 더 짧게 바꿔 주세요");
  await page.getByTestId("forked-from-open").click();
  await page.getByTestId("writer-elsewhere-card").waitFor();
  assert.equal(await cards.count(), 0, "the comment is not in two places");
  console.log("PASS a fork takes a comment along without other text");
} finally {
  if (app) await closeApp(app);
  await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5 });
}
