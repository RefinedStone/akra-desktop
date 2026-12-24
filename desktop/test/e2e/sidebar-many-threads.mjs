// 화면 시험: 스레드가 많아도 사이드바의 아래 폴더에 닿는다. 폴더마다 최근 것만 보이고, 볼 일이 있는 것은 오래되어도 보인다.
// 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-many-threads-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const now = Math.floor(Date.now() / 1000);
// 짝수는 shop, 홀수는 billing 이다. 번호가 클수록 오래됐다. shop 의 30번은 일하는 중이다.
const data = Array.from({ length: 40 }, (_, index) => ({ ...listed, id: `thread-${index}`, name: `작업 ${index}번`, cwd: index % 2 ? "/work/billing" : "/work/shop",
  updatedAt: now - index * 3_600, status: index === 30 ? { type: "active", activeFlags: [] } : { type: "idle" } }));
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : data, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...data.find(({ id }) => id === params.threadId), turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  const folder = (name) => page.locator("section.project").filter({ has: page.getByTestId("project-toggle").filter({ hasText: name }) });
  const rows = (name) => folder(name).locator(".thread-title").allInnerTexts();
  await folder("shop").getByTestId("threads-show-all").waitFor({ timeout: 30_000 });
  assert.deepEqual(await rows("shop"), ["작업 0번", "작업 2번", "작업 4번", "작업 6번", "작업 8번", "작업 30번"], "the running thread stays in the short list");
  assert.deepEqual(await rows("billing"), ["작업 1번", "작업 3번", "작업 5번", "작업 7번", "작업 9번"]);

  const all = folder("billing").getByTestId("threads-show-all");
  assert.equal(await all.innerText(), "모두 보기 (20)");
  await all.click();
  assert.equal((await rows("billing")).length, 20);
  await folder("billing").getByTestId("thread-entry").filter({ hasText: "작업 25번" }).click();
  await all.click();
  assert.deepEqual((await rows("billing")).slice(-1), ["작업 25번"], "the open thread stays in the short list");
  console.log("PASS a folder shows its recent threads and those that matter");

  await folder("shop").getByTestId("project-toggle").click();
  await folder("shop").getByTestId("thread-entry").first().waitFor({ state: "detached" });
  await page.reload();
  await folder("billing").getByTestId("threads-show-all").waitFor({ timeout: 30_000 });
  assert.equal(await folder("shop").getByTestId("project-toggle").getAttribute("aria-expanded"), "false");
  assert.equal(await folder("shop").getByTestId("thread-entry").count(), 0, "a folded folder stays folded after a restart of the window");
  await folder("shop").getByTestId("project-toggle").click();
  assert.equal((await rows("shop")).length, 6);
  console.log("PASS a folded folder stays folded");

  await page.getByRole("button", { name: "상태", exact: true }).click();
  const rest = page.locator('[data-attention-group="rest"]');
  assert.equal(await rest.getByTestId("thread-entry").count(), 5);
  assert.equal(await rest.getByTestId("threads-show-all").innerText(), "모두 보기 (39)");
  console.log("PASS the state list is short too");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
