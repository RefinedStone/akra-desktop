// 화면 시험: 명령 창, 찾기, 메뉴, 이름 바꾸기, 패널, 터미널을 닫으면 포커스가 있던 곳으로 돌아온다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-return-focus-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const threads = ["하나", "둘"].map((name, index) => ({ ...listed, id: name, name, cwd: userData, updatedAt: 100 - index, status: { type: "idle" } }));
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : threads, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...threads.find(({ id }) => id === params.threadId), turns: [] } } };
    // 스크롤이 있는 대화이다. 스크롤 상자는 포커스를 받는다.
    if (method === "thread/turns/list") return { result: { data: [{ id: "turn", status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000,
      items: [{ type: "agentMessage", id: "answer", phase: "final_answer", text: Array.from({ length: 80 }, (_, line) => `줄 ${line}`).join("\n\n") }] }], nextCursor: null, backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  // 진짜 셸은 Windows 에서 사용자 화면에 창을 띄울 수 있다. main 의 터미널 요청을 가짜로 받는다.
  await app.evaluate(({ ipcMain }) => {
    ipcMain.removeHandler("akra:terminal-open");
    globalThis.shells = [];
    ipcMain.handle("akra:terminal-open", (_event, { cwd }) => new Promise((resolve) => {
      const id = globalThis.shells.length + 1;
      globalThis.shells.push((answer) => resolve({ ok: true, id, cwd: cwd ?? "fixture", shell: "fixture", ...answer }));
    }));
    for (const channel of ["akra:terminal-write", "akra:terminal-resize", "akra:terminal-close"]) ipcMain.removeAllListeners(channel);
    globalThis.shellInput = "";
    ipcMain.on("akra:terminal-write", (_event, id, data) => { globalThis.shellInput += id === 1 ? data : `<${id}${data}>`; });
  });
  page.setDefaultTimeout(20_000);
  const row = (name) => page.getByTestId("thread-entry").filter({ hasText: name });
  const composer = page.getByTestId("composer-input");
  /** 포커스가 그 자리에 올 때까지 기다린다. */
  const focused = async (locator, what) => {
    const element = await locator.elementHandle();
    await page.waitForFunction((target) => document.activeElement === target, element).catch(() => assert.fail(`${what}: the focus did not come back`));
  };
  const palette = page.getByTestId("palette").getByRole("textbox");
  await row("하나").click({ timeout: 30_000 });
  await focused(composer, "opening a thread");

  await page.keyboard.press("ControlOrMeta+k");
  await focused(palette, "opening the palette");
  await page.keyboard.press("Escape");
  await focused(composer, "closing the palette");
  await page.keyboard.press("ControlOrMeta+f");
  await focused(page.getByTestId("find-input"), "opening find");
  await page.keyboard.press("Escape");
  await focused(composer, "closing find");
  // 명령 창에서 연 설정을 닫아도 명령 창을 열기 전의 자리로 온다.
  await page.keyboard.press("ControlOrMeta+k");
  await palette.fill("설정");
  await page.getByTestId("palette").locator("li button.selected").filter({ hasText: "설정" }).waitFor();
  await page.keyboard.press("Enter");
  await focused(page.getByTestId("settings-search"), "opening the settings");
  await page.keyboard.press("Escape");
  await focused(composer, "closing the settings");
  // 포커스를 가져가지 않는 명령이면 바로 입력창으로 온다. 고른 Enter 가 초안에 줄바꿈을 넣지 않는다.
  await page.keyboard.press("ControlOrMeta+k");
  await palette.fill("그래프");
  await page.getByTestId("palette").locator("li button.selected").filter({ hasText: "그래프" }).waitFor();
  await page.keyboard.press("Enter");
  await page.getByTestId("git-graph-panel").waitFor();
  await focused(composer, "running a command");
  assert.equal(await composer.inputValue(), "");
  // 패널을 최대화해도, 명령 창이 떠 있어도 키 하나로 입력창에 온다.
  await page.getByTestId("right-panel").getByRole("button", { name: /최대화/ }).click();
  await composer.waitFor({ state: "hidden" });
  await page.keyboard.press("ControlOrMeta+l");
  await focused(composer, "the key for the composer");
  await page.keyboard.press("ControlOrMeta+k");
  await focused(palette, "opening the palette over a panel");
  await page.keyboard.press("ControlOrMeta+l");
  await focused(composer, "the key for the composer in the palette");
  await page.getByTestId("palette").waitFor({ state: "detached" });
  await page.getByTestId("right-panel").getByRole("button", { name: /닫기/ }).first().click();
  await page.getByTestId("right-panel").waitFor({ state: "detached" });
  await focused(composer, "closing the panel that the palette opened");
  // 입력창이 없는 화면에서는 아무것도 닫지 않는다.
  await page.getByTestId("fleet-open").click();
  await composer.waitFor({ state: "detached" });
  await page.keyboard.press("ControlOrMeta+k");
  await focused(palette, "opening the palette over the fleet");
  await page.keyboard.press("ControlOrMeta+l");
  await page.waitForTimeout(200);
  await focused(palette, "the key for the composer without a composer");
  await page.keyboard.press("Escape");
  await page.getByTestId("palette").waitFor({ state: "detached" });
  await row("하나").click();
  await focused(composer, "opening the thread again");
  console.log("PASS the palette, find, and settings give the focus back to the composer");

  // 창이 떠 있는 동안 `Tab` 은 뒤의 화면으로 가지 않는다. 가려진 승인 단추를 모르고 누를 수 있다.
  const keepsTab = async (box, what) => {
    await box.waitFor();
    const stops = await box.locator("button:enabled, input, textarea").count();
    for (const key of ["Tab", "Shift+Tab"]) for (let press = 0; press <= stops; press++) {
      await page.keyboard.press(key);
      assert.equal(await box.evaluate((node) => node.contains(document.activeElement)), true, `${what}: ${key} left the dialog after ${press + 1} presses`);
    }
  };
  await page.keyboard.press("ControlOrMeta+k");
  await focused(palette, "opening the palette for Tab");
  await keepsTab(page.getByTestId("palette"), "the palette");
  await page.keyboard.press("ControlOrMeta+k");
  await focused(composer, "closing the palette with its shortcut");
  const diagnostics = page.getByTestId("diagnostics-open");
  for (const [opener, box] of [[page.getByTitle("단축키", { exact: true }), page.getByRole("dialog", { name: "단축키" })],
    [diagnostics, page.getByTestId("diagnostics-dialog")]]) {
    await opener.click();
    // 진단은 미리보기를 읽은 뒤에 단추가 더 생긴다.
    if (opener === diagnostics) await page.getByTestId("diagnostics-save").waitFor();
    await keepsTab(box, await box.getAttribute("aria-label"));
    await page.keyboard.press("Escape");
    await box.waitFor({ state: "detached" });
    await focused(opener, "closing a dialog of the sidebar");
    await opener.click();
    await box.waitFor();
    const size = await box.evaluate((node) => ({ bottom: node.getBoundingClientRect().bottom, window: innerHeight, hidden: node.scrollHeight - node.clientHeight, scrolled: (node.scrollTop = 1e6, node.scrollTop) }));
    assert.ok(size.bottom <= size.window && size.scrolled >= size.hidden - 1, `a dialog must not run out of the window: ${JSON.stringify(size)}`);
    await page.mouse.click(5, 400);
    await box.waitFor({ state: "detached" });
    // 창 위에서 찾기를 열어도, 이미 열린 찾기 막대로 다시 가도 입력란에 포커스가 온다. 닫으면 창을 연 자리로 온다.
    for (const again of [false, true]) {
      await opener.focus();
      await page.keyboard.press("Enter");
      await box.waitFor();
      await page.keyboard.press("ControlOrMeta+f");
      await focused(page.getByTestId("find-input"), `find over a dialog, ${again ? "already open" : "closed before"}`);
      await box.waitFor({ state: "detached" });
    }
    await page.keyboard.press("Escape");
    await focused(opener, "closing find that opened over a dialog");
  }
  await composer.focus();
  console.log("PASS Tab stays inside the palette, the shortcuts, and the diagnostics");

  await row("둘").click({ button: "right" });
  await page.getByTestId("thread-menu").waitFor();
  await page.keyboard.press("Escape");
  await focused(row("둘"), "closing the thread menu");
  await row("둘").click({ button: "right" });
  await page.getByTestId("thread-menu-rename").click();
  await focused(page.getByTestId("thread-rename-input"), "renaming");
  await page.keyboard.press("Escape");
  await focused(row("둘"), "cancelling the new name");
  const second = await row("둘").locator(".thread-title").innerText();
  await row("둘").press("F2");
  await focused(page.getByTestId("thread-rename-input"), "F2 on a row");
  // 이름 칸에서 다시 눌러도 열린 스레드로 옮겨 가지 않는다.
  await page.keyboard.press("F2");
  await page.waitForTimeout(200);
  assert.deepEqual(await page.getByTestId("thread-rename-input").evaluateAll((inputs) => inputs.map((input) => input.value)), [second]);
  await page.keyboard.press("Escape");
  await focused(row("둘"), "cancelling the new name");
  console.log("PASS the thread menu and the name field give the focus back to the row");
  // 줄에 포커스가 없으면 열린 스레드이다.
  const openTitle = await page.locator(".thread.selected .thread-title").innerText();
  await composer.press("F2");
  await focused(page.getByTestId("thread-rename-input"), "F2 in the message box");
  assert.equal(await page.getByTestId("thread-rename-input").inputValue(), openTitle);
  await page.keyboard.press("Escape");
  await focused(composer, "cancelling the new name of the open thread");
  console.log("PASS F2 renames the focused thread, or the open one");

  // Esc 는 맨 위에 뜬 것만 닫는다. 뒤에 열린 찾기 막대는 다음 Esc 가 닫는다.
  await composer.focus();
  await page.keyboard.press("ControlOrMeta+f");
  await focused(page.getByTestId("find-input"), "opening find under a menu");
  const findStays = async (closed, what) => {
    await page.keyboard.press("Escape");
    await closed.waitFor({ state: "detached" });
    assert.equal(await page.getByTestId("find-bar").count(), 1, `${what}: Escape closed the find bar too`);
  };
  await row("둘").click({ button: "right" });
  await page.getByTestId("thread-menu").waitFor();
  await findStays(page.getByTestId("thread-menu"), "the thread menu");
  await row("둘").click({ button: "right" });
  await page.getByTestId("thread-menu-rename").click();
  await focused(page.getByTestId("thread-rename-input"), "renaming under find");
  await findStays(page.getByTestId("thread-rename-input"), "the name field");
  await row("둘").click({ button: "right" });
  await page.getByTestId("thread-menu-choose").click();
  await page.getByTestId("chosen-threads").waitFor();
  await findStays(page.getByTestId("chosen-threads"), "the chosen threads");
  await page.getByTestId("conversation").click({ button: "right" });
  await page.locator(".conversation-menu, [role=menu]").first().waitFor();
  await findStays(page.locator("[role=menu]"), "the menu of the conversation");
  // 위에 명령 창이 뜨면 메뉴는 닫힌다. 그래서 다음 Esc 는 명령 창의 것이다.
  await row("둘").click({ button: "right" });
  await page.getByTestId("thread-menu").waitFor();
  await page.keyboard.press("ControlOrMeta+k");
  await focused(palette, "opening the palette over a menu and find");
  await page.getByTestId("thread-menu").waitFor({ state: "detached" });
  await findStays(palette, "the palette");
  await page.getByTestId("find-input").focus();
  await page.keyboard.press("Escape");
  await page.getByTestId("find-bar").waitFor({ state: "detached" });
  await composer.focus();
  console.log("PASS Escape closes only the thing on top");

  const review = page.locator(".top-bar").getByTestId("review-toggle");
  await review.focus();
  await page.keyboard.press("Enter");
  await page.getByTestId("right-panel").getByRole("button", { name: /닫기/ }).first().click();
  await focused(review, "closing the panel");
  await composer.focus();
  // 셸이 시작되기 전에 친 글도 셸로 간다.
  await page.keyboard.press("ControlOrMeta+j");
  await page.waitForFunction(() => document.activeElement?.closest(".terminal-body, [data-testid=terminal-view]"));
  await page.keyboard.type("git st");
  await app.evaluate(() => globalThis.shells[0]());
  await page.waitForFunction(() => document.querySelector("[data-testid=terminal-view]"));
  for (let tries = 0; tries < 100 && await app.evaluate(() => globalThis.shellInput) !== "git st"; tries += 1) await page.waitForTimeout(50);
  // 찍힌 주소와 프로그램이 보낸 링크는 Ctrl+클릭으로 연다. 그냥 클릭은 터미널을 고르는 일이다.
  const printed = join(root, "package.json");
  await app.evaluate(({ BrowserWindow, ipcMain, shell }, path) => {
    globalThis.opened = [];
    shell.openExternal = async (url) => { globalThis.opened.push(url); };
    ipcMain.removeHandler("akra:open-answer-file");
    ipcMain.handle("akra:open-answer-file", (_event, _folder, file, line) => { globalThis.opened.push(`${file} ${line}`); });
    BrowserWindow.getAllWindows()[0].webContents.send("akra:terminal-data", 1, `\r\n주소 https://example.com/device.\r\n\u001b]8;;https://example.com/hidden\u0007shown\u001b]8;;\u0007\r\n${path}:3:1 error\r\n`);
  }, printed);
  const terminalView = page.getByTestId("terminal-view");
  const onLink = async (row, column, url) => {
    const at = await page.waitForFunction(([down, across]) => {
      const view = document.querySelector("[data-testid=terminal-view]"), terminal = view?.akraTerminal, area = view?.querySelector(".xterm-screen")?.getBoundingClientRect();
      const first = terminal && Array.from({ length: terminal.rows }, (_, line) => terminal.buffer.active.getLine(line)?.translateToString() ?? "").findIndex((text) => text.includes("example.com/device"));
      return first >= 0 && { x: area.x + area.width / terminal.cols * across, y: area.y + area.height / terminal.rows * (first + down + 0.5) };
    }, [row, column]).then((handle) => handle.jsonValue());
    await page.mouse.move(at.x - 3, at.y);
    await page.mouse.move(at.x, at.y);
    await page.waitForFunction((address) => document.querySelector("[data-testid=terminal-view]")?.title.startsWith(address), url);
    assert.match(await terminalView.getAttribute("title"), /클릭으로 열기$/);
    await page.mouse.click(at.x, at.y);
    await page.keyboard.down("ControlOrMeta");
    await page.mouse.click(at.x, at.y);
    await page.keyboard.up("ControlOrMeta");
  };
  await onLink(0, 12, "https://example.com/device\n");
  await onLink(1, 3, "https://example.com/hidden\n");
  // 파일은 고른 편집기에서 그 줄을 연다.
  await onLink(2, 3, `${printed}:3\n`);
  for (let tries = 0; tries < 100 && await app.evaluate(() => globalThis.opened.length) < 3; tries += 1) await page.waitForTimeout(50);
  assert.deepEqual(await app.evaluate(() => globalThis.opened), ["https://example.com/device", "https://example.com/hidden", `${printed} 3`]);
  // 출력에서 찾는다. 스크롤백에 있는 것도 찾고, 찾은 글을 고르고, 닫으면 셸로 돌아간다. 셸에는 아무 글쇠도 가지 않는다.
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].webContents.send("akra:terminal-data", 1, `첫 FAIL\r\n${"ok\r\n".repeat(200)}둘째 fail\r\n${"ok\r\n".repeat(100)}`));
  await page.waitForFunction(() => document.querySelector("[data-testid=terminal-view]").akraTerminal.buffer.active.viewportY > 290);
  await page.keyboard.press("ControlOrMeta+Shift+f");
  const finder = page.getByTestId("terminal-find"), findField = finder.getByRole("textbox");
  await focused(findField, "opening find in the terminal");
  const place = async (text, chosen) => {
    await finder.getByRole("status").filter({ hasText: text }).waitFor();
    const now = await terminalView.evaluate(({ akraTerminal: { buffer: { active }, rows, getSelection, getSelectionPosition }, akraTerminal }) => {
      const at = getSelectionPosition.call(akraTerminal)?.start.y ?? -1;
      return [getSelection.call(akraTerminal), at >= active.viewportY && at < active.viewportY + rows];
    });
    assert.deepEqual(now, chosen);
  };
  await findField.fill("fail");
  await place("2/2", ["fail", true]);
  await page.keyboard.press("Enter");
  await place("1/2", ["FAIL", true]);
  await page.keyboard.press("Shift+Enter");
  await place("2/2", ["fail", true]);
  await findField.fill("nowhere");
  await place("없음", ["", false]);
  // 단추에 초점이 있어도 찾는 글쇠와 Esc 는 이 막대의 것이다.
  await finder.getByRole("button", { name: "닫기" }).focus();
  await page.keyboard.press("ControlOrMeta+f");
  await focused(findField, "the find key inside the bar of the terminal");
  assert.equal(await page.getByTestId("find-bar").count(), 0);
  await finder.getByRole("button", { name: "닫기" }).focus();
  await page.keyboard.press("Escape");
  assert.equal(await finder.count(), 0);
  await focused(page.locator(".xterm-helper-textarea").first(), "closing find in the terminal");
  assert.equal(await app.evaluate(() => globalThis.shellInput), "git st");
  // 연 글쇠로 닫는다. 셸에서 Ctrl+J 는 Enter 라서, 셸로 가면 쓰던 명령을 실행한다. 다른 Ctrl 조합은 셸의 것이다.
  await page.keyboard.press("Control+k");
  await page.keyboard.press("ControlOrMeta+j");
  await focused(composer, "hiding the terminal with the key that opened it");
  assert.equal(await app.evaluate(() => globalThis.shellInput), "git st\v");
  // 폴더가 없어서 셸이 다른 폴더에서 열렸거나 셸이 시작하지 못했으면, 미리 친 글은 가지 않고 까닭을 말한다.
  for (const [index, answer, words] of [[1, { cwd: "/somewhere/else" }, "폴더가 없어서 실행하지 않았습니다"], [2, { ok: false, message: "모의 실패" }, "모의 실패"]]) {
    await page.keyboard.press("Control+Backquote");
    await page.getByTestId("terminal-add").click();
    await page.waitForFunction(() => {
      const views = [...document.querySelectorAll("[data-testid=terminal-view]")];
      return views.length === 2 && document.activeElement?.closest("[data-testid=terminal-view]") === views[1];
    });
    await page.keyboard.type("rm x\r");
    await app.evaluate((_electron, [at, given]) => globalThis.shells[at](given), [index, answer]);
    await page.waitForFunction((text) => {
      const buffer = [...document.querySelectorAll("[data-testid=terminal-view]")].at(-1)?.akraTerminal?.buffer.active;
      return buffer && Array.from({ length: buffer.length }, (_, line) => buffer.getLine(line)?.translateToString() ?? "").join("").includes(text);
    }, words);
    assert.equal(await app.evaluate(() => globalThis.shellInput), "git st\v", "the early text does not run in another folder");
    await page.getByTestId("terminal-close").last().click();
    await page.keyboard.press("Control+Backquote");
    await page.getByTestId("terminal-dock").waitFor({ state: "hidden" });
    await composer.focus();
  }
  await page.keyboard.press("Control+Backquote");
  await page.waitForFunction(() => document.activeElement?.closest(".terminal-body, [data-testid=terminal-view]"));
  await page.keyboard.press("Control+Backquote");
  await focused(composer, "hiding the terminal");
  // 명령 창에서 단축키로 터미널을 열어도 명령 창 앞의 자리로 온다.
  await page.keyboard.press("ControlOrMeta+k");
  await focused(palette, "opening the palette again");
  await page.keyboard.press("Control+Backquote");
  await page.waitForFunction(() => document.activeElement?.closest("[data-testid=terminal-view]"));
  await page.keyboard.press("Control+Backquote");
  await focused(composer, "hiding the terminal that a shortcut opened over the palette");
  // 찾기 전에 있던 곳이 그동안 숨었으면 대화로 간다.
  await page.keyboard.press("Control+Backquote");
  await page.getByTestId("terminal-tab").first().focus();
  await page.keyboard.press("ControlOrMeta+f");
  await focused(page.getByTestId("find-input"), "opening find from a terminal tab");
  await page.keyboard.press("Control+Backquote");
  await page.getByTestId("terminal-dock").waitFor({ state: "hidden" });
  await page.keyboard.press("Escape");
  await focused(page.getByTestId("conversation"), "closing find after its opener was hidden");
  await composer.focus();
  // 마지막 탭을 닫아도 같다.
  await page.keyboard.press("Control+Backquote");
  await page.getByTestId("terminal-close").first().click();
  await page.getByTestId("terminal-dock").waitFor({ state: "hidden" });
  await focused(composer, "closing the terminal");
  // 다른 곳을 눌러 닫으면 누른 곳에 남는다.
  await row("둘").click({ button: "right" });
  await page.getByTestId("thread-menu").waitFor();
  await composer.click();
  await page.getByTestId("thread-menu").waitFor({ state: "detached" });
  await focused(composer, "clicking elsewhere");
  console.log("PASS the panel and the terminal give the focus back, and a click elsewhere keeps its focus");

  // 새 기능 목록은 명령 창에서 연다. 처음 쓰는 사람에게는 알리지 않는다.
  const newFeatures = page.getByTestId("new-features");
  assert.equal(await page.getByTestId("toast-action").count(), 0);
  await page.keyboard.press("ControlOrMeta+k");
  await palette.fill("새 기능");
  await page.keyboard.press("Enter");
  await newFeatures.waitFor();
  const times = (rows) => rows.evaluateAll((all) => all.map((row) => row.dataset.featureAt));
  const listed = await times(newFeatures.locator("[data-feature-at]"));
  const newer = listed.filter((at) => at > listed.at(-1));
  const fresh = newFeatures.locator("section").filter({ hasText: "지난번 빌드 뒤로" }).locator("li");
  assert.equal(await fresh.count(), 0);
  assert.equal(await newFeatures.evaluate((element) => getComputedStyle(element).outlineStyle), "none", "no ring around a whole dialog");
  await page.keyboard.press("Escape");
  await focused(composer, "closing the new features");
  // 단추가 아닌 것의 포커스도 앱의 색이다.
  await page.evaluate(() => { document.body.insertAdjacentHTML("beforeend", '<a id="ring" href="#x">x</a>'); document.getElementById("ring").focus({ focusVisible: true }); });
  assert.deepEqual(await page.locator("#ring").evaluate((element) => { const { outlineStyle, outlineWidth } = getComputedStyle(element); element.remove(); return [outlineStyle, outlineWidth]; }), ["solid", "2px"]);
  await composer.focus();
  // 커밋 하나만 받은 곳(prerelease CI)에서 만든 빌드에는 목록이 없다. 알리는 동작은 newFeatures.test.ts 도 본다.
  if (newer.length === 0) {
    console.log("SKIP the notice of new features: this build has no Git history");
  } else {
    await page.evaluate((at) => localStorage.setItem("akra.newFeaturesSeen", at), listed.at(-1));
    await page.reload();
    const notice = page.locator(".toast").filter({ hasText: `새 기능 ${newer.length}개가 들어왔습니다.` });
    await focused(composer, "starting the app");
    await notice.getByRole("button", { name: "보기" }).click();
    await newFeatures.waitFor();
    assert.deepEqual(await times(fresh), newer);
    await page.keyboard.press("Escape");
    await focused(composer, "closing the new features that a notice opened");
    await page.reload();
    await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor();
    assert.equal(await notice.count(), 0, "the same features are announced once");
    console.log("PASS a build with newer features says so once and lists them first");
  }
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
