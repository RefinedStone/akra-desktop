// 화면 시험 (R3): 브라우저 패널로 로컬 시험 서버를 열고, 프로필마다 쿠키가 따로 있는지 확인한다.
// 실제 codex 와 턴은 쓰지 않는다 (가짜 Gateway). userData 는 임시 폴더를 쓴다 (사용자 앱 데이터에 쓰지 않는다).
import { clickTool } from "./fixtures/toolMenu.mjs";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);

// /set 은 쿠키를 심고, /echo 는 받은 쿠키를 제목에 보여 준다.
let echoes = 0;
const site = createServer((request, response) => {
  const page = (title) => `<!doctype html><title>${title}</title><p>${title}</p>`;
  if (request.url === "/set") {
    response.writeHead(200, { "content-type": "text/html", "set-cookie": "akra=1; Path=/; Max-Age=3600" });
    response.end(page("set"));
  } else if (request.url === "/keep") {
    response.writeHead(200, { "content-type": "text/html" });
    response.end('<!doctype html><title>keep</title><script>setInterval(() => { document.cookie = "akra=again; Max-Age=3600"; }, 20)</script>');
  } else if (request.url === "/zoom") {
    response.writeHead(200, { "content-type": "text/html" });
    response.end('<!doctype html><title>zoom fixture</title><main style="min-height: 300vh">Zoom fixture</main>');
  } else {
    if (request.url === "/echo") echoes += 1;
    response.writeHead(200, { "content-type": "text/html" });
    response.end(page(`cookie:${request.headers.cookie ?? ""}`));
  }
});
await new Promise((resolve) => site.listen(0, "127.0.0.1", resolve));
const origin = `127.0.0.1:${site.address().port}`;

const userData = mkdtempSync(join(tmpdir(), "akra-e2e-browser-"));
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.BASIC_RECORDING]);
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData, AKRA_HOME: userData };
delete env.ELECTRON_RUN_AS_NODE;

const failures = [];
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${!ok && detail ? ` | ${detail}` : ""}`);
  if (!ok) failures.push(name);
};

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await clickTool(page, "browser-toggle");
  await page.getByTestId("browser-panel").waitFor({ timeout: 10_000 });

  const slot = page.getByTestId("browser-slot");
  // The renderer selector changes optimistically; the main process returns
  // BrowserState only after the target partition's view has been installed.
  // Await that observed profile instead of an unrelated web-contents event.
  const waitForAppliedProfile = (profileId) =>
    page.waitForFunction(
      (expected) => document.querySelector('[data-testid="browser-slot"]')?.getAttribute("data-active-profile") === expected,
      profileId,
      { timeout: 10_000 },
    );
  const go = async (path) => {
    await page.getByTestId("browser-address").fill(`${origin}${path}`);
    await page.getByTestId("browser-address").press("Enter");
  };
  const titleIs = async (title) => {
    try {
      await page.waitForFunction((expected) => document.querySelector('[data-testid="browser-slot"]')?.getAttribute("title") === expected, title, { timeout: 15_000 });
      return true;
    } catch {
      return false;
    }
  };

  await go("/set");
  check("the panel opens a page", await titleIs("set"), await slot.getAttribute("title"));
  await go("/echo");
  check("the default profile keeps its cookie", await titleIs("cookie:akra=1"), await slot.getAttribute("title"));

  // 페이지에서 누른 글쇠이다. 브라우저처럼 앞뒤로 가고 다시 읽는다.
  const pressInPage = (keyCode, ...modifiers) => app.evaluate(({ BrowserWindow }, event) => {
    const contents = BrowserWindow.getAllWindows()[0].contentView.children.find((child) => child.webContents).webContents;
    contents.sendInputEvent({ ...event, type: "keyDown" });
    contents.sendInputEvent({ ...event, type: "keyUp" });
  }, { keyCode, modifiers });
  const mac = process.platform === "darwin";
  if (!mac) {
    await pressInPage("Left", "alt");
    check("Alt+Left in the page goes back", await titleIs("set"), await slot.getAttribute("title"));
    await pressInPage("Right", "alt");
    check("Alt+Right in the page goes forward", await titleIs("cookie:akra=1"), await slot.getAttribute("title"));
  }
  const readsBefore = echoes;
  await pressInPage("F5");
  for (let waited = 0; echoes === readsBefore && waited < 5_000; waited += 50) await page.waitForTimeout(50);
  check("F5 in the page reads it again", echoes > readsBefore);

  // 앱 메뉴의 Ctrl+W 는 창을 닫는다. 페이지나 패널이 있으면 그것만 닫는다.
  await pressInPage("W", mac ? "meta" : "control");
  await page.getByTestId("browser-panel").waitFor({ state: "detached", timeout: 5_000 });
  check("Ctrl+W in the page closes the panel and keeps the window", await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows().length) === 1);
  // 메뉴의 단축키는 보이는 창에서만 돈다. 그래서 화면이 글쇠를 가져가서 메뉴로 보내지 않는지를 본다.
  await page.evaluate(() => window.addEventListener("keydown", (event) => { if (event.code === "KeyW") window.tookClose = event.defaultPrevented; }));
  const takesClose = async (...more) => {
    await page.evaluate(() => { window.tookClose = null; });
    await app.evaluate(({ BrowserWindow }, modifiers) => {
      const { webContents } = BrowserWindow.getAllWindows()[0];
      webContents.sendInputEvent({ type: "keyDown", keyCode: "W", modifiers });
      webContents.sendInputEvent({ type: "keyUp", keyCode: "W", modifiers });
    }, [mac ? "meta" : "control", ...more]);
    return (await page.waitForFunction(() => window.tookClose !== null && { took: window.tookClose }, null, { timeout: 5_000 })).evaluate(({ took }) => took);
  };
  check("Ctrl+W without a panel is left to the window", !(await takesClose()));
  check("a held Ctrl+W does not reach the window", await takesClose("isautorepeat"));
  await clickTool(page, "issues-toggle");
  await page.getByTestId("issues-maximize").click();
  await page.locator(".with-maximized-panel").waitFor();
  check("Ctrl+W in the app closes the open panel", await takesClose());
  await page.getByTestId("right-panel").waitFor({ state: "detached", timeout: 5_000 });
  check("closing a maximized panel shows the thread again", await page.locator(".with-maximized-panel").count() === 0);
  await clickTool(page, "browser-toggle");
  await page.getByTestId("browser-panel").waitFor({ timeout: 10_000 });
  await page.getByTestId("settings-open").click();
  await page.locator("dialog.settings-modal[open]").waitFor({ timeout: 5_000 });
  const tookDialog = await takesClose();
  await page.locator("dialog.settings-modal[open]").waitFor({ state: "detached", timeout: 5_000 });
  check("Ctrl+W closes an open dialog before the panel", tookDialog && await page.getByTestId("browser-panel").count() === 1);


  // #3379: Command+wheel is delivered through Blink. Use a native CDP input event, not a DOM dispatch.
  await go("/zoom");
  check("the zoom fixture is loaded", await titleIs("zoom fixture"));
  const pageState = () => app.evaluate(async ({ BrowserWindow }) => {
    const owner = BrowserWindow.getAllWindows()[0];
    const contents = owner.contentView.children.find(child => child.webContents).webContents;
    return {
      factor: contents.getZoomFactor(),
      scroll: await contents.executeJavaScript("window.scrollY"),
      appBridge: await contents.executeJavaScript("typeof window.akra"),
    };
  });
  await app.evaluate(async ({ BrowserWindow }) => {
    const contents = BrowserWindow.getAllWindows()[0].contentView.children.find(child => child.webContents).webContents;
    await contents.executeJavaScript(`window.dispatchEvent(new WheelEvent("wheel", {
      metaKey: true, deltaY: 120, cancelable: true,
    }));`);
  });
  const beforeWheel = await pageState();
  check("the page cannot issue zoom via a synthetic DOM event or an app bridge", beforeWheel.factor === 1 && beforeWheel.appBridge === "undefined");
  await app.evaluate(async ({ BrowserWindow }) => {
    const contents = BrowserWindow.getAllWindows()[0].contentView.children.find(child => child.webContents).webContents;
    contents.debugger.attach("1.3");
    try {
      await contents.debugger.sendCommand("Input.dispatchMouseEvent", {
        type: "mouseWheel", x: 20, y: 20, deltaX: 0, deltaY: 120, modifiers: 4, // Meta
      });
    } finally {
      contents.debugger.detach();
    }
  });
  await page.waitForFunction(async () => (await window.akra.zoom.get())["browser-page"] === 0.9);
  const afterWheel = await pageState();
  check("Command+wheel zooms the browser page once without scrolling it",
    Math.abs(afterWheel.factor - 0.9) < 0.001 && beforeWheel.scroll === 0 && afterWheel.scroll === 0,
    JSON.stringify({ before: beforeWheel, after: afterWheel }));

  // A native menu can take key focus from the BrowserWindow. Reproduce the missing isFocused() signal.
  const chooseMenu = (id, surface) => app.evaluate(({ BrowserWindow, Menu }, request) => {
    const owner = BrowserWindow.getAllWindows()[0];
    const contents = owner.contentView.children.find(child => child.webContents).webContents;
    const wasFocused = contents.isFocused;
    contents.isFocused = () => false;
    try {
      if (request.surface) {
        const inputTarget = request.surface === "page" ? contents : owner.webContents;
        inputTarget.emit("before-mouse-event", {}, { type: "mouseDown" });
      }
      const item = Menu.getApplicationMenu().getMenuItemById(request.id);
      item.click({}, owner, contents);
    } finally {
      contents.isFocused = wasFocused;
    }
  }, { id, surface });
  for (const [menu, expected] of [["zoom-in", 1], ["zoom-out", 0.9], ["zoom-reset", 1]]) {
    await chooseMenu(menu, "page");
    const factors = await page.evaluate(() => window.akra.zoom.get());
    const factor = (await pageState()).factor;
    check(`${menu} still targets the browser page when the native menu has focus`,
      (factors["browser-page"] ?? 1) === expected && Math.abs(factor - expected) < 0.001
      && Object.keys(factors).every(scope => scope === "browser-page"), JSON.stringify({ factors, factor }));
  }
  const pageRuns = (code) => app.evaluate(({ BrowserWindow }, source) =>
    BrowserWindow.getAllWindows()[0].contentView.children.find(child => child.webContents).webContents.executeJavaScript(source), code);
  await pageRuns("window.beforeReload = true");
  await page.evaluate(() => { window.beforeReload = true; });
  await chooseMenu("reload", "page");
  let pageReloaded = false;
  for (let tries = 0; tries < 50 && !pageReloaded; tries += 1) {
    await page.waitForTimeout(100);
    pageReloaded = await pageRuns("document.readyState === 'complete' && !window.beforeReload").catch(() => false);
  }
  check("reload from the menu reloads the focused browser page and keeps the app document",
    pageReloaded && await page.evaluate(() => window.beforeReload === true));
  check("reload from the menu reaches the focused page of a window that is not an app window", await app.evaluate(({ Menu, webContents }) => {
    const original = webContents.getFocusedWebContents;
    let reloads = 0;
    webContents.getFocusedWebContents = () => ({ reload: () => { reloads += 1; } });
    try { Menu.getApplicationMenu().getMenuItemById("reload").click({}, undefined); } finally { webContents.getFocusedWebContents = original; }
    return reloads === 1;
  }));
  // 빈 팝업(`window.open("")` 도 about:blank 로 온다)은 보일 것이 없다. 주소가 있는 새 창만 같은 보기에서 연다.
  const loads = await app.evaluate(async ({ BrowserWindow }, address) => {
    const contents = BrowserWindow.getAllWindows()[0].contentView.children.find(child => child.webContents).webContents;
    const load = contents.loadURL;
    const urls = [];
    contents.loadURL = (url) => { urls.push(url); return load.call(contents, url); };
    try {
      for (const url of ["", "about:blank", address]) await contents.executeJavaScript(`window.open(${JSON.stringify(url)}, "_blank"); null`, true);
    } finally { contents.loadURL = load; }
    return urls;
  }, `http://${origin}/echo`);
  check("a blank popup keeps the page and a popup with an address opens in the same view",
    loads.join("|") === `http://${origin}/echo` && await titleIs("cookie:akra=1"), loads.join("|"));

  await page.getByTestId("composer-input").focus();
  await chooseMenu("zoom-in", "app");
  await page.waitForFunction(async () => Object.entries(await window.akra.zoom.get()).some(([scope, value]) =>
    scope !== "browser-page" && value === 1.1));
  check("a click in the app restores app zoom commands", (await pageState()).factor === 1);
  await chooseMenu("zoom-reset");
  await page.waitForFunction(async () => Object.keys(await window.akra.zoom.get()).length === 0);

  const addQa = async () => {
    await page.getByTestId("browser-menu").click();
    await page.getByTestId("browser-add-profile").click();
    await page.getByTestId("browser-profile-name").fill("QA");
    await page.getByTestId("browser-profile-name").press("Enter");
    await waitForAppliedProfile("qa");
  };
  const useProfile = async (name, id) => {
    await page.getByTestId("browser-menu").click();
    await page.getByTestId("browser-menu-profile").filter({ hasText: name }).click();
    await waitForAppliedProfile(id);
  };
  const shoot = async (name) => {
    if (!process.env.AKRA_QA_SCREENSHOT_DIR) return;
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    writeFileSync(join(process.env.AKRA_QA_SCREENSHOT_DIR, name), Buffer.from(png, "base64"));
  };
  await shoot("browser-page.png");
  await addQa();
  await go("/echo");
  check("a new profile has no cookie from the default profile", await titleIs("cookie:"), await slot.getAttribute("title"));

  await useProfile("기본", "default");
  await go("/echo");
  check("switching back finds the default profile's cookie", await titleIs("cookie:akra=1"), await slot.getAttribute("title"));

  const favorite = page.getByTestId("browser-favorite");
  const pressed = (on) => page.locator(`[data-testid="browser-favorite"][aria-pressed="${on}"]`).waitFor({ timeout: 10_000 });
  await favorite.click();
  await pressed(true);
  await useProfile("QA", "qa");
  await go("/set");
  check("the new profile gets its own login and its name is on the toolbar", await titleIs("set") && (await page.getByTestId("browser-profile").innerText()) === "QA");
  // 페이지에 쓰던 것은 다른 탭에 갔다 와도 남는다. 다른 프로필로 열면 페이지가 닫힌다.
  await app.evaluate(({ webContents }, address) => webContents.getAllWebContents().find((each) => each.getURL() === `http://${address}/set`).executeJavaScript('window.typed = "half"'), origin);
  await clickTool(page, "issues-toggle");
  await slot.waitFor({ state: "detached" });
  await clickTool(page, "browser-toggle");
  await page.waitForFunction(() => document.querySelector('[data-testid="browser-slot"]')?.getAttribute("data-active-profile"));
  const back = await app.evaluate(({ webContents }, address) => webContents.getAllWebContents().find((each) => each.getURL() === `http://${address}/set`)?.executeJavaScript("window.typed") ?? "closed", origin);
  check("another panel leaves the page of the chosen profile open", back === "half" && (await slot.getAttribute("data-active-profile")) === "qa", back);
  await page.getByTestId("browser-menu").click();
  await shoot("browser-menu.png");
  await page.getByTestId("browser-menu-favorite").click();
  await waitForAppliedProfile("default");
  check("a favorite switches to its profile and opens its address", await titleIs("cookie:akra=1"), await slot.getAttribute("title"));

  // 메뉴보다 낮은 창에서도 메뉴의 끝까지 스크롤해서 누를 수 있다. 가장 작은 창(600)에는 지금 메뉴가 다 들어가므로 더 줄인다.
  const fullSize = await app.evaluate(({ BrowserWindow }) => { const own = BrowserWindow.getAllWindows()[0], size = own.getSize(); own.setMinimumSize(800, 400); own.setSize(800, 400); return size; });
  await page.evaluate(() => { for (let step = 0; step < 5; step += 1) window.akra.zoom.step("panel:browser", "in"); });
  await page.waitForFunction(() => innerWidth <= 800 && document.querySelector(".panel-body").currentCSSZoom === 2);
  // 줄이 모자라면 주소 칸이 다음 줄로 간다.
  const readableBar = await page.waitForFunction(() => {
    const bar = document.querySelector(".browser-toolbar"), edge = bar.getBoundingClientRect().right;
    const boxes = [...bar.querySelectorAll("button, input")].map((child) => child.getBoundingClientRect()).filter((box) => box.width > 0);
    const covered = boxes.some((a, at) => a.right > edge + 1 || boxes.slice(at + 1).some((b) => a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1));
    return bar.querySelector("input").clientWidth >= 80 && !covered;
  }, undefined, { timeout: 10_000 }).then(() => true, () => false);
  check("the address is readable and nothing covers another in a narrow bar", readableBar);
  await shoot("browser-narrow.png");
  await page.getByTestId("browser-menu").click();
  await page.waitForFunction(() => document.querySelector('[data-testid="browser-menu-list"]').currentCSSZoom === 2);
  const tall = await page.getByTestId("browser-menu-list").evaluate((menu) => {
    menu.scrollTop = menu.scrollHeight;
    const box = menu.getBoundingClientRect(), last = [...menu.querySelectorAll("button")].at(-1).getBoundingClientRect();
    return { top: box.top, below: innerHeight - box.bottom, last: box.bottom - last.bottom, scrolls: menu.scrollHeight > menu.clientHeight };
  });
  check("a menu taller than the window scrolls to its last item", tall.top >= 0 && tall.below >= 0 && tall.last >= 0 && tall.scrolls, JSON.stringify(tall));
  await page.keyboard.press("Escape");
  await page.evaluate(() => window.akra.zoom.step("panel:browser", "reset"));
  await app.evaluate(({ BrowserWindow }, [width, height]) => BrowserWindow.getAllWindows()[0].setSize(width, height), fullSize);
  await page.waitForFunction(() => innerWidth > 800 && document.querySelector(".panel-body").currentCSSZoom === 1);

  // 지운 프로필의 로그인은 같은 이름으로 다시 만들어도 돌아오지 않는다.
  await page.getByTestId("browser-menu").click();
  await page.getByTestId("browser-profile-remove").nth(1).click();
  await page.getByTestId("browser-profile-remove-confirm").click();
  await page.waitForFunction(() => document.querySelectorAll('[data-testid="browser-menu-profile"]').length === 1, null, { timeout: 10_000 });
  check("the last profile cannot be removed", (await page.getByTestId("browser-profile-remove").count()) === 0);
  await page.keyboard.press("Escape");
  await addQa();
  await page.getByTestId("browser-start-favorite").waitFor({ timeout: 10_000 });
  await shoot("browser-start.png");
  await go("/echo");
  check("a removed profile leaves no login behind", await titleIs("cookie:"), await slot.getAttribute("title"));
  check("a page has one line of controls above it", (await page.getByTestId("browser-start").count()) === 0 && (await page.getByTestId("browser-agent-status").count()) === 0);
  // 지우는 창이 그 프로필을 보고 있으면 메뉴가 열린 동안 보기가 없다. 그 창도 다시 지운 결과를 받는다.
  const removeSecond = async () => {
    await page.getByTestId("browser-profile-remove").nth(1).click();
    await page.getByTestId("browser-profile-remove-confirm").press("Enter");
  };
  await app.evaluate(({ session }) => {
    const target = session.fromPartition("persist:akra-browser-qa");
    target.clearData = async () => { delete target.clearData; throw new Error("쓰는 중입니다."); };
  });
  await page.getByTestId("browser-menu").click();
  await removeSecond();
  await page.getByTestId("browser-message").filter({ hasText: "지우지 못했습니다" }).waitFor({ timeout: 10_000 });
  await removeSecond();
  await page.waitForFunction(() => document.querySelectorAll('[data-testid="browser-menu-profile"]').length === 1, null, { timeout: 10_000 });
  await page.evaluate(() => window.addEventListener("keydown", (event) => { if (event.key === "Escape") window.leakedEscape = true; }, { once: true }));
  await page.keyboard.press("Escape");
  await waitForAppliedProfile("default");
  check("the window that shows a profile leaves it when its removal succeeds on the second try", (await page.getByTestId("browser-profile").count()) === 0);
  check("Escape after a removal closes only the menu and returns the focus to its button",
    await page.evaluate(() => document.activeElement?.getAttribute("data-testid") === "browser-menu" && window.leakedEscape === undefined));
  await addQa();
  await useProfile("기본", "default");
  await page.getByTestId("browser-start-favorite").click();
  await pressed(true);
  await favorite.click();
  await pressed(false);
  check("a favorite can be removed", JSON.parse(readFileSync(join(userData, "browser-settings.json"), "utf8")).presets.length === 0);

  await page.getByTestId("browser-address").fill("file:///etc/passwd");
  await page.getByTestId("browser-address").press("Enter");
  await page.getByTestId("browser-message").waitFor({ timeout: 5_000 });
  check("non-http addresses are refused", true);

  // 개발 서버가 꺼져 있으면 까닭과 "다시 시도"가 있다. 서버를 켜고 누르면 페이지가 열리고 글은 없어진다.
  const failure = page.getByTestId("browser-failure");
  let answers = 0;
  const devServer = createServer(({ url }, response) => response.end(url === "/" ? `<title>dev server ${answers += 1}</title>` : ""));
  const shown = (title) => page.locator(`[data-testid="browser-slot"][title="${title}"]`).waitFor({ timeout: 10_000 });
  const listen = (port) => new Promise((resolve) => devServer.listen(port, "127.0.0.1", resolve));
  const closeServer = () => new Promise((resolve) => { devServer.close(resolve); devServer.closeAllConnections(); });
  await listen(0);
  const devPort = devServer.address().port;
  await closeServer();
  await page.getByTestId("browser-address").fill(`localhost:${devPort}`);
  await page.getByTestId("browser-address").press("Enter");
  await failure.filter({ hasText: `localhost:${devPort} 에 연결할 수 없습니다.` }).waitFor({ timeout: 10_000 });
  check("the refused address is no longer named", (await page.getByTestId("browser-message").count()) === 0);
  await clickTool(page, "browser-toggle");
  await failure.waitFor({ state: "detached" });
  await clickTool(page, "browser-toggle");
  await failure.waitFor({ timeout: 10_000 });
  check("a reopened panel still says why the page is empty", true);
  await listen(devPort);
  await page.getByTestId("browser-retry").click();
  await shown("dev server 1");
  check("a page that opens takes the failure away", (await failure.count()) === 0);
  await app.evaluate(({ webContents }, port) => webContents.getAllWebContents().find((each) => each.getURL().includes(`:${port}/`)).forcefullyCrashRenderer(), devPort);
  await failure.filter({ hasText: "페이지가 멈췄습니다." }).waitFor({ timeout: 10_000 });
  await page.getByTestId("browser-retry").click();
  // 두 번째 답의 제목이다. 실제로 다시 읽었다.
  await shown("dev server 2");
  check("a crashed page opens again", (await failure.count()) === 0);
  await closeServer();

  // 페이지는 main 의 보기라서 renderer 의 대화 상자 위에 그려진다. 팔레트가 열린 동안 보기를 숨기고, 닫으면 같은 페이지를 다시 보인다.
  const nativeView = () => app.evaluate(({ BrowserWindow }) => {
    const view = BrowserWindow.getAllWindows()[0].contentView.children.find((child) => child.webContents);
    return view ? { visible: view.getVisible(), url: view.webContents.getURL() } : null;
  });
  const viewBecomes = async (visible) => {
    const deadline = Date.now() + 10_000;
    while (Date.now() < deadline) {
      if ((await nativeView())?.visible === visible) return true;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    return false;
  };
  const before = await nativeView();
  await page.getByTestId("tools-more").click();
  await page.getByTestId("extensions-manage").waitFor({ state: "visible" });
  check("the tools popover hides the native browser view", await viewBecomes(false));
  await page.keyboard.press("Escape");
  await page.getByTestId("extensions-manage").waitFor({ state: "hidden" });
  check("dismissing tools restores the same browser page",
    await viewBecomes(true) && (await nativeView())?.url === before?.url);

  await page.getByRole("button", { name: "검색과 명령" }).click();
  await page.getByTestId("palette").waitFor({ timeout: 10_000 });
  check("an open palette hides the browser view", await viewBecomes(false), JSON.stringify(await nativeView()));
  await page.keyboard.press("Escape");
  await page.getByTestId("palette").waitFor({ state: "detached", timeout: 10_000 });
  check("closing the palette shows the browser view again", await viewBecomes(true), JSON.stringify(await nativeView()));
  check("the browser view keeps its page across the palette", (await nativeView())?.url === before?.url, JSON.stringify({ before, after: await nativeView() }));

  // 다른 창에서 지운 프로필의 페이지가 살아 있으면 지운 쿠키를 다시 쓴다.
  const secondWindow = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu().getMenuItemById("new-window").click());
  const other = await secondWindow;
  await other.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await clickTool(other, "browser-toggle");
  const otherProfile = (id) => other.waitForFunction((expected) => document.querySelector('[data-testid="browser-slot"]')?.getAttribute("data-active-profile") === expected, id, { timeout: 10_000 });
  await otherProfile("default");
  await other.getByTestId("browser-menu").click();
  await other.getByTestId("browser-menu-profile").filter({ hasText: "QA" }).click();
  await otherProfile("qa");
  await other.getByTestId("browser-address").fill(`${origin}/keep`);
  await other.getByTestId("browser-address").press("Enter");
  await other.waitForFunction(() => document.querySelector('[data-testid="browser-slot"]')?.getAttribute("title") === "keep", null, { timeout: 15_000 });
  // 정리가 실패하면 프로필은 목록에 남고 다시 지울 수 있다.
  await app.evaluate(({ session }) => { session.fromPartition("persist:akra-browser-qa").clearData = async () => { throw new Error("쓰는 중입니다."); }; });
  await page.getByTestId("browser-menu").click();
  await page.getByTestId("browser-profile-remove").nth(1).click();
  await page.getByTestId("browser-profile-remove-confirm").click();
  await page.getByTestId("browser-message").filter({ hasText: "지우지 못했습니다" }).waitFor({ timeout: 10_000 });
  check("a profile that could not be cleared stays in the list", (await page.getByTestId("browser-menu-profile").count()) === 2);
  // 이번에는 지우는 동안 다른 창이 즐겨찾기를 저장한다.
  await app.evaluate(({ session }) => {
    const target = session.fromPartition("persist:akra-browser-qa");
    delete target.clearData;
    const clear = target.clearData.bind(target);
    target.clearData = async () => {
      await globalThis.saveDuringClear;
      await clear();
      delete target.clearData;
    };
    globalThis.saveDuringClear = new Promise((done) => { globalThis.savedDuringClear = done; });
  });
  await other.getByTestId("browser-start").waitFor({ timeout: 10_000 });
  await other.getByTestId("browser-address").fill(`${origin}/keep`);
  await other.getByTestId("browser-address").press("Enter");
  await other.waitForFunction(() => document.querySelector('[data-testid="browser-slot"]')?.getAttribute("title") === "keep", null, { timeout: 15_000 });
  await page.getByTestId("browser-profile-remove").nth(1).click();
  await page.getByTestId("browser-profile-remove-confirm").click();
  await page.evaluate(async (url) => {
    const saved = await window.akra.browser.loadSettings();
    await window.akra.browser.saveSettings({ ...saved, presets: [{ name: "During", url, profileId: "default" }] });
  }, `http://${origin}/echo`);
  await app.evaluate(() => globalThis.savedDuringClear());
  await otherProfile("default");
  check("a favorite that was saved during the removal stays", (await page.evaluate(() => window.akra.browser.loadSettings())).presets.map(({ name }) => name).join() === "During");
  await page.keyboard.press("Escape");
  await other.close();
  await addQa();
  await go("/echo");
  check("a page of another window does not bring back the login of a removed profile", await titleIs("cookie:"), await slot.getAttribute("title"));

  await useProfile("기본", "default");
  await app.evaluate(({ ipcMain }) => {
    globalThis.saveBrowserSettings = ipcMain._invokeHandlers.get("akra:browser-save-settings");
    ipcMain.removeHandler("akra:browser-save-settings");
    ipcMain.handle("akra:browser-save-settings", () => { throw new Error("디스크가 찼습니다."); });
  });
  await page.getByTestId("browser-menu").click();
  await page.getByTestId("browser-add-profile").click();
  await page.getByTestId("browser-profile-name").fill("Lost");
  await page.getByTestId("browser-profile-name").press("Enter");
  await page.getByTestId("browser-message").filter({ hasText: "저장하지 못했습니다" }).waitFor({ timeout: 10_000 });
  await page.waitForTimeout(200);
  check("a profile that was not saved is not used", (await slot.getAttribute("data-active-profile")) === "default");
  await app.evaluate(({ ipcMain }) => {
    ipcMain.removeHandler("akra:browser-save-settings");
    ipcMain.handle("akra:browser-save-settings", globalThis.saveBrowserSettings);
  });

  const saved = JSON.parse(readFileSync(join(userData, "browser-settings.json"), "utf8"));
  check("profiles are saved in the userData folder", saved.profiles.some((profile) => profile.id === "qa"));

  // A renderer reload keeps the BrowserWindow / WebContents id alive. Old
  // native WebContentsView instances nevertheless must be destroyed.
  const oldViewIds = await app.evaluate(({ BrowserWindow }) => {
    const window = BrowserWindow.getAllWindows()[0];
    return window.contentView.children
      .filter((view) => view.webContents)
      .map((view) => view.webContents.id);
  });
  check("reload test begins with a native browser view", oldViewIds.length > 0);
  await page.reload();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  const remainingOldViews = await app.evaluate(({ BrowserWindow }, ids) => {
    const window = BrowserWindow.getAllWindows()[0];
    return window.contentView.children.some((view) => view.webContents && ids.includes(view.webContents.id));
  }, oldViewIds);
  check("renderer reload releases the previous native browser view", !remainingOldViews);
} catch (error) {
  check(`flow finished without error (${String(error).split("\n")[0]})`, false);
} finally {
  const exited = new Promise((resolve) => app.process().once("exit", resolve));
  for (const window of app.windows()) await window.close();
  await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 10_000))]);
  await gateway.close();
  site.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(failures.length === 0 ? 0 : 1);
