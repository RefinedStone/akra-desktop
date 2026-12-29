// 화면 시험 (#2838): 입력창에 붙여넣은 이미지가 미리보기로 보이고, 보내면 turn/start 입력의 image 항목으로 간다.
// 이미지가 아닌 파일과 너무 큰 이미지는 이유와 함께 거절한다. 실제 codex 와 턴은 쓰지 않는다 (가짜 Gateway).
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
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

const starts = [];
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-image-attach-"));
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  onRequest(method, params) {
    if (method === "turn/start" || method === "turn/steer") starts.push(params);
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

// 묶음마다 붙여넣기 하나이다. 한 번에 보내므로 앞 묶음의 읽기가 끝나기 전에 다음 묶음이 붙는다.
const paste = (page, ...batches) => page.getByTestId("composer-input").evaluate((element, list) => {
  for (const files of list) {
    const data = new DataTransfer();
    for (const { name, type, size } of files) data.items.add(new File([new Uint8Array(size)], name, { type }));
    element.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
  }
}, batches);

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("composer-input").waitFor({ timeout: 15_000 });

  await paste(page, [{ name: "shot.png", type: "image/png", size: 64 }], [{ name: "second.png", type: "image/png", size: 64 }]);
  await page.getByTestId("attachments").waitFor({ timeout: 5_000 });
  await page.waitForFunction(() => document.querySelectorAll('[data-testid="attachments"] img').length >= 2, null, { timeout: 5_000 }).catch(() => {});
  check("two quick pastes keep both images", (await page.locator('[data-testid="attachments"] img').count()) === 2);
  await paste(page, [{ name: "huge.png", type: "image/png", size: 10 * 1024 * 1024 + 1 }]);
  await page.locator(".composer-area .error").filter({ hasText: "MB 까지" }).waitFor({ timeout: 5_000 });
  check("an image over the size limit is refused with a reason", (await page.locator('[data-testid="attachments"] img').count()) === 2);

  const reason = page.locator(".composer-area .error"), box = page.getByTestId("composer-input");
  await box.pressSequentially("가");
  await reason.waitFor({ state: "detached", timeout: 5_000 });
  await box.fill("");
  await paste(page, [{ name: "huge.png", type: "image/png", size: 10 * 1024 * 1024 + 1 }]);
  await reason.waitFor({ timeout: 5_000 });
  check("the reason of a refused image stays until the message changes", true);

  // 세 번째 이미지는 읽기가 끝나지 않은 채로 둔다.
  await page.evaluate(() => {
    const read = FileReader.prototype.readAsDataURL;
    FileReader.prototype.readAsDataURL = function (file) {
      FileReader.prototype.readAsDataURL = read;
      globalThis.finishRead = () => read.call(this, file);
    };
  });
  await paste(page, [{ name: "slow.png", type: "image/png", size: 64 }]);
  await reason.waitFor({ state: "detached", timeout: 5_000 });
  check("the next image takes the old reason away", true);
  await page.getByTestId("composer-input").fill("이 화면을 보세요");
  await page.getByTestId("composer-input").press("Enter");
  await page.locator(".composer-area .error").filter({ hasText: "이미지를 읽는 중" }).waitFor({ timeout: 5_000 });
  check("a message is not sent while an image is still loading", starts.length === 0 && await page.getByTestId("composer-input").inputValue() === "이 화면을 보세요");
  await page.evaluate(() => globalThis.finishRead());
  await page.waitForFunction(() => document.querySelectorAll('[data-testid="attachments"] img').length === 3, null, { timeout: 5_000 });
  await reason.waitFor({ state: "detached", timeout: 5_000 });
  check("an image that is read is no longer called loading", true);
  await page.getByTestId("composer-send").click();
  const deadline = Date.now() + 10_000;
  while (starts.length === 0 && Date.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 50));
  const input = starts[0]?.input ?? [];
  check("the images go to the turn input after the text", input.length === 4 && input[0].type === "text"
    && input.slice(1).every((item) => item.type === "image" && String(item.url).startsWith("data:image/png;base64,")), JSON.stringify(input).slice(0, 200));
  await page.waitForFunction(() => document.querySelector('[data-testid="attachments"]') === null, null, { timeout: 5_000 });
  check("the attachments clear after sending", true);

  // 읽지 못한 까닭은 읽기가 끝나도 남는다. ↑ 로 앞의 글을 불러오면 없어진다.
  await page.evaluate(() => {
    const read = FileReader.prototype.readAsDataURL;
    FileReader.prototype.readAsDataURL = function () { FileReader.prototype.readAsDataURL = read; setTimeout(() => this.onerror(), 50); };
  });
  await paste(page, [{ name: "broken.png", type: "image/png", size: 64 }]);
  await reason.filter({ hasText: "broken.png" }).waitFor({ timeout: 5_000 });
  await page.waitForTimeout(500);
  check("the reason of a failed read stays after the reading ends", (await reason.count()) === 1);
  await box.press("ArrowUp");
  await reason.waitFor({ state: "detached", timeout: 5_000 });
  check("a recalled message takes the old reason away", await box.inputValue() === "이 화면을 보세요");
  await box.fill("");

  // 보낸 메시지에는 내부 이름이 아니라 이미지가 보인다.
  const picture = await page.evaluate(() => {
    const canvas = Object.assign(document.createElement("canvas"), { width: 600, height: 400 });
    const context = canvas.getContext("2d");
    context.fillStyle = "steelblue";
    context.fillRect(0, 0, 600, 400);
    return canvas.toDataURL("image/png");
  });
  const threadId = starts[0].threadId;
  gateway.sendAppServerNotification("turn/started", { threadId, turn: { id: "images", status: "inProgress", items: [], error: null, startedAt: 1, completedAt: null, durationMs: null } });
  gateway.sendAppServerNotification("item/completed", { threadId, turnId: "images", item: { type: "userMessage", id: "sent", content: [
    { type: "text", text: "이 화면을 보세요", text_elements: [] }, { type: "image", url: picture }, { type: "localImage", path: "/fixture/shot.png" }] } });
  const message = page.getByTestId("item-user").filter({ hasText: "이 화면을 보세요" }).last();
  // 파일과 보던 위치를 붙인 메시지는 JSON 하나로 간다. 사람이 쓴 글과 붙인 것의 이름만 보인다.
  gateway.sendAppServerNotification("item/completed", { threadId, turnId: "images", item: { type: "userMessage", id: "files", content: [{ type: "text", text_elements: [], text: JSON.stringify({
    instruction: "이 줄을 고쳐 주세요",
    quotedContext: [{ filePath: "src/pay/Retry.kt", sourceKind: "head_worktree", side: "new", startLine: 3, endLine: 8, before: "", selected: "code", after: "", diffExcerpt: "", partial: true, useOriginal: false, feedback: "여기서 두 번 보냅니다" }],
    viewing: { kind: "commit", cwd: "/w", commit: "a".repeat(40) },
  }, null, 2) }] } });
  const withFiles = page.getByTestId("item-user").filter({ hasText: "이 줄을 고쳐 주세요" });
  await withFiles.getByText("Retry.kt:3–8").waitFor({ timeout: 5_000 });
  check("a message with files shows the written text, the files and the notes", (await withFiles.innerText()).includes("여기서 두 번 보냅니다")
    && !(await withFiles.innerText()).includes("instruction"), await withFiles.innerText());
  const image = message.getByTestId("sent-image");
  await image.waitFor({ timeout: 5_000 });
  await message.getByText("이미지 · shot.png").waitFor({ timeout: 5_000 });
  const height = () => image.locator("img").evaluate((element) => element.decode().then(() => element.getBoundingClientRect().height));
  const small = await height();
  if (process.env.SHOT) for (let shot = 0; shot < 3; shot += 1) {
    await page.waitForTimeout(150);
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    writeFileSync(process.env.SHOT, Buffer.from(png, "base64"));
  }
  // 숨은 창에서는 오른쪽 단추가 메뉴 이벤트를 만들지 않으므로 이벤트를 직접 보낸다. 사용자의 클립보드를 쓰지 않게 복사는 가짜이다.
  const copied = await app.evaluate(({ BrowserWindow, Menu }) => {
    const { webContents } = BrowserWindow.getAllWindows()[0];
    const build = Menu.buildFromTemplate, calls = [];
    let template = [];
    Menu.buildFromTemplate = (items) => { template = items; return { popup() {} }; };
    webContents.copyImageAt = (x, y) => { calls.push(x, y); };
    webContents.emit("context-menu", {}, { x: 7, y: 9, hasImageContents: true, isEditable: false, selectionText: "", linkURL: "", misspelledWord: "", dictionarySuggestions: [], editFlags: {} });
    Menu.buildFromTemplate = build;
    template[0]?.click();
    return [...template.map(({ label }) => label), ...calls];
  });
  check("the menu of an image copies it", copied.join() === "이미지 복사,7,9", copied.join());
  await image.click();
  const view = page.getByTestId("picture-view");
  check("a sent image is drawn small and opens large on a click", small === 160 && (await view.locator("img").evaluate((element) => element.decode().then(() => element.getBoundingClientRect().height))) > 300, String(small));
  await page.keyboard.press("Escape");
  await view.waitFor({ state: "detached" });
  check("no internal input name is shown", !/\[(image|localImage)\]/.test(await message.innerText()));
} catch (error) {
  check(`flow finished without error (${String(error).split("\n")[0]})`, false);
} finally {
  const exited = new Promise((resolve) => app.process().once("exit", resolve));
  for (const window of app.windows()) await window.close();
  await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 10_000))]);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(failures.length === 0 ? 0 : 1);
