// 화면 시험 (plan 26 U2): 설정 화면을 열고, 글자 크기·알림·잠자기 방지를 바꾸고, 저장과 적용을 확인한다.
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

const userData = mkdtempSync(join(tmpdir(), "akra-e2e-settings-"));
const endpoint = fake.uniqueTestEndpoint();
const hosts = [];
const gateway = await fake.startFakeGateway(endpoint, [fake.BASIC_RECORDING], { hosts });
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

const failures = [];
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${!ok && detail ? ` | ${detail}` : ""}`);
  if (!ok) failures.push(name);
};
const saved = () => {
  try {
    return JSON.parse(readFileSync(join(userData, "app-settings.json"), "utf8"));
  } catch {
    return null;
  }
};
const savedWhen = async (page, done) => {
  for (let attempt = 0; attempt < 30; attempt += 1) {
    const settings = saved();
    if (settings && done(settings)) return true;
    await page.waitForTimeout(100);
  }
  return false;
};
const launch = () => electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
const quit = async (app) => {
  // 프로세스는 앱이 끝나기 전에 한 번만 받는다. 앱이 끝난 뒤의 `app.process()` 는 오류이다: playwright 가 그 객체를 지운다.
  const child = app.process();
  const exited = new Promise((resolve) => child.once("exit", resolve));
  for (const window of app.windows()) await window.close();
  await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 10_000))]);
  // macOS 에서는 창을 모두 닫아도 앱이 남는다.
  if (child.exitCode === null) child.kill();
};
const token = (page, name) => page.evaluate((property) => document.documentElement.style.getPropertyValue(property), name);

let app = await launch();
try {
  let page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });

  const trigger = page.getByTestId("settings-open");
  await trigger.focus();
  await trigger.press("Enter");
  const filter = page.getByTestId("settings-search");
  await filter.fill("ChatGPT");
  const delegated = page.getByTestId("settings-row-delegated-chat");
  const separated = await delegated.evaluate(row => {
    const panel = row.closest(".settings-body");
    panel.style.width = "320px";
    panel.style.fontSize = "20px";
    const text = row.firstElementChild.getBoundingClientRect();
    const control = row.lastElementChild.getBoundingClientRect();
    const fits = row.scrollWidth <= row.clientWidth + 1 && text.width > 100 &&
      (text.bottom <= control.top || text.right <= control.left);
    panel.style.removeProperty("width");
    panel.style.removeProperty("font-size");
    return fits;
  });
  check("long ChatGPT settings stack without overlap", separated);
  await filter.fill("akra-no-such-setting");
  const focused = locator => locator.evaluate(node => document.activeElement === node);
  const close = page.getByTestId("settings").getByTitle("닫기");
  await filter.press("Tab");
  check("tab wraps inside settings", await focused(close));
  await close.press("Shift+Tab");
  check("reverse tab wraps inside settings", await focused(filter));
  await page.keyboard.press("Escape");
  await filter.waitFor({ state: "detached" });
  check("escape restores the settings opener", await focused(trigger));

  // 앱 메뉴의 "설정…" 이 설정 화면을 연다.
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu()?.getMenuItemById("open-settings")?.click());
  await page.getByTestId("settings").waitFor({ timeout: 5_000 });
  check("the app menu opens the settings", true);
  // 이 시험의 Gateway 는 앱이 시작한 것이 아니다. 끄면 다시 띄울 수 없으므로 끄지 않고 그렇게 말한다.
  await page.getByTestId("settings-search").fill("Akra Gateway");
  const gatewayRow = page.getByTestId("settings-row-gateway");
  await gatewayRow.getByRole("button", { name: "다시 시작", exact: true }).click();
  await gatewayRow.getByRole("status").filter({ hasText: "이 앱이 시작한 Gateway 가 아니라서 다시 시작하지 못합니다." }).waitFor();
  check("a Gateway of someone else is not restarted, and its long answer fits the row",
    await gatewayRow.evaluate((row) => row.scrollWidth <= row.clientWidth + 1 && row.firstElementChild.getBoundingClientRect().width > 200));
  if (process.env.SHOT_GATEWAY) {
    await page.waitForTimeout(6_000);
    writeFileSync(process.env.SHOT_GATEWAY, Buffer.from(await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64")), "base64"));
  }
  await page.getByTestId("settings-search").fill("다음 입력 예측");
  const prediction = page.getByTestId("settings-row-next-prompt");
  await prediction.waitFor();
  check("prediction support is visible without a toggle promising an unsafe route",
    (await prediction.getByText("미지원 / 설정 안 됨", { exact: true }).count()) === 1 && (await prediction.getByRole("button").allInnerTexts()).join() === "자세히");
  await page.getByTestId("settings-search").fill("AI 대화 제목");
  const autoTitle = page.getByTestId("settings-row-auto-title");
  await autoTitle.waitFor();
  check("title generation support is visible without a toggle promising an unsafe route",
    (await autoTitle.getByText("미지원 / 설정 안 됨", { exact: true }).count()) === 1 && (await autoTitle.getByRole("button").allInnerTexts()).join() === "자세히");
  await page.getByTestId("settings-search").fill("");

  // 설정은 앱 창을 모두 쓴다. 목차로 가고, 스크롤하면 목차가 따라온다 (plan 52).
  const size = await page.getByTestId("settings").evaluate((node) => {
    const { x, y, width, height } = node.getBoundingClientRect();
    return [x, y, width - innerWidth, height - innerHeight, document.querySelector(".settings-body").scrollWidth - document.querySelector(".settings-body").clientWidth];
  });
  check("the settings fill the window without side scrolling", size.join() === "0,0,0,0,0", size.join());
  const currentGroup = () => page.locator(".settings-nav [aria-current]").innerText();
  const inBody = (id) => page.getByTestId(id).evaluate((node) => {
    const box = node.closest(".settings-body").getBoundingClientRect(), own = node.getBoundingClientRect();
    return own.top >= box.top && own.bottom <= box.bottom;
  });
  for (const [group, name, row] of [["connect", "연결", "delegated-chat"], ["extensions", "확장", "akra.tech-blog"], ["screen", "화면", "theme"]]) {
    await page.getByTestId(`settings-nav-${group}`).click();
    await page.waitForTimeout(100);
    check(`the contents go to ${group}`, (await currentGroup()) === name && (await inBody(`settings-row-${row}`)));
  }
  // Linux 의 숨긴 창은 요청이 없으면 프레임을 그리지 않고, 프레임이 없으면 스크롤 이벤트도 오지 않는다.
  const drawn = () => page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  // 스크롤이 바꾼 상태는 뒤의 작업에서 그려진다. 느린 러너에서는 두 프레임보다 늦다.
  const reaches = async (name) => {
    for (let turn = 0; turn < 50 && (await currentGroup()) !== name; turn += 1) await drawn();
    return (await currentGroup()) === name;
  };
  await drawn();
  await page.locator(".settings-body").evaluate((node) => { node.scrollTop = node.scrollHeight; });
  check("the contents follow the scroll", await reaches("확장"));
  // 느린 화면에서는 목차의 이동과 다음 스크롤이 한 프레임에 합쳐져 이벤트가 하나만 온다.
  await page.getByTestId("settings-nav-screen").evaluate((node) => {
    node.click();
    const box = document.querySelector(".settings-body");
    box.scrollTop = box.scrollHeight;
  });
  check("the contents follow a scroll in the same frame as a jump", await reaches("확장"));
  const longText = page.getByText("서버 이름은 직접 검토·저장할 때만 바뀝니다", { exact: false });
  check("the full explanation is folded at first", (await longText.count()) === 0);
  await autoTitle.getByRole("button", { name: "자세히" }).click();
  check("자세히 opens the full explanation", await longText.isVisible());
  if (process.platform === "darwin") {
    check("the title leaves room for the macOS window buttons", (await page.locator(".settings header strong").evaluate((node) => node.getBoundingClientRect().left)) >= 84);
  }

  const detail = page.getByTestId("settings-conversation-detail");
  check("conversation detail defaults to normal", (await detail.locator(".selected").getAttribute("data-value")) === "normal");
  await detail.getByRole("button",{name:"자세히",exact:true}).click();
  check("main saves detailed conversation view", await savedWhen(page, settings => settings.conversationDetail === "detailed"));

  check("Enter sends at first", (await page.getByTestId("settings-send-key").locator(".selected").getAttribute("data-value")) === "enter");
  await page.getByTestId("settings-send-key").getByRole("button").last().click();
  check("main saves the send key", await savedWhen(page, settings => settings.sendKey === "mod-enter"));

  // 글자 크기: 대화 글자를 두 단계 키운다.
  const reading = page.getByTestId("settings-font-reading");
  await reading.getByRole("button", { name: "대화 글자 크기 늘리기" }).click();
  await reading.getByRole("button", { name: "대화 글자 크기 늘리기" }).click();
  check("the reading size steps up", (await page.getByTestId("settings-font-reading-value").textContent()) === "17px");
  check("the reading size reaches the CSS token", (await token(page, "--text-reading")) === "17px");
  await page.getByTestId("settings-font-ui").getByRole("button", { name: "UI 글자 크기 줄이기" }).click();
  check("the UI size moves the UI tokens together", (await token(page, "--text-m")) === "12px" && (await token(page, "--text-s")) === "11px");

  // 확대: 사이드바는 설정 창에서만 바꾼다. 사이드바만 커지고 본문은 그대로이다 (#2628).
  const sidebarWidth = () => page.getByTestId("folders").evaluate((element) => element.getBoundingClientRect().width);
  const widthBefore = await sidebarWidth();
  await page.getByTestId("settings-zoom-scope").selectOption("sidebar");
  await page.getByTestId("settings-zoom").getByRole("button", { name: "사이드바 확대 늘리기" }).click();
  check("the settings zoom names its scope", (await page.getByTestId("settings-zoom-value").textContent()) === "110%");
  await page.waitForFunction((width) => document.querySelector('[data-testid="folders"]').getBoundingClientRect().width > width, widthBefore, { timeout: 5_000 }).catch(() => undefined);
  const zooms = await page.evaluate(() => window.akra.zoom.get());
  check("the settings zoom changes only the chosen scope", (await sidebarWidth()) > widthBefore && zooms.sidebar === 1.1 && zooms.thread === undefined, JSON.stringify(zooms));
  await page.getByTestId("settings-zoom-value").click();
  check("clicking the zoom value resets the scope", (await page.getByTestId("settings-zoom-value").textContent()) === "100%");

  // 알림과 잠자기 방지.
  await page.getByTestId("settings-notify-mode").locator('[data-value="always"]').click();
  // 글을 눌러도 켜고 끈다. "자세히" 는 켜고 끄지 않는다.
  await page.getByTestId("settings-row-notify-sound").getByText("알림 소리", { exact: true }).click();
  check("the words of a switch turn it off", !(await page.getByTestId("settings-notify-sound").isChecked()));
  const agentUi = await page.getByTestId("settings-agent-ui").isChecked();
  await page.getByTestId("settings-row-agent-ui").locator(".settings-more").click();
  check("the details of a switch do not turn it", (await page.getByTestId("settings-agent-ui").isChecked()) === agentUi
    && (await page.getByTestId("settings-row-agent-ui").locator(".settings-detail").count()) === 1);
  await page.getByTestId("settings-keep-awake").locator('[data-value="working"]').click();
  check(
    "main saves the settings in the userData folder",
    await savedWhen(page, (settings) => settings.fonts.reading === 17 && settings.fonts.ui === 12 && settings.notifications.mode === "always" && settings.notifications.sound === false && settings.keepAwake === "working"),
    JSON.stringify(saved()),
  );

  // 두 창이 서로의 사본을 기다리지 않고 별도 중첩 필드를 바꿔도 모두 남는다.
  const secondWindow = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu()?.getMenuItemById("new-window")?.click());
  const second = await secondWindow;
  await second.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await Promise.all([
    page.evaluate(() => window.akra.settings.set({ fonts: { code: 18 }, notifications: { mode: "off" } })),
    second.evaluate(() => window.akra.settings.set({ fonts: { terminal: 16 }, notifications: { sound: true } })),
  ]);
  check("independent nested settings from two windows survive in the saved authority",
    await savedWhen(page, (settings) => settings.fonts.reading === 17 && settings.fonts.code === 18 && settings.fonts.terminal === 16 && settings.notifications.mode === "off" && settings.notifications.sound === true));
  await second.close();

  // 설명은 오류처럼 보이지 않는다. 빨간 줄과 굵은 글자는 role="alert" 에만 있다.
  const hintStyles = await page.locator('.settings-modal .muted:not([role="alert"])').evaluateAll((hints) => hints.map((hint) => {
    const { borderInlineStartWidth, fontWeight } = getComputedStyle(hint);
    return `${borderInlineStartWidth} ${fontWeight}`;
  }));
  check("setting hints do not look like errors", hintStyles.length > 0 && hintStyles.every((style) => style === "0px 400"), JSON.stringify(hintStyles));

  // 가장 작은 창, 어두운 화면, 가장 큰 UI 글자와 위 막대에서도 모든 묶음과 닫기를 쓸 수 있다 (plan 52).
  const window = await app.browserWindow(page);
  const [fullWidth, fullHeight] = await window.evaluate((own) => own.getSize());
  await window.evaluate((own) => own.setSize(800, 600));
  // 고르지 않았으면 운영체제를 따른다. 켜진 동안 바뀌어도 따라가고, 고른 뒤에는 따라가지 않는다.
  const theme = page.getByTestId("settings-theme"), chosen = () => theme.locator('[aria-checked="true"], [aria-pressed="true"]').getAttribute("data-value");
  const shows = (value) => page.waitForFunction((expected) => document.documentElement.dataset.theme === expected, value, { timeout: 5_000 }).then(() => true, () => false);
  /** 창의 바탕, 제목 막대와 운영체제의 메뉴도 고른 밝기이다. */
  const native = async (source, background) => {
    let now;
    for (let tries = 0; tries < 100; tries += 1) {
      now = await app.evaluate(({ BrowserWindow, nativeTheme }) => [nativeTheme.themeSource, BrowserWindow.getAllWindows()[0].getBackgroundColor()].join(" "));
      if (now === `${source} ${background}`) return true;
      await page.waitForTimeout(50);
    }
    console.log("native theme:", now);
    return false;
  };
  check("without a choice the theme is the one of the system", (await chosen()) === "system");
  await page.emulateMedia({ colorScheme: "dark" });
  check("the app turns dark together with the system", await shows("dark") && await native("system", "#111214"));
  await theme.locator('[data-value="light"]').click();
  check("a choice wins over the system", await shows("light") && await native("light", "#FFFFFF"));
  await page.emulateMedia({ colorScheme: "light" });
  await page.emulateMedia({ colorScheme: "dark" });
  check("a choice stays when the system changes", (await page.evaluate(() => new Promise(requestAnimationFrame).then(() => document.documentElement.dataset.theme))) === "light");
  await theme.locator('[data-value="system"]').click();
  check("the person can go back to the system", await shows("dark") && (await page.evaluate(() => localStorage.getItem("akra.theme"))) === null);
  await page.emulateMedia({ colorScheme: null });
  // 흉내 없이도 되돌아온다. 고른 밝기가 운영체제의 값을 덮고 있다가 늦게 풀린다.
  await theme.locator('[data-value="light"]').click();
  check("the window is light before the choice goes away", await native("light", "#FFFFFF"));
  await theme.locator('[data-value="system"]').click();
  const system = await app.evaluate(async ({ nativeTheme }) => {
    for (let tries = 0; tries < 200 && nativeTheme.themeSource !== "system"; tries += 1) await new Promise((done) => setTimeout(done, 20));
    return nativeTheme.shouldUseDarkColors ? "dark" : "light";
  });
  check("back at the system the page and the window have its real theme", await shows(system) && await native("system", system === "dark" ? "#111214" : "#FFFFFF"));
  await page.getByTestId("settings-theme").locator('[data-value="dark"]').click();
  await page.evaluate(async () => {
    await window.akra.settings.set({ fonts: { ui: 24 } });
    for (let step = 0; step < 10; step += 1) window.akra.zoom.step("topbar", "in");
  });
  await page.waitForFunction(() => innerWidth <= 800 && document.documentElement.style.getPropertyValue("--text-m") === "24px");
  await page.waitForFunction(async () => (await window.akra.zoom.get()).topbar === 2);
  await page.waitForTimeout(200);
  const tight = await page.getByTestId("settings").evaluate((node) => {
    const inside = (own) => { const box = own.getBoundingClientRect(); return box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight; };
    return {
      wide: [node, ...node.querySelectorAll(".settings-body, .settings-nav, .settings-row")].filter((own) => own.scrollWidth > own.clientWidth + 1).map((own) => own.dataset.testid ?? own.className),
      hidden: [...node.querySelectorAll("header button, .settings-nav > button")].filter((own) => !inside(own)).map((own) => own.textContent || own.title),
      header: node.querySelector("header").getBoundingClientRect().height,
    };
  });
  check("the smallest window with the largest text hides nothing", tight.wide.length === 0 && tight.hidden.length === 0, JSON.stringify(tight));
  // main 은 창 단추를 배율을 곱한 막대의 가운데에 둔다: 200% 이면 아래 끝이 52px 이다.
  if (process.platform === "darwin") check("the header covers the lowered macOS window buttons", tight.header >= 88, String(tight.header));
  await page.getByTestId("settings-nav-extensions").click();
  await page.waitForTimeout(100);
  check("the contents still work in the smallest window", (await currentGroup()) === "확장" && (await page.getByTestId("settings-row-akra.tech-blog").isVisible()));
  await page.evaluate(async () => { window.akra.zoom.step("topbar", "reset"); await window.akra.settings.set({ fonts: { ui: 12 } }); });
  await page.getByTestId("settings-theme").locator('[data-value="light"]').click();
  await window.evaluate((own, [width, height]) => own.setSize(width, height), [fullWidth, fullHeight]);

  // 설정 찾기.
  await page.getByTestId("settings-search").fill("터미널 글자");
  check("search keeps only the matching setting", (await page.locator('[data-testid^="settings-row-"]').count()) === 1 && (await page.getByTestId("settings-row-font-terminal").count()) === 1);
  await page.getByTestId("settings-search").fill("터미널 글ㅈ");
  check("search keeps the setting while a Korean word is typed", (await page.getByTestId("settings-row-font-terminal").count()) === 1);
  await page.getByTestId("settings-search").fill("폰트");
  check("search finds a setting by another word for it", (await page.locator('[data-testid^="settings-row-"]').count()) === 4);
  await page.getByTestId("settings-search").fill("akra-no-such-setting");
  check("search reports no match", (await page.locator('[data-testid^="settings-row-"]').count()) === 0);
  await page.keyboard.press("Escape");
  check("escape closes the settings", (await page.getByTestId("settings").count()) === 0);

  // ChatGPT 가 없는 Gateway 에서 목표를 시작하면, 켜는 방법과 다시 시작하는 단추만 한 화면에 있다.
  await page.keyboard.press((process.platform === "darwin" ? "Meta" : "Control") + "+n");
  await page.getByTestId("home").getByRole("button", { name: "목표 시작" }).click();
  await page.locator(".chat-setup").filter({ hasText: "Gateway에 ChatGPT가 없습니다." }).waitFor();
  check("the setup without ChatGPT keeps only the restart of the Gateway",
    (await page.locator('[data-testid^="settings-row-"]').evaluateAll((rows) => rows.map((row) => row.dataset.testid).join())) === "settings-row-gateway");
  await page.getByTestId("settings-gateway-restart").click();
  await page.getByTestId("settings-row-gateway").getByText("다시 시작하지 못합니다.").waitFor();
  check("a refused restart stays in the setup", (await page.locator(".chat-setup").count()) === 1);
  // 다시 시작한 Gateway 에 ChatGPT 가 있으면 같은 화면이 쓰기 허용으로 바뀐다. 허용은 사용자가 누른다.
  hosts.push("chatgpt-poc");
  gateway.disconnectClients();
  const permission = page.getByTestId("settings-remote-write-chatgpt-poc");
  await permission.waitFor({ timeout: 30_000 });
  check("the setup goes on to the permission without giving it", !(await permission.isChecked()));
  await page.waitForFunction(() => document.activeElement?.dataset.testid === "settings-remote-write-chatgpt-poc", null, { timeout: 5_000 });
  await page.keyboard.press("Space");
  await page.locator(".chat-setup").filter({ hasNotText: "아래에서 쓰기를 허용하면" }).waitFor();
  check("the keyboard gives the permission in the same place", await permission.isChecked());
  await permission.uncheck();
  // 찾으면 보통 설정이다. 글을 지워도 돌아가지 않는다.
  await page.getByTestId("settings-search").fill("테마");
  await page.getByTestId("settings-search").fill("");
  check("a search leaves the setup", (await page.locator(".chat-setup").count()) === 0 && (await page.getByTestId("settings-row-theme").count()) === 1);
  await page.keyboard.press("Escape");

  // 다시 실행하면 저장한 값으로 시작한다.
  await quit(app);
  app = await launch();
  page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.waitForFunction(() => document.documentElement.style.getPropertyValue("--text-reading") === "17px", null, { timeout: 5_000 });
  await page.getByTestId("settings-open").click();
  check("a restart keeps the settings", (await page.getByTestId("settings-keep-awake").locator(".selected").getAttribute("data-value")) === "working");
  check("a restart keeps detailed conversation view", (await page.getByTestId("settings-conversation-detail").locator(".selected").getAttribute("data-value")) === "detailed");
  // 값을 누르면 기본값으로 돌아간다.
  await page.getByTestId("settings-font-reading-value").click();
  check("clicking a value restores its default", (await page.getByTestId("settings-font-reading-value").textContent()) === "15px");
} catch (error) {
  check(`flow finished without error (${String(error).split("\n")[0]})`, false);
} finally {
  await quit(app);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(failures.length === 0 ? 0 : 1);
