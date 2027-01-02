// 화면 시험 (#2841): 사이드바 스레드의 오른쪽 클릭 메뉴로 이름 바꾸기, 보관과 되돌리기를 공식 app-server 요청으로 보낸다.
// 실제 codex 와 턴은 쓰지 않는다 (가짜 Gateway). userData 는 임시 폴더를 쓴다.
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);

const failures = [];
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${!ok && detail ? ` | ${detail}` : ""}`);
  if (!ok) failures.push(name);
};

// 녹화의 스레드 하나이다. 보관을 되돌리는 응답으로 돌려준다.
const listed = readFileSync(fake.APPROVAL_THREAD_LIST_RECORDING, "utf8").split(/\r?\n/).filter(Boolean)
  .map((line) => JSON.parse(JSON.parse(line).text)).find((message) => message.result?.data)?.result.data[0];
listed.gitInfo = { branch: "menu-copy-fixture", sha: null, originUrl: null };
const claudeThread = { ...listed, id: "claude-copy-thread", sessionId: "stale-session-id", name: "Claude copy fixture" };
let claudeSessionId = "current-session-id";
let failClaudeRead = false;
const claudeReads = [];
const requests = [];
const restored = [];
let releaseRestore = null;
let failUnarchive = true;
let failDelete = true;
const deleted = [];
let releaseRead = null;
// 보관한 스레드의 두 쪽이다. 둘째 쪽은 첫 쪽의 스레드를 다시 준다.
const archivedThreads = ["a", "b", "c"].map((id, index) => ({ ...listed, id: `archived-${id}`, name: `보관한 대화 ${id}`, updatedAt: listed.updatedAt - index }));
const failArchivedPages = [null, "page-2"];
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-thread-menu-"));
// 이 시험만 브랜치가 있는 목록을 쓴다. 공용 녹화와 실제 클립보드는 바꾸지 않는다.
const threadList = join(userData, "thread-list.jsonl");
writeFileSync(threadList, readFileSync(fake.APPROVAL_THREAD_LIST_RECORDING, "utf8").split(/\r?\n/).filter(Boolean).map((line) => {
  const record = JSON.parse(line), frame = JSON.parse(record.text);
  if (frame.result?.data) frame.result.data[0] = listed;
  return JSON.stringify({ ...record, text: JSON.stringify(frame) });
}).join("\n"));
const endpoint = fake.uniqueTestEndpoint();
let newThreads = 0;
const task = "Kafka 결제 중복 재현";
const external = join(userData, "external.jsonl");
writeFileSync(external, [
  ["client", { method: "fixture/external-name" }],
  ["gateway", { method: "thread/name/updated", params: { threadId: "new-2", threadName: `${task} #2` } }],
].map(([direction, frame]) => JSON.stringify({ direction, text: JSON.stringify(frame) })).join("\n"));
// 녹화 둘: 스레드 목록과, initialize 응답이 있는 턴 녹화이다.
const gateway = await fake.startFakeGateway(endpoint, [external, threadList, fake.INTERRUPTED_TURN_RECORDING], {
  hosts: ["claude"],
  appServer(method, params, _id, host) {
    if (host === "claude" && method === "thread/list") return { result: { data: [claudeThread], nextCursor: null, backwardsCursor: null } };
    if (host === "claude" && method === "thread/read") {
      claudeReads.push(params.threadId);
      if (failClaudeRead) return { error: { code: -32000, message: "session lookup failed" } };
      return { result: { thread: { ...claudeThread, sessionId: claudeSessionId, turns: [] } } };
    }
    if (method === "thread/start") return { result: { thread: { ...listed, name: null, preview: "", id: `new-${++newThreads}`, turns: [] } } };
    if (method === "turn/start") return { result: { turn: { id: "active-fixture", status: "inProgress", items: [] } } };
    if (method === "turn/steer") return { result: { turnId: params.expectedTurnId } };
    if (method === "thread/list" && params?.archived) {
      requests.push({ method, params });
      if (failArchivedPages.length > 0 && failArchivedPages[0] === (params.cursor ?? null)) {
        failArchivedPages.shift();
        return { error: { code: -32000, message: "목록 오류" } };
      }
      const kept = archivedThreads.filter((thread) => !restored.includes(thread.id) && !deleted.includes(thread.id));
      return { result: params.cursor ? { data: kept.slice(1), nextCursor: null, backwardsCursor: null } : { data: kept.slice(0, 2), nextCursor: "page-2", backwardsCursor: null } };
    }
    const archived = archivedThreads.find((thread) => thread.id === params?.threadId);
    if (method === "thread/read" && archived) return { result: { thread: { ...archived, turns: [] } }, replyAfter: new Promise((resolve) => { releaseRead = resolve; }) };
    if (method === "thread/resume" && archived) return { result: { thread: { ...archived, turns: [] } } };
    if (method === "thread/turns/list" && archived) {
      return { result: { data: [{ id: `turn-${archived.id}`, status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1000,
        items: [{ type: "agentMessage", id: `answer-${archived.id}`, text: `${archived.name} 의 답` }] }], nextCursor: null, backwardsCursor: null } };
    }
    if (!["thread/name/set", "thread/archive", "thread/unarchive", "thread/delete"].includes(method)) return undefined;
    requests.push({ method, params });
    if (method === "thread/delete" && failDelete) {
      failDelete = false;
      return { error: { code: -32000, message: "삭제 오류" } };
    }
    if (method === "thread/delete") deleted.push(params.threadId);
    if (method === "thread/archive" && archived) restored.splice(restored.indexOf(archived.id), 1);
    if (method === "thread/unarchive" && params.threadId.startsWith("archived-")) {
      restored.push(params.threadId);
      return { result: { thread: archived }, ...(params.threadId === "archived-b" && { replyAfter: new Promise((resolve) => { releaseRestore = resolve; }) }) };
    }
    if (method === "thread/unarchive" && failUnarchive) {
      failUnarchive = false;
      return { error: { code: -32000, message: "일시 오류" } };
    }
    return { result: method === "thread/unarchive" ? { thread: listed } : {} };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  const entry = page.getByTestId("thread-entry").first();
  await entry.waitFor({ timeout: 10_000 });

  // 운영 클립보드를 건드리지 않고 실제 메뉴의 성공, 실패, 다시 시도를 검증한다.
  await page.evaluate(() => {
    window.copyWrites = [];
    window.copyAttempts = [];
    window.rejectCopy = false;
    navigator.clipboard.writeText = async (text) => {
      window.copyAttempts.push(text);
      if (window.rejectCopy) throw new Error("fixture clipboard unavailable");
      window.copyWrites.push(text);
    };
  });
  const clearNotices = async () => {
    // 숨긴 창의 그리기를 기다리는 동안 성공 알림이 자동으로 닫힐 수 있다. 정리는 남은 알림에만 한다.
    await page.locator(".toast").getByTitle("알림 닫기").evaluateAll((buttons) => buttons.forEach((button) => button.click()));
  };
  const copyFromMenu = async (row, item) => {
    await row.click({ button: "right" });
    await page.getByTestId(`thread-menu-copy-${item}`).click();
  };
  const checkCopy = async (row, item, text, done, name) => {
    await clearNotices();
    await page.evaluate(() => { window.copyWrites = []; window.copyAttempts = []; window.rejectCopy = false; });
    await copyFromMenu(row, item);
    await page.locator(".toast").getByText(done, { exact: true }).waitFor({ timeout: 5_000 });
    check(`${name} copies the value, closes the menu, and announces success`,
      JSON.stringify(await page.evaluate(() => window.copyWrites)) === JSON.stringify([text])
      && (await page.getByTestId("thread-menu").count()) === 0
      && (await page.getByTestId("toast-action").count()) === 0);

    await clearNotices();
    await page.evaluate(() => { window.copyWrites = []; window.copyAttempts = []; window.rejectCopy = true; });
    await copyFromMenu(row, item);
    const failed = page.locator(".toast").filter({ hasText: "복사하지 못했습니다" });
    await failed.getByRole("button", { name: "다시 시도", exact: true }).waitFor({ timeout: 5_000 });
    check(`${name} announces failure without claiming success`,
      (await page.evaluate(() => window.copyWrites.length)) === 0
      && (await page.getByText(done, { exact: true }).count()) === 0
      && (await page.getByTestId("thread-menu").count()) === 0);
    await page.evaluate(() => { window.rejectCopy = false; });
    await failed.getByRole("button", { name: "다시 시도", exact: true }).click();
    await page.locator(".toast").getByText(done, { exact: true }).waitFor({ timeout: 5_000 });
    check(`${name} retries the same value and announces success`,
      JSON.stringify(await page.evaluate(() => window.copyWrites)) === JSON.stringify([text])
      && JSON.stringify(await page.evaluate(() => window.copyAttempts)) === JSON.stringify([text, text])
      && (await failed.count()) === 0);
    await clearNotices();
  };
  await checkCopy(entry, "path", listed.cwd, "경로를 복사했습니다.", "Codex path");
  await checkCopy(entry, "branch", listed.gitInfo.branch, "브랜치를 복사했습니다.", "Codex branch");
  await checkCopy(entry, "id", listed.id, "ID 를 복사했습니다.", "Codex ID");

  await entry.click({ button: "right" });
  await page.getByTestId("thread-menu").waitFor({ timeout: 5_000 });
  check("the menu covers the text below it", await page.getByTestId("thread-menu").evaluate((menu) => getComputedStyle(menu).backgroundColor.startsWith("rgb(")));
  check("the menu offers the copy items", (await page.getByTestId("thread-menu-copy-id").count()) === 1);
  await page.getByTestId("thread-menu-rename").click();
  // 이름은 200자까지이다. 브라우저는 넘친 글을 말없이 자르므로 앱이 알린다. 그림도 말없이 버린다.
  const rename = page.getByTestId("thread-rename-input"), before = await rename.inputValue();
  const paste = (text) => rename.evaluate((input, pasted) => {
    const clipboardData = new DataTransfer();
    if (pasted === null) clipboardData.items.add(new File(["x"], "image.png", { type: "image/png" }));
    else clipboardData.setData("text/plain", pasted);
    const native = input.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
    if (native && pasted !== null) document.execCommand("insertText", false, pasted);
    return input.value;
  }, text);
  check("a pasted name that fits gives no notice", await paste(`${"가".repeat(200)}\n`) === "가".repeat(200) && await page.locator(".toast").count() === 0);
  await rename.evaluate((input) => input.setSelectionRange(10, 20));
  check("the browser cuts the end of a long paste", await paste("나".repeat(13)) === "가".repeat(10) + "나".repeat(10) + "가".repeat(180));
  await page.getByText("이 칸에는 200자까지 쓸 수 있습니다. 붙여 넣은 글의 끝 3자가 빠졌습니다.").waitFor();
  await paste(null);
  await page.getByText("이 칸에는 글만 붙여 넣을 수 있습니다.").waitFor();
  await rename.fill(before);
  await page.getByTestId("thread-rename-input").fill("새 이름");
  await page.getByTestId("thread-rename-input").press("Enter");
  await page.getByTestId("thread-entry").filter({ hasText: "새 이름" }).waitFor({ timeout: 5_000 });
  check("rename sends thread/name/set and shows the new title",
    JSON.stringify(requests.at(-1)) === JSON.stringify({ method: "thread/name/set", params: { threadId: listed.id, name: "새 이름" } }), JSON.stringify(requests));

  await page.getByTestId("thread-entry").first().click({ button: "right" });
  await page.keyboard.press("Escape");
  check("escape closes the menu", (await page.getByTestId("thread-menu").count()) === 0);

  await page.getByTestId("thread-entry").first().click({ button: "right" });
  await page.getByTestId("thread-menu-archive").click();
  await page.getByTestId("archived-notice").waitFor({ timeout: 5_000 });
  check("archive sends thread/archive and removes the thread", requests.at(-1)?.method === "thread/archive"
    && (await page.getByTestId("thread-entry").count()) === 0, JSON.stringify(requests.at(-1)));
  await page.getByTestId("archived-undo").click();
  await page.getByTestId("archived-undo").and(page.locator(":enabled")).waitFor({ timeout: 5_000 });
  check("a failed undo keeps the undo button", requests.at(-1)?.method === "thread/unarchive"
    && (await page.getByTestId("thread-entry").count()) === 0);
  await page.getByTestId("archived-undo").click();
  await page.getByTestId("thread-entry").first().waitFor({ timeout: 5_000 });
  await page.getByTestId("archived-notice").waitFor({ state: "detached", timeout: 5_000 });
  check("the undo notice closes after a successful undo", true);
  check("undo sends thread/unarchive and brings the thread back", requests.at(-1)?.method === "thread/unarchive");

  // 알림을 닫은 뒤에도 보관한 스레드를 찾아 되돌린다. 펼치기 전에는 읽지 않는다.
  const archivedReads = () => requests.filter((request) => request.method === "thread/list");
  check("archived threads are not read before the section opens", archivedReads().length === 0);
  await page.getByTestId("archived-toggle").click();
  await page.getByText("보관한 대화를 읽지 못했습니다: 목록 오류").waitFor({ timeout: 5_000 });
  await page.getByRole("button", { name: "다시 시도" }).click();
  const archivedRows = page.getByTestId("archived-thread");
  await archivedRows.nth(1).waitFor({ timeout: 5_000 });
  check("the first page asks for archived threads only", archivedReads().at(-1).params.archived === true && !archivedReads().at(-1).params.cursor);
  await page.getByTestId("archived-more").click();
  await page.getByRole("button", { name: "다시 시도" }).click();
  await archivedRows.nth(2).waitFor({ timeout: 5_000 });
  check("the next page joins without repeated threads", (await archivedRows.count()) === 3 && archivedReads().at(-1).params.cursor === "page-2"
    && (await page.getByTestId("archived-more").count()) === 0);
  if (process.env.SHOT) for (let shot = 0; shot < 3; shot += 1) {
    await page.waitForTimeout(150);
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    writeFileSync(process.env.SHOT, Buffer.from(png, "base64"));
  }
  const listedBefore = await page.getByTestId("thread-entry").count();
  await page.getByRole("button", { name: "‘보관한 대화 c’ 되돌리기" }).click();
  await page.getByTestId("thread-entry").filter({ hasText: "보관한 대화 c" }).waitFor({ timeout: 5_000 });
  await page.getByTestId("conversation").getByText("보관한 대화 c 의 답").waitFor({ timeout: 5_000 });
  check("restoring puts the thread back in the list and opens it", (await page.getByTestId("thread-entry").count()) === listedBefore + 1
    && (await archivedRows.filter({ hasText: "보관한 대화 c" }).count()) === 0);
  // 늦은 답은 그 사이에 옮긴 화면을 바꾸지 않는다.
  await page.getByRole("button", { name: "‘보관한 대화 b’ 되돌리기" }).click();
  while (!releaseRestore) await page.waitForTimeout(20);
  await page.getByTestId("new-folder-thread").click();
  await page.getByTestId("conversation").waitFor({ state: "detached", timeout: 5_000 });
  releaseRestore();
  await page.getByTestId("thread-entry").filter({ hasText: "보관한 대화 b" }).waitFor({ timeout: 5_000 });
  await page.getByText("‘보관한 대화 b’ 을(를) 목록에 되돌렸습니다.").waitFor({ timeout: 5_000 });
  check("a late restore does not pull the person away from the screen they moved to", (await page.getByTestId("conversation").count()) === 0);

  // 보관한 대화는 물은 뒤에만 지운다. 보내지 않은 글도 함께 지운다.
  await page.getByRole("button", { name: "‘보관한 대화 a’ 되돌리기" }).click();
  const deletable = page.getByTestId("thread-entry").filter({ hasText: "보관한 대화 a" });
  await deletable.waitFor({ timeout: 5_000 });
  await page.getByTestId("conversation").getByText("보관한 대화 a 의 답").waitFor({ timeout: 5_000 });
  await page.getByTestId("composer-input").fill("지울 대화의 글");
  const saved = () => page.evaluate(() => JSON.stringify(localStorage).includes("지울 대화의 글"));
  check("the text for the conversation is kept as a draft", await saved());
  await deletable.click({ button: "right" });
  await page.getByTestId("thread-menu-archive").click();
  const deleting = page.getByRole("button", { name: "‘보관한 대화 a’ 영구히 지우기" });
  await deleting.waitFor({ timeout: 5_000 });
  const deletions = () => requests.filter((request) => request.method === "thread/delete");
  await deleting.click();
  await page.getByTestId("confirm").getByText("되돌릴 수 없습니다").waitFor();
  await page.keyboard.press("Enter");
  await page.getByTestId("confirm").waitFor({ state: "detached" });
  check("the question about a deletion starts on cancel", deletions().length === 0 && (await archivedRows.count()) === 1);
  const remove = async () => { await deleting.and(page.locator(":enabled")).click(); await page.getByTestId("confirm").getByRole("button", { name: "영구히 지우기" }).click(); };
  await remove();
  await page.getByText("대화를 지우지 못했습니다: 삭제 오류").waitFor({ timeout: 5_000 });
  check("a refused deletion keeps the conversation and its draft", (await archivedRows.count()) === 1 && await saved());
  // 묻는 동안 다른 창에서 되돌린 대화는 다시 쓰는 대화이다.
  await deleting.and(page.locator(":enabled")).click();
  restored.push("archived-a");
  gateway.sendAppServerNotification("thread/unarchived", { threadId: "archived-a" });
  // 되돌린 대화를 아직 읽는 중이라 목록에는 없다.
  while (!releaseRead) await page.waitForTimeout(20);
  await page.getByTestId("confirm").getByRole("button", { name: "영구히 지우기" }).click();
  await page.getByText("그사이에 목록으로 되돌린 대화입니다.").waitFor({ timeout: 5_000 });
  check("a conversation that came back while the question was open is not deleted", deletions().length === 1 && (await deletable.count()) === 0);
  releaseRead();
  await deletable.waitFor({ timeout: 5_000 });
  await deletable.click({ button: "right" });
  await page.getByTestId("thread-menu-archive").click();
  await deleting.waitFor({ timeout: 5_000 });
  await remove();
  await archivedRows.first().waitFor({ state: "detached", timeout: 5_000 });
  check("a deletion sends the official request and removes the draft", deletions().at(-1).params.threadId === "archived-a" && !(await saved()));
  await page.getByTestId("archived-toggle").click();

  // 사이드바를 확대해도 메뉴는 누른 자리에 열린다. 창보다 아래로 넘치면 창의 아래 끝에 붙는다.
  for (const zoom of ["1.25", "1.5"]) {
    await page.locator(".sidebar").evaluate((sidebar, scale) => { sidebar.style.zoom = scale; }, zoom);
    const box = await page.getByTestId("thread-entry").first().boundingBox();
    const click = { x: box.x + 10, y: box.y + 5 };
    await page.mouse.click(click.x, click.y, { button: "right" });
    const menu = await page.getByTestId("thread-menu").evaluate((element) => ({ ...element.getBoundingClientRect().toJSON(), room: window.innerHeight }));
    check(`the menu opens at the click point in a sidebar at ${zoom}`, Math.abs(menu.left - click.x) < 2 && Math.abs(menu.top - Math.min(click.y, menu.room - menu.height)) < 2,
      JSON.stringify({ click, menu }));
    await page.keyboard.press("Escape");
  }
  // Start with a greeting. The first useful text is accepted through steer, not turn/start.
  const makeCandidate = async (text, precedingText = "안녕하세요!") => {
    await page.getByTestId("new-thread").first().click();
    const input = page.getByTestId("composer-input");
    await input.fill(precedingText);
    await page.getByTestId("composer-send").click();
    await page.getByTestId("conversation").waitFor();
    await input.fill(text);
    await page.getByTestId("composer-send").click();
    const row = page.getByTestId("thread-entry").filter({ hasText: text });
    await row.click({ button: "right", timeout: 5_000 });
    await page.getByRole("menuitem", { name: "제목 후보 검토 및 저장…" }).click();
  };
  const nameWrites = () => requests.filter(request => request.method === "thread/name/set");
  const editor = page.getByTestId("thread-rename-input");
  await makeCandidate(task);
  check("review does not write", nameWrites().length === 1 && await editor.inputValue() === task);
  await editor.press("Enter");
  await page.getByTestId("thread-entry").filter({ hasText: task }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "이름 바꾸기" }).waitFor();
  check("explicit Enter saves the unchanged local candidate once", nameWrites().length === 2
    && nameWrites().at(-1).params.threadId === "new-1" && nameWrites().at(-1).params.name === task);
  await page.keyboard.press("Escape");
  await makeCandidate(`${task} #2`);
  await editor.fill("저장하면 안 되는 초안");
  await page.evaluate(() => window.akra.send(JSON.stringify({ method: "fixture/external-name" })));
  await editor.waitFor({ state: "detached", timeout: 5_000 });
  check("an equal external name invalidates the edited candidate without writing", nameWrites().length === 2);

  const credentialFixture = "api\u200bkey: fixture-value";
  await makeCandidate("정산 지연 조사", credentialFixture);
  check("a credential-shaped first input cannot become a reviewable title after cleanup",
    await editor.inputValue() === "정산 지연 조사");
  await editor.press("Escape");
  check("dismissing the safe candidate does not write a name", nameWrites().length === 2);


  // Claude 목록의 오래된 id 가 아니라 host 에서 지금 읽은 세션 id 를 복사한다.
  await page.getByTestId("settings-open").click();
  await page.getByTestId("settings-remote-write-claude").check();
  await page.getByTestId("settings").getByTitle("닫기").click();
  const claudeRow = page.getByTestId("remote-thread-entry").filter({ hasText: "Claude copy fixture" });
  await claudeRow.waitFor({ timeout: 15_000 });
  await checkCopy(claudeRow, "id", claudeSessionId, "ID 를 복사했습니다.", "Claude session ID");
  check("Claude copies read the host session rather than the list id",
    JSON.stringify(claudeReads) === JSON.stringify([claudeThread.id, claudeThread.id]));

  // 세션 읽기 실패도 삼키지 않는다. 다시 시도는 세션부터 다시 읽고 복사한다.
  failClaudeRead = true;
  await page.evaluate(() => { window.copyWrites = []; window.copyAttempts = []; });
  await copyFromMenu(claudeRow, "id");
  const readFailed = page.locator(".toast").filter({ hasText: "ID 를 복사하지 못했습니다: session lookup failed" });
  await readFailed.getByRole("button", { name: "다시 시도", exact: true }).waitFor({ timeout: 5_000 });
  check("a failed Claude session read never writes to the clipboard", (await page.evaluate(() => window.copyAttempts.length)) === 0);
  failClaudeRead = false;
  claudeSessionId = "session-after-read-retry";
  await readFailed.getByRole("button", { name: "다시 시도", exact: true }).click();
  await page.locator(".toast").getByText("ID 를 복사했습니다.", { exact: true }).waitFor({ timeout: 5_000 });
  check("retry after a Claude session read failure reads and copies the current session",
    JSON.stringify(await page.evaluate(() => window.copyWrites)) === JSON.stringify([claudeSessionId])
    && claudeReads.length === 4 && (await readFailed.count()) === 0);

} catch (error) {
  console.error(error);
  check(`flow finished without error (${String(error).split("\n")[0]})`, false);
} finally {
  const exited = new Promise((resolve) => app.process().once("exit", resolve));
  for (const window of app.windows()) await window.close();
  await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 10_000))]);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(failures.length === 0 ? 0 : 1);
