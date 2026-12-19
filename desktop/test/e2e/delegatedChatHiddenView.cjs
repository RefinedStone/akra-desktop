const assert = require("node:assert/strict");
const { once } = require("node:events");
const { mkdir } = require("node:fs/promises");
const { createServer } = require("node:http");
const { join } = require("node:path");
const { app, powerMonitor } = require("electron");

app.setPath("userData", process.env.AKRA_E2E_USER_DATA);
const { DelegatedChatWindow } = require("../../out/delegated-chat-qa/window.cjs");
const { createDelegatedChatPage, delegatedChatDiagnostic } = require("../../out/delegated-chat-qa/page.cjs");

const SECRETS = ["FIXTURE-MESSAGE-TEXT", "fixture-bearer-token", "0f8fad5b-d9cb-469f-a165-70867728950e"];
const html = `<!doctype html><title>Delegated chat fixture</title>
<main><a href="/c/${SECRETS[2]}">chat</a>
<div data-message-author-role="user" data-token="${SECRETS[1]}">${SECRETS[0]}</div>
<form><div id="prompt-textarea" contenteditable="true" style="min-height:40px"></div>
<button type="button" data-testid="send-button">Send</button><button type="button" data-testid="stop-button" disabled hidden>Stop</button></form></main>`;
const temporaryUrl = "https://chatgpt.com/?temporary-chat=true";
const temporaryConversationUrl = "https://chatgpt.com/c/00000000-0000-4000-8000-000000000001?temporary-chat=true";
const temporaryFixture = `<!doctype html><title>Offline temporary chat fixture</title>
<main></main>
<form>
  <div id="prompt-textarea" contenteditable="true" style="min-height:40px"></div>
  <button type="button" data-testid="send-button">Send</button>
</form>
<script>
  const main = document.querySelector("main");
  const composer = document.querySelector("#prompt-textarea");
  const send = document.querySelector('[data-testid="send-button"]');
  send.addEventListener("click", (event) => {
    if (!event.isTrusted) return;
    const user = document.createElement("div");
    user.dataset.messageAuthorRole = "user";
    user.textContent = composer.innerText;
    main.append(user);
    composer.replaceChildren();
    history.pushState(null, "", ${JSON.stringify(temporaryConversationUrl)});
    const approval = document.createElement("section");
    approval.setAttribute("role", "alert");
    approval.innerHTML = "<p>Allow ChatGPT to use Fixture App?</p>" +
      "<p>ChatGPT will call Fixture App's status tool.</p>";
    for (const [label, answer] of [["Allow once", "fixture allowed"], ["Deny", "fixture denied"]]) {
      const button = document.createElement("button");
      button.textContent = label;
      button.addEventListener("click", (choice) => {
        if (!choice.isTrusted) return;
        approval.remove();
        const message = document.createElement("article");
        message.dataset.testid = "conversation-turn-2";
        message.innerHTML = label === "Allow once"
          ? '<div data-content-search-unit-key="fixture-assistant">' +
            '<h4 data-conversation-role="assistant" style="display:none">Heading</h4>' +
            '<div data-markdown-text-style="assistant-message"></div></div>' +
            '<div class="turn-action-controls"><button aria-label="복사">Copy</button></div>'
          : '<div data-message-author-role="assistant"><div class="markdown"></div></div>' +
            '<button data-testid="copy-turn-action-button">Copy</button>';
        message.querySelector('[data-markdown-text-style="assistant-message"],.markdown').textContent = answer;
        main.append(message);
      });
      approval.append(button);
    }
    main.append(approval);
  });
</script>`;
const site = createServer((_request, response) => {
  response.writeHead(200, { "content-type": "text/html" });
  response.end(html);
});
const deadline = setTimeout(() => { console.error("Delegated chat view fixture timed out"); app.exit(1); }, 45_000);

async function testTemporaryChat(page, contents) {
  // The HTTPS handler belongs to this isolated test partition. Every request ends locally.
  const protocol = contents.session.protocol;
  protocol.handle("https", request => request.url === temporaryUrl
    ? new Response(temporaryFixture, { headers: { "content-type": "text/html; charset=utf-8",
      "content-security-policy": "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'" } })
    : new Response(null, { status: 404 }));
  const { acquireHostLease, ChatSessionService } = await import("akra-tunnel-core/chat");
  const home = join(process.env.AKRA_E2E_USER_DATA, "temporary-chat-core");
  await mkdir(home, { recursive: true });
  const lease = await acquireHostLease(home);
  assert.ok(lease);
  try {
    const service = new ChatSessionService({
      home, lease, pageFor: () => page, inputDrivenFrames: true, settleMs: 0,
    });
    for (const [decision, answer] of [["allow_once", "fixture allowed"], ["deny", "fixture denied"]]) {
      const request = { requestId: decision, session: { mode: "temporary" }, maxResumes: 0, instruction: "Offline fixture" };
      assert.equal((await service.submit(request)).delivery, "host_acknowledged");
      assert.equal((await service.submit(request)).delivery, "host_acknowledged");
      assert.equal(await page.url(), temporaryConversationUrl);
      const pending = await service.observe(request.requestId);
      assert.equal(pending.phase, "blocked");
      assert.equal(pending.reason, "approval");
      assert.equal(pending.approval.app, "Fixture App");
      const choice = await service.resolveApproval(request.requestId, { cardId: pending.approval.id, decision });
      assert.equal(choice.clicked, true);
      assert.equal((await service.observe(request.requestId)).phase, "complete");
      const result = await service.readResultEvidence(request.requestId);
      assert.ok(result);
      assert.equal(result.text, answer);
      assert.ok(result.marker);
      const diagnostic = await contents.executeJavaScriptInIsolatedWorld(1001, [{ code: `(${delegatedChatDiagnostic.toString()})()` }]);
      assert.equal(diagnostic.selectors.assistant.visible, 1);
      assert.equal((await service.resolveApproval(request.requestId, { cardId: pending.approval.id, decision })).clicked, false);
      const userTurns = await contents.executeJavaScript('document.querySelectorAll("[data-message-author-role=user]").length');
      assert.equal(userTurns, 1);
    }
    console.log("delegated temporary chat: trusted submit, approval decisions and result read passed");
  } finally {
    await lease.release();
  }
}

async function run() {
  site.listen(0, "127.0.0.1");
  await once(site, "listening");
  const fixture = `http://127.0.0.1:${site.address().port}/`;
  await app.whenReady();
  const window = new DelegatedChatWindow();
  window.watchPowerTransitions(powerMonitor);
  const contents = window.getContents();
  await contents.loadURL(fixture);
  const measure = () => contents.executeJavaScript(`({ width: innerWidth, height: innerHeight, focused: document.hasFocus(),
    send: document.querySelector('[data-testid="send-button"]').getBoundingClientRect().width > 0 })`);
  console.log("hidden view before emulation", JSON.stringify(await measure()));

  // The view has `devTools: false`. focus() attaches webContents.debugger; it throws if that is refused.
  let page = createDelegatedChatPage(window);
  await page.focus();
  assert.equal(page.cdp.isAttached(), true, "webContents.debugger attaches to a devTools: false view");
  assert.deepEqual(await measure(), { width: 1000, height: 780, focused: true, send: true });

  const diagnostic = await contents.executeJavaScriptInIsolatedWorld(1001, [{ code: `(${delegatedChatDiagnostic.toString()})()` }]);
  assert.deepEqual(diagnostic.viewport, { width: 1000, height: 780 });
  assert.deepEqual(diagnostic.selectors.send, { count: 1, visible: 1, enabled: 1 });
  assert.deepEqual(diagnostic.selectors.stop, { count: 1, visible: 0, enabled: 0 });
  assert.deepEqual(diagnostic.selectors.composer, { count: 1, visible: 1, enabled: 1 });
  assert.equal(diagnostic.selectors.user.count, 1);
  const serialized = JSON.stringify(diagnostic);
  for (const secret of [...SECRETS, "127.0.0.1"]) assert.ok(!serialized.includes(secret), "diagnostic holds no page content");

  // A new document must work again after the next focus().
  await contents.loadURL(fixture + "?next");
  console.log("hidden view after a new document", JSON.stringify(await measure()));
  await page.focus();
  assert.deepEqual(await measure(), { width: 1000, height: 780, focused: true, send: true });

  await contents.executeJavaScript(`document.getElementById("prompt-textarea").textContent = "fixture draft"`);
  for (const event of ["lock-screen", "unlock-screen", "suspend", "resume"]) {
    const interrupted = assert.rejects(page.focus(), /chat_manual_action/, event);
    powerMonitor.emit(event);
    await interrupted;
    assert.throws(() => page.url(), /chat_manual_action/, event);
    page = createDelegatedChatPage(window);
    assert.equal(page.url(), fixture + "?next");
    assert.equal(await contents.executeJavaScript(`document.getElementById("prompt-textarea").textContent`), "fixture draft");
  }
  console.log("delegated chat power transitions: existing page rejected, room and draft preserved");

  await testTemporaryChat(page, contents);
  window.close();
  assert.equal(contents.isDestroyed() || !contents.debugger.isAttached(), true);
  console.log("delegated chat hidden view: ok");
}

function finish(code) {
  clearTimeout(deadline);
  site.close();
  app.exit(code);
}
run().then(() => finish(0), (error) => { console.error(error); finish(1); });
