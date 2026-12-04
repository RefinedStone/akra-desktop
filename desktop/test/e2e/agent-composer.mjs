// 화면 시험 (plan 36 AU10, #3173): 입력창이 AI 화면 조작의 표면(composer)이다. 시험이 MCP frame 을 직접 보낸다: 실제
// broker(AKRA_GATEWAY_BIN) → Desktop main → 숨긴 창의 renderer. 모델은 메시지 칸을 채우고 보내기를 준비만 한다. 모델이
// 넣은 글의 `@` 는 파일 찾기를 보내지 않는다. 다음 턴 설정은 data-agent-deny 아래라 보이지 않는다. 사람이 누르면 그 글로
// turn/start 하나가 가짜 Gateway 에 간다. 모델 턴은 쓰지 않는다.
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";
import { agentUiMcp } from "./fixtures/agentUiMcp.mjs";

const gatewayBin = process.env.AKRA_GATEWAY_BIN;
assert.ok(gatewayBin, "AKRA_GATEWAY_BIN must point to the built native gateway (the broker)");
const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);

const failures = [];
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${!ok && detail ? ` | ${detail}` : ""}`);
  if (!ok) failures.push(name);
};

const listed = readFileSync(fake.APPROVAL_THREAD_LIST_RECORDING, "utf8").split(/\r?\n/).filter(Boolean)
  .map((line) => JSON.parse(JSON.parse(line).text)).find((message) => message.result?.data)?.result.data[0];
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-agent-composer-"));
const akraHome = mkdtempSync(join(tmpdir(), "akra-e2e-agent-composer-home-"));
const requests = [];
/** 모델의 채우기와 준비가 보내면 안 되는 요청이다. 조회 polling 은 시험과 무관하게 돈다. */
const WRITE_METHODS = new Set(["fuzzyFileSearch", "turn/start", "turn/steer", "thread/start", "akra/kernel/command"]);
const starts = [];
const turnStarts = [];
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  onRequest: (method) => requests.push(method),
  appServer(method, params) {
    if (method === "thread/start") {
      starts.push(params);
      return { result: { thread: { ...listed, name: null, preview: "", id: `new-${starts.length}`, turns: [] } } };
    }
    if (method === "turn/start") {
      turnStarts.push(params);
      return { result: { turn: { id: `turn-${turnStarts.length}`, status: "inProgress", items: [] } } };
    }
    if (method === "fuzzyFileSearch") return { result: { files: [] } };
    return undefined;
  },
});
const turn = (id, status) => ({ threadId: "new-1", turn: { id, status, items: [], error: null } });
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_GATEWAY_BIN: gatewayBin, AKRA_HOME: akraHome,
  AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
let helper;
try {
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.evaluate(() => window.akra.settings.set({ agentUi: true }));
  await page.getByTestId("new-thread").first().click();
  await page.getByTestId("composer-input").fill("입력창 표면");
  await page.getByTestId("composer-send").click();
  await page.getByTestId("conversation").waitFor();
  const sessionFile = starts[0]?.config?.["mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE"];
  assert.ok(typeof sessionFile === "string", `the new thread registers the UI bundle: ${JSON.stringify(starts[0])}`);
  // 첫 턴을 끝낸다. 사람이 누르는 보내기가 steer 가 아닌 turn/start 가 되게 한다.
  gateway.sendAppServerNotification("turn/completed", turn("turn-1", "completed"));
  await page.waitForFunction(() => !document.querySelector('[data-testid="composer-interrupt"]'), null, { timeout: 10_000 });
  helper = agentUiMcp(desktopDir, sessionFile);
  assert.ok((await helper.initialize()).result);
  const tool = (name, args) => helper.tool(name, args, "new-1");
  const input = page.getByTestId("composer-input");

  const tree = String((await tool("ui_snapshot", { surface: "composer" })).result);
  check("the snapshot shows the message field and the send button as commit", tree.includes("surface composer")
    && tree.includes("field message [textarea]") && tree.includes("action send [commit]"), tree);
  const deniedSettings = await page.locator("[data-agent-deny] .next-turn-settings").count();
  check("the next-turn settings sit under data-agent-deny and stay out of the snapshot", deniedSettings === 1
    && !/approval|sandbox|next-turn/i.test(tree), JSON.stringify({ deniedSettings, tree }));
  check("attachments, the viewing chip, reservation, and interrupt are not exposed",
    (tree.match(/^\s+(field|action) /gm) ?? []).length === 2, tree);

  // 조용한 창의 Gateway 요청을 모은다. 채우기와 준비 동안에는 그 밖의 요청이 없어야 한다.
  let mark = requests.length;
  await page.waitForTimeout(3_000);
  const quiet = new Set(requests.slice(mark));
  const onlyPolling = (from) => requests.slice(from).filter((method) => WRITE_METHODS.has(method) || !quiet.has(method));

  // Synthetic composition events exercise the actual renderer listener without an OS IME.
  await input.focus();
  await input.evaluate((el) => el.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true, data: "ㅎ" })));
  await page.waitForTimeout(1_700);
  const beforeComposition = await input.inputValue();
  const composing = await tool("ui_fill", { field: "composer/message", value: "조합 덮기 금지" });
  check("ui_fill cannot overwrite a long composition", composing.status === "user_editing"
    && await input.inputValue() === beforeComposition, JSON.stringify(composing));
  await input.evaluate((el) => el.dispatchEvent(new CompositionEvent("compositionend", { bubbles: true, data: "한" })));
  await page.waitForTimeout(1_700);

  const text = "이 파일을 봐 주세요 @src/";
  mark = requests.length;
  const filled = await tool("ui_fill", { field: "composer/message", value: text });
  await page.waitForTimeout(1_000);
  check("ui_fill puts the text in the composer through React", filled.status === "done" && await input.inputValue() === text,
    JSON.stringify(filled));
  check("the model's @ text sends no file search and no other request", onlyPolling(mark).length === 0
    && await page.getByTestId("mention-list").count() === 0, onlyPolling(mark).join(","));
  check("the filled message carries the AI input mark",
    await page.locator('[data-testid="agent-fill-mark"][data-name="composer/message"]').count() === 1);

  const prepared = await tool("ui_invoke", { action: "composer/send" });
  const armedMark = page.locator('[data-testid="agent-armed-mark"][data-name="composer/send"]');
  await armedMark.waitFor({ timeout: 5_000 }).catch(() => undefined);
  check("send is prepared, not pressed", prepared.status === "awaiting_user" && !prepared.isError
    && (await armedMark.textContent())?.includes("AI 입력 1칸")
    && await page.getByTestId("composer-send").evaluate((button) => button.classList.contains("agent-armed")), JSON.stringify(prepared));
  const blocked = await tool("ui_fill", { field: "composer/message", value: "덮기" });
  check("ui_fill on the prepared composer answers armed and changes nothing", blocked.status === "armed"
    && await input.inputValue() === text, JSON.stringify(blocked));
  await page.waitForTimeout(1_000);
  check("nothing is sent before the user presses", turnStarts.length === 1 && onlyPolling(mark).length === 0, onlyPolling(mark).join(","));

  await page.getByTestId("composer-send").click();
  for (let at = Date.now(); turnStarts.length === 1 && Date.now() - at < 10_000;) await page.waitForTimeout(100);
  await page.waitForTimeout(500);
  check("the user's press sends exactly one turn/start with the text the user saw", turnStarts.length === 2
    && JSON.stringify(turnStarts[1]).includes(JSON.stringify(text).slice(1, -1))
    && requests.filter((method) => method === "turn/start").length === 2, JSON.stringify(turnStarts.slice(1)));
  check("the press ends the preparation", await armedMark.count() === 0);

  // 대조: 사람이 친 `@` 는 지금처럼 파일을 찾는다. 위의 0 이 찾기 경로가 없어서가 아님을 보인다.
  gateway.sendAppServerNotification("turn/completed", turn("turn-2", "completed"));
  await page.waitForFunction(() => !document.querySelector('[data-testid="composer-interrupt"]'), null, { timeout: 10_000 });
  mark = requests.length;
  await input.click();
  await page.keyboard.type("사람이 @src");
  for (let at = Date.now(); !requests.slice(mark).includes("fuzzyFileSearch") && Date.now() - at < 5_000;) await page.waitForTimeout(100);
  check("a user's @ still searches files", requests.slice(mark).includes("fuzzyFileSearch"), requests.slice(mark).join(","));
} catch (error) {
  failures.push(String(error));
  console.error(error);
} finally {
  helper?.child.kill();
  await app.close().catch(() => undefined);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true });
  rmSync(akraHome, { recursive: true, force: true });
}
if (failures.length) {
  console.error(`FAILED: ${failures.join(", ")}`);
  process.exit(1);
}
console.log("PASS agent composer: snapshot, deny, model @ text sends no search, send is prepared, user press sends one turn/start");
