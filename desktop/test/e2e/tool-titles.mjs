// 화면 시험: 도구 호출 줄은 모델이 쓴 제목이나 앱의 이름을 보인다. 펼치면 실행한 코드, 도구가 돌려준 그림, 요청 인자를 볼 수 있다.
// 가짜 Gateway 가 모든 요청에 답하고, 진짜 모델을 부르지 않는다.
import assert from "node:assert/strict";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-tool-titles-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const PIXEL = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const tool = (id, server, name, args, content, fields = {}) => ({ type: "mcpToolCall", id, server, environmentId: null, tool: name, status: "completed", arguments: args, appContext: null, mcpAppUi: null, pluginId: null, readOnlyHint: null, result: { content, structuredContent: null, _meta: null }, error: null, durationMs: 1200, ...fields });
const text = (value) => ({ type: "text", text: value });
const web = (id, query, action, results) => ({ type: "webSearch", id, query, action, results: results.map((result) => ({ type: "text_result", ref_id: id, domain: "d", ...result })) });
const items = [
  { type: "userMessage", id: "u1", clientId: null, content: [{ type: "text", text: "주문 화면을 확인하세요", text_elements: [] }] },
  tool("t1", "cua_repl", "js", { title: "주문 화면을 열고 그림으로 확인", code: "await page.goto('/orders');\nawait shot();" }, [text("주문 12개"), { type: "image", data: PIXEL, mimeType: "image/png" }]),
  tool("t2", "codex_apps", "github.fetch_issue", { number: 42 }, [text("이슈의 글")], { appContext: { connectorId: "c", linkId: null, resourceUri: null, appName: "GitHub", actionName: "fetch_issue" } }),
  tool("t3", "docs", "search", {}, []),
  { type: "commandExecution", id: "c1", command: "pwsh", cwd: "C:\\work\\orders", processId: null, source: "agent", status: "completed", commandActions: [{ type: "unknown", command: "@'\r\nimport json\r\nprint(json.load(open('orders.json')))\r\n'@ | python -X utf8 -" }], aggregatedOutput: "12", exitCode: 0, durationMs: 1200 },
  tool("t4", "codex_apps", "tunnel_win.write_file", { path: "C:\\work\\orders\\src\\pay.ts", content: "secret body" }, []),
  web("w1", "결제 오류 목록", { type: "search", query: "결제 오류 목록", queries: null }, [{ title: "결제 오류 안내", url: "https://www.example.com/errors", snippet: "오류 코드와 뜻" }, { title: "", url: "https://docs.example.org/pay", snippet: "" }]),
  web("w2", "", { type: "other" }, [{ title: "결제 오류 안내", url: "https://www.example.com/errors", snippet: "Total lines: 9" }]),
  web("w3", "", { type: "openPage", url: "https://www.example.com/errors" }, [{ title: "결제 오류 안내", url: "https://www.example.com/errors", snippet: "Total lines: 9" }]),
  // Codex 앱의 브라우저 도구는 결과 전체를 글 하나에 넣는다.
  tool("t5", "cua_repl", "js", { title: "결제 화면을 확인", code: "await page.goto('/pay');" }, [text(JSON.stringify({ content: [text("결제 화면의 글")], isError: false,
    _meta: { "codex/toolSurface": { kind: "browserUse", screenshot: { pageUrl: "https://shop.example/pay", tabId: "1", url: `data:image/png;base64,${PIXEL}` } } } }))]),
  { type: "agentMessage", id: "a1", text: "주문 화면은 정상입니다.", phase: "final_answer", questions: null },
];
const turns = [{ id: "turn", status: "completed", error: null, startedAt: 1, completedAt: 2, durationMs: 1000, items }];
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [listed], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: turns, nextCursor: null, backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByText("주문 화면은 정상입니다.").waitFor();
  const steps = page.getByTestId("item-tool");
  if (!(await steps.first().isVisible())) await page.getByTestId("item-activity").getByRole("button").first().click();
  await steps.first().waitFor();
  assert.deepEqual(await steps.locator(".step-line code").allTextContents(), ["주문 화면을 열고 그림으로 확인", "GitHub · fetch_issue · #42", "docs.search", "tunnel_win.write_file · src/pay.ts", "결제 오류 목록", "결제 오류 안내 · example.com", "결제 오류 안내 · example.com", "결제 화면을 확인"]);
  assert.equal(await page.getByTestId("item-command").locator(".step-line code").innerText(), "python · print(json.load(open('orders.json')))", "a script says what it does and not how it was handed over");
  console.log("PASS each tool call says what it did");

  // 진짜 클립보드는 건드리지 않는다.
  await page.evaluate(() => { navigator.clipboard.writeText = async (text) => { globalThis.copied = text; }; });
  const command = page.getByTestId("item-command"), line = command.locator(".step-line");
  const copy = async (place, label) => {
    await place.click({ button: "right" });
    await page.getByRole("menuitem", { name: label, exact: true }).click();
    return page.evaluate(() => globalThis.copied);
  };
  const script = items.find(({ id }) => id === "c1").commandActions[0].command;
  assert.equal(await copy(line, "명령 복사"), script, "a folded line gives the whole command");
  await line.click();
  await command.getByText("'@ | python -X utf8 -").waitFor();
  const shown = command.locator(".step-command").first();
  assert.equal(await copy(shown, "명령 복사"), script);
  assert.equal(await copy(command.locator(".step-output:not(.step-command)"), "출력 복사"), "12");
  await shown.click({ button: "right" });
  assert.equal(await page.getByRole("menuitem", { name: "코드 복사" }).count(), 0);
  await page.keyboard.press("Escape");
  assert.equal((await shown.evaluate((element) => { getSelection().selectAllChildren(element); return getSelection().toString(); })).trim().replaceAll("\r", ""), script.replaceAll("\r", ""), "a selection leaves the prompt sign out");
  await page.evaluate(() => getSelection().removeAllRanges());
  // 셸까지 전체 명령에서는 그 글을 준다.
  await command.getByTestId("full-command").locator("summary").click();
  assert.equal(await copy(command.getByTestId("full-command").locator("pre"), "명령 복사"), "pwsh");
  await line.click();
  console.log("PASS a command is copied without the prompt sign");

  await steps.nth(0).locator(".step-line").click();
  assert.equal(await steps.nth(0).getByTestId("step-code").innerText(), "await page.goto('/orders');\nawait shot();");
  await steps.nth(0).getByText("주문 12개").waitFor();
  await page.waitForFunction(() => document.querySelector('[data-testid="step-picture"] img')?.naturalWidth === 1);
  assert.equal(await steps.nth(0).getByRole("button", { name: "요청 인자 보기" }).count(), 0, "the code is already there");
  await steps.nth(1).locator(".step-line").click();
  await steps.nth(1).getByRole("button", { name: "요청 인자 보기" }).click();
  assert.deepEqual(JSON.parse(await steps.nth(1).getByTestId("step-request-arguments").innerText()), { number: 42 });
  assert.equal(await steps.nth(2).locator(".step-line").isDisabled(), true, "nothing to open");
  // 찾은 페이지는 기본 브라우저로 연다.
  await app.evaluate(({ shell }) => { globalThis.opened = []; shell.openExternal = async (url) => { globalThis.opened.push(url); }; });
  await steps.nth(4).locator(".step-line").click();
  const pages = steps.nth(4).getByTestId("step-pages").getByRole("listitem");
  assert.deepEqual(await pages.allInnerTexts(), ["결제 오류 안내 · example.com\n\n오류 코드와 뜻", "https://docs.example.org/pay"]);
  await pages.getByRole("link", { name: "결제 오류 안내" }).click();
  for (let tries = 0; (await app.evaluate(() => globalThis.opened.length)) === 0 && tries < 50; tries += 1) await page.waitForTimeout(100);
  assert.deepEqual(await app.evaluate(() => globalThis.opened), ["https://www.example.com/errors"]);
  await steps.nth(6).locator(".step-line").click();
  const opened = steps.nth(6).getByTestId("step-pages");
  assert.equal(await opened.innerText(), "결제 오류 안내 · example.com", "an opened page shows no words of the tool");
  assert.equal(await opened.getByRole("link").getAttribute("href"), "https://www.example.com/errors");
  const browser = steps.nth(7);
  await browser.locator(".step-line").click();
  await browser.getByText("결제 화면의 글", { exact: true }).waitFor();
  await browser.getByRole("img", { name: "이때의 페이지 · https://shop.example/pay" }).waitFor();
  assert.ok(!(await browser.innerText()).includes("toolSurface"), "the result is not shown as raw data");
  if (process.env.AKRA_QA_SCREENSHOT_DIR) {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    await writeFile(join(process.env.AKRA_QA_SCREENSHOT_DIR, "tool-titles.png"), Buffer.from(png, "base64"));
  }
  console.log("PASS an opened call shows its code, picture and arguments");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
