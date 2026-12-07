// 화면 시험 (plan 36 AU4, #3167): 모델이 ui_snapshot 으로 작업 편집기의 허용한 칸과 버튼을 본다. 시험이 MCP frame 을 직접
// 보낸다: 실제 broker(AKRA_GATEWAY_BIN) → Desktop main → 숨긴 창의 renderer 수집기. `data-agent-deny` 아래와 password 값은
// 나오지 않는다. snapshot 은 요청을 보내지 않는다. 실제 codex 와 모델 턴은 쓰지 않는다 (가짜 Gateway).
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
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-agent-elements-"));
const akraHome = mkdtempSync(join(tmpdir(), "akra-e2e-agent-elements-home-"));
const fields = { direction_id: "dir-1", title: "Existing task", description: "Existing description", acceptance: [
  { id: "c1", scenario: "Observable result", channel: "screen", essential: true }], status: "awaiting_user" };
const kernel = {
  kernel: "agent-elements-repository",
  queries: {
    thread_activity: { type: "thread_activity", threads: [] },
    auto_follow: { type: "auto_follow", max_turns: 0, paused: true },
    planning: { type: "planning", status: "ready_without_task", active_tasks: [], proposed_tasks: [], skipped_tasks: [] },
    parallel: { type: "parallel", enabled: false },
  },
  onRequest(method, params) {
    if (method === "akra/kernel/query" && params.query?.type === "list_tasks") {
      return { result: { type: "list_tasks", available: true, planning_revision: 1,
        tasks: [{ task_id: "task-existing", fields, acceptance_revision: 1, updated_at: "2026-12-03T00:00:00Z" },
          { task_id: "task-active", fields: { ...fields, title: "Running task", status: "in_progress" }, acceptance_revision: 1,
            updated_at: "2026-12-03T00:00:00Z" }] } };
    }
    return undefined;
  },
};
const requests = [];
/** 화면 읽기가 보내면 안 되는 요청이다. 조회 polling 은 시험과 무관하게 돈다. */
const WRITE_METHODS = new Set(["akra/kernel/command", "turn/start", "turn/steer", "thread/start"]);
const starts = [];
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  kernel,
  onRequest: (method) => requests.push(method),
  appServer(method, params) {
    if (method === "thread/start") {
      starts.push(params);
      return { result: { thread: { ...listed, name: null, preview: "", id: `new-${starts.length}`, turns: [] } } };
    }
    if (method === "turn/start") return { result: { turn: { id: "active-fixture", status: "inProgress", items: [] } } };
    return undefined;
  },
});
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
  await page.getByTestId("composer-input").fill("작업 편집기 보기");
  await page.getByTestId("composer-send").click();
  await page.getByTestId("conversation").waitFor();
  const sessionFile = starts[0]?.config?.["mcp_servers.akra_desktop.env.AKRA_AGENT_SESSION_FILE"];
  assert.ok(typeof sessionFile === "string", `the new thread registers the UI bundle: ${JSON.stringify(starts[0])}`);
  helper = agentUiMcp(desktopDir, sessionFile);
  assert.ok((await helper.initialize()).result);
  const snapshot = (args = {}) => helper.tool("ui_snapshot", args, "new-1");

  const empty = await snapshot();
  // 입력창 표면(AU10)은 대화 화면에 늘 있다. 작업 편집기를 열기 전에는 그 표면만 보인다.
  check("before the editor opens the snapshot has the window line and only the composer surface", empty.status === "done"
    && empty.result.split("\n")[0] === "window view=thread thread=new-1 panel=none"
    && (empty.result.match(/^surface /gm) ?? []).join() === "surface ", JSON.stringify(empty));

  const opened = await helper.tool("ui_open", { target: "akra:panel/kernel" }, "new-1");
  await page.getByTestId("kernel-panel").waitFor({ timeout: 10_000 });
  check("ui_open opens the kernel panel", opened.status === "done", JSON.stringify(opened));
  const edit = page.getByTestId("kernel-edit-tasks");
  await page.waitForFunction(() => document.querySelector('[data-testid="kernel-edit-tasks"]')?.disabled === false, null, { timeout: 15_000 });
  await edit.click();
  const editor = page.getByTestId("task-editor");
  await editor.waitFor();
  await page.waitForFunction(() => document.querySelector('[data-testid="task-editor-select"]')?.disabled === false, null, { timeout: 15_000 });
  await page.locator("#task-editor-task-title").fill("로그인 실패 시 재시도");
  const long = "설명 ".repeat(200).trim();
  await page.locator("#task-editor-description").fill(long);
  // 실행 중 검사의 증거: 허용한 파일 밖에서 붙은 것처럼 금지 구역과 password 칸을 편집기 안에 넣는다.
  await editor.evaluate((dialog) => {
    const denied = document.createElement("section");
    denied.setAttribute("data-agent-deny", "");
    denied.innerHTML = '<input data-agent-field="policy" value="never-visible">';
    const secret = document.createElement("input");
    secret.type = "password";
    secret.value = "hunter2";
    secret.setAttribute("data-agent-field", "secret");
    dialog.append(denied, secret);
  });

  const before = requests.length;
  const tree = await snapshot();
  const lines = String(tree.result ?? "").split("\n");
  check("the snapshot lists the task editor surface", tree.status === "done" && lines.includes("surface task-editor"), JSON.stringify(tree));
  check("the title field shows its value and label",
    lines.includes('  field title [text] "로그인 실패 시 재시도" label="작업 제목"'), lines.join(" | "));
  check("the long description shows as a character count",
    lines.includes(`  field detail [textarea] ${long.length.toLocaleString("en-US")} chars label="작업 설명"`), lines.join(" | "));
  check("open-existing and save are commit actions", lines.includes('  action open-existing [commit] label="기존 작업 열기"')
    && lines.some((line) => line.startsWith("  action save [commit]")), lines.join(" | "));
  check("nothing under data-agent-deny and no password value", !tree.result.includes("policy") && !tree.result.includes("never-visible")
    && lines.includes("  field secret [password] hidden") && !tree.result.includes("hunter2"), lines.join(" | "));
  check("other screen text stays out of the snapshot", !tree.result.includes("작업 ID로 열기") && !tree.result.includes("Existing task"),
    lines.join(" | "));
  const writes = requests.slice(before).filter((method) => WRITE_METHODS.has(method));
  check("reading the snapshot sends no write request", writes.length === 0, writes.join(","));

  const full = await snapshot({ surface: "task-editor" });
  check("asking for the surface returns the full description", full.status === "done"
    && full.result.includes(`  field detail [textarea] ${JSON.stringify(long)} label="작업 설명"`), String(full.result).slice(0, 300));

  // 응답 한도(65,536자)를 넘는 설명도 surface 를 통째로 거절하지 않는다. 잘린 앞부분과 offset 으로 나머지를 읽는다.
  const huge = "가\"\n".repeat(23_334).slice(0, 70_000);
  // Playwright fill 은 7만 자에서 느리다. React 가 듣는 값 setter 와 input 사건으로 넣는다.
  const setDescription = (value) => page.locator("#task-editor-description").evaluate((area, next) => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set.call(area, next);
    area.dispatchEvent(new Event("input", { bubbles: true }));
  }, value);
  const readCut = async () => {
    const tree = await snapshot({ surface: "task-editor" });
    const line = String(tree.result).split("\n").find((entry) => entry.startsWith("  field detail")) ?? "";
    const match = /^ {2}field detail \[textarea\] (".*") cut at (\d+) of 70000 chars; read the rest with field, offset=(\d+) and revision=(\S+) /
      .exec(line);
    return { tree, line, match };
  };
  await setDescription(huge);
  const { tree: cutTree, line: cutLine, match: cut } = await readCut();
  check("a 70,000-char description is cut inside the answer limit and other fields stay", cutTree.status === "done" && cut !== null
    && String(cutTree.result).includes('  field title [text] "로그인 실패 시 재시도" label="작업 제목"'), cutLine.slice(0, 200));
  // 나눠 읽는 사이에 사용자가 중간을 고치면(같은 길이) 이어 붙이지 않고 stale 로 답한다.
  await setDescription(`${huge.slice(0, 35_000)}X${huge.slice(35_001)}`);
  const stale = await snapshot({ surface: "task-editor", field: "detail", offset: cut ? Number(cut[3]) : 1, revision: cut?.[4] ?? "none" });
  check("a mid-text edit between chunks answers stale", stale.status === "stale", JSON.stringify(stale).slice(0, 200));
  await setDescription(huge);
  const again = await readCut();
  let read = again.match ? JSON.parse(again.match[1]) : "";
  for (let offset = again.match ? Number(again.match[3]) : huge.length, guard = 0; offset < huge.length && guard < 5; guard += 1) {
    const part = await snapshot({ surface: "task-editor", field: "detail", offset, revision: again.match[4] });
    const [, range = "", chunk = '""'] = String(part.result).split("\n");
    read += JSON.parse(chunk);
    offset = Number(/next offset=(\d+)$/.exec(range)?.[1] ?? huge.length);
  }
  check("field, offset and revision read the rest of the description", read === huge && again.match?.[4] === cut?.[4],
    `${read.length} of ${huge.length}`);
  await page.locator("#task-editor-description").fill(long);

  // 진행 중인 작업은 fieldset 이 막는다. 모델에게도 편집할 수 없는 칸으로 보인다.
  await page.getByTestId("task-editor-select").selectOption("task-active");
  await page.locator("#task-editor-task-title").and(page.locator(":disabled")).waitFor();
  const locked = await snapshot();
  check("fields locked by the disabled fieldset show as disabled", String(locked.result).includes('  field title [text] "Running task" disabled label="작업 제목"'),
    String(locked.result));

  await editor.getByRole("button", { name: "작업 편집 닫기" }).click();
  await editor.waitFor({ state: "detached" });
  const closed = await snapshot();
  check("a closed editor leaves no surface", closed.result.split("\n")[0] === "window view=thread thread=new-1 panel=kernel"
    && !closed.result.includes("surface task-editor"), JSON.stringify(closed));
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
console.log("PASS agent elements: task editor fields and commit actions in ui_snapshot, deny subtree and password hidden, no request");
