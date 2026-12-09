const assert = require("node:assert/strict");
const { once } = require("node:events");
const { createServer } = require("node:http");
const { app } = require("electron");

app.setPath("userData", process.env.AKRA_E2E_USER_DATA);
const { DelegatedChatWindow } = require("../../out/delegated-chat-qa/window.cjs");
const { createDelegatedChatPage, delegatedChatDiagnostic } = require("../../out/delegated-chat-qa/page.cjs");

const SECRETS = ["FIXTURE-MESSAGE-TEXT", "fixture-bearer-token", "0f8fad5b-d9cb-469f-a165-70867728950e"];
const html = `<!doctype html><title>Delegated chat fixture</title>
<main><a href="/c/${SECRETS[2]}">chat</a>
<div data-message-author-role="user" data-token="${SECRETS[1]}">${SECRETS[0]}</div>
<form><div id="prompt-textarea" contenteditable="true" style="min-height:40px"></div>
<button type="button" data-testid="send-button">Send</button><button type="button" data-testid="stop-button" disabled hidden>Stop</button></form></main>`;
const site = createServer((_request, response) => {
  response.writeHead(200, { "content-type": "text/html" });
  response.end(html);
});
const deadline = setTimeout(() => { console.error("Delegated chat view fixture timed out"); app.exit(1); }, 45_000);

async function run() {
  site.listen(0, "127.0.0.1");
  await once(site, "listening");
  const fixture = `http://127.0.0.1:${site.address().port}/`;
  await app.whenReady();
  const window = new DelegatedChatWindow();
  const contents = window.getContents();
  await contents.loadURL(fixture);
  const measure = () => contents.executeJavaScript(`({ width: innerWidth, height: innerHeight, focused: document.hasFocus(),
    send: document.querySelector('[data-testid="send-button"]').getBoundingClientRect().width > 0 })`);
  console.log("hidden view before emulation", JSON.stringify(await measure()));

  // The view has `devTools: false`. focus() attaches webContents.debugger; it throws if that is refused.
  const page = createDelegatedChatPage(window);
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
