// 화면 시험 (plan 25): 빌드한 앱을 원격 호스트가 있는 가짜 Gateway 에 붙인다. 실제 클라우드와 턴은 쓰지 않는다.
// 원격 구역은 기본값이 꺼짐이고, 꺼져 있으면 원격 호스트에 접속하지 않는다. 켜면 그 호스트의 대화를 읽기 전용으로
// 보여 주고, 끄면 구역이 사라진다. 창은 숨긴 채로 돌린다.
import { clickTool } from "./fixtures/toolMenu.mjs";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";
import { acceptConfirms } from "./fixtures/confirm.mjs";
import { commitComposition } from "./fixtures/imeCommit.mjs";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);

const endpoint = fake.uniqueTestEndpoint();
const dotMessages = [
  { id: "m1", createdAt: "2026-11-14T01:00:00Z", author: "Me", fromDot: false, text: "status?" },
  { id: "m2", createdAt: "2026-11-14T01:00:05Z", author: "Mika", fromDot: true, text: "All **green**." },
];
const dots = [{ id: "dot-1", displayName: "Mika", status: "active", kind: "orbit", paused: false, rootThreadId: "01a1abfb-8f0a-7581-a8e4-c2953347f470", messagingRoomId: "room-1" }];
/** 값이 있으면 dot 에 보낸 글의 답을 이 약속이 끝날 때까지 미룬다. */
let heldDotSend;
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  hosts: ["cloud"],
  dots,
  beforeDotSend: () => heldDotSend?.promise,
  dotMessages,
  chats: [{ id: "chat-1", title: "내 ChatGPT 대화" }],
  // 첫 목록 조회는 제한된다. 사용자가 다시 읽을 수 있어야 한다.
  chatsRateLimited: true,
  chatConversations: {
    "chat-1": {
      id: "chat-1",
      title: "내 ChatGPT 대화",
      messages: [
        { id: "c1", role: "user", text: "날씨 알려줘" },
        { id: "c2", role: "assistant", text: "오늘은 **맑음**." },
        ...Array.from({ length: 24 }, (_, index) => ({ id: `extra-${index}`, role: "user", text: `Follow-up ${index + 1}` })),
      ],
    },
  },
});
// 켜고 끄는 설정을 사용자의 실제 앱 데이터 폴더에 쓰지 않는다.
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-remote-"));
// AKRA_HOME 도 임시 폴더로 둔다. 이 컴퓨터의 dots 플래그(`~/.akra/dots/cloud-enabled`)가 시험의 기본값을 바꾸지 않는다.
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData, AKRA_HOME: userData };
delete env.ELECTRON_RUN_AS_NODE;

const failures = [];
const check = (name, ok) => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}`);
  if (!ok) failures.push(name);
};

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  const warnings = await acceptConfirms(page);
  const toggleRemoteAgents = async () => {
    await page.getByRole("button", { name: "검색과 명령" }).click();
    await page.getByTestId("palette").getByText("Dots 켜기 / 끄기").click();
  };

  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().waitFor({ timeout: 15_000 });
  check("the remote section is hidden by default", (await page.getByTestId("remote-host").count()) === 0);
  check("no remote connection is opened while it is off", gateway.remoteReceivedMethods.length === 0);

  await toggleRemoteAgents();
  await page.getByTestId("remote-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 15_000 });
  check("the opt-in warning discloses ChatGPT history reads and the shared limit", warnings.length === 1 && warnings[0].includes("ChatGPT 대화 기록") && warnings[0].includes("공식 ChatGPT 앱과 공유"));
  // 원격 구역은 로컬 작업 폴더보다 위에 있다. 스크롤하지 않아도 보인다.
  const remoteTop = (await page.getByTestId("remote-host").boundingBox())?.y ?? Infinity;
  const firstLocalTop = (await page.getByTestId("thread-entry").first().boundingBox())?.y ?? -Infinity;
  check("the remote section is above the local threads", remoteTop < firstLocalTop);
  check("the sidebar lists the dots of the remote host", (await page.getByTestId("remote-dot-entry").filter({ hasText: "Mika" }).count()) === 1);
  // Dots 는 클라우드 구역과 다른 구역이고, 그 위에 있다.
  const dotsTop = (await page.getByTestId("dots-section").boundingBox())?.y ?? Infinity;
  const cloudTop = (await page.getByTestId("remote-host").boundingBox())?.y ?? -Infinity;
  check("the dots have their own section above the cloud section", dotsTop < cloudTop && (await page.getByTestId("remote-host").getByTestId("remote-dot-entry").count()) === 0);
  // dot 을 누르면 그 dot 과의 대화(메시지 방)가 옆 칸에 열린다. 보던 화면은 그대로 남는다. 읽기 전용이고 입력창이 없다.
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("composer-input").waitFor({ timeout: 10_000 });
  await page.getByTestId("remote-dot-entry").first().click();
  await page.getByTestId("dot-message").nth(1).waitFor({ timeout: 10_000 });
  check("the dot chat opens beside the open thread", (await page.getByTestId("dot-dock").count()) === 1 && (await page.getByTestId("composer-input").count()) === 1);
  check("the chat has no refresh button while the live channel is up", (await page.getByTestId("dot-refresh").count()) === 0);
  check("the dot chat shows the messages of the room", (await page.getByTestId("dot-message").count()) === 2 && (await page.getByTestId("dot-chat").innerText()).includes("green"));
  check("the dot chat is read over the remote connection", gateway.remoteReceivedMethods.includes("akra/dots/messages") && !gateway.receivedMethods.includes("akra/dots/messages"));
  check("the dot chat has no composer before the user permits sending", (await page.getByTestId("dot-composer-input").count()) === 0);
  check("nothing was sent to the dot before the user permits it", !gateway.remoteReceivedMethods.includes("akra/dots/send"));
  // "세션 한 번 허용": 경고를 확인하면 입력창이 나타난다. 보낸 글은 가짜 Gateway 의 방에 들어간다.
  await page.getByTestId("dot-allow-send").click();
  await page.getByTestId("dot-composer-input").fill("ship it");
  await page.evaluate(() => { window.moved = []; for (const id of ["dot-chat", "conversation"]) document.querySelector(`[data-testid=${id}]`).scrollBy = () => window.moved.push(id); });
  await page.getByTestId("dot-composer-input").press("PageUp");
  await page.getByTestId("composer-input").press("PageUp");
  check("a page key moves the conversation of its own input", (await page.evaluate(() => window.moved.join())) === "dot-chat,conversation");
  await page.getByTestId("new-thread").first().click();
  await page.getByTestId("home").getByTestId("composer-input").press("PageUp");
  check("a page key in the new thread screen leaves the dot chat", (await page.getByTestId("dot-dock").count()) === 1 && (await page.evaluate(() => window.moved.length)) === 2);
  // 다른 대화를 열어도 옆 칸은 남는다. 클라우드 스레드는 읽기 전용이다.
  await page.getByTestId("remote-thread-entry").first().click();
  await page.getByTestId("remote-banner").waitFor({ timeout: 10_000 });
  await page.getByTestId("turn").first().waitFor({ timeout: 15_000 });
  check("the dot chat stays beside another conversation", (await page.getByTestId("dot-dock").count()) === 1);
  check("the remote thread is read over the remote connection", gateway.remoteReceivedMethods.includes("thread/read") && !gateway.remoteReceivedMethods.includes("thread/resume") && !gateway.receivedMethods.includes("thread/read"));
  // 클라우드 스레드에는 입력창도, 보내기를 여는 단추도 없다. 입력창은 옆 칸의 dot 것 하나뿐이다.
  check("the cloud conversation has no composer", (await page.getByTestId("composer-input").count()) === 0);
  check("the cloud conversation cannot be opened for sending", (await page.getByTestId("remote-allow-send").count()) === 0);
  // 옆 칸을 닫았다 열어도 쓰던 글과 보내기 허락이 남는다. dot 줄을 다시 누르면 닫힌다.
  await page.getByTestId("remote-dot-entry").first().click();
  await page.getByTestId("dot-dock").waitFor({ state: "detached", timeout: 10_000 });
  check("closing the dot chat leaves the conversation in view", (await page.getByTestId("remote-banner").count()) === 1);
  await page.getByTestId("remote-dot-entry").first().click();
  await page.getByTestId("dot-composer-input").waitFor({ timeout: 10_000 });
  check("the draft for the dot survives closing the chat", (await page.getByTestId("dot-composer-input").inputValue()) === "ship it");
  await page.getByTestId("dot-message").nth(1).waitFor({ timeout: 10_000 });
  const trailing = await commitComposition(page.getByTestId("dot-composer-input"));
  await page.waitForTimeout(300);
  check("the Enter that commits Korean input does not send to the dot", !trailing.trailingDown && !gateway.remoteReceivedMethods.includes("akra/dots/send"));
  await page.getByTestId("dot-composer-send").click();
  await page.getByTestId("dot-message").nth(2).waitFor({ timeout: 10_000 });
  check("permitting the dot shows a second warning", warnings.length === 2 && warnings[1].includes("실계정"));
  check("the message goes to the dot once over the remote connection", gateway.remoteReceivedMethods.filter((method) => method === "akra/dots/send").length === 1 && !gateway.receivedMethods.includes("akra/dots/send"));
  check("the sent message appears in the chat", (await page.getByTestId("dot-chat").innerText()).includes("ship it"));
  // 보낸 뒤에는 dot 이 답을 만드는 동안 표시가 보이고, "새로 고침"을 누르지 않아도 답이 나타난다. 그 뒤에는 다시
  // 읽지 않는다. 실시간 상태는 Gateway 가 민다.
  await page.getByTestId("dot-typing").waitFor({ timeout: 5_000 });
  check("the chat shows that the dot is working", (await page.getByTestId("dot-status").innerText()).includes("Thinking"));
  // dot 이 답보다 먼저 방에 넣은 중간 메시지는 답을 기다리지 않고 나타난다. 그때 dot 은 아직 일하는 중이다.
  await page.getByTestId("dot-message").nth(3).waitFor({ timeout: 15_000 });
  const chatWithInterim = await page.getByTestId("dot-chat").innerText();
  check("an interim message of the dot appears while the dot still works", chatWithInterim.includes("Let me check.") && !chatWithInterim.includes("On it.") && (await page.getByTestId("dot-typing").count()) === 1);
  await page.getByTestId("dot-message").nth(4).waitFor({ timeout: 15_000 });
  check("the reply of the dot appears without a manual refresh", (await page.getByTestId("dot-chat").innerText()).includes("On it."));
  await page.getByTestId("dot-typing").waitFor({ state: "detached", timeout: 5_000 });
  check("my message that the dot has read shows the read mark", (await page.getByTestId("dot-read").count()) === 1);
  check("the room was watched once over the remote connection", gateway.remoteReceivedMethods.filter((method) => method === "akra/dots/watch").length === 1);
  await page.waitForTimeout(3_000);
  const readsAfterReply = gateway.remoteReceivedMethods.filter((method) => method === "akra/dots/messages").length;
  await page.waitForTimeout(5_000);
  check("the chat stops reading after the reply", gateway.remoteReceivedMethods.filter((method) => method === "akra/dots/messages").length === readsAfterReply);
  // 중간 메시지를 읽은 뒤 live만 끊는다. GET은 가능하고, 최종 답은 재접속 없이 나타나야 한다.
  const beforeDisconnect = await page.getByTestId("dot-message").count();
  await page.getByTestId("dot-composer-input").fill("finish after live disconnect");
  await page.getByTestId("dot-composer-send").click();
  await page.getByTestId("dot-message").nth(beforeDisconnect + 1).waitFor({ timeout: 15_000 });
  gateway.setDotLiveState(false, true);
  await page.getByTestId("dot-refresh").waitFor({ timeout: 5_000 });
  await page.getByTestId("dot-message").nth(beforeDisconnect + 2).waitFor({ timeout: 15_000 });
  check("the final reply appears by GET after an interim reply and live disconnect",
    (await page.getByTestId("dot-message").last().innerText()).includes("On it.") &&
    (await page.getByTestId("dot-refresh").count()) === 1);
  gateway.setDotLiveState(true, false);
  await page.getByTestId("dot-refresh").waitFor({ state: "detached", timeout: 5_000 });

  // 따로 뜬 창으로 옮긴다. 옆 칸은 닫힌다. 그 창은 dot 의 대화만 보이고 자기 접속으로 읽는다. 쓰던 글도 간다.
  await page.getByTestId("dot-composer-input").fill("from the side");
  const [dotWindow] = await Promise.all([app.waitForEvent("window"), page.getByTestId("dot-pop-out").click()]);
  await dotWindow.getByTestId("dot-message").nth(1).waitFor({ timeout: 15_000 });
  check("the detached Dot window does not request another history list", gateway.remoteReceivedMethods.filter((method) => method === "akra/chats/list").length === 1);
  check("moving the chat to a window closes the side chat", (await page.getByTestId("dot-dock").count()) === 0);
  check("the dot window shows only the chat with the dot", (await dotWindow.getByTestId("dot-window").count()) === 1 && (await dotWindow.getByTestId("thread-entry").count()) === 0 && (await dotWindow.getByTestId("dot-pop-out").count()) === 0);
  // 두 창은 주소의 query 만 다르다. main 은 query 가 아니라 등록한 창으로 본 창을 안다.
  const askToolHosts = (window) => window.evaluate(() => window.akra.tunnel.toolHosts().then(() => "answered", (error) => error.message));
  check("main answers a main window request and refuses it from the dot window",
    (await askToolHosts(page)) === "answered" && (await askToolHosts(dotWindow)) === "기본 Desktop 창에서 열어 주세요.");
  // 보내기 허락은 앱을 켠 동안 하나이다. 창을 옮겨도 다시 묻지 않는다.
  await dotWindow.getByTestId("dot-composer-input").waitFor({ timeout: 10_000 });
  check("the dot window keeps the permission to send", warnings.length === 2);
  await dotWindow.waitForFunction(() => document.querySelector('[data-testid="dot-composer-input"]')?.value === "from the side", null, { timeout: 5_000 }).catch(() => undefined);
  check("the draft moves to the dot window", (await dotWindow.getByTestId("dot-composer-input").inputValue()) === "from the side");
  await dotWindow.getByTestId("dot-composer-input").fill("from the window");
  // 창의 단추로 본 창의 옆 칸으로 되돌린다. 창은 닫힌다.
  await Promise.all([dotWindow.waitForEvent("close"), dotWindow.getByTestId("dot-dock-back").click()]);
  await page.getByTestId("dot-dock").waitFor({ timeout: 10_000 });
  check("the dot window moves the chat back beside the main window", app.windows().length === 1 && (await page.getByTestId("dot-composer-input").count()) === 1);
  check("the draft moves back with the chat", (await page.getByTestId("dot-composer-input").inputValue()) === "from the window");
  // 창으로 옮긴 글의 사본은 옆 칸에 남지 않는다. 창을 그냥 닫고 옆 칸을 다시 열면 입력창이 비어 있다.
  const [secondWindow] = await Promise.all([app.waitForEvent("window"), page.getByTestId("dot-pop-out").click()]);
  await secondWindow.getByTestId("dot-composer-input").waitFor({ timeout: 15_000 });
  await Promise.all([secondWindow.waitForEvent("close"), secondWindow.close()]);
  await page.getByTestId("remote-dot-entry").first().click();
  await page.getByTestId("dot-composer-input").waitFor({ timeout: 10_000 });
  check("the side chat keeps no copy of a draft that moved to a window", (await page.getByTestId("dot-composer-input").inputValue()) === "");
  // 좁은 창에서는 단축키로 연 패널도 옆 칸과 함께 있지 않는다.
  await page.keyboard.press(`${process.platform === "darwin" ? "Meta" : "Control"}+Backslash`);
  await page.getByTestId("dot-dock").waitFor({ state: "detached", timeout: 5_000 }).catch(() => undefined);
  check("the panel shortcut does not crowd a narrow window", (await page.getByTestId("dot-dock").count()) === 0);
  // 넓은 창에서는 둘이 함께 있다. 창을 줄이면 옆 칸이 닫힌다.
  const mainWindow = await app.browserWindow(page);
  await mainWindow.evaluate((window) => window.setSize(1600, 800));
  await page.waitForFunction(() => window.innerWidth >= 1400, null, { timeout: 5_000 });
  await page.getByTestId("remote-dot-entry").first().click();
  await page.getByTestId("dot-dock").waitFor({ timeout: 5_000 });
  check("a wide window holds the panel and the side chat together", (await page.getByTestId("review-toggle").getAttribute("aria-pressed")) === "true");
  // 두 칸을 끝까지 넓혀도 본문이 남고 옆 칸이 창 안에 있다.
  for (const column of [".right-panel", ".dot-dock"]) {
    const handle = await page.locator(`${column} > .resize-handle`).boundingBox();
    await page.mouse.move(handle.x + 3, handle.y + 200);
    await page.mouse.down();
    await page.mouse.move(handle.x - 900, handle.y + 200, { steps: 4 });
    await page.mouse.up();
  }
  const mainBox = await page.locator(".workspace-body > .main").boundingBox();
  const dockBox = await page.getByTestId("dot-dock").boundingBox();
  check("widened side columns leave the main view and stay in the window", mainBox.width >= 279 && dockBox.x + dockBox.width <= (await page.evaluate(() => window.innerWidth)) + 1);

  // 이슈 최대화는 도크를 장착한 채 가린다. 숨김 시험 창에서도 화면 자체는 보이는 상황으로 한정한다.
  // 운영체제 알림 대신 기록용 Notification을 쓰고, 읽음/가시성 판단은 실제 renderer 경로를 지난다.
  await page.evaluate(() => {
    globalThis.dotVisibilityFixture = {
      hiddenDescriptor: Object.getOwnPropertyDescriptor(document, "hidden"),
      notificationDescriptor: Object.getOwnPropertyDescriptor(window, "Notification"),
      originalFocus: window.focus,
      documentHidden: false,
      notifications: [],
    };
    Object.defineProperty(document, "hidden", {
      configurable: true,
      get: () => globalThis.dotVisibilityFixture.documentHidden,
    });
    window.Notification = class {
      static permission = "granted";
      constructor(title, options) {
        this.title = title;
        this.body = options.body;
        globalThis.dotVisibilityFixture.notifications.push(this);
      }
      close() {}
    };
    window.focus = () => undefined;
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await clickTool(page, "issues-toggle");
  await page.getByTestId("dot-composer-input").fill("keep while covered");
  const replyBehindPanel = async (text, count) => {
    gateway.setDotLiveState(true, true);
    await page.waitForFunction(() => document.querySelector('[data-testid="dot-status"]')?.textContent.includes("Thinking"));
    dotMessages.push({ id: `covered-${count}`, createdAt: "2026-11-14T03:00:00Z", author: "Mika", fromDot: true, text });
    gateway.setDotLiveState(true, false);
    await page.waitForFunction((expected) => (
      [...document.querySelectorAll('[data-testid="dot-message"]')].some((message) => message.textContent.includes(expected))
    ), text);
    await page.waitForFunction((expected) => globalThis.dotVisibilityFixture.notifications.length === expected, count);
  };

  await page.getByTestId("issues-maximize").click();
  check("maximizing issues keeps the dot mounted but visually hidden", (await page.getByTestId("dot-dock").count()) === 1 && !(await page.getByTestId("dot-dock").isVisible()));
  check("the covered dot is not selected as the visible conversation", (await page.getByTestId("remote-dot-entry").first().getAttribute("aria-pressed")) === "false");
  await replyBehindPanel("A reply behind the issue panel.", 1);
  check("a covered dot reply stays unread and creates one notification", (await page.getByTestId("dot-unread").count()) === 1 && (await page.evaluate(() => globalThis.dotVisibilityFixture.notifications[0].body)) === "새 답이 왔습니다.");
  await page.getByTestId("issues-restore").click();
  await page.getByTestId("dot-unread").waitFor({ state: "detached", timeout: 5_000 });
  check("restoring shows the loaded answer and only then clears unread", await page.getByTestId("dot-dock").isVisible() && (await page.getByTestId("dot-chat").innerText()).includes("A reply behind the issue panel."));
  check("the dot draft survives maximizing and restoring", (await page.getByTestId("dot-composer-input").inputValue()) === "keep while covered");

  await page.getByTestId("issues-maximize").click();
  await replyBehindPanel("Open this reply from its notification.", 2);
  check("another covered reply remains unread before its notification is opened", (await page.getByTestId("dot-unread").count()) === 1);
  await page.evaluate(() => globalThis.dotVisibilityFixture.notifications.at(-1).onclick());
  await page.getByTestId("dot-unread").waitFor({ state: "detached", timeout: 5_000 });
  check("opening the notification reveals the dot without closing the issues panel", await page.getByTestId("dot-dock").isVisible() && (await page.getByTestId("right-panel").getAttribute("data-maximized")) === "false" && (await page.getByTestId("issues-toggle").getAttribute("aria-pressed")) === "true");

  await page.getByTestId("issues-maximize").click();
  await page.evaluate(() => { globalThis.dotVisibilityFixture.documentHidden = true; });
  await replyBehindPanel("Keep this unread until the window is visible.", 3);
  await page.getByTestId("issues-restore").click();
  check("restoring a dock inside a hidden window does not mark its answer read", (await page.getByTestId("dot-unread").count()) === 1);
  await page.evaluate(() => {
    globalThis.dotVisibilityFixture.documentHidden = false;
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await page.getByTestId("dot-unread").waitFor({ state: "detached", timeout: 5_000 });
  check("showing the window finally marks its loaded answer read", (await page.getByTestId("dot-unread").count()) === 0);

  await page.getByTestId("issues-maximize").click();
  await page.getByTestId("remote-dot-entry").first().click();
  check("selecting a covered dot reveals it instead of closing it", await page.getByTestId("dot-dock").isVisible() && (await page.getByTestId("right-panel").getAttribute("data-maximized")) === "false");
  await page.evaluate(() => {
    const fixture = globalThis.dotVisibilityFixture;
    if (fixture.hiddenDescriptor) Object.defineProperty(document, "hidden", fixture.hiddenDescriptor);
    else delete document.hidden;
    if (fixture.notificationDescriptor) Object.defineProperty(window, "Notification", fixture.notificationDescriptor);
    else delete window.Notification;
    window.focus = fixture.originalFocus;
    delete globalThis.dotVisibilityFixture;
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await mainWindow.evaluate((window) => window.setSize(1200, 800));
  await page.getByTestId("dot-dock").waitFor({ state: "detached", timeout: 5_000 }).catch(() => undefined);
  check("shrinking the window closes the side chat beside an open panel", (await page.getByTestId("dot-dock").count()) === 0);
  // 좁은 창에서 칸 하나를 열어도 그 칸이 창 밖으로 나가지 않는다.
  await mainWindow.evaluate((window) => window.setSize(800, 800));
  await page.waitForFunction(() => window.innerWidth <= 800, null, { timeout: 5_000 });
  await page.getByTestId("sidebar-toggle").click();
  await page.getByTestId("remote-dot-entry").first().click();
  await page.getByTestId("dot-dock").waitFor({ timeout: 5_000 });
  const narrowDock = await page.getByTestId("dot-dock").boundingBox();
  check("the side chat stays inside a narrow window", narrowDock.x + narrowDock.width <= (await page.evaluate(() => window.innerWidth)) + 1);
  await mainWindow.evaluate((window) => window.setSize(1200, 800));
  await page.keyboard.press(`${process.platform === "darwin" ? "Meta" : "Control"}+Backslash`);
  check("the cloud conversation was read without a resume", gateway.remoteReceivedMethods.includes("thread/read") && !gateway.remoteReceivedMethods.includes("thread/resume"));

  console.log("--- remote conversation text ---");
  console.log(await page.getByTestId("remote-banner").innerText());
  console.log((await page.getByTestId("remote-host").innerText()).split("\n").slice(0, 4).join(" | "));
  console.log("----------------------------");

  // ChatGPT 개인 대화 구역 (plan 25). 첫 목록 조회가 제한됐다: 구역은 이유를 보이고, 제한이 풀리면 다시 읽는다.
  await page.getByTestId("chats-problem").waitFor({ timeout: 10_000 });
  check("a limited first list shows the reason and no conversation", (await page.getByTestId("chats-problem").innerText()).includes("30초") && (await page.getByTestId("remote-chat-entry").count()) === 0);
  gateway.setChatsRateLimited(false);
  await page.getByTestId("chats-reload").click();
  await page.getByTestId("remote-chat-entry").first().waitFor({ timeout: 10_000 });
  check("reading again after the limit shows the list and clears the reason", (await page.getByTestId("chats-problem").count()) === 0);
  // dot 과 다른 구역이고, 누르면 읽기 전용 대화가 옆 칸에 열린다.
  check("the sidebar lists the ChatGPT conversations", (await page.getByTestId("remote-chat-entry").filter({ hasText: "내 ChatGPT 대화" }).count()) === 1);
  check("the ChatGPT list is read over the remote connection", gateway.remoteReceivedMethods.includes("akra/chats/list") && !gateway.receivedMethods.includes("akra/chats/list"));
  await page.getByTestId("remote-chat-entry").first().click();
  await page.getByTestId("chat-message").nth(1).waitFor({ timeout: 10_000 });
  check("the ChatGPT chat opens read-only beside the view", (await page.getByTestId("chat-dock").count()) === 1 && (await page.getByTestId("chat-dock").getByTestId("composer-input").count()) === 0);
  check("the ChatGPT chat renders the assistant message as Markdown", (await page.getByTestId("chat-message").nth(1).locator("strong").innerText()) === "맑음");
  check("the conversation is read over the remote connection", gateway.remoteReceivedMethods.includes("akra/chats/read") && !gateway.receivedMethods.includes("akra/chats/read"));
  const messages = page.getByTestId("chat-messages");
  const readingPosition = await messages.evaluate((element) => {
    element.scrollTop = 240;
    return element.scrollTop;
  });
  gateway.setChatsRateLimited(true);
  await page.getByTestId("chats-reload").click();
  await page.getByTestId("chats-problem").waitFor({ timeout: 10_000 });
  check("a stale list keeps the selected conversation open", (await page.getByTestId("remote-chat-entry").count()) === 1 && (await messages.evaluate((element) => element.scrollTop)) === readingPosition);
  await page.getByTestId("chat-refresh").click();
  await page.getByTestId("chat-stale").waitFor({ timeout: 10_000 });
  check("a stale conversation keeps its messages and reading position", (await page.getByTestId("chat-stale").innerText()).includes("30초") && (await page.getByTestId("chat-message").count()) === 26 && readingPosition === 240 && (await messages.evaluate((element) => element.scrollTop)) === readingPosition);
  gateway.setChatsRateLimited(false);
  await page.getByTestId("chat-refresh").click();
  await page.getByTestId("chat-stale").waitFor({ state: "detached", timeout: 10_000 });
  check("a fresh conversation clears the stale notice at the same position", (await messages.evaluate((element) => element.scrollTop)) === readingPosition);
  await page.getByTestId("chat-close").click();
  await page.getByTestId("chat-dock").waitFor({ state: "detached", timeout: 10_000 });
  check("closing the ChatGPT chat leaves the list", (await page.getByTestId("remote-chat-entry").count()) === 1);

  const accountA = { chats: [{ id: "chat-1", title: "내 ChatGPT 대화" }], chatConversations: { "chat-1": { id: "chat-1", title: "내 ChatGPT 대화", messages: [{ id: "private-a", role: "user", text: "A private message" }] } } };
  const accountB = { chats: [{ id: "chat-b", title: "Account B private chat" }], chatConversations: { "chat-b": { id: "chat-b", title: "Account B private chat", messages: [{ id: "private-b", role: "assistant", text: "B private message" }] } } };
  const openHistory = async () => {
    await page.getByTestId("remote-chat-entry").click();
    await page.getByTestId("chat-message").first().waitFor({ timeout: 10_000 });
  };
  await openHistory();
  gateway.switchChatAccount(accountB);
  gateway.setChatsRateLimited(true);
  await page.getByTestId("chat-refresh").click();
  await page.getByTestId("chats-problem").waitFor({ timeout: 10_000 });
  check("an uncached read after switching accounts clears the previous list and dock", (await page.getByTestId("remote-chat-entry").count()) === 0 && (await page.getByTestId("chat-dock").count()) === 0);

  gateway.setChatsRateLimited(false);
  await page.getByTestId("chats-reload").click();
  await openHistory();
  gateway.switchChatAccount(accountA);
  await page.getByTestId("chats-reload").click();
  await page.getByTestId("remote-chat-entry").filter({ hasText: "내 ChatGPT 대화" }).waitFor({ timeout: 10_000 });
  check("a fresh list after switching accounts removes the previous open body", (await page.getByTestId("chat-dock").count()) === 0);

  await openHistory();
  gateway.switchChatAccount(accountB);
  gateway.setChatsRateLimited(true);
  await page.getByTestId("chats-reload").click();
  await page.getByTestId("chats-problem").waitFor({ timeout: 10_000 });
  check("an uncached list after switching accounts clears the previous list and dock", (await page.getByTestId("remote-chat-entry").count()) === 0 && (await page.getByTestId("chat-dock").count()) === 0);

  await toggleRemoteAgents();
  await page.getByTestId("remote-host").waitFor({ state: "detached", timeout: 10_000 });
  check("turning it off hides the section and leaves the remote conversation", (await page.getByTestId("remote-banner").count()) === 0);

  // dot 이 둘이다. 보낸 뒤에도 포커스가 입력창에 남고, 늦게 온 실패는 다른 dot 에 보이지 않는다.
  dots.push({ ...dots[0], id: "dot-2", displayName: "Noa", messagingRoomId: "room-2" });
  await toggleRemoteAgents();
  const dotEntry = (name) => page.getByTestId("remote-dot-entry").filter({ hasText: name });
  const dotInput = page.getByTestId("dot-composer-input");
  await dotEntry("Noa").click({ timeout: 15_000 });
  await page.getByTestId("dot-allow-send").click();
  await dotInput.waitFor();
  await dotEntry("Mika").click();
  await page.getByTestId("dot-dock").getByText("Mika", { exact: true }).first().waitFor();
  await dotInput.fill("to Mika");
  heldDotSend = Promise.withResolvers();
  await dotInput.press("Enter");
  await page.waitForFunction(() => document.querySelector('[data-testid="dot-composer-send"]')?.disabled);
  check("the dot input keeps the focus while a message is being sent", await dotInput.evaluate((element) => element === document.activeElement));
  await dotEntry("Noa").click();
  await page.waitForFunction(() => document.querySelector('[data-testid="dot-composer-input"]')?.value === "");
  heldDotSend.reject(new Error("rejected by the room"));
  await page.waitForTimeout(500);
  check("a failed send to one dot is not shown on another dot", (await page.getByTestId("dot-dock").getByText("rejected by the room").count()) === 0);
  await dotEntry("Mika").click();
  await page.waitForFunction(() => document.querySelector('[data-testid="dot-composer-input"]')?.value === "to Mika");
  check("the text of the failed send stays with its dot", await dotInput.isEditable());
  check("the failure is shown when its dot is opened again", (await page.getByTestId("dot-dock").getByText("rejected by the room").count()) === 1);

  // 보낸 dot 으로 이미 돌아온 뒤에 결과가 와도 그 화면이 결과를 안다.
  const awayAndBack = async () => {
    heldDotSend = Promise.withResolvers();
    await dotInput.press("Enter");
    await page.waitForFunction(() => document.querySelector('[data-testid="dot-composer-send"]')?.disabled);
    await dotEntry("Noa").click();
    await page.waitForFunction(() => document.querySelector('[data-testid="dot-composer-input"]')?.value === "");
    await dotEntry("Mika").click();
    await page.waitForFunction(() => document.querySelector('[data-testid="dot-composer-input"]')?.value === "to Mika");
    check("a send that is still waiting blocks a second one", (await page.getByTestId("dot-dock").getByText("rejected by the room").count()) === 0 && !await dotInput.isEditable());
  };
  await awayAndBack();
  heldDotSend.reject(new Error("rejected by the room"));
  await page.getByTestId("dot-dock").getByText("rejected by the room").waitFor({ timeout: 5_000 });
  await awayAndBack();
  heldDotSend.resolve();
  await page.waitForFunction(() => document.querySelector('[data-testid="dot-composer-input"]')?.value === "");
  await page.getByTestId("dot-dock").getByText("to Mika", { exact: true }).waitFor({ timeout: 5_000 });
  check("a late result reaches the dot that was opened again", true);

  // dot 의 방이 접속마다의 한도(8개)보다 많다. 연 dot 이 다른 방 하나의 자리를 받는다.
  for (let index = 3; index <= 9; index += 1) dots.push({ ...dots[0], id: `dot-${index}`, displayName: `Dot ${index}`, messagingRoomId: `room-${index}` });
  await toggleRemoteAgents();
  await page.getByTestId("remote-host").waitFor({ state: "detached", timeout: 10_000 });
  let callsBefore = gateway.remoteReceivedMethods.length;
  await toggleRemoteAgents();
  await dotEntry("Dot 9").click({ timeout: 15_000 });
  const releasedOneRoom = async () => {
    const roomCalls = () => gateway.remoteReceivedMethods.slice(callsBefore).filter((method) => /^akra\/dots\/(un)?watch$/.test(method));
    for (const until = Date.now() + 15_000; roomCalls().length < 12 && Date.now() < until;) await page.waitForTimeout(100);
    return roomCalls().join() === [...Array(10).fill("akra/dots/watch"), "akra/dots/unwatch", "akra/dots/watch"].join();
  };
  check("opening a dot beyond the watch limit releases one other room", await releasedOneRoom());
  callsBefore = gateway.remoteReceivedMethods.length;
  gateway.disconnectClients();
  check("the open dot is watched again after a reconnection", await releasedOneRoom());
  check("no turn, thread start, or kernel request went to the remote host", !gateway.remoteReceivedMethods.some((method) => method.startsWith("turn/") || method === "thread/start" || method.startsWith("akra/kernel/")));
} catch (error) {
  check(`flow finished without error (${String(error).split("\n")[0]})`, false);
} finally {
  // 창을 닫으면 앱이 끝난다. app.close() 는 쓰지 않는다 (P2 기록 참고).
  const exited = new Promise((resolve) => app.process().once("exit", resolve));
  for (const window of app.windows()) await window.close();
  await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 10_000))]);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(failures.length === 0 ? 0 : 1);
