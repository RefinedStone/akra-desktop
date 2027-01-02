import assert from "node:assert/strict";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { app, BaseWindow, powerMonitor, session } from "electron";

import { DELEGATED_CHAT_PARTITION, DelegatedChatWindow } from "../../src/main/delegatedChatWindow.ts";
import { sampleGoalPage } from "../../src/main/goalPageActivity.ts";
import { createDelegatedChatPage } from "../../src/main/delegatedChatPage.ts";

const temp = mkdtempSync(join(tmpdir(), "akra-chat-window-"));
app.setPath("userData", temp);
const url = "https://chatgpt.com/";
const timer = setTimeout(() => app.exit(1), 12_000);
void app.whenReady().then(async () => {
  const partition = session.fromPartition(DELEGATED_CHAT_PARTITION);
  assert.notEqual(partition, session.defaultSession);
  const requested = [];
  // All fixture requests, including any unexpected navigation, terminate in this handler.
  partition.protocol.handle("https", (request) => {
    requested.push(request.url);
    if (request.url === "https://chatgpt.com/api/auth/session") return Response.json({ account: { id: "fixture-account" } });
    return new Response(`<!doctype html><title>Login fixture</title><button id="login">Login</button><textarea id="fixture-input"></textarea>
      <a id="escape" href="https://outside.fixture.invalid/">outside</a>`, {
      headers: { "Content-Type": "text/html" },
    });
  });
  const host = new DelegatedChatWindow(url);
  try {
    const contents = host.getContents();
    const window = BaseWindow.getAllWindows()[0];
    assert.equal(window.isVisible(), false);
    assert.equal(contents.session, partition);
    if (!process.argv.includes("--manual-fixture")) {
      host.watchPowerTransitions(powerMonitor);
      await contents.loadURL(url);
      const page = createDelegatedChatPage(host);
      assert.equal(await page.url(), url);
      assert.equal(await page.evaluate(() => document.title), "Login fixture");
      assert.equal(await contents.executeJavaScript(`typeof window.akra + "," + typeof require`), "undefined,undefined");
      assert.equal(await contents.executeJavaScript(`Notification.requestPermission()`), "denied");
      assert.equal(await contents.executeJavaScript(`window.open("https://outside.fixture.invalid/") === null`), true);
      const blocked = once(contents, "will-frame-navigate");
      await contents.executeJavaScript(`document.getElementById("escape").click()`);
      await blocked;
      assert.equal(await page.url(), url);
      await page.evaluate(() => {
        document.body.insertAdjacentHTML("beforeend", `<article data-message-author-role="user">[fixture]</article>
          <div id="prompt-textarea" class="ProseMirror" contenteditable="true">
            <p data-empty-paragraph data-placeholder="hint"><span class="ProseMirror-widget" data-cumberbatch
              inert aria-hidden="true" contenteditable="false"><span>suggestion</span></span><br></p>
          </div>`);
      });
      const probe = () => page.evaluate(sampleGoalPage, { marker: "[fixture]", url });
      assert.equal((await probe()).draft, false);
      await page.evaluate(() => document.querySelector("#prompt-textarea p").prepend("typed"));
      assert.equal((await probe()).draft, true);
      assert.equal(await page.evaluate(() => document.querySelector("#prompt-textarea p").textContent), "typedsuggestion");
      // The page reads its own account and clicks in one task (#3787).
      const click = () => { document.title = "Stopped " + location.pathname; return { clicked: true }; };
      const permit = (signal = new AbortController().signal) => ({ signal, expiresAtMs: Date.now() + 5_000 });
      assert.equal(page.evaluateBoundStop, undefined, "a page without an account cannot stop");
      const other = createDelegatedChatPage(host, "other-account");
      assert.deepEqual(await other.evaluateBoundStop(click, {}, permit()), { clicked: false });
      const owned = createDelegatedChatPage(host, "fixture-account");
      const revoked = new AbortController();
      const late = owned.evaluateBoundStop(click, {}, permit(revoked.signal));
      revoked.abort();
      assert.deepEqual(await late, { clicked: false });
      await assert.rejects(owned.evaluateBoundStop(click, {}, permit(revoked.signal)), /chat_stop_revoked/);
      assert.equal(await page.evaluate(() => document.title), "Login fixture");
      assert.deepEqual(await owned.evaluateBoundStop(click, {}, permit()), { clicked: true });
      assert.equal(await page.evaluate(() => document.title), "Stopped /");
      await page.evaluate(() => document.querySelector("#fixture-input").focus());
      await page.insertText("first generation");
      powerMonitor.emit("lock-screen");
      await assert.rejects(async () => page.insertText("stale input"), /chat_manual_action/);
      const currentPage = createDelegatedChatPage(host);
      assert.equal(await currentPage.evaluate(() => document.querySelector("#fixture-input").value), "first generation");
      assert.equal(window.isVisible(), false);
      host.close();
      await assert.rejects(async () => currentPage.url(), /chat_manual_action/);
      console.log("Delegated chat hidden Electron view passed");
      return;
    }
    const loaded = once(contents, "did-finish-load");
    assert.equal(await host.openForManualUse(), true, "manual window opening");
    await loaded;
    assert.equal(window.isVisible(), true, "manual view visible");
    assert.equal(host.isManual, true, "manual mode active");
    assert.equal(await contents.executeJavaScript(`document.title`), "Login fixture");
    assert.equal(await contents.executeJavaScript(`typeof window.akra + "," + typeof require`), "undefined,undefined");
    assert.equal(await contents.executeJavaScript(`Notification.requestPermission()`), "denied");
    // Manual sign-in may open a social sign-in popup in the same partition.
    const created = once(contents, "did-create-window");
    assert.equal(await contents.executeJavaScript(`window.open("https://outside.fixture.invalid/popup") !== null`), true, "manual popup opened");
    const [popup] = await created;
    assert.equal(popup.webContents.session, partition);
    // Manual sign-in may also leave the chat origin for an identity provider.
    const signIn = once(contents, "did-finish-load");
    await contents.executeJavaScript(`document.getElementById("escape").click()`);
    await signIn;
    assert.equal(contents.getURL(), "https://outside.fixture.invalid/");
    window.close();
    assert.equal(window.isVisible(), false);
    assert.equal(host.isManual, false);
    assert.equal(contents.isDestroyed(), false);
    assert.equal(popup.isDestroyed(), true, "manual popup closed");
    // Automation stays on the chat origin and opens no popups.
    await contents.loadURL(url);
    assert.equal(await contents.executeJavaScript(`window.open("https://outside.fixture.invalid/") === null`), true);
    const blocked = once(contents, "will-frame-navigate");
    await contents.executeJavaScript(`document.getElementById("escape").click()`);
    await blocked;
    assert.equal(contents.getURL(), url);
    console.log("Delegated chat Electron fixture passed");
  } finally {
    host.close();
  }
}).then(() => app.exit(0), (error) => {
  console.error(error);
  app.exit(1);
});
app.on("quit", () => {
  clearTimeout(timer);
  try { rmSync(temp, { recursive: true, force: true }); } catch {}
});
