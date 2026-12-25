// 화면 시험: 답의 파일 링크는 그 파일을 편집기에서 그 줄로 연다. 폴더와 프로그램은 파일 관리자에서 보이기만 하고, 없는 파일은
// 이유를 알린다. 턴을 보내지 않는다 (가짜 Gateway). 편집기와 파일 관리자는 열지 않고 부른 것만 적는다.
import assert from "node:assert/strict";
import { mkdir, mkdtemp, realpath, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(await realpath(tmpdir()), "akra-answer-files-"));
const folder = join(userData, "my app");
await mkdir(join(folder, "src"), { recursive: true });
for (const name of ["src/app.ts", "setup.exe"]) await writeFile(join(folder, name), "");
const target = join(folder, "src", "app.ts").replaceAll("\\", "/");
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const text = `[절대](<${target}:12>) [상대](src/app.ts#L7) [폴더](src/) [프로그램](setup.exe) [없음](src/none.ts) [주소](https://example.com/a)`;
const turn = { id: "files", status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1_000, items: [
  { type: "userMessage", id: "u", content: [{ type: "text", text: "고쳐 줘", text_elements: [] }] }, { type: "agentMessage", id: "a", text, phase: null }] };
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method) {
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, cwd: folder, turns: [] }, cwd: folder } };
    if (method === "thread/turns/list") return { result: { data: [turn], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(userData, "data") };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  await app.evaluate(({ app: electronApp, shell }) => {
    globalThis.opened = [];
    electronApp.getApplicationNameForProtocol = () => "editor";
    shell.openExternal = async (url) => { globalThis.opened.push(url); };
    shell.showItemInFolder = (path) => { globalThis.opened.push(`show ${path}`); };
  });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  const link = (name) => page.getByTestId("item-agent").getByRole("link", { name });
  const opens = async (name, expected) => {
    await link(name).click();
    for (let i = 0; i < 50 && await app.evaluate(() => globalThis.opened.length) === 0; i += 1) await page.waitForTimeout(50);
    assert.deepEqual(await app.evaluate(() => globalThis.opened.splice(0)), [expected], name);
  };
  const editor = `vscode://file/${target.split("/").map((part, index) => (index === 0 ? part : encodeURIComponent(part))).join("/")}`;
  await opens("절대", `${editor}:12`);
  await opens("상대", `${editor}:7`);
  await opens("주소", "https://example.com/a");
  console.log("PASS a file link opens the file at its line");
  await opens("폴더", `show ${join(folder, "src")}`);
  await opens("프로그램", `show ${join(folder, "setup.exe")}`);
  console.log("PASS folders and programs are only shown");
  await link("없음").click();
  await page.getByText("이 PC 에 없는 파일입니다.").waitFor();
  assert.deepEqual(await app.evaluate(() => globalThis.opened), []);
  console.log("PASS a missing file gives the reason");
  // 사용자의 클립보드를 바꾸지 않는다.
  await page.evaluate(() => { navigator.clipboard.writeText = async (text) => { globalThis.copied = text; }; });
  await link("절대").click({ button: "right" });
  assert.equal(await page.getByTestId("conversation-menu-copy-link").count(), 0);
  await page.getByTestId("conversation-menu-copy-file").click();
  assert.equal(await page.evaluate(() => globalThis.copied), target);
  console.log("PASS the menu copies the file path");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
