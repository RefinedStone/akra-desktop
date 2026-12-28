// 화면 시험: 고정은 Codex 앱과 같은 것이다. 그쪽에서 고정한 대화가 여기에도 고정으로 보이고, 여기서 바꾼 것을 서버에 적는다.
// 실제 codex 와 턴은 쓰지 않는다 (가짜 Gateway). userData 는 임시 폴더를 쓴다.
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

const PINNED = { id: "01984de2-8f74-7c91-a3b2-5c5e937cf318", name: "Pinned", appearance: null };
const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const fake = await import(new URL("../fake-gateway/fakeGateway.ts", import.meta.url).href);
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-pins-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const CUSTOM = { id: "01a2b83b-0000-7000-8000-000000000001", name: "Release", appearance: null };
const sections = { codex: PINNED, mine: null, before: null, grouped: CUSTOM };
const listing = () => Object.keys(sections).map((id, index) => ({ ...listed, id, name: id, updatedAt: 300 - index, status: { type: "notLoaded" }, section: sections[id] }));
/** 서버에 적은 고정이다. */
const moves = [];
let refuse = false;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : listing(), nextCursor: null, backwardsCursor: null } };
    if (method === "thread/section/move") {
      if (refuse) return { error: { code: -32600, message: "section store is busy" } };
      moves.push(params);
      sections[params.threadId] = params.sectionId ? PINNED : null;
      return { result: {} };
    }
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  const entries = page.getByTestId("thread-entry");
  const pinned = page.getByTestId("pinned-threads").getByTestId("thread-entry");
  const pin = async (name) => {
    await entries.filter({ hasText: name }).first().click({ button: "right" });
    await page.getByTestId("thread-menu-pin").click();
  };
  await pinned.filter({ hasText: "codex" }).waitFor({ timeout: 30_000 });
  assert.equal(await pinned.count(), 1);
  console.log("PASS a pin of the Codex app is a pin here");

  await pin("mine");
  await pinned.filter({ hasText: "mine" }).waitFor();
  await pin("codex");
  await pinned.filter({ hasText: "codex" }).waitFor({ state: "detached" });
  assert.deepEqual(moves.splice(0), [{ threadId: "mine", sectionId: PINNED.id }, { threadId: "codex", sectionId: null }]);
  console.log("PASS a pin that the person changes here is written to Codex");

  // 돌아오면 Codex 앱에서 바꾼 고정을 읽는다. 대화의 시각은 바뀌지 않는다.
  sections.codex = PINNED;
  sections.mine = null;
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await pinned.filter({ hasText: "codex" }).waitFor();
  await pinned.filter({ hasText: "mine" }).waitFor({ state: "detached" });
  console.log("PASS a pin that changed in the Codex app changes here when the person comes back");

  refuse = true;
  await pin("mine");
  await page.getByText("고정을 바꾸지 못했습니다: section store is busy").waitFor();
  assert.equal(await pinned.filter({ hasText: "mine" }).count(), 0);
  refuse = false;
  console.log("PASS a refused pin says why and changes nothing");

  // 전에는 고정을 이 PC 에 적었다. 그 고정을 서버로 한 번 옮긴다.
  await page.evaluate((endpoint) => { for (const id of ["before", "grouped"]) localStorage.setItem(`akra:sidebar:thread-pin:${JSON.stringify(endpoint)}:${id}`, "true"); }, gateway.endpoint);
  await page.reload();
  await pinned.filter({ hasText: "before" }).waitFor({ timeout: 30_000 });
  const kept = () => page.evaluate(() => Object.keys(localStorage).filter((key) => key.startsWith("akra:sidebar:thread-pin:")).map((key) => key.split(":").at(-1)));
  await page.waitForFunction(() => !Object.keys(localStorage).some((key) => key.startsWith("akra:sidebar:thread-pin:") && key.endsWith(":before")));
  assert.deepEqual(moves, [{ threadId: "before", sectionId: PINNED.id }]);
  assert.equal(await pinned.filter({ hasText: "before" }).count(), 1);
  console.log("PASS an old pin of this PC moves to Codex once");

  // 사람이 만든 다른 묶음에 있는 대화는 스스로 옮기지 않는다. 그 고정을 풀어도 묶음은 그대로이다.
  assert.equal(await pinned.filter({ hasText: "grouped" }).count(), 1);
  assert.deepEqual(await kept(), ["grouped"]);
  await pin("grouped");
  await pinned.filter({ hasText: "grouped" }).waitFor({ state: "detached" });
  assert.deepEqual(await kept(), []);
  assert.equal(moves.length, 1);
  assert.equal(sections.grouped, CUSTOM);
  console.log("PASS an old pin does not take a conversation out of a section that the person made");

  // 폴더의 대화를 모두 고정하면 폴더의 제목 아래가 빈다. 왜 비었는지 말한다.
  const allPinned = page.getByText("이 폴더의 스레드는 위에 고정했습니다.");
  await pin("mine");
  assert.equal(await allPinned.count(), 0);
  await pin("grouped");
  await allPinned.waitFor();
  await pin("mine");
  await allPinned.waitFor({ state: "detached" });
  console.log("PASS a folder whose conversations are all pinned says so");
} finally {
  await app?.close().catch(() => undefined);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
