// plan 60 L1: 환경 변수만 영어를 켠다. 옮긴 화면은 영어로 나오고, 보통 실행은 시스템 언어와 관계없이 한국어이다.
// 언어는 창의 주소에 있다. 그래서 주소를 비교하는 본 창 확인이 두 언어에서 모두 통과하는지 함께 본다.
// Fake Gateway, hidden window, no model turn.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import * as fake from "../fake-gateway/fakeGateway.ts";
import { isolatedGitEnvironment } from "./fixtures/isolatedGit.ts";
import { clickTool } from "./fixtures/toolMenu.mjs";
import { closeApp } from "./fixtures/closeApp.mjs";

const root = await mkdtemp(join(tmpdir(), "akra-language-"));
const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const saved = [{ id: "view-1", threadId: "thread-1", sourceHost: "cloud", savedAt: "2026-12-28T12:00:00.000Z", view: { parts: [{ type: "text", markdown: "view" }] } }];

const thread = { ...fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0], id: "t1", name: "Task",
  cwd: "/work/shop", status: { type: "idle" }, updatedAt: Math.floor(Date.now() / 1000) };

// Both start languages must accept both names without expanding the default palette.
async function newWindowPalette(app, page, language) {
  const title = language === "en" ? "New window" : "새 창";
  const phase = language === "en" ? "Connected" : "연결됨";
  const palette = page.getByTestId("palette");
  const input = palette.getByRole("textbox");
  const result = palette.getByRole("button", { name: new RegExp("^" + title) });
  // Ignore the changing age of threads, but keep the displayed names, hints and order.
  const names = () => palette.locator("button .palette-hint").evaluateAll(hints =>
    hints.map(hint => [hint.previousElementSibling.textContent, hint.textContent]));
  await app.evaluate(({ Menu }) => {
    const item = Menu.getApplicationMenu().getMenuItemById("new-window");
    if (!item) throw new Error("new-window menu is missing");
    globalThis.languageNewWindowClicks = 0;
    const click = item.click;
    item.click = (...args) => { ++globalThis.languageNewWindowClicks; return click(...args); };
  });
  const counts = () => app.evaluate(({ BrowserWindow }) => ({
    windows: BrowserWindow.getAllWindows().length,
    clicks: globalThis.languageNewWindowClicks,
    visible: BrowserWindow.getAllWindows().some(window => window.isVisible()),
  }));
  for (const [index, query] of ["새 창", "new window"].entries()) {
    await page.keyboard.press(process.platform === "darwin" ? "Meta+k" : "Control+k");
    await input.waitFor();
    assert.equal(await input.inputValue(), "");
    const baseline = await names();
    assert.ok(baseline.length >= 19, "the existing palette commands must be present");
    assert.equal(await result.count(), 0, "new-window is search-only");
    await input.fill("   ");
    assert.deepEqual(await names(), baseline, "whitespace must keep the empty-query list and order");
    assert.equal(await result.count(), 0);
    await input.fill("");
    assert.deepEqual(await names(), baseline, "clearing the query restores the same list");
    assert.deepEqual(await counts(), { windows: index + 1, clicks: index, visible: false });
    await input.fill(query);
    await result.waitFor({ timeout: 5000 });
    assert.equal(await result.count(), 1, query);
    const [opened] = await Promise.all([app.waitForEvent("window", { timeout: 10000 }), result.click()]);
    await palette.waitFor({ state: "detached" });
    await opened.getByTestId("connection-phase").filter({ hasText: phase }).waitFor({ timeout: 30000 });
    assert.equal(await opened.evaluate(() => document.documentElement.lang), language);
    await page.waitForTimeout(250);
    assert.deepEqual(await counts(), { windows: index + 2, clicks: index + 1, visible: false });
    console.log("PASS " + language + ": empty and whitespace palette unchanged; " + query + " selects one new window via one menu click");
  }
}

async function shown(language) {
  const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
    appServer: (method, params) => method !== "thread/list" ? undefined : { result: { data: params.archived ? [] : [thread], nextCursor: null, backwardsCursor: null } },
  });
  const env = { ...isolatedGitEnvironment(), AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1",
    AKRA_DESKTOP_USER_DATA: join(root, language ?? "default"), AKRA_HOME: root, ...(language ? { AKRA_DESKTOP_LANGUAGE: language } : {}) };
  delete env.ELECTRON_RUN_AS_NODE;
  if (!language) delete env.AKRA_DESKTOP_LANGUAGE;
  const app = await electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
    args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  try {
    const page = await app.firstWindow();
    await page.getByTestId("connection-phase").filter({ hasText: language ? "Connected" : "연결됨" }).waitFor({ timeout: 30_000 });
    await page.getByTestId("thread-entry").first().waitFor();
    await newWindowPalette(app, page, language ?? "ko");
    // 메뉴와, 여러 개 고르기 막대이다. 영어가 더 길다.
    await page.getByTestId("thread-entry").first().click({ button: "right" });
    const menu = await page.getByTestId("thread-menu").innerText();
    await page.getByTestId("thread-menu-choose").click();
    const bar = page.getByTestId("chosen-threads");
    await bar.waitFor({ timeout: 10_000 });
    const choice = await bar.innerText();
    const clipped = await bar.evaluate((element) => [...element.querySelectorAll("button")].filter((button) => button.scrollWidth > button.clientWidth || button.getBoundingClientRect().right > element.getBoundingClientRect().right).length);
    await page.keyboard.press("Escape");
    await page.evaluate((views) => localStorage.setItem("akra.savedViews", JSON.stringify(views)), saved);
    await clickTool(page, "saved-views-toggle");
    await page.getByTestId("saved-view").waitFor({ timeout: 10_000 });
    // 복원본 창은 전용 HTML 이다. 언어는 main 이 그 주소에도 적는다. 자동화로 실행한 앱은 열람을 보류한다.
    const opened = app.waitForEvent("window");
    await page.evaluate((target) => window.akra.vaultRestore.open(target), { workspace: desktop, issueUrl: "https://github.com/fixture-owner/fixture-repo/issues/7",
      issue: { provider: "github", server_id: "github.com", repository_id: "R_fixture", issue_id: "I_fixture", project_scope: { workspace_dir: desktop } } });
    const restore = await opened;
    await restore.locator('#root[data-phase="held"]').waitFor({ timeout: 10_000 });
    return {
      menu, choice, clipped,
      restore: [await restore.evaluate(() => document.documentElement.lang), await restore.title(), await restore.locator("#root").innerText()],
      lang: await page.evaluate(() => document.documentElement.lang),
      spelling: await page.evaluate(() => [...document.querySelectorAll("textarea, input:not([type]), input[type=text], input[type=search]")].map((field) => field.spellcheck)),
      newThread: await page.getByTestId("new-folder-thread").innerText(),
      // 앱 메뉴는 main 이 그린다. 명령 표는 언어를 정한 뒤에 읽어야 한다.
      newWindow: await app.evaluate(({ Menu }) => Menu.getApplicationMenu().items.flatMap((item) => item.submenu?.items ?? []).find((item) => item.accelerator === "CmdOrCtrl+Shift+N")?.label),
      appMenu: await app.evaluate(({ Menu }) => { const labels = (menu) => menu.items.flatMap((item) => [item.label, ...(item.submenu ? labels(item.submenu) : [])]); return labels(Menu.getApplicationMenu()).join("\n"); }),
      panel: await page.getByTestId("saved-views-panel").innerText(),
      // 본 창이 아니라고 보면 main 이 이 요청을 거절한다.
      toolHosts: await page.evaluate(() => window.akra.tunnel.toolHosts().then(() => "answered", (error) => error.message)),
    };
  } finally {
    try {
      await closeApp(app);
    } finally {
      await gateway.close();
    }
  }
}

try {
  // Wait for both apps and their cleanup even when a locale regression fails.
  const [koResult, enResult] = await Promise.allSettled([shown(undefined), shown("en")]);
  if (koResult.status === "rejected") throw koResult.reason;
  if (enResult.status === "rejected") throw enResult.reason;
  const [korean, english] = [koResult.value, enResult.value];
  assert.equal(korean.lang, "ko");
  // 한국어 사전은 개발 낱말을 틀렸다고 한다. AI 에게 쓰는 글과 검색칸은 검사하지 않는다.
  assert(korean.spelling.length > 0 && !korean.spelling.includes(true), String(korean.spelling));
  assert(english.spelling.length > 0 && english.spelling.includes(true), String(english.spelling));
  assert.match(korean.newThread, /^새 대화/);
  assert.match(korean.panel, /^저장한 보기\n[\s\S]*2026\. 12\. 28\.[\s\S]* 저장 · 원격 호스트 cloud · 로컬 파일을 열 수 없습니다\. 삭제$/);
  assert.equal(english.lang, "en");
  assert.match(english.newThread, /^New conversation/);
  assert.deepEqual([korean.newWindow, english.newWindow], ["새 창", "New window"]);
  assert.match(korean.appMenu, /^파일$/m);
  assert.match(english.appMenu, /^File$/m);
  assert.doesNotMatch(english.appMenu, /[가-힣]/);
  assert.match(korean.menu, /^고정\n읽지 않음으로 표시\n[\s\S]*\n보관\n/);
  assert.match(english.menu, /^Pin\nMark as unread\n[\s\S]*\nArchive\n/);
  assert.match(english.choice, /^1 selected · (⌘|Ctrl\+)click, Shift\+click to select more\nArchive 1/);
  assert.doesNotMatch(english.menu + english.choice, /[가-힣]/);
  assert.equal(english.clipped, 0, "the buttons of the selection bar fit in the sidebar");
  assert.match(english.panel, /^Saved views\n[\s\S]*Saved 12\/28\/2026, [\s\S]* · Remote host cloud · Local files cannot be opened\. Delete$/);
  assert.doesNotMatch(english.panel, /[가-힣]/);
  assert.deepEqual(korean.restore.slice(0, 2), ["ko", "로컬 복원본 · 읽기 전용"]);
  assert.deepEqual(english.restore, ["en", "Local restored copy · Read-only", "Not opened\n\nThis app runs with an automation or debugging connection. The copy does not open in this mode.\n\nConfirm and open"]);
  assert.deepEqual([korean.toolHosts, english.toolHosts], ["answered", "answered"], "the language in the address does not change which window may ask");
  console.log("PASS Electron language: Korean by default, English with AKRA_DESKTOP_LANGUAGE, and the main window check accepts both");
} finally {
  await rm(root, { recursive: true, force: true, maxRetries: 5 });
}
