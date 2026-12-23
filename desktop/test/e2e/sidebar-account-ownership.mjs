// Regression: account catalogs are shared services, not one catalog per execution host.
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import * as fake from "../fake-gateway/fakeGateway.ts";
import { acceptConfirms } from "./fixtures/confirm.mjs";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const userData = mkdtempSync(join(tmpdir(), "akra-sidebar-owner-"));
const endpoint = fake.uniqueTestEndpoint();
const calls = [];
const dots = ["one", "two"].map(id => ({
  id, displayName: "Same dot", status: "active", kind: "orbit", paused: false,
  rootThreadId: null, messagingRoomId: "room-" + id,
}));
const chats = ["one", "two"].map(id => ({ id, title: "Same chat" }));
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  hosts: ["chatgpt-poc", "cloud"],
  dots, chats, dotMessages: [],
  chatConversations: Object.fromEntries(chats.map(chat => [chat.id, {
    ...chat, messages: [{ id: "message-" + chat.id, role: "assistant", text: "Body " + chat.id }],
  }])),
  onRequest: (method, params, host) => calls.push({ method, params, host }),
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1",
  AKRA_DESKTOP_USER_DATA: userData, AKRA_HOME: userData, AKRA_TUNNEL_HOME: userData };
delete env.ELECTRON_RUN_AS_NODE;
let app;
const launch = async () => {
  app = await electron.launch({ executablePath: electronPath, args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15000);
  await acceptConfirms(page);
  return page;
};
const click = locator => locator.evaluate(element => element.click());
const connected = page => page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ state: "attached", timeout: 30000 });
const toggle = async page => {
  await click(page.getByRole("button", { name: "검색과 명령" }));
  await click(page.getByTestId("palette").getByText("Dots 켜기 / 끄기"));
};
const verify = async (page, start, label) => {
  await page.waitForFunction(() => document.querySelectorAll('[data-testid="remote-host"]').length === 2 &&
    document.querySelectorAll('[data-testid="remote-dot-entry"]').length >= 2 &&
    document.querySelectorAll('[data-testid="remote-chat-entry"]').length >= 2);
  // Wait for both execution hosts to finish their initial thread list, not just the account owner.
  await page.waitForFunction(() => [...document.querySelectorAll('[data-testid="remote-host"]')].every(node =>
    node.querySelector('[data-testid="remote-phase"]')?.textContent.includes("연결됨") &&
    node.querySelector('[data-testid="remote-thread-entry"]') !== null));
  assert.equal(await page.getByTestId("dots-section").count(), 1, label + ": Dots section");
  assert.equal(await page.getByTestId("chats-section").count(), 1, label + ": ChatGPT section");
  assert.equal(await page.getByTestId("remote-dot-entry").count(), 2, label + ": distinct dots");
  assert.equal(await page.getByTestId("remote-chat-entry").count(), 2, label + ": distinct same-title chats");
  assert.deepEqual(await page.getByTestId("remote-host").evaluateAll(nodes => nodes.map(node => node.dataset.host)), ["chatgpt-poc", "cloud"]);
  const catalogCalls = calls.slice(start).filter(call => /^(akra\/dots\/(list|watch)|akra\/chats\/list)$/.test(call.method));
  assert.ok(catalogCalls.every(call => call.host === "cloud"), label + ": account owner");
  assert.equal(catalogCalls.filter(call => call.method === "akra/dots/list").length, 1);
  assert.equal(catalogCalls.filter(call => call.method === "akra/chats/list").length, 1);
  assert.deepEqual(catalogCalls.filter(call => call.method === "akra/dots/watch").map(call => call.params.roomId).sort(), ["room-one", "room-two"]);
  console.log("PASS " + label);
};
try {
  let page = await launch();
  await connected(page);
  assert.equal(await page.getByTestId("dots-section").count(), 0);
  assert.equal(await page.getByTestId("chats-section").count(), 0);
  let start = calls.length;
  await toggle(page);
  await verify(page, start, "initial activation");
  // Duplicate live events cannot create extra rows or sections.
  const live = { roomId: "room-two", connected: true, working: false, activityLabel: null, usingComputer: false };
  for (let i = 0; i < 2; i++) {
    gateway.sendAppServerNotification("akra/dots/live", live, "cloud");
    gateway.sendAppServerNotification("akra/dots/live", live, "chatgpt-poc");
  }
  await click(page.getByTestId("thread-entry").first());
  for (const host of ["cloud", "chatgpt-poc"]) {
    await click(page.locator('[data-testid="remote-host"][data-host="' + host + '"]').getByTestId("remote-thread-entry").first());
    await page.getByTestId("remote-banner").waitFor({ state: "attached" });
  }
  await click(page.getByTestId("new-folder-thread"));
  await verify(page, start, "duplicate events and session navigation");
  await click(page.getByTestId("remote-chat-entry").nth(1));
  await page.getByTestId("chat-message").filter({ hasText: "Body two" }).waitFor({ state: "attached" });
  await click(page.getByTestId("remote-chat-entry").first());
  await page.getByTestId("chat-message").filter({ hasText: "Body one" }).waitFor({ state: "attached" });
  start = calls.length;
  await page.reload({ waitUntil: "domcontentloaded" });
  await connected(page);
  await verify(page, start, "renderer reload");
  await app.close();
  app = undefined;
  start = calls.length;
  page = await launch();
  await connected(page);
  await verify(page, start, "application restart");
  await toggle(page);
  await page.getByTestId("dots-section").waitFor({ state: "detached" });
  await page.getByTestId("chats-section").waitFor({ state: "detached" });
  start = calls.length;
  await toggle(page);
  await verify(page, start, "disable and re-enable");
  assert.ok(!calls.some(call => call.method.startsWith("turn/") || call.method === "thread/start"));
} finally {
  try { if (app) await app.close(); }
  finally {
    await gateway.close();
    rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
  }
}
