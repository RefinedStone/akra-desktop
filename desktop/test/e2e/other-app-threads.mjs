// 화면 시험: Codex 앱은 다른 app-server 를 쓰므로 그쪽 대화의 알림은 오지 않는다. Akra 로 돌아오면 목록에 보여야 한다.
// 실제 codex 와 턴은 쓰지 않는다 (가짜 Gateway). userData 는 임시 폴더를 쓴다.
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const fake = await import(new URL("../fake-gateway/fakeGateway.ts", import.meta.url).href);
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-other-app-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const thread = (id, updatedAt) => ({ ...listed, id, name: id, updatedAt });
let listing = [thread("first", 200), thread("second", 100)];
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : listing, nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  const entries = page.getByTestId("thread-entry");
  await entries.filter({ hasText: "second" }).waitFor({ timeout: 30_000 });
  const names = async () => (await entries.allInnerTexts()).map((text) => text.split("\n")[0]);
  assert.deepEqual(await names(), ["first", "second"]);

  // Codex 앱에서 새 대화를 만들고 옛 대화를 이어 갔다.
  listing = [thread("made elsewhere", 400), thread("second", 300), thread("first", 200)];
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await entries.filter({ hasText: "made elsewhere" }).waitFor();
  assert.deepEqual(await names(), ["made elsewhere", "second", "first"]);
  console.log("PASS a conversation of the Codex app shows when the person comes back");
} finally {
  await app?.close().catch(() => undefined);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 3 });
}
