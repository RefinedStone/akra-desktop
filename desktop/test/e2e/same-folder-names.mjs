// 화면 시험: 이름이 같은 폴더가 둘이면 사이드바와 다른 목록이 위 폴더로 구별한다. 이름이 하나뿐인 폴더에는 아무것도 붙이지 않는다.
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
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-same-name-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const now = Math.floor(Date.now() / 1000);
const folders = { shop: "/work/shop", "work app": "/work/app", "home app": "/home/u/projects/a-very-long-customer-project-name-2026/app" };
const data = Object.entries(folders).map(([name, cwd], index) => ({ ...listed, id: name, name: `${name} 의 작업`, cwd, updatedAt: now - index * 60, recencyAt: now - index * 60, status: { type: "idle" } }));
// 목록에 없는 대화이다: 보관했거나 오래되었다.
const unlisted = ["/a/shop", "/b/tool", "/c/tool"].map((cwd) => ({ ...data[0], id: cwd, name: `${cwd} 의 옛 작업`, cwd }));
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? unlisted.slice(0, 1) : data, nextCursor: null, backwardsCursor: null } };
    if (method === "thread/search") return { result: { data: unlisted.map((thread) => ({ thread, snippet: "... 옛 글" })), nextCursor: null, backwardsCursor: null } };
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
  page.setDefaultTimeout(15_000);
  const headers = page.getByTestId("project-toggle");
  await headers.nth(2).waitFor({ timeout: 30_000 });
  assert.deepEqual(await headers.evaluateAll((all) => all.map((header) => [...header.querySelectorAll("span")].map((part) => part.textContent))),
    [["shop"], ["app", "work"], ["app", "a-very-long-customer-project-name-2026"]]);
  const widths = await headers.nth(2).locator("span").evaluateAll((parts) => parts.map((part) => part.scrollWidth <= part.clientWidth));
  assert.equal(widths[0], true, "the name of the folder is whole");

  await page.getByRole("group", { name: "목록 묶기" }).getByRole("button", { name: "상태", exact: true }).click();
  const place = (name) => page.getByTestId("thread-entry").filter({ hasText: `${name} 의 작업` }).locator(".thread-folder").innerText();
  await page.locator("[data-attention-group]").first().waitFor();
  assert.deepEqual([await place("shop"), await place("work app"), await place("home app")], ["shop", "app (work)", "app (a-very-long-customer-project-name-2026)"]);

  await page.getByTestId("thread-entry").filter({ hasText: "work app 의 작업" }).click();
  await page.locator(".top-title .muted").filter({ hasText: "app (work)" }).waitFor();
  await page.keyboard.press("ControlOrMeta+k");
  await page.getByTestId("palette").locator("input").fill("app a-very");
  const found = page.getByTestId("palette").locator("li button");
  await found.filter({ hasText: "home app 의 작업" }).waitFor();
  assert.equal(await found.filter({ hasText: "work app 의 작업" }).count(), 0, "the folder above finds the conversation");
  await page.getByTestId("palette").locator("input").fill("옛 글");
  const hint = (cwd) => found.filter({ hasText: `${cwd} 의 옛 작업` }).locator(".palette-hint").innerText();
  assert.deepEqual([await hint("/a/shop"), await hint("/b/tool"), await hint("/c/tool")], ["shop (a)", "tool (b)", "tool (c)"], "found conversations count too");
  await page.keyboard.press("Escape");
  await page.getByTestId("archived-toggle").click();
  assert.match(await page.getByTestId("archived-thread").locator(".thread-sub").innerText(), /^shop \(a\) · /);
  console.log("PASS folders with the same name are told apart by the folder above");
} finally {
  await app?.close().catch(() => undefined);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
