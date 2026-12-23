// 화면 시험 (plan 36 AU10, #3173): 검토 메모 표면. 시험이 MCP frame 을 직접 보낸다: 실제 broker(AKRA_GATEWAY_BIN) →
// Desktop main → 숨긴 창의 renderer. 모델이 "AI에게 피드백" 폼의 수정 지시를 채우고 "지시에 담기"를 준비한다. 사람이 눌러야
// 첨부 카드가 생긴다. 카드의 피드백 수정 칸도 모델이 채울 수 있다. 채우고 준비하는 동안 Gateway 에 쓰기 요청이 없다.
// 모델 턴은 쓰지 않는다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { agentUiMcp } from "./fixtures/agentUiMcp.mjs";
import { isolatedGitEnvironment } from "./fixtures/isolatedGit.ts";
import { APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";
import { compare } from "./fixtures/reviewMenu.mjs";

const gatewayBin = process.env.AKRA_GATEWAY_BIN;
assert.ok(gatewayBin, "AKRA_GATEWAY_BIN must point to the built native gateway (the broker)");
const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const root = await mkdtemp(join(tmpdir(), "akra-agent-review-"));
const repo = join(root, "repo");
const cwd = repo.replaceAll("\\", "/");
const gitEnv = { ...isolatedGitEnvironment(), GIT_MASTER: "1" };
const git = (...args) => execFileSync("git", ["-c", "core.autocrlf=false", "-c", "user.name=Fixture",
  "-c", "user.email=fixture@localhost.invalid", "-c", "commit.gpgsign=false", ...args], { cwd: repo, encoding: "utf8", windowsHide: true, env: gitEnv });

const failures = [];
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${!ok && detail ? ` | ${detail}` : ""}`);
  if (!ok) failures.push(name);
};
/** 모델의 채우기와 준비가 보내면 안 되는 요청이다. 조회 polling 은 시험과 무관하게 돈다. */
const WRITE_METHODS = new Set(["turn/start", "turn/steer", "thread/start", "akra/kernel/command"]);

let app, gateway, helper;
try {
  await mkdir(repo);
  git("init", "-q");
  await writeFile(join(repo, "review.txt"), "one\nbase\nend\n");
  git("add", "--", "review.txt");
  git("commit", "-qm", "base");
  await writeFile(join(repo, "review.txt"), "one\ncandidate\nend\n");
  const recordings = [];
  for (const [i, source] of [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING].entries()) {
    const recording = join(root, `gateway-${i}.jsonl`);
    await writeFile(recording, (await readFile(source, "utf8")).replaceAll("/work/example-app", cwd));
    recordings.push(recording);
  }
  const listed = (await readFile(recordings[0], "utf8")).split(/\r?\n/).filter(Boolean)
    .map((line) => JSON.parse(JSON.parse(line).text)).find((message) => message.result?.data)?.result.data[0];
  const starts = [], requests = [];
  gateway = await startFakeGateway(uniqueTestEndpoint(), recordings, {
    onRequest: (method) => requests.push(method),
    appServer(method, params) {
      if (method === "akra/context/manifest") return { result: { manifest: { id: "a".repeat(64), entries: [] }, changed: false, unverifiedCount: 0 } };
      if (method === "thread/start") {
        starts.push(params);
        return { result: { thread: { ...listed, cwd, name: null, preview: "", id: "new-1", turns: [] } } };
      }
      if (method === "turn/start") return { result: { turn: { id: "active-fixture", status: "inProgress", items: [] } } };
      return undefined;
    },
  });
  const env = { ...isolatedGitEnvironment(), AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_GATEWAY_BIN: gatewayBin,
    AKRA_HOME: join(root, "home"), AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile") };
  delete env.ELECTRON_RUN_AS_NODE;
  app = await electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
    args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.evaluate(() => window.akra.settings.set({ agentUi: true }));
  await page.getByTestId("new-thread").first().click();
  await page.getByTestId("composer-input").fill("검토 메모");
  await page.getByTestId("composer-send").click();
  await page.getByTestId("conversation").waitFor();
  const sessionFile = starts[0]?.config?.["mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE"];
  assert.ok(typeof sessionFile === "string", `the new thread registers the UI bundle: ${JSON.stringify(starts[0])}`);
  helper = agentUiMcp(desktop, sessionFile);
  assert.ok((await helper.initialize()).result);
  const tool = (name, args) => helper.tool(name, args, "new-1");

  // 사람이 검토에서 줄을 고르고 "AI에게 피드백"을 연다. 모델은 그 폼만 다룬다.
  await page.getByTestId("review-toggle").click();
  await compare(page, "index_worktree");
  const file = page.getByTestId("git-file").filter({ has: page.locator('summary > code[title="review.txt"]') });
  await file.locator("summary").first().click();
  const view = file.getByTestId("snapshot-diff");
  await view.locator('[data-diff-style="split"]').waitFor({ timeout: 15_000 });
  await view.locator('[data-additions] [data-column-number="2"]').click();
  await file.getByRole("button", { name: "AI에게 피드백" }).click();
  await page.getByTestId("feedback-selection").waitFor({ timeout: 10_000 });
  const instruction = page.locator(".diff-feedback-editor textarea");
  const cards = page.getByTestId("file-attachment-card");

  // 조용한 창의 요청을 모은다. 채우기와 준비 동안에는 그 밖의 요청과 쓰기 요청이 없어야 한다.
  let mark = requests.length;
  await page.waitForTimeout(2_000);
  const quiet = new Set(requests.slice(mark));
  const extra = (from) => requests.slice(from).filter((method) => WRITE_METHODS.has(method) || !quiet.has(method));

  const tree = String((await tool("ui_snapshot", { surface: "diff-feedback" })).result);
  check("the snapshot shows the instruction field and the add button as commit",
    tree.includes("surface diff-feedback") && tree.includes("field instruction [textarea]") && tree.includes("action add [commit]"), tree);
  mark = requests.length;
  const filled = await tool("ui_fill", { field: "diff-feedback/instruction", value: "재시도 로직을 고쳐 주세요" });
  check("ui_fill writes the instruction through React", filled.status === "done" && await instruction.inputValue() === "재시도 로직을 고쳐 주세요"
    && await page.locator('[data-testid="agent-fill-mark"][data-name="diff-feedback/instruction"]').isVisible(), JSON.stringify(filled));
  const prepared = await tool("ui_invoke", { action: "diff-feedback/add" });
  const armedMark = page.locator('[data-testid="agent-armed-mark"][data-name="diff-feedback/add"]');
  await armedMark.waitFor({ timeout: 5_000 }).catch(() => undefined);
  await page.waitForTimeout(1_000);
  check("the add button is prepared, not pressed", prepared.status === "awaiting_user" && await armedMark.isVisible()
    && await cards.count() === 0, JSON.stringify(prepared));
  check("filling and preparing send no request", extra(mark).length === 0, extra(mark).join(","));

  await page.getByRole("button", { name: "지시에 담기" }).click();
  await cards.first().waitFor({ timeout: 5_000 });
  const card = cards.first();
  const key = await card.getAttribute("data-agent-key");
  check("the user's press adds one card with the instruction the user saw", await cards.count() === 1
    && await card.locator("textarea").inputValue() === "재시도 로직을 고쳐 주세요" && typeof key === "string" && key.length > 0);

  const cardTree = String((await tool("ui_snapshot", { surface: "attachments" })).result);
  check("the attachment card's feedback is a keyed field", cardTree.includes(`field feedback[${key}] [textarea] "재시도 로직을 고쳐 주세요"`), cardTree);
  mark = requests.length;
  const edited = await tool("ui_fill", { field: `attachments/feedback[${key}]`, value: "재시도 횟수를 3회로 제한해 주세요",
    expected: "재시도 로직을 고쳐 주세요" });
  await page.waitForTimeout(1_000);
  check("ui_fill changes the card's feedback", edited.status === "done"
    && await card.locator("textarea").inputValue() === "재시도 횟수를 3회로 제한해 주세요", JSON.stringify(edited));
  check("filling the card sends no request", extra(mark).length === 0, extra(mark).join(","));
  const stale = await tool("ui_fill", { field: `attachments/feedback[${key}]`, value: "덮기", expected: "재시도 로직을 고쳐 주세요" });
  check("a stale expected value is refused", stale.status === "stale"
    && await card.locator("textarea").inputValue() === "재시도 횟수를 3회로 제한해 주세요", JSON.stringify(stale));
  check("no fill or preparation started a turn", starts.length === 1 && requests.filter((method) => method === "turn/start").length === 1);
} catch (error) {
  failures.push(String(error));
  console.error(error);
} finally {
  helper?.child.kill();
  await app?.close().catch(() => undefined);
  await gateway?.close();
  await rm(root, { recursive: true, force: true }).catch(() => undefined);
}
if (failures.length) {
  console.error(`FAILED: ${failures.join(", ")}`);
  process.exit(1);
}
console.log("PASS agent review feedback: instruction fill, add prepared then pressed by the user, keyed card feedback fill, no requests");
