// #3165 화면 시험: 입력창의 "보는 중" 칩이 열린 패널(커밋 그래프)의 선택을 따라가고, 켰을 때만 다음 메시지에 위치를 싣는다.
// 가짜 Gateway 가 받은 turn/start·turn/steer 의 입력으로 확인한다. 모델 턴은 없다. 창은 숨긴다.
import { clickTool } from "./fixtures/toolMenu.mjs";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { isolatedGitEnvironment } from "./fixtures/isolatedGit.ts";
import { graphFixture } from "./fixtures/gitGraphGateway.mjs";
import { FIRST_PAGE_ROWS, SECOND_PAGE_ROWS, sha } from "./fixtures/gitGraphPages.mjs";
import { APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const root = mkdtempSync(join(tmpdir(), "akra-viewing-chip-"));
const workspace = join(root, "repo");
mkdirSync(workspace);
execFileSync("git", ["init", "-q"], { cwd: workspace, windowsHide: true, env: isolatedGitEnvironment() });
const recordings = [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING].map((source, index) => {
  const target = join(root, `recording-${index}.jsonl`);
  writeFileSync(target, readFileSync(source, "utf8").replaceAll("/work/example-app", workspace.replaceAll("\\", "/")));
  return target;
});
const { handlers } = graphFixture();
const sent = [];
let threadId;
const gateway = await startFakeGateway(uniqueTestEndpoint(), recordings, { ...handlers, appServer(method, params) {
  if (method !== "turn/start" && method !== "turn/steer") return;
  sent.push(params.input[0].text);
  threadId = params.threadId;
  return { result: { turn: { id: `received-${sent.length}` }, turnId: params.expectedTurnId } };
} });
const env = { ...isolatedGitEnvironment(), AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile") };
delete env.ELECTRON_RUN_AS_NODE;
const total = FIRST_PAGE_ROWS + SECOND_PAGE_ROWS;

const app = await electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
  args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("conversation").waitFor();
  const chip = page.getByTestId("viewing-chip");
  const composer = page.getByTestId("composer-input");
  const send = async (text) => {
    const before = sent.length;
    await composer.fill(text);
    await page.getByTestId("composer-send").click();
    for (let i = 0; i < 100 && sent.length === before; i++) await new Promise((resolve) => setTimeout(resolve, 100));
    assert.equal(sent.length, before + 1, `${text} was sent once`);
    return sent.at(-1);
  };

  await clickTool(page, "git-graph-toggle");
  await page.getByTestId("git-graph-row").first().waitFor({ timeout: 15_000 });
  assert.equal(await chip.count(), 0, "no chip before a commit is selected");

  const rowWith = (text) => page.getByTestId("git-graph-row").filter({ hasText: text });
  await rowWith("Topic work").locator(".git-row-time").click();
  await chip.filter({ hasText: `커밋 ${sha(total - 1).slice(0, 12)}` }).waitFor();
  await page.getByTestId("git-commit-close").click();
  await chip.waitFor({ state: "detached" });
  await rowWith("Main work").locator(".git-row-time").click();
  await chip.filter({ hasText: `커밋 ${sha(total - 2).slice(0, 12)}` }).waitFor();
  assert.equal(await chip.getAttribute("aria-pressed"), "false");
  assert.ok((await chip.getAttribute("title")).includes(sha(total - 2)), "the tooltip shows the exact location that would be sent");

  assert.equal(await send("chip off"), "chip off", "an untouched chip attaches nothing");

  await chip.click();
  assert.equal(await chip.getAttribute("aria-pressed"), "true");
  await chip.click();
  assert.equal(await chip.getAttribute("aria-pressed"), "false", "the user can take the location out again");
  await chip.click();
  const running = (method, status) => gateway.sendAppServerNotification(method, { threadId, turn: { id: "running", status, items: [], error: null, startedAt: 1, completedAt: null, durationMs: null } });
  running("turn/started", "inProgress");
  assert.equal(await page.getByTestId("composer-queue").isDisabled(), true, "reservation never drops an attached location");
  await composer.fill("chip on");
  await composer.press("Control+Enter");
  await page.getByText("보던 위치를 붙인 글은 예약할 수 없습니다.", { exact: false }).waitFor();
  running("turn/completed", "completed");
  await page.getByTestId("composer-queue").waitFor({ state: "detached" });
  const wire = JSON.parse(await send("chip on"));
  assert.equal(wire.instruction, "chip on");
  assert.equal(wire.quotedContext, undefined);
  assert.equal(wire.viewing.kind, "commit");
  assert.equal(wire.viewing.commit, sha(total - 2));
  assert.equal(typeof wire.viewing.cwd, "string");
  assert.ok(wire.viewing.cwd.length > 0);
  await page.waitForFunction(() => document.querySelector('[data-testid="viewing-chip"]')?.getAttribute("aria-pressed") === "false");
  assert.equal(await send("after send"), "after send", "the chip turns off after one message");

  // Chip on, then the panel closes: the next message carries nothing and a reopened panel starts off.
  await chip.click();
  assert.equal(await chip.getAttribute("aria-pressed"), "true");
  await clickTool(page, "git-graph-toggle");
  await chip.waitFor({ state: "detached" });
  assert.equal(await send("panel closed"), "panel closed", "a closed panel attaches nothing");
  await clickTool(page, "git-graph-toggle");
  await page.getByTestId("git-graph-row").first().waitFor({ timeout: 15_000 });
  await rowWith("Main work").locator(".git-row-time").click();
  await chip.waitFor();
  assert.equal(await chip.getAttribute("aria-pressed"), "false", "closing the panel turned the chip off");
  assert.equal(await send("reopened"), "reopened", "a reopened panel does not attach on its own");
  console.log("PASS viewing chip follows the graph selection, attaches only when on, and leaves with the panel");
} finally {
  await app.close();
  await gateway.close();
  rmSync(root, { recursive: true, force: true });
}
