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

const root = await mkdtemp(join(tmpdir(), "akra-language-"));
const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const saved = [{ id: "view-1", threadId: "thread-1", sourceHost: "cloud", savedAt: "2026-12-28T12:00:00.000Z", view: { parts: [{ type: "text", markdown: "view" }] } }];

const thread = { ...fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0], id: "t1", name: "Task",
  cwd: "/work/shop", status: { type: "idle" }, updatedAt: Math.floor(Date.now() / 1000) };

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
    await app.close();
    await gateway.close();
  }
}

try {
  const [korean, english] = await Promise.all([shown(undefined), shown("en")]);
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
  await rm(root, { recursive: true, force: true });
}
