// Real Electron UI, synthetic Gateway only: reserving input never calls Codex.
import { closeApp } from "./fixtures/closeApp.mjs";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { _electron as electron } from "playwright-core";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);
const PICTURE = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const requests = [];
let refuse = false;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.APPROVAL_TURN_RECORDING], {
  appServer(method, params) {
    if (method.startsWith("turn/")) requests.push({ method, params });
    if (method === "turn/start" && refuse) return { error: { code: -32000, message: "Synthetic refusal" } };
    if (method === "turn/start") return { result: { turn: { id: `queued-turn-${requests.length}`, status: "inProgress", items: [], error: null } } };
    return undefined;
  },
});
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-queue-"));
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("approval").waitFor({ timeout: 15_000 });
  if (await page.getByTestId("composer-queue").innerText() !== "끝나면 보내기") throw new Error("missing timing");
  if (await page.getByTestId("composer-send").innerText() !== "진행 중인 작업에 추가") throw new Error("missing steer label");
  await page.getByTestId("composer-input").fill("다음 작업의 첫 초안");
  await page.getByTestId("composer-queue").click();
  const queued = page.getByTestId("queued-inputs");
  await queued.waitFor();
  // 예약한 말도 보낸 말처럼 다시 불러온다. hook 이 막으면 예약과 대화 어디에도 남지 않는다.
  await page.getByTestId("composer-input").press("ArrowUp");
  if (await page.getByTestId("composer-input").inputValue() !== "다음 작업의 첫 초안") throw new Error("a reserved message is not recalled");
  await page.getByTestId("composer-input").fill("");
  const notice = await app.evaluate(({ BrowserWindow, dialog }) => {
    let detail;
    dialog.showMessageBoxSync = (...args) => {
      detail = args.at(-1).detail;
      return args.at(-1).cancelId;
    };
    BrowserWindow.getAllWindows()[0].close();
    return detail;
  });
  if (!notice?.includes("예약 입력 1건") || notice.includes("첫 초안")) throw new Error("missing or unsafe discard notice");
  if (["win32", "darwin"].includes(process.platform)) {
    const restored = await app.evaluate(({ BrowserWindow, dialog, Tray }) => {
      const win = BrowserWindow.getAllWindows()[0];
      let menu, visible = true, hidden = false;
      const install = Tray.prototype.setContextMenu;
      Tray.prototype.setContextMenu = function(value) { menu = value; return install.call(this, value); };
      // Real Tray menu, instrumented visibility and modal choices; no visible test window.
      win.isVisible = () => visible;
      win.hide = () => { hidden = true; visible = false; win.emit("hide"); };
      win.show = () => { visible = true; win.emit("show"); };
      dialog.showMessageBoxSync = (...args) => args.at(-1).buttons.indexOf("트레이로 최소화");
      win.close();
      menu.items[0].click();
      return hidden && visible;
    });
    if (!restored || !(await queued.innerText()).includes("다음 작업의 첫 초안")) throw new Error("tray lost reservation");
  }
  if (requests.length !== 0) throw new Error("reservation dispatched during the active turn");
  await queued.getByRole("button", { name: "수정", exact: true }).click();
  await queued.getByRole("textbox", { name: "예약 입력 수정" }).fill("수정한 다음 작업");
  await queued.getByRole("button", { name: "수정 저장", exact: true }).click();
  await page.getByTestId("composer-input").fill("삭제할 예약\n둘째 줄");
  await page.getByTestId("composer-input").press("Control+Enter");
  await queued.getByText("다음 턴 예약 2").waitFor();
  if (await page.getByTestId("composer-input").inputValue() !== "" || requests.length !== 0) throw new Error("Ctrl+Enter must reserve, not steer");
  if (await page.getByTestId("composer-queue").innerText() !== "끝나면 보내기") throw new Error("the button keeps its name with a reservation");
  const height = (await queued.boundingBox()).height;
  if (height > 110) throw new Error(`two reservations take ${height}px`);
  await page.getByTestId("image-picker").setInputFiles({ name: "a.png", mimeType: "image/png", buffer: Buffer.from(PICTURE, "base64") });
  await page.getByTestId("attachment-remove").waitFor();
  await page.getByTestId("composer-input").fill("이미지와 함께");
  await page.getByTestId("composer-input").press("Control+Enter");
  await queued.getByText("이미지 1개", { exact: true }).waitFor();
  if (await page.getByTestId("attachment-remove").count() !== 0) throw new Error("the image moves from the draft to the reservation");
  await queued.getByRole("button", { name: "삭제", exact: true }).nth(1).click();
  // 잘못 지운 예약은 글과 자리가 그대로 돌아온다.
  await page.getByTestId("toast-action").click();
  await queued.getByText("다음 턴 예약 3").waitFor();
  if (await queued.locator(".queued-input-text").nth(1).getAttribute("title") !== "삭제할 예약\n둘째 줄") throw new Error("the undone reservation lost its text or place");
  await queued.getByRole("button", { name: "삭제", exact: true }).nth(1).click();
  await queued.getByRole("button", { name: "2번 예약 위로" }).click();
  await queued.getByRole("button", { name: "삭제", exact: true }).last().click();
  if (!(await queued.textContent()).includes("이 창을 닫으면 지워집니다")) throw new Error("missing memory lifetime notice");
  if (process.env.AKRA_QA_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.AKRA_QA_SCREENSHOT_DIR, "next-turn-queue.png"), animations: "disabled" });
  await queued.getByRole("button", { name: "수정", exact: true }).click();
  await queued.getByRole("textbox", { name: "예약 입력 수정" }).fill("턴이 끝난 뒤 저장한 작업");
  await page.getByTestId("approval-accept").click();
  await page.locator('[data-testid="turn"][data-status="completed"]').last().waitFor({ timeout: 15_000 });
  await page.waitForTimeout(500);
  if (requests.length !== 0 || await queued.getByRole("textbox", { name: "예약 입력 수정" }).inputValue() !== "턴이 끝난 뒤 저장한 작업") {
    throw new Error("the queue sent or closed an entry during its edit");
  }
  await queued.getByRole("button", { name: "수정 저장", exact: true }).click();
  await queued.waitFor({ state: "detached", timeout: 15_000 });
  if (requests.length !== 1 || requests[0].method !== "turn/start" || requests[0].params.input[0].text !== "턴이 끝난 뒤 저장한 작업"
    || requests[0].params.input[1]?.url !== `data:image/png;base64,${PICTURE}`) {
    throw new Error("queued input did not dispatch once as a new turn: " + JSON.stringify(requests));
  }
  const complete = (id) => gateway.sendAppServerNotification("turn/completed", { threadId: requests[0].params.threadId, turn: { id, status: "completed", items: [], error: null, startedAt: 1, completedAt: 2, durationMs: 1000 } });
  complete("queued-turn-1");
  await page.getByTestId("composer-send").filter({ hasText: "지금 보내기" }).waitFor();
  await page.getByTestId("composer-input").fill("할 일이 없을 때");
  if (await page.getByTestId("composer-queue").count() !== 0) throw new Error("an idle thread has one way to send");
  // macOS 는 ⌘ 를 누른 채 뗀 Enter 의 keyup 을 보내지 않는다. 한글 조합을 끝낸 ⌘+Enter 다음의 것은 보내야 한다.
  await page.getByTestId("composer-input").evaluate((input) => {
    const bubble = { bubbles: true, cancelable: true };
    input.dispatchEvent(new KeyboardEvent("keydown", { ...bubble, key: "Process", code: "Enter", keyCode: 229, isComposing: true, metaKey: true }));
    input.dispatchEvent(new KeyboardEvent("keyup", { ...bubble, key: "Meta", code: "MetaLeft" }));
  });
  await page.getByTestId("composer-input").press("Control+Enter");
  for (let wait = 0; wait < 50 && requests.length < 2; wait += 1) await page.waitForTimeout(100);
  await page.waitForTimeout(300);
  if (requests.length !== 2 || requests[1].method !== "turn/start" || requests[1].params.input[0].text !== "할 일이 없을 때") throw new Error("Ctrl+Enter on an idle thread sends: " + JSON.stringify(requests));
  // 이미지만 있는 초안도 단추로 예약한다. 보내지 못했으면 입력창으로 되찾는다.
  gateway.sendAppServerNotification("turn/started", { threadId: requests[0].params.threadId, turn: { id: "queued-turn-2", status: "inProgress", items: [], error: null, startedAt: 3, completedAt: null, durationMs: null } });
  await page.getByTestId("composer-queue").waitFor();
  await page.getByTestId("image-picker").setInputFiles({ name: "b.png", mimeType: "image/png", buffer: Buffer.from(PICTURE, "base64") });
  await page.getByTestId("attachment-remove").waitFor();
  await page.getByTestId("composer-queue").click();
  await queued.getByText("이미지 1개", { exact: true }).waitFor();
  refuse = true;
  complete("queued-turn-2");
  await queued.getByText("결과 불명", { exact: true }).waitFor();
  if (await page.getByTestId("attachment-remove").count() !== 0) throw new Error("the draft is empty before the rewrite");
  await queued.getByRole("button", { name: "입력 다시 쓰기" }).click();
  await queued.waitFor({ state: "detached" });
  if (await page.getByTestId("attachment-remove").count() !== 1 || requests.length !== 3) throw new Error("the image of a refused reservation comes back, and is not sent again");
  console.log("PASS a reservation that was not sent goes back to the draft with its image");
  console.log("PASS reservation/edit/delete waits for completion and starts exactly one synthetic turn");
} finally {
  await app.evaluate(({ dialog }) => {
    dialog.showMessageBoxSync = (...args) => args.at(-1).buttons.length - 1;
  });
  await closeApp(app);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
