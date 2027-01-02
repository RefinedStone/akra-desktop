// 화면 시험: 명령 창을 열면 할 일이 있는 스레드가 먼저 보이고, Enter 로 간다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-palette-threads-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const now = Math.floor(Date.now() / 1000);
// 번호가 클수록 오래됐다. 8번은 일하는 중이고, 9번은 승인을 기다린다.
const data = Array.from({ length: 12 }, (_, index) => ({ ...listed, id: `thread-${index}`, name: `작업 ${index}번`, cwd: index % 2 ? "/work/billing" : "/work/shop",
  updatedAt: now - index * 3_600, status: index === 8 || index === 9 ? { type: "active", activeFlags: [] } : { type: "idle" } }));
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : data, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/search") return { result: { data: [], nextCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...data.find(({ id }) => id === params.threadId), turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  const palette = page.getByTestId("palette"), input = palette.getByRole("textbox");
  const openPalette = async () => { await page.keyboard.press("ControlOrMeta+k"); await input.waitFor(); };
  const lines = () => palette.locator("li button > span:not(.palette-hint, .palette-age, .status-mark)").allInnerTexts();
  const title = page.getByTestId("gateway-info");
  await page.getByTestId("thread-entry").filter({ hasText: "작업 0번" }).click({ timeout: 30_000 });
  await page.getByText("아직 메시지가 없습니다.").waitFor();
  const status = (threadId, type) => gateway.sendAppServerNotification("thread/status/changed", { threadId, status: type === "active" ? { type, activeFlags: [] } : { type } });
  gateway.sendServerRequest("local", { id: "approval-1", method: "item/commandExecution/requestApproval",
    params: { threadId: "thread-9", turnId: "turn", itemId: "command", startedAtMs: Date.now(), command: "npm test", cwd: "/work/billing", reason: null } });
  // 7번은 보지 않는 동안 끝난다.
  status("thread-7", "active");
  status("thread-7", "idle");
  // 포인터가 목록 위에 있으면 이유의 줄은 새로 생기지 않는다. 상태의 점은 바로 바뀐다.
  await page.getByTestId("thread-entry").filter({ hasText: "작업 7번" }).getByRole("img", { name: "읽지 않음" }).waitFor();
  await page.getByTestId("thread-entry").filter({ hasText: "작업 9번" }).getByText("승인", { exact: true }).waitFor();

  await openPalette();
  assert.deepEqual((await lines()).slice(0, 7), ["작업 9번", "작업 7번", "작업 8번", "작업 1번", "작업 2번", "작업 3번", "새 대화"],
    "threads that wait for the person come first, then the running and the recent ones; the open thread is left out");
  assert.deepEqual(await palette.getByRole("heading").allInnerTexts(), ["대화", "명령"]);
  assert.equal(await palette.getByRole("img", { name: "승인 대기" }).count(), 1);
  const line = (name) => palette.locator("li").filter({ hasText: name });
  assert.equal(await line("작업 3번").locator(".palette-age").innerText(), "3시간", "a thread says when it changed last");
  assert.equal(await line("새 대화").locator(".palette-age").count(), 0);
  // 명령 창이 열려 있는 동안 상태가 바뀌어도 고른 줄은 그대로이다.
  // 끝난 때는 초로 센다. 7번보다 늦게 끝나야 한다.
  await page.waitForTimeout(1_100);
  status("thread-8", "idle");
  await page.getByTestId("thread-entry").filter({ hasText: "작업 8번" }).getByText("읽지 않음").waitFor();
  assert.deepEqual((await lines()).slice(0, 3), ["작업 9번", "작업 7번", "작업 8번"], "lines do not move while the palette is open");
  await page.keyboard.press("Enter");
  await title.getByText("작업 9번").waitFor();
  console.log("PASS the palette starts with the threads that wait for the person");

  // 승인을 기다리는 9번 다음은 보지 않는 동안 끝난 대화이고, 최근 것이 앞이다. 연 답은 읽음이 되지만 9번으로 돌아가지 않는다.
  const next = async (name) => {
    await page.keyboard.press("ControlOrMeta+y");
    await page.waitForFunction((before) => document.querySelector(".top-title strong")?.textContent !== before, await page.locator(".top-title strong").innerText()).catch(() => undefined);
    assert.equal(await page.locator(".top-title strong").innerText(), name);
  };
  await next("작업 8번");
  // 다른 대화에 다녀오면 급한 것부터 다시 돈다.
  for (const name of ["작업 0번", "작업 8번"]) {
    await page.getByTestId("thread-entry").filter({ hasText: name }).click();
    await title.getByText(name).waitFor();
  }
  await next("작업 9번");
  await next("작업 7번");
  status("thread-8", "active");
  status("thread-8", "idle");
  await page.getByTestId("thread-entry").filter({ hasText: "작업 8번" }).getByRole("img", { name: "읽지 않음" }).waitFor();
  await next("작업 8번");
  await next("작업 9번");
  console.log("PASS the next key goes through the waiting threads and then the finished answers");

  await openPalette();
  await input.fill("번 billing");
  assert.deepEqual((await lines()).slice(0, 2), ["작업 9번", "작업 7번"], "a folder name narrows the threads");
  assert.equal((await lines()).some((line) => line === "작업 2번"), false);
  assert.deepEqual(await palette.getByRole("heading").allInnerTexts(), []);
  // 예전 이름으로도 찾는다.
  await input.fill("새 스레드");
  assert.equal((await lines())[0], "새 대화");
  // "터미널"을 치는 동안의 글자이다. 목록이 비었다가 돌아오면 줄이 번쩍인다.
  for (const typed of ["ㅌ", "터", "텀", "터미", "터민", "터미너", "터미널"]) {
    await input.fill(typed);
    assert.equal((await lines()).some((line) => line.startsWith("터미널")), true, `"${typed}" keeps the terminal command`);
  }
  await input.fill("작업 9ㅂ");
  assert.equal((await lines())[0], "작업 9번", "a thread stays while its name is typed");
  await input.fill("다크 모ㄷ");
  assert.equal((await lines())[0], "밝은 화면 / 어두운 화면", "a command stays while its other name is typed");
  console.log("PASS a search finds commands, and threads by name and folder");

  // 설정과, 단추나 단축키로만 하던 일도 찾는다. 처음 목록에는 없다.
  await input.fill("");
  assert.equal((await lines()).some((line) => line === "단축키" || line === "알림 소리"), false, "the first list stays short");
  await input.fill("폰트");
  assert.deepEqual(await lines(), ["UI 글자 크기", "대화 글자 크기", "코드와 diff 글자 크기", "터미널 글자 크기"]);
  await input.press("Enter");
  await page.getByTestId("settings-row-font-ui").waitFor();
  await page.keyboard.press("Escape");
  await page.getByTestId("settings").waitFor({ state: "detached" });
  await openPalette();
  await input.fill("재시작");
  await input.press("Enter");
  await page.locator('[data-testid="settings-nav-connect"][aria-current=true]').waitFor();
  await page.keyboard.press("Escape");
  await page.getByTestId("settings").waitFor({ state: "detached" });
  await page.keyboard.press("Control+b");
  await page.getByTestId("settings-open").waitFor({ state: "hidden" });
  await openPalette();
  await input.fill("진단");
  await input.press("Enter");
  await page.getByRole("dialog", { name: "연결 진단" }).waitFor();
  await page.keyboard.press("Escape");
  await page.getByRole("dialog").waitFor({ state: "detached" });
  await openPalette();
  await input.fill("단축키");
  await input.press("Enter");
  await page.getByRole("dialog", { name: "단축키" }).waitFor();
  await page.keyboard.press("Escape");
  await openPalette();
  await input.fill("사이드바");
  await input.press("Enter");
  await page.getByTestId("settings-open").waitFor();
  console.log("PASS a search finds settings, the shortcuts, and the diagnostics while the sidebar is closed");

  // 스레드가 6개보다 적으면 목록이 길어지거나 짧아질 수 있다. 그래도 고른 줄은 그대로이다.
  const entry = (name) => page.getByTestId("thread-entry").filter({ hasText: name });
  const archive = async (index) => { gateway.sendAppServerNotification("thread/archived", { threadId: `thread-${index}` }); await entry(`작업 ${index}번`).waitFor({ state: "detached" }); };
  for (const index of [1, 2, 3, 4, 5, 6, 10, 11]) await archive(index);
  await openPalette();
  const selected = () => palette.locator("button.selected > span:not(.palette-hint, .palette-age, .status-mark)").innerText();
  assert.equal((await lines()).indexOf("새 대화"), 3);
  for (let press = 0; press < 3; press += 1) await page.keyboard.press("ArrowDown");
  assert.equal(await selected(), "새 대화");
  gateway.sendAppServerNotification("thread/started", { thread: { ...data[0], id: "thread-new", name: "다른 창의 작업", updatedAt: now + 60, turns: [] } });
  await entry("다른 창의 작업").waitFor();
  assert.equal(await selected(), "새 대화", "a new thread does not move the selection");
  assert.equal((await lines()).includes("다른 창의 작업"), false, "a new thread does not push the commands down");
  await archive(0);
  assert.equal(await selected(), "새 대화", "a removed thread does not move the selection");
  console.log("PASS the selected line stays when the list of threads changes");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
