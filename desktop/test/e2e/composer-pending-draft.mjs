// 일반 텍스트 전송의 응답이 늦어도 새로 작성한 초안을 보존한다. 실제 모델은 호출하지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { APPROVAL_THREAD_LIST_RECORDING, APPROVAL_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-composer-pending-"));
let held;
const sent = [], stopped = [];
const gateway = await startFakeGateway(uniqueTestEndpoint(), [APPROVAL_THREAD_LIST_RECORDING, APPROVAL_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "turn/interrupt") { stopped.push(params.turnId); return { result: {} }; }
    if (method !== "turn/steer" && method !== "turn/start") return;
    assert.equal(method, "turn/steer", "the recording has an active turn");
    assert.ok(held, "only an explicit send may reach the fake Gateway");
    const request = held;
    held = undefined;
    sent.push(params);
    request.entered.resolve();
    return { result: { turnId: params.expectedTurnId }, replyAfter: request.reply.promise };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
let app;
try {
  app = await electron.launch({
    executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
    args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env,
  });
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("approval").waitFor();
  const input = page.getByTestId("composer-input");
  const send = page.getByTestId("composer-send");
  const completed = page.getByTestId("composer-interrupt").and(page.locator(":enabled"));
  const text = "same instruction";
  const scenarios = [
    { name: "untouched sent text is cleared", edits: [], expected: "" },
    { name: "different next draft survives", edits: ["next instruction"], expected: "next instruction" },
    { name: "cleared and retyped text survives", edits: ["", text], expected: text },
    { name: "A → B → A next draft survives", edits: ["temporary revision", text], expected: text },
  ];
  for (const [index, scenario] of scenarios.entries()) {
    await input.fill(text);
    const request = { entered: Promise.withResolvers(), reply: Promise.withResolvers() };
    held = request;
    try {
      await send.click();
      const timeout = setTimeout(() => request.entered.reject(new Error("fake Gateway did not receive the send")), 5_000);
      try { await request.entered.promise; } finally { clearTimeout(timeout); }
      assert.equal(await input.isEnabled(), true, "the next draft can be edited while a send is pending");
      for (const edit of scenario.edits) await input.fill(edit);
      assert.equal(sent.length, index + 1, "editing alone must not submit another message");
      assert.equal(sent[index].input[0].text, text, "the pending request keeps the original text");
    } finally {
      request.reply.resolve();
    }
    // 중단 단추는 요청 중에 비활성화된다. 다시 활성화될 때까지 기다려 응답 후의 초안을 검사한다.
    await completed.waitFor({ timeout: 5_000 });
    assert.equal(await input.inputValue(), scenario.expected, scenario.name);
    console.log("PASS " + scenario.name);
  }
  for (const [name, elsewhere] of [["another input", true], ["the composer", false]]) {
    await input.fill(text);
    const request = { entered: Promise.withResolvers(), reply: Promise.withResolvers() };
    held = request;
    await send.click();
    await request.entered.promise;
    if (elsewhere) {
      await page.keyboard.press("ControlOrMeta+f");
      await page.getByTestId("find-input").fill("typed elsewhere");
    }
    request.reply.resolve();
    await completed.waitFor({ timeout: 5_000 });
    await page.waitForTimeout(200);
    const focused = await page.evaluate(() => document.activeElement?.getAttribute("data-testid"));
    assert.equal(focused, elsewhere ? "find-input" : "composer-input", "a late send reply keeps the focus on " + name);
    if (elsewhere) await page.keyboard.press("Escape");
    console.log("PASS a late send reply keeps the focus on " + name);
  }

  // Esc 를 두 번 누르면 진행 중인 턴을 멈춘다. 한 번으로는 멈추지 않고, 쓰던 글은 남는다.
  await input.fill("/th");
  await page.getByTestId("slash-command-list").waitFor();
  await input.press("Escape");
  await page.getByTestId("slash-command-list").waitFor({ state: "detached" });
  const armed = page.getByTestId("composer-interrupt").getByText("Esc 한 번 더", { exact: true });
  assert.equal(await armed.count(), 0, "a key that closes the list does not count");
  await input.press("Escape");
  await armed.waitFor();
  await armed.waitFor({ state: "detached", timeout: 5_000 });
  await page.keyboard.press("ControlOrMeta+f");
  await page.getByTestId("find-input").press("Escape");
  await page.getByTestId("find-input").waitFor({ state: "detached" });
  assert.equal(await armed.count(), 0, "a key that closes the find bar does not count");
  await input.evaluate((element) => {
    for (const extra of [{ repeat: true }, { isComposing: true }]) element.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true, ...extra }));
  });
  await page.locator(".workspace-body").evaluate((element) => {
    element.classList.add("with-maximized-panel");
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    element.classList.remove("with-maximized-panel");
  });
  await page.waitForTimeout(200);
  assert.equal(await armed.count(), 0, "a held key, a key of the input method, and a key over a hidden conversation do not count");
  // 대화의 글을 눌러 입력창을 떠나도 된다.
  await page.locator(".user-message").last().click();
  assert.notEqual(await page.evaluate(() => document.activeElement?.getAttribute("data-testid")), "composer-input");
  await page.keyboard.press("Escape");
  await armed.waitFor();
  assert.deepEqual(stopped, [], "a late second key starts again");
  await page.keyboard.press("Escape");
  await armed.waitFor({ state: "detached" });
  await completed.waitFor({ timeout: 5_000 });
  assert.deepEqual(stopped, [sent[0].expectedTurnId]);
  assert.equal(await input.inputValue(), "/th", "the draft stays");
  console.log("PASS two Escape keys stop the running turn");
} finally {
  held?.reply.resolve();
  if (app) await app.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
