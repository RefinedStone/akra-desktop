import assert from "node:assert/strict";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { createConnection } from "node:net";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import {
  APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint,
} from "../fake-gateway/fakeGateway.ts";

// Run against the native binary for this tree on Windows or macOS.
assert.ok(["win32", "darwin"].includes(process.platform));
assert.ok(process.env.AKRA_GATEWAY_BIN, "AKRA_GATEWAY_BIN must point to the native Gateway");
const desktop = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const root = await mkdtemp(join(tmpdir(), "akra-agent-e2e-"));
const gateway = await startFakeGateway(uniqueTestEndpoint(), [
  APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING,
]);
const env = {
  ...process.env,
  AKRA_HOME: join(root, "home"),
  AKRA_DESKTOP_USER_DATA: join(root, "profile"),
  AKRA_GATEWAY_ENDPOINT: gateway.endpoint,
};
delete env.ELECTRON_RUN_AS_NODE;
delete env.AKRA_DESKTOP_HIDDEN;

let app;
const clients = [];
async function awaitValue(read) {
  const end = Date.now() + 8_000;
  for (;;) {
    const value = await read();
    if (value) return value;
    assert.ok(Date.now() < end, "timed out waiting for Desktop pairing");
    await new Promise((resolveValue) => setTimeout(resolveValue, 30));
  }
}

try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktop], env });
  await app.evaluate(({ dialog, clipboard }) => {
    globalThis.testPairing = {};
    const original = dialog.showMessageBox.bind(dialog);
    dialog.showMessageBox = async (window, options) => {
      if (options.message === "이 창에 외부 CLI 연결") return { response: 0, checkboxChecked: false };
      if (options.message !== "이 창의 외부 CLI 연결을 허용합니까?") return original(window, options);
      globalThis.testPairing.code = /[0-9]{6}/.exec(options.detail)[0];
      return new Promise((resolveDialog) => {
        const finish = (response) => resolveDialog({ response, checkboxChecked: false });
        globalThis.testPairing.finish = finish;
        options.signal.addEventListener("abort", () => finish(1), { once: true });
      });
    };
    clipboard.writeText = (value) => { globalThis.testPairing.command = value; };
  });

  async function openPairing() {
    await app.evaluate(({ BrowserWindow, Menu }) => {
      const window = BrowserWindow.getAllWindows()[0];
      globalThis.testPairing = {};
      Menu.getApplicationMenu().getMenuItemById("desktop-agent-pair").click({}, window, {});
    });
    const command = await awaitValue(() => app.evaluate(() => globalThis.testPairing.command));
    const endpoint = /desktop-agent-connect '([^']+)'$/.exec(command)?.[1];
    assert.ok(endpoint);
    const socket = createConnection(endpoint);
    clients.push(socket);
    await once(socket, "connect", { signal: AbortSignal.timeout(8_000) });
    const reader = createInterface({ input: socket })[Symbol.asyncIterator]();
    return {
      socket,
      send: (request) => socket.write(JSON.stringify(request) + "\n"),
      read: async () => {
        let timer;
        try {
          const line = await Promise.race([
            reader.next(),
            new Promise((_, reject) => { timer = setTimeout(() => reject(new Error("agent reply timed out")), 8_000); }),
          ]);
          return line.done ? null : JSON.parse(line.value);
        } finally { clearTimeout(timer); }
      },
    };
  }

  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor();

  const premature = await openPairing();
  premature.send({ request_id: "early", method: "session/status" });
  assert.deepEqual(await premature.read(), { request_id: "early", status: "denied" });
  assert.equal(await premature.read(), null);

  const approved = await openPairing();
  approved.send({ request_id: "pair", method: "session/pair" });
  const pending = await approved.read();
  assert.equal(pending.status, "awaiting_user");
  assert.deepEqual(pending.methods, ["session/status"]);
  assert.equal(pending.pairing_code, await awaitValue(() => app.evaluate(() => globalThis.testPairing.code)));
  await app.evaluate(() => globalThis.testPairing.finish(0));
  assert.deepEqual(await approved.read(), { request_id: "pair", status: "done" });
  approved.send({ request_id: "other", method: "session/status", window_id: "other-window" });
  assert.equal((await approved.read()).status, "denied");
  approved.send({ request_id: "status", method: "session/status" });
  assert.deepEqual(await approved.read(), { request_id: "status", status: "done" });
  await page.getByTestId("thread-entry").first().click();
  assert.equal(await approved.read(), null, "switching the actual Desktop thread revokes the connection");
  assert.ok(!gateway.receivedMethods.some((method) => method === "turn/start" || method === "turn/steer"));
  console.log("Passed native Desktop IPC: preapproval denial, one-use pairing, wrong window denial, thread-change revocation");
} finally {
  for (const socket of clients) socket.destroy();
  try { await app?.close(); }
  finally {
    await gateway.close();
    await rm(root, { recursive: true, force: true, maxRetries: 6, retryDelay: 300 });
  }
}
