// Kills the real Web Host process right before and right after the send click and the approval click (#3535).
// The page is synthetic and lives in this process. A request of the page blocks its renderer, so each kill
// lands at one exact point. No account, no chatgpt.com, no visible window.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, realpath, rename, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { WebSocketServer } from "ws";
import { selectChatHome } from "akra-tunnel-core/chat";

const electron = createRequire(import.meta.url)("electron");
const entry = fileURLToPath(new URL("webHostWithFakeSite.cjs", import.meta.url));
const root = await mkdtemp(join(await realpath(tmpdir()), "akra-web-host-kill-"));
const endpoint = process.platform === "win32" ? "\\\\.\\pipe\\akra-web-host-kill-" + process.pid : join(root, "gateway.sock");
const ACCOUNT = "fixture-account";
const CHAT = "/c/00000000-0000-4000-8000-000000000001";

/** What the site has: one conversation with at most one approval card for its last message. */
let site;
/** `typed`, `sent`, `pressed` or `clicked`: the page event at which the Web Host dies. */
let killAt;
let host;
let profile;
const reset = () => { site = { messages: [], clicks: [], card: false, answer: "" }; };

const page = () => `<!doctype html><title>Offline fixture</title><main></main>
<form><div id="prompt-textarea" contenteditable="true" style="min-height:40px"></div>
<button type="button" data-testid="send-button">Send</button></form>
<script>
  const site = ${JSON.stringify(site).replaceAll("<", "\\u003c")};
  const main = document.querySelector("main"), composer = document.querySelector("#prompt-textarea");
  const tell = (event, body) => {
    const request = new XMLHttpRequest();
    request.open("POST", "/fixture/" + event, false);
    request.send(body ?? "");
    Object.assign(site, JSON.parse(request.responseText));
  };
  function draw() {
    if (location.pathname !== ${JSON.stringify(CHAT)}) return;
    main.replaceChildren(...site.messages.map(text => {
      const user = document.createElement("div");
      user.dataset.messageAuthorRole = "user";
      user.textContent = text;
      return user;
    }));
    if (site.answer) main.insertAdjacentHTML("beforeend", '<article data-testid="conversation-turn-2">' +
      '<div data-message-author-role="assistant"><div class="markdown">' + site.answer + '</div></div>' +
      '<button data-testid="copy-turn-action-button">Copy</button></article>');
    if (!site.card) return;
    const card = document.createElement("section");
    card.setAttribute("role", "alert");
    card.innerHTML = "<p>Allow ChatGPT to use Fixture App?</p><p>ChatGPT will call Fixture App's status tool.</p>";
    for (const label of ["Allow once", "Deny"]) {
      const button = document.createElement("button");
      button.textContent = label;
      button.addEventListener("mousedown", event => event.isTrusted && tell("pressed"));
      button.addEventListener("click", event => {
        if (!event.isTrusted) return;
        tell("clicked", label);
        draw();
      });
      card.append(button);
    }
    main.append(card);
  }
  let typed = false;
  composer.addEventListener("input", () => { if (!typed) { typed = true; tell("typed"); } });
  document.querySelector('[data-testid="send-button"]').addEventListener("click", event => {
    if (!event.isTrusted) return;
    const text = composer.innerText;
    composer.replaceChildren();
    history.pushState(null, "", ${JSON.stringify(CHAT)});
    tell("sent", text);
    draw();
  });
  draw();
</script>`;

const web = createServer(async (request, response) => {
  let body = "";
  for await (const chunk of request) body += chunk;
  const event = request.url.match(/^\/fixture\/(\w+)$/)?.[1];
  if (event === "sent") Object.assign(site, { messages: [...site.messages, body], card: true });
  if (event === "clicked") Object.assign(site, { clicks: [...site.clicks, body], card: false, answer: "fixture " + body });
  if (event && event === killAt) {
    // No reply: the renderer waits here until its process is gone.
    killAt = undefined;
    host.child.kill("SIGKILL");
    return;
  }
  const json = event ? site : request.url === "/api/auth/session"
    ? { user: { id: "fixture" }, accessToken: "fixture", account: { id: ACCOUNT } } : undefined;
  response.writeHead(200, { "content-type": json ? "application/json" : "text/html; charset=utf-8" });
  response.end(json ? JSON.stringify(json) : page());
});
web.listen(0, "127.0.0.1");
await once(web, "listening");

// The Gateway side of the reverse connection.
const daemon = createServer();
const sockets = new WebSocketServer({ server: daemon });
let driver;
let generation = 0;
let nextId = 0;
const replies = new Map();
daemon.listen(endpoint);
await once(daemon, "listening");
sockets.on("connection", socket => {
  socket.on("close", () => { if (driver === socket) driver = undefined; });
  socket.on("message", raw => {
    const message = JSON.parse(raw.toString());
    if (message.method === "akra/delegationDriver/register") {
      driver = socket;
      socket.send(JSON.stringify({ jsonrpc: "2.0", id: message.id, result: { protocolVersion: 1, generation: String(++generation) } }));
    } else if (!message.method) {
      replies.get(message.id)?.(message);
      replies.delete(message.id);
    }
  });
});

async function until(what, read) {
  for (const end = Date.now() + 30_000; Date.now() < end; await setTimeout(100)) {
    const value = await read();
    if (value) return value;
  }
  throw new Error("timeout: " + what);
}

async function call(method, params) {
  await until("the Web Host registers", () => driver);
  const id = "fixture-" + ++nextId;
  const reply = new Promise(resolve => replies.set(id, resolve));
  driver.send(JSON.stringify({ jsonrpc: "2.0", id, method: "akra/delegationDriver/" + method, params }));
  const message = await Promise.race([reply, setTimeout(20_000, undefined, { ref: false })]);
  assert.ok(message, method + " got no reply");
  if (message.error) throw new Error(message.error.message);
  return message.result;
}

async function launch() {
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) =>
    !["ELECTRON_RUN_AS_NODE", "ELECTRON_RENDERER_URL", "NODE_OPTIONS", "AKRA_DESKTOP_TUNNEL_RECEIPT"].includes(key.toUpperCase())));
  const child = spawn(electron, [entry, "--akra-web-host"], {
    windowsHide: true, stdio: ["ignore", "ignore", "inherit", "ipc"],
    env: { ...env, AKRA_FIXTURE_SITE: `http://127.0.0.1:${web.address().port}/`, AKRA_WEB_HOST_DESKTOP_DATA: join(profile, "desktop-data"),
      AKRA_HOME: join(profile, "akra"), AKRA_TUNNEL_HOME: join(profile, "tunnel"), AKRA_GATEWAY_ENDPOINT: endpoint },
  });
  host = { child, exit: once(child, "exit") };
  const [ready] = await Promise.race([once(child, "message"), host.exit.then(([code]) => { throw new Error("Web Host exited " + code); })]);
  assert.deepEqual(ready, { status: "ready" });
}

const job = (jobId, session = { mode: "new" }) => ({ jobId, instruction: "Offline fixture", session, maxResumes: 1,
  expectedAccountId: ACCOUNT, requireAccountMatch: true });
const observe = jobId => call("observe", { jobId });
/** Long enough for a repeated send or click to reach the page. */
const settled = jobId => setTimeout(2_500).then(() => observe(jobId));

/** Sends the job and waits until the Web Host dies at `point`. A new Web Host then takes the same profile. */
async function killedAt(point, action) {
  killAt = point;
  await action().catch(() => undefined);
  await until("the page reaches " + point, () => killAt === undefined);
  await host.exit;
  await until("the old connection closes", () => !driver);
  await launch();
}

async function stopHost() {
  host?.child.kill("SIGKILL");
  await host?.exit;
}

/** A new profile. Its journal is where Desktop puts it, and nothing else writes there. */
async function fresh(point) {
  await stopHost();
  reset();
  profile = join(root, point);
  const journal = await selectChatHome({ sourceHome: join(profile, "tunnel"),
    destinationHome: join(profile, "desktop-data", "chat-host"), renameNoReplace: rename });
  await journal.lease.release();
  await launch();
  return "kill-" + point;
}

const NEW = { mode: "new" };
const CONTINUE = { mode: "continue", chatUrl: "https://chatgpt.com" + CHAT };

try {
  for (const session of [NEW, CONTINUE]) {
    // Before the click the journal has no send attempt, so the request is proved unsent. It is not sent again.
    let jobId = await fresh("typed-" + session.mode);
    await killedAt("typed", () => call("submit", job(jobId, session)));
    assert.equal((await observe(jobId)).delivery, "not_sent");
    await call("submit", job(jobId, session));
    assert.equal((await settled(jobId)).delivery, "not_sent");
    assert.equal(site.messages.length, 0);

    // After the click only the page can prove the message. A new chat had no address yet, so it stays unknown.
    jobId = await fresh("sent-" + session.mode);
    await killedAt("sent", () => call("submit", job(jobId, session)));
    const delivery = session === NEW ? "uncertain" : "observed";
    assert.equal((await observe(jobId)).delivery, delivery);
    await call("submit", job(jobId, session));
    assert.equal((await settled(jobId)).delivery, delivery);
    assert.equal(site.messages.length, 1);
  }
  for (const [point, clicks, phase] of [["pressed", 0, "blocked"], ["clicked", 1, "complete"]]) {
    const jobId = await fresh(point);
    await call("submit", job(jobId, NEW));
    const card = await until("the approval card", async () => (await observe(jobId)).approval);
    const choice = { jobId, cardId: card.id, decision: "allow_once", expectedAccountId: ACCOUNT };
    await killedAt(point, () => call("resolveApproval", choice));
    const seen = await observe(jobId);
    assert.deepEqual([seen.delivery, seen.phase], ["observed", phase]);
    // The reopened page gives a card a new id, so the earlier decision never applies to it.
    assert.notEqual(seen.approval?.id, card.id);
    assert.deepEqual(await call("resolveApproval", choice), { clicked: false, reason: "approval_changed" });
    assert.equal((await settled(jobId)).phase, phase);
    assert.equal(site.clicks.length, clicks);
    if (seen.approval) {
      // Nothing was clicked, so a person can decide again. That decision clicks one time.
      const again = { ...choice, cardId: seen.approval.id };
      assert.equal((await call("resolveApproval", again)).clicked, true);
      assert.equal((await call("resolveApproval", again)).clicked, false);
    }
    assert.deepEqual(site.clicks, ["Allow once"]);
    assert.equal(site.messages.length, 1);
  }
  console.log("Web Host kill recovery: send and approval, before and after the click, are never repeated.");
} finally {
  await stopHost();
  for (const socket of sockets.clients) socket.terminate();
  sockets.close();
  daemon.close();
  web.closeAllConnections();
  web.close();
  await rm(root, { recursive: true, force: true, maxRetries: 6 });
}
