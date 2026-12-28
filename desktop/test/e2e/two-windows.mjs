// 화면 시험: 두 창이 같은 목록을 쓴다. 한 창이 붙인 읽지 않음 표시, 고정한 도구, 켠 호스트를 다른 창이 바로 보이고, 자기 것을
// 적을 때 지우지 않는다. 모델은 부르지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { closeApp } from "./fixtures/closeApp.mjs";
import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const root = await mkdtemp(join(tmpdir(), "akra-two-windows-"));
const template = (await readFile(new URL("../fake-gateway/fixtures/thread-start.jsonl", import.meta.url), "utf8"))
  .trim().split(/\r?\n/).map((line) => JSON.parse(JSON.parse(line).text)).find((frame) => frame.result?.thread).result;
const known = (id) => ({ ...template.thread, id, name: `${id} thread`, cwd: root, gitInfo: null, turns: [], status: { type: "notLoaded" } });
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING], {
  hosts: ["claude"],
  appServer(method, params, _id, host) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : (host === "claude" ? ["asked"] : ["one", "two", "three"]).map(known), nextCursor: null } };
    if (method === "thread/resume") return { result: { ...template, cwd: root, thread: known(params.threadId) } };
    if (method === "thread/read") return { result: { thread: known(params.threadId) } };
    if (method === "thread/turns/list") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "user-data"), AKRA_HOME: root };
delete env.ELECTRON_RUN_AS_NODE;

const app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const ready = async (page) => {
    page.setDefaultTimeout(15_000);
    await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
    await row(page, "three").waitFor();
    return page;
  };
  const row = (page, name) => page.getByTestId("thread-entry").filter({ hasText: `${name} thread` });
  const unread = (page, name) => row(page, name).getByLabel("읽지 않음");
  const mark = async (page, name) => {
    await row(page, name).click({ button: "right" });
    await page.getByTestId("thread-menu-unread").click();
    await unread(page, name).waitFor();
  };
  const first = await ready(await app.firstWindow());
  const opened = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu().getMenuItemById("new-window").click());
  const second = await ready(await opened);

  // 두 창에서 하나씩 표시한다. 두 창 모두 둘을 보인다.
  await mark(first, "one");
  await mark(second, "two");
  await unread(second, "one").waitFor();
  await unread(first, "two").waitFor();
  // 한 창에서 읽으면 다른 창의 표시도 없어진다.
  await row(first, "two").click();
  await unread(second, "two").waitFor({ state: "detached" });
  assert.equal(await unread(second, "one").count(), 1);

  // 도구를 하나씩 고정한다.
  const pin = async (page, name) => {
    await page.getByTestId("tools-more").click();
    await page.getByRole("button", { name: `${name} 고정`, exact: true }).click();
    await page.keyboard.press("Escape");
  };
  await pin(first, "문서");
  await second.getByTestId("documents-toggle").waitFor();
  await pin(second, "업무");
  await first.getByTestId("work-toggle").waitFor();
  assert.ok(await first.getByTestId("documents-toggle").isVisible());

  // 한 창에서 Claude 를 켜면 다른 창에서도 켜진다.
  const toggleClaude = async (page) => {
    await page.getByTestId("settings-open").click();
    await page.getByTestId("settings-remote-write-claude").click();
    await page.getByTestId("settings").getByRole("button", { name: "닫기", exact: true }).click();
  };
  await second.getByTestId("claude-offer-open").click();
  await second.getByTestId("confirm").getByRole("button", { name: "켜기" }).click();
  const claude = (page) => page.getByTestId("remote-thread-entry").filter({ hasText: "asked thread" });
  await claude(first).waitFor();
  assert.equal(await first.getByTestId("claude-offer").count(), 0);
  // 끄면 다른 창이 보이던 Claude 대화도 닫힌다. 쓰던 글은 남는다.
  await claude(second).click();
  await second.getByTestId("composer-input").fill("a letter to Claude");
  await toggleClaude(first);
  await claude(second).waitFor({ state: "detached" });
  await second.getByTestId("home").waitFor();
  await toggleClaude(first);
  await claude(second).click();
  await second.waitForFunction(() => document.querySelector('[data-testid="composer-input"]')?.value === "a letter to Claude");

  // 다시 읽어도 남은 표시는 하나이다.
  await second.reload();
  await ready(second);
  await unread(second, "one").waitFor();
  assert.equal(await unread(second, "two").count(), 0);
  console.log("PASS two windows share unread marks, pinned tools and hosts");
} finally {
  await closeApp(app);
  await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5 }).catch(() => undefined);
}
