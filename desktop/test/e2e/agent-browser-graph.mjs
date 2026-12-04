// 화면 시험 (plan 36 AU10, #3173): 브라우저 주소 칸과 그래프 필터를 AI 화면 조작 표면으로 연다. 시험이 MCP frame 을
// 직접 보낸다: 실제 broker(AKRA_GATEWAY_BIN) → Desktop main → 숨긴 창의 renderer. 모델이 칸을 채우는 동안에는 페이지
// 이동도 그래프 다시 읽기도 없다. "이동"과 "필터 적용"은 commit 이라 준비만 되고, 사람이 눌러야 한 번 나간다. 모델 턴은 쓰지 않는다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";
import { agentUiMcp } from "./fixtures/agentUiMcp.mjs";
import { graphFixture } from "./fixtures/gitGraphGateway.mjs";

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

// 페이지 요청을 센다. 칸을 채우는 동안에는 늘지 않아야 한다.
const hits = [];
const site = createServer((request, response) => {
  hits.push(request.url);
  const title = request.url === "/agent" ? "agent-page" : "start-page";
  response.writeHead(200, { "content-type": "text/html" });
  response.end(`<!doctype html><title>${title}</title><p>${title}</p>`);
});
await new Promise((resolve) => site.listen(0, "127.0.0.1", resolve));
const origin = `127.0.0.1:${site.address().port}`;

const root = mkdtempSync(join(tmpdir(), "akra-e2e-agent-browser-graph-"));
const repo = join(root, "repo");
mkdirSync(repo);
execFileSync("git", ["init", "-q"], { cwd: repo, windowsHide: true });
const listed = readFileSync(fake.APPROVAL_THREAD_LIST_RECORDING, "utf8").split(/\r?\n/).filter(Boolean)
  .map((line) => JSON.parse(JSON.parse(line).text)).find((message) => message.result?.data)?.result.data[0];
const { handlers, graphRequests } = graphFixture();
const requests = [];
/** 모델의 채우기와 준비가 보내면 안 되는 요청이다. 조회 polling 은 시험과 무관하게 돈다. */
const WRITE_METHODS = new Set(["akra/kernel/command", "turn/start", "turn/steer", "thread/start"]);
const starts = [];
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  ...handlers,
  onRequest: (method) => requests.push(method),
  appServer(method, params) {
    if (method === "thread/start") {
      starts.push(params);
      return { result: { thread: { ...listed, cwd: repo.replaceAll("\\", "/"), name: null, preview: "", id: `new-${starts.length}`, turns: [] } } };
    }
    if (method === "turn/start") return { result: { turn: { id: "active-fixture", status: "inProgress", items: [] } } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_GATEWAY_BIN: gatewayBin, AKRA_HOME: join(root, "home"),
  AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "user-data") };
delete env.ELECTRON_RUN_AS_NODE;

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
let helper;
try {
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.evaluate(() => window.akra.settings.set({ agentUi: true }));
  await page.getByTestId("new-thread").first().click();
  await page.getByTestId("composer-input").fill("화면 칸 채우기");
  await page.getByTestId("composer-send").click();
  await page.getByTestId("conversation").waitFor();
  const sessionFile = starts[0]?.config?.["mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE"];
  assert.ok(typeof sessionFile === "string", `the new thread registers the UI bundle: ${JSON.stringify(starts[0])}`);
  helper = agentUiMcp(desktopDir, sessionFile);
  assert.ok((await helper.initialize()).result);
  const tool = (name, args) => helper.tool(name, args, "new-1");
  const writesSince = (from) => requests.slice(from).filter((method) => WRITE_METHODS.has(method));

  // 브라우저: 주소 칸은 채워도 이동하지 않는다. "이동"은 준비만 되고 사람이 누르면 그 주소로 간다.
  assert.equal((await tool("ui_open", { target: "akra:panel/browser" })).status, "done");
  await page.getByTestId("browser-panel").waitFor({ timeout: 10_000 });
  // 사람이 쓴 주소를 "이동"으로 연다: 포커스가 버튼으로 옮겨 가도 쓴 주소가 그대로 간다.
  await page.getByTestId("browser-address").fill(`${origin}/start`);
  await page.getByTestId("browser-go").click();
  const slot = page.getByTestId("browser-slot");
  await page.waitForFunction(() => document.querySelector('[data-testid="browser-slot"]')?.getAttribute("title") === "start-page", null, { timeout: 15_000 });
  // 사람이 방금 쓴 칸은 user_editing 이다. 칸을 떠나 1.5초가 지나야 모델이 채운다.
  await page.getByTestId("browser-address").blur();
  await page.waitForTimeout(1_600);
  const browserTree = String((await tool("ui_snapshot", { surface: "browser" })).result);
  check("the browser snapshot shows the address field and the commit go button",
    browserTree.includes("field address [text]") && browserTree.includes("action go [commit]") && !browserTree.includes("프리셋"), browserTree);

  let hitMark = hits.length, mark = requests.length;
  const filledAddress = await tool("ui_fill", { field: "browser/address", value: `${origin}/agent` });
  await page.waitForTimeout(1_000);
  check("filling the address neither navigates nor sends a request", filledAddress.status === "done"
    && await page.getByTestId("browser-address").inputValue() === `${origin}/agent` && hits.length === hitMark
    && await slot.getAttribute("title") === "start-page" && writesSince(mark).length === 0,
    JSON.stringify({ filledAddress, hits: hits.slice(hitMark), writes: writesSince(mark) }));
  check("the filled address shows the AI input mark", await page.locator('[data-testid="agent-fill-mark"][data-name="browser/address"]').isVisible());

  const go = await tool("ui_invoke", { action: "browser/go" });
  const goMark = page.locator('[data-testid="agent-armed-mark"][data-name="browser/go"]');
  await goMark.waitFor({ timeout: 5_000 }).catch(() => undefined);
  await page.waitForTimeout(500);
  check("go is prepared, not pressed", go.status === "awaiting_user" && await goMark.isVisible() && hits.length === hitMark,
    JSON.stringify({ go, hits: hits.slice(hitMark) }));
  await page.getByTestId("browser-go").click();
  await page.waitForFunction(() => document.querySelector('[data-testid="browser-slot"]')?.getAttribute("title") === "agent-page", null, { timeout: 15_000 })
    .catch(() => undefined);
  await goMark.waitFor({ state: "detached", timeout: 5_000 }).catch(() => undefined);
  check("the user's press opens the filled address once", await slot.getAttribute("title") === "agent-page"
    && hits.slice(hitMark).filter((url) => url === "/agent").length === 1 && await goMark.count() === 0, JSON.stringify(hits.slice(hitMark)));

  // 주소의 사용자 정보·query·fragment 는 어떤 답에도, 어떤 화면 사건에도 나가지 않는다 (plan §5.3 조건 4).
  gateway.sendAppServerNotification("turn/started", { threadId: "new-1", turn: { id: "active-fixture", status: "inProgress", items: [], error: null } });
  await page.getByTestId("agent-ui-watching").waitFor({ timeout: 10_000 });
  const cursor = JSON.parse((await tool("ui_wait", { timeout_ms: 0 })).result).cursor;
  await page.getByTestId("browser-address").fill(`${origin}/agent?token=secret#hash-secret`);
  await page.getByTestId("browser-go").click();
  await page.waitForFunction(() => document.querySelector('[data-testid="browser-address"]')?.value.includes("token="), null, { timeout: 15_000 });
  await page.getByTestId("browser-address").fill(`http://u:p@${origin}/typed?token=secret`);
  await page.waitForTimeout(400);
  await page.getByTestId("browser-address").blur();
  await page.waitForTimeout(1_600);
  const answers = [
    await tool("ui_snapshot", {}),
    await tool("ui_snapshot", { surface: "browser" }),
    await tool("ui_snapshot", { surface: "browser", field: "address" }),
    await tool("ui_fill", { field: "browser/address", value: `${origin}/next`, expected: "http://example.invalid/old" }),
    await tool("ui_wait", { after: cursor, timeout_ms: 1_000 }),
  ];
  const leaked = JSON.stringify(answers);
  check("no tool answer or screen event carries the address userinfo, query or fragment",
    !/secret|u:p@/.test(leaked) && leaked.includes("(query hidden)") && /field_changed/.test(leaked) && /selection/.test(leaked), leaked);
  const unchanged = await page.getByTestId("browser-address").inputValue();
  check("the window keeps the full address for the user", unchanged.includes("token=secret"), unchanged);

  // 그래프 필터: 칸은 폼 상태만 바꾼다. "필터 적용"은 준비만 되고, 사람이 누르면 그 값으로 그래프를 한 번 다시 읽는다.
  assert.equal((await tool("ui_open", { target: "akra:panel/graph" })).status, "done");
  await page.getByTestId("git-graph-row").first().waitFor({ timeout: 15_000 });
  const graphTree = String((await tool("ui_snapshot", { surface: "git-graph" })).result);
  check("the graph snapshot shows the filter fields and buttons", ["field branch [select]", "field path [text]", "field author [text]",
    "field message [text]", "field hide [checkbox]", "action filters [local]", "action apply [commit]", "action reset [commit]"]
    .every((line) => graphTree.includes(line)), graphTree);

  const target = await page.locator('details[data-agent-surface="git-graph"]').getAttribute("data-agent-target");
  check("graph filter revisions bind to the actual repository", target?.replaceAll("\\", "/") === repo.replaceAll("\\", "/"), String(target));

  const opened = await tool("ui_invoke", { action: "git-graph/filters" });
  check("the local filters toggle opens the form", opened.status === "done"
    && await page.locator('details[data-agent-surface="git-graph"]').evaluate((details) => details.open), JSON.stringify(opened));

  const filtered = graphRequests.length;
  mark = requests.length;
  const author = await tool("ui_fill", { field: "git-graph/author", value: "needle" });
  const hide = await tool("ui_fill", { field: "git-graph/hide", value: "checked" });
  await page.waitForTimeout(1_000);
  check("filling the filters sends no request", author.status === "done" && hide.status === "done" && graphRequests.length === filtered
    && writesSince(mark).length === 0, JSON.stringify({ author, hide, writes: writesSince(mark) }));

  const apply = await tool("ui_invoke", { action: "git-graph/apply" });
  const applyMark = page.locator('[data-testid="agent-armed-mark"][data-name="git-graph/apply"]');
  await applyMark.waitFor({ timeout: 5_000 }).catch(() => undefined);
  await page.waitForTimeout(500);
  check("apply is prepared, not pressed", apply.status === "awaiting_user" && await applyMark.isVisible()
    && graphRequests.length === filtered && writesSince(mark).length === 0, JSON.stringify({ apply, writes: writesSince(mark) }));
  await page.getByRole("button", { name: "필터 적용" }).click();
  for (let at = Date.now(); graphRequests.length === filtered && Date.now() - at < 10_000;) await page.waitForTimeout(100);
  await applyMark.waitFor({ state: "detached", timeout: 5_000 }).catch(() => undefined);
  check("the user's press reads the graph with the filled filter", graphRequests.length > filtered
    && graphRequests.at(-1).filter?.author === "needle" && graphRequests.at(-1).filter?.hide === true && await applyMark.count() === 0,
    JSON.stringify(graphRequests.slice(filtered)));
  check("no fill or preparation started a turn", starts.length === 1 && requests.filter((method) => method === "turn/start").length === 1);
} catch (error) {
  failures.push(String(error));
  console.error(error);
} finally {
  helper?.child.kill();
  await app.close().catch(() => undefined);
  await gateway.close();
  site.close();
  rmSync(root, { recursive: true, force: true });
}
if (failures.length) {
  console.error(`FAILED: ${failures.join(", ")}`);
  process.exit(1);
}
console.log("PASS agent browser and graph surfaces: fills send nothing, go and apply are prepared, the user's press runs them once");
