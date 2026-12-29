// 화면 시험: dot 과의 대화에서 읽고 쓰는 흐름이다. 글이 30개인 방을 가짜 Gateway 에서 읽는다. 실제 클라우드는 쓰지 않는다.
// 위의 글을 읽는 동안 새 글이 와도 그 자리에 있고, 읽기가 실패해도 대화가 남는다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { _electron as electron } from "playwright-core";
import { APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";
import { acceptConfirms } from "./fixtures/confirm.mjs";

const root = resolve(import.meta.dirname, "../..");
const answer = "PR 세 개를 확인했습니다.\n\n- `#1` 병합 가능\n- `#2` 병합 가능\n- `#3` 은 Windows 작업이 실패했습니다.\n\n다시 돌릴까요?";
const ask = (i) => `PR 상태를 확인해 주세요. (${String(i).padStart(2, "0")})`;
const dotMessages = Array.from({ length: 30 }, (_, i) => ({ id: `m${i}`, createdAt: new Date(Date.UTC(2026, 10, 13, 1, i * 7)).toISOString(),
  author: i % 3 ? "Mika" : "Me", fromDot: i % 3 !== 0, text: [ask(i), "확인해 볼게요.", answer][i % 3] }));
const dots = [{ id: "dot-1", displayName: "Mika", status: "active", kind: "orbit", paused: false, rootThreadId: null, messagingRoomId: "room-1" }];
let readError, sendError, sends = 0;
const sentByAkra = ["m27"];
let holdThrows;
const gateway = await startFakeGateway(uniqueTestEndpoint(), [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING], {
  hosts: ["cloud"], dots, dotMessages, dotSentByAkra: sentByAkra, beforeDotThrows: () => holdThrows?.(), chats: [], dotMessagesError: () => readError, beforeDotSend() {
    sends += 1;
    if (!sendError) return;
    // 접수했지만 답이 오지 않았다.
    dotMessages.push({ id: "lost", createdAt: "2026-11-14T02:10:00Z", author: "Me", fromDot: false, text: "한 번 더요." });
    return Promise.reject(sendError);
  },
});
const userData = await mkdtemp(join(tmpdir(), "akra-dot-chat-"));
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData, AKRA_HOME: userData };
delete env.ELECTRON_RUN_AS_NODE;
const app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  await acceptConfirms(page);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByRole("button", { name: "검색과 명령" }).click();
  await page.getByTestId("palette").getByText("Dots 켜기 / 끄기").click();
  await page.getByTestId("remote-dot-entry").first().click();
  const chat = page.getByTestId("dot-chat"), messages = page.getByTestId("dot-message"), input = page.getByTestId("dot-composer-input");
  await messages.nth(29).waitFor();
  const atEnd = () => page.waitForFunction(() => { const view = document.querySelector("[data-testid=dot-chat]"); return view.scrollHeight - view.scrollTop - view.clientHeight < 2; });
  await atEnd();
  await page.getByText("최근 글 30개까지 보입니다.").waitFor();
  // 내 이름으로 간 글 가운데 Akra 가 보낸 것만 표시한다.
  const byAkra = page.getByTestId("dot-sent-by-akra");
  await byAkra.waitFor();
  assert.ok((await messages.filter({ has: byAkra }).innerText()).includes(ask(27)));
  assert.equal((await byAkra.innerText()).trim(), "· Akra 가 보냄");

  await page.getByTestId("dot-allow-send").click();
  await page.waitForFunction(() => document.activeElement?.dataset.testid === "dot-composer-input");
  const oneLine = (await input.boundingBox()).height;
  await page.keyboard.insertText("지금 상태는요?\n그리고 #3 도\n봐 주세요.");
  assert.ok((await input.boundingBox()).height > oneLine, "the input grows with its lines");
  assert.ok(await input.evaluate((field) => field.scrollHeight <= field.clientHeight), "every line is in view");
  await atEnd();
  console.log("PASS the person can write at once, and the input shows every line");

  await page.getByTestId("dot-composer-send").click();
  await page.getByTestId("dot-typing").waitFor();
  await atEnd();
  const reading = messages.filter({ hasText: ask(15) });
  await reading.evaluate((row) => { row.scrollIntoView({ block: "start" }); });
  const place = (await reading.boundingBox()).y;
  const toEnd = page.getByTestId("dot-view").getByRole("button", { name: "맨 아래로" });
  await toEnd.waitFor();
  // 새 글이 온 만큼 앞의 글이 방에서 빠진다.
  await messages.filter({ hasText: "On it." }).waitFor({ timeout: 15_000 });
  assert.equal(await messages.filter({ hasText: ask(0) }).count(), 0);
  assert.ok(Math.abs((await reading.boundingBox()).y - place) < 2, "new messages leave the place that the person reads");
  await toEnd.click();
  await atEnd();
  await toEnd.waitFor({ state: "detached" });
  // 빠진 글과 새 글의 높이가 같아서 대화의 크기가 그대로이다.
  await page.getByTestId("dot-typing").waitFor({ state: "detached" });
  gateway.setDotLiveState(true, true);
  await page.getByTestId("dot-typing").waitFor();
  dotMessages.push({ id: "same", createdAt: "2026-11-14T02:05:00Z", author: "Me", fromDot: false, text: ask(33) });
  await messages.filter({ hasText: ask(33) }).waitFor({ timeout: 15_000 });
  await atEnd();
  // 일하는 동안 방을 되풀이해 읽는다. 앞의 읽기가 물은 장부의 답이 뒤의 답보다 늦게 와도 표시를 지우지 않는다.
  let release;
  await new Promise((asked) => {
    holdThrows = () => { holdThrows = undefined; asked(); return new Promise((resolve) => { release = resolve; }); };
  });
  sentByAkra.push("m21");
  await byAkra.nth(1).waitFor();
  release();
  await page.waitForTimeout(300);
  assert.equal(await byAkra.count(), 2, "a late answer of the ledger does not remove a mark");
  gateway.setDotLiveState(true, false);
  await page.getByTestId("dot-typing").waitFor({ state: "detached" });
  console.log("PASS new messages do not move the person who reads above, and follow at the end");

  // 답이 끝난 뒤의 두 번째 읽기가 지나간 다음에 실패하게 한다.
  await page.waitForTimeout(2_000);
  readError = "the dots room messages request failed (HTTP 502)";
  sendError = "the dots send message request failed (exit code: 28)";
  await input.fill("한 번 더요.");
  await input.press("Enter");
  await page.getByRole("alert").filter({ hasText: "보냈는지 확인하지 못했습니다. 접수됐으면 위의 대화에 나타납니다. 다시 보내면 같은 글이 두 번 갈 수 있습니다" }).waitFor();
  await page.getByTestId("dot-read-problem").filter({ hasText: "새 글을 읽지 못했습니다" }).waitFor();
  assert.equal(await messages.count(), 30, "a failed read keeps the conversation");
  assert.equal(await input.inputValue(), "한 번 더요.");
  readError = undefined;
  await page.getByTestId("dot-refresh").click();
  await page.getByTestId("dot-read-problem").waitFor({ state: "detached" });
  await messages.filter({ hasText: "한 번 더요." }).waitFor();
  console.log("PASS a failed read or send keeps the conversation and the text");

  sendError = undefined;
  const sendsBefore = sends;
  await input.fill("가".repeat(8_002));
  await page.getByTestId("dot-too-long").filter({ hasText: "2자를 줄이거나 나누어 보내세요." }).waitFor();
  assert.ok(await page.getByTestId("dot-composer-send").isDisabled());
  await input.press("Enter");
  await page.waitForTimeout(300);
  assert.deepEqual([(await input.inputValue()).length, sends], [8_002, sendsBefore], "the text stays and is not sent");
  await input.press("Backspace");
  await input.press("Backspace");
  await page.getByTestId("dot-too-long").waitFor({ state: "detached" });
  await input.press("Enter");
  await page.waitForFunction(() => document.querySelector('[data-testid="dot-composer-input"]').value === "");
  assert.equal(sends, sendsBefore + 1);
  console.log("PASS a text that is too long says how much to cut before it is sent");
} finally {
  await app.close().catch(() => undefined);
  await gateway.close();
  await rm(userData, { recursive: true, force: true });
}
