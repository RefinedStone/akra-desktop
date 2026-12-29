// 화면 시험: 턴이 만든 커밋은 카드에 보이고, 펼치면 그 커밋의 변경을 읽는다. 턴의 변경 카드는 한 파일을 한 줄로 보인다. 여러 번 고친 파일도 한 줄이다. 다섯 개보다 많으면 접는다. 작업 폴더 밖의
// 파일은 그 폴더 아래에 모이고, 편집기에서 열린다. 편집기는 가짜이다. 가짜 Gateway 가 모든 요청에 답하고, 진짜 모델을 부르지 않는다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, realpath, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";
import { pickView } from "./fixtures/reviewMenu.mjs";
import { clickTool } from "./fixtures/toolMenu.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(await realpath(tmpdir()), "akra-turn-files-"));
const slashed = (path) => path.replaceAll("\\", "/");
const folder = slashed(join(userData, "shop"));
const other = slashed(join(userData, "shop-worktrees/fix-total"));
await mkdir(join(other, "src"), { recursive: true });
await mkdir(folder);
const branch = `feat/${"긴브랜치".repeat(10)}`;
execFileSync("git", ["-C", folder, "init", "-q", "-b", branch], { windowsHide: true });
execFileSync("git", ["-C", folder, "-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "first"], { windowsHide: true });
await writeFile(join(other, "src/total.ts"), "");
const commit = async (number) => {
  await writeFile(join(folder, "total.ts"), `line ${number}\n`);
  if (number === 2) await writeFile(join(folder, "shot.png"), Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64"));
  execFileSync("git", ["-C", folder, "add", "."], { windowsHide: true });
  return execFileSync("git", ["-C", folder, "-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-m", `fix: ${number}번째로 합계를 고친다. ${"긴 제목 ".repeat(number === 1 ? 30 : 0)}`], { windowsHide: true, encoding: "utf8" });
};
let commits = "";
for (let number = 1; number <= 7; number += 1) commits += await commit(number);
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const update = (path, text = "new") => ({ path, kind: { type: "update", move_path: null }, diff: `@@ -1,2 +1,2 @@\n line\n-old\n+${text}\n` });
const turn = (id, ...edits) => ({ id, status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [
  { type: "userMessage", id: `${id}-u`, clientId: null, content: [{ type: "mention", name: `${"긴이름".repeat(60)}.pdf`, path: "/files/a.pdf" }, { type: "text", text: `${id} 를 고쳐 주세요`, text_elements: [] }] },
  ...edits.map((paths, index) => ({ type: "fileChange", id: `${id}-${index}`, status: "completed", changes: paths.map((path) => update(path, `edit-${index + 1}`)) })),
  { type: "agentMessage", id: `${id}-a`, text: `${id} 를 고쳤습니다.`, phase: "final_answer", questions: null },
] });
const many = Array.from({ length: 6 }, (_, index) => `${folder}/src/file-${index}.ts`);
const ran = (id, aggregatedOutput) => ({ type: "commandExecution", id, command: "git commit -m x", cwd: folder, processId: null, source: "agent", status: "completed", commandActions: [], aggregatedOutput, exitCode: 0, durationMs: 10 });
const committed = { ...turn("커밋"), items: [...turn("커밋").items.slice(0, 1), ran("made", commits), ran("elsewhere", "[main 1234567] 다른 저장소의 커밋\n 1 file changed, 1 insertion(+)\n"), ...turn("커밋").items.slice(1)] };
const turns = [committed, turn("밖", [`${other}/src/total.ts`, `${other}/docs/total.md`]), turn("안", [...many, `${other}/a.ts`], [many[0]], [many[0]])];
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method) {
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, cwd: folder, turns: [] }, cwd: folder } };
    if (method === "thread/turns/list") return { result: { data: turns, nextCursor: null, backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(userData, "data") };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  await app.evaluate(({ app: electronApp, shell }) => {
    globalThis.opened = [];
    electronApp.getApplicationNameForProtocol = () => "editor";
    shell.openExternal = async (url) => { globalThis.opened.push(url); };
    shell.showItemInFolder = (path) => { globalThis.opened.push(`show ${path}`); };
  });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  const card = (id) => page.locator(`[data-turn-id="${id}"]`).getByTestId("turn-changes");
  const rows = (id) => card(id).locator("[data-testid=diff-file] > summary").evaluateAll((all) => all.map((row) => [...row.querySelectorAll("code, .diff-folder, .diff-counts")].map((part) => part.textContent).join(" | ")));

  await card("안").waitFor();
  assert.equal(await card("안").locator("header > span").first().textContent(), "파일 7개 변경");
  assert.deepEqual(await rows("안"), ["file-0.ts | src | +3 -3", ...[1, 2, 3, 4].map((index) => `file-${index}.ts | src | +1 -1`)]);
  const fold = card("안").getByTestId("turn-changes-fold");
  await fold.filter({ hasText: "나머지 2개 파일 보기" }).click();
  assert.deepEqual((await rows("안")).slice(5), ["file-5.ts | src | +1 -1", "a.ts |  | +1 -1"]);
  assert.equal(await card("안").getByTestId("turn-changes-outside").textContent(), `작업 폴더 밖 · ${other}`);
  await fold.filter({ hasText: "접기" }).click();
  assert.equal((await rows("안")).length, 5);
  const first = card("안").getByTestId("diff-file").first();
  // 바뀐 파일을 오른쪽 클릭하면 그 경로를 복사한다. 사용자의 클립보드를 바꾸지 않는다.
  await page.evaluate(() => { navigator.clipboard.writeText = async (text) => { globalThis.copied = text; }; });
  await first.locator("summary").first().click({ button: "right" });
  await page.getByTestId("conversation-menu-copy-file").click();
  assert.equal(await page.evaluate(() => globalThis.copied), await first.locator("summary").first().getAttribute("title"));
  await first.locator("summary").first().click();
  await first.getByText("3번째 변경").waitFor();
  for (const index of [1, 2, 3]) await first.getByText(`edit-${index}`).first().waitFor();
  const places = await Promise.all([1, 2, 3].map(async (index) => (await first.getByText(`edit-${index}`).first().boundingBox()).y));
  assert.deepEqual(places, places.toSorted((a, b) => a - b), "the edits are in their order");
  assert.equal(await first.getByTestId("turn-source").count(), 0, "the source tool stays folded");
  console.log("PASS a file has one row with all of its edits, and a long list is folded");

  // 변경 패널에서 고른 diff 의 모양은 대화의 diff 에도 맞고, 앱을 다시 켜도 남는다.
  const lines = (overflow) => first.locator(`[data-overflow="${overflow}"]`).first().waitFor();
  const toggleWrap = async () => {
    await clickTool(page, "review-toggle");
    await pickView(page, "diff-wrap-toggle");
    await page.getByTestId("right-panel").getByTitle("패널 닫기").click();
  };
  await lines("scroll");
  await toggleWrap();
  await lines("wrap");
  await page.reload();
  await page.getByTestId("thread-entry").first().click();
  await card("안").waitFor();
  await first.locator("summary").first().click();
  await lines("wrap");
  await toggleWrap();
  await lines("scroll");
  console.log("PASS long lines wrap in every diff, also after a restart");

  assert.equal(await card("안").getByRole("button", { name: "변경 검토" }).count(), 1);
  assert.equal(await card("밖").getByRole("button", { name: "변경 검토" }).count(), 0, "the review panel does not have these files");
  assert.deepEqual(await rows("밖"), ["total.ts | src | +1 -1", "total.md | docs | +1 -1"]);
  await card("밖").getByRole("button", { name: "total.ts 파일 열기" }).click();
  for (let i = 0; i < 100 && await app.evaluate(() => globalThis.opened.length) === 0; i += 1) await page.waitForTimeout(50);
  assert.match((await app.evaluate(() => globalThis.opened)).join(), /^vscode:.*\/fix-total\/src\/total\.ts$/);
  assert.equal(await card("밖").getByTestId("diff-file").first().getAttribute("open"), null, "the button does not open the row");
  console.log("PASS files of another folder are listed under it and open in the editor");

  // 명령으로 고친 파일은 변경 카드에 없다. 커밋에서 본다.
  const made = page.locator('[data-turn-id="커밋"]').getByTestId("turn-commits");
  const subjects = () => made.getByTestId("branch-commit").evaluateAll((all) => all.map((row) => `${row.querySelector(".commit-subject").textContent.slice(0, 16)}|${row.querySelector(".diff-counts").textContent}`));
  assert.match(await made.locator("header").innerText(), /^커밋 8개\s*\+8 -6$/);
  assert.deepEqual(await subjects(), ["fix: 1번째로 합계를 고친|+1 -0", ...[2, 3, 4, 5].map((number) => `fix: ${number}번째로 합계를 고친|+1 -1`)]);
  await made.getByRole("button", { name: "나머지 3개 커밋 보기" }).click();
  await made.getByTestId("branch-commit").nth(1).locator("summary").first().click();
  const change = made.getByTestId("branch-commit").nth(1).getByTestId("diff-file");
  await change.filter({ hasText: "total.ts" }).waitFor();
  // 커밋에 있는 그림도 보인다.
  await change.filter({ hasText: "shot.png" }).locator("summary").click();
  await change.getByTestId("changed-pictures").getByText("새 그림 · 1×1").waitFor();
  await made.getByTestId("branch-commit").nth(7).locator("summary").first().click();
  await made.getByText("이 저장소에 없는 커밋입니다.").waitFor();
  if (process.env.AKRA_QA_SCREENSHOT_DIR) {
    await made.scrollIntoViewIfNeeded();
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(join(process.env.AKRA_QA_SCREENSHOT_DIR, "turn-commits.png"), Buffer.from(png, "base64"));
  }
  console.log("PASS a turn lists its commits, and an opened commit shows its changes");

  // 일하는 동안 파일이 늘어도, 펼쳐서 읽는 줄은 접히지 않는다.
  const send = (method, params) => gateway.sendAppServerNotification(method, { threadId: listed.id, ...params });
  const edited = (id, ...paths) => send("item/completed", { turnId: "일", item: { type: "fileChange", id, status: "completed", changes: paths.map((path) => update(path)) } });
  send("turn/started", { turn: { ...turn("일"), status: "inProgress", completedAt: null, durationMs: null, items: [] } });
  edited("live-1", ...many);
  const sixth = card("일").getByTestId("diff-file").filter({ hasText: "file-5.ts" });
  await sixth.locator("summary").first().click();
  await sixth.getByTestId("turn-source-toggle").waitFor();
  edited("live-2", `${folder}/src/file-6.ts`, `${folder}/src/file-7.ts`);
  await card("일").locator("header").getByText("파일 8개 변경").waitFor();
  assert.deepEqual((await rows("일")).map((row) => row.split(" | ")[0]), [0, 1, 2, 3, 4, 5].map((index) => `file-${index}.ts`));
  assert.equal(await sixth.getByTestId("turn-source-toggle").count(), 1);
  await card("일").getByTestId("turn-changes-fold").filter({ hasText: "나머지 2개 파일 보기" }).click();
  await card("일").getByTestId("turn-changes-fold").filter({ hasText: "접기" }).click();
  assert.equal((await rows("일")).length, 5, "folding by hand folds every row");
  console.log("PASS an open row stays while the turn changes more files");

  // 좁은 창에서도 한 파일은 한 줄이다.
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setSize(760, 700));
  await page.waitForFunction(() => innerWidth < 800);
  const heights = await card("밖").locator("[data-testid=diff-file] > summary").evaluateAll((all) => all.map((row) => row.getBoundingClientRect().height));
  heights.push(...await made.locator("[data-testid=branch-commit] > summary").evaluateAll((all) => all.map((row) => row.getBoundingClientRect().height)));
  assert.ok(heights.every((height) => height < 45), `one line for each file: ${heights}`);
  console.log("PASS a narrow window keeps one line for each file");

  // 과정에서 펼친 변경도 이름과 폴더가 한 줄이다. 긴 절대 경로와 보낸 파일의 긴 이름이 대화를 옆으로 늘이지 않는다.
  const outside = page.locator('[data-turn-id="밖"]');
  const step = outside.getByTestId("item-file-change");
  if (!(await step.isVisible())) await outside.getByRole("button", { expanded: false }).filter({ hasText: "파일 변경 1회" }).first().click();
  if (!(await step.isVisible())) await outside.locator(".activity-summary").click();
  await step.locator(".step-line").click();
  const opened = await step.locator("[data-testid=diff-file] > summary").evaluateAll((all) => all.map((row) => ({ name: row.querySelector("code").textContent, title: row.title, height: row.getBoundingClientRect().height })));
  assert.deepEqual(opened.map(({ name, title }) => [name, title]), [["total.ts", `${other}/src/total.ts`], ["total.md", `${other}/docs/total.md`]]);
  assert.ok(opened.every(({ height }) => height < 45), JSON.stringify(opened));
  const extra = await page.getByTestId("conversation").evaluate((element) => [element, ...element.querySelectorAll("*")].filter((each) => /auto|scroll/.test(getComputedStyle(each).overflowX) && each.contains(document.querySelector('[data-turn-id="밖"]'))).map((each) => each.scrollWidth - each.clientWidth));
  assert.ok(extra.every((width) => width <= 0), `the conversation does not scroll sideways: ${extra}`);
  console.log("PASS an opened change in the work keeps its path on one line");

  // 가장 큰 글자와 긴 브랜치에서도 제목이 남고, 위 막대의 단추는 창 안에 있고, 사이드바의 줄은 겹치지 않는다.
  await page.evaluate(() => window.akra.settings.set({ fonts: { ui: 24, reading: 24 } }));
  await page.waitForFunction(() => getComputedStyle(document.querySelector(".top-title strong")).fontSize === "24px");
  const top = await page.locator(".top-title").evaluate((bar) => ({ width: innerWidth, title: bar.querySelector("strong").clientWidth,
    ends: [...bar.children].map((part) => part.getBoundingClientRect().right), branch: bar.querySelector(".top-branch").textContent }));
  assert.equal(top.branch, branch);
  assert.ok(top.title >= 100 && top.ends.every((end) => end <= top.width), JSON.stringify(top));
  if (!(await page.locator(".sidebar-nav").isVisible())) await page.getByTestId("sidebar-toggle").click();
  const nav = await page.locator(".nav-item").evaluateAll((all) => all.map((row) => [row.scrollHeight - row.clientHeight, row.getBoundingClientRect().height]));
  assert.ok(nav.length >= 3 && nav.every(([over]) => over <= 0), JSON.stringify(nav));
  console.log("PASS the largest text keeps the title, the buttons, and the sidebar rows apart");

  await gateway.close();
  const retry = page.locator(".connection-retry");
  await retry.waitFor();
  const [text, next] = [await retry.boundingBox(), await page.locator(".sidebar-footer .icon-button").first().boundingBox()];
  assert.ok(text.x + text.width <= next.x + 1, `the time of the next connection stays off the buttons: ${JSON.stringify([text, next])}`);
  console.log("PASS the largest text keeps the reconnect time readable");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
