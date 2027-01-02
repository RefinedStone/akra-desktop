// 화면 시험 (plan 62 §4): 지금 브랜치의 카드. git 은 진짜이고 그래프는 그 저장소에서 읽는다. 계획과 실행만 가짜 Gateway 가 답한다.
// 모르는 것과 없는 것을 구별하고, 커밋이 빠지는 옮기기를 막고, "실행" 전에는 저장소를 바꾸는 요청이 없는지 본다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";
import { clickTool } from "./fixtures/toolMenu.mjs";

const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const base = await mkdtemp(join(tmpdir(), "akra-branch-card-"));
const run = (cwd, ...args) => execFileSync("git", ["-c", "user.name=Tester", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", ...args], { cwd, encoding: "utf8", windowsHide: true }).trim();
const origin = join(base, "origin.git"), repository = join(base, "app");
run(base, "init", "-q", "--bare", "-b", "main", origin);
run(base, "clone", "-q", origin, repository);
const git = (...args) => run(repository, ...args);
const commit = (subject) => git("commit", "-q", "--allow-empty", "-m", subject);
git("checkout", "-q", "-b", "main");
for (let count = 0; count < 60; count += 1) commit(`start ${count}`);
git("push", "-q", "-u", "origin", "main");
git("remote", "set-head", "origin", "main");
git("checkout", "-q", "-b", "feat/lock");
commit("mine 1");
commit("mine 2");
git("push", "-q", "-u", "origin", "feat/lock");
commit("mine 3");
git("checkout", "-q", "main");
commit("base 1");
commit("base 2");
git("push", "-q", "origin", "main");
git("checkout", "-q", "feat/lock");

const template = (await readFile(new URL("../fake-gateway/fixtures/thread-start.jsonl", import.meta.url), "utf8"))
  .trim().split(/\r?\n/).map((line) => JSON.parse(JSON.parse(line).text)).find((frame) => frame.result?.thread).result.thread;
const KINDS = { heads: "local_branch", remotes: "remote_branch", tags: "tag" };
const refsText = () => `${git("symbolic-ref", "-q", "HEAD")} ${git("for-each-ref", "--format=%(refname) %(objectname)", "refs/heads", "refs/remotes")}`;
let readable = false, limit = 200, pageRows = null, blockers = [], progress = { operationInProgress: null, conflictedFiles: 0 };
const plans = [], executed = [];
const planned = (operation) => {
  const place = { commit: git("rev-parse", "HEAD"), branch: git("branch", "--show-current") };
  return { operation, expectation: refsText(), branch: place.branch, before: place, after: null, impact: null, blockers, picks: [{ commit: place.commit, prediction: { status: "clean" } }] };
};
// `pageRows` 가 있으면 진짜 Gateway 처럼 쪽으로 나누어 준다.
const page = (rows, { cursor, limit: asked }) => {
  if (pageRows === null) return { rows: rows.slice(0, limit), next: null };
  const from = cursor?.skip ?? 0, end = from + (asked ?? pageRows);
  return { rows: rows.slice(from, end), next: end < rows.length ? { skip: end } : null };
};
const manyCommits = (from, to) => execFileSync("git", ["fast-import", "--quiet"], { cwd: repository, windowsHide: true, input: Array.from({ length: to - from + 1 }, (_, index) => {
  const subject = `long ${from + index}.`;
  return `commit refs/heads/feat/lock\ncommitter Tester <t@example.invalid> ${1_800_000_000 + from + index} +0000\ndata ${subject.length}\n${subject}\n${index === 0 ? "from refs/heads/feat/lock^0\n" : ""}\n`;
}).join("") });
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING], {
  gitGraph: (params) => {
    if (!readable) throw new Error("git log failed: cannot open the object database");
    const rows = git("log", "--branches", "--remotes", "--topo-order", "--format=%H%x09%P%x09%at%x09%s").split("\n").map((line) => {
      const [id, parents, time, subject] = line.split("\t");
      return { id, parents: parents.split(" ").filter(Boolean), subject, authorName: "Tester", authorTime: Number(time), lane: 0, lanesIn: [0], lanesOut: [0], lanesThrough: [] };
    });
    const current = git("branch", "--show-current");
    const refs = git("for-each-ref", "--format=%(refname) %(objectname)", "refs/heads", "refs/remotes").split("\n").map((line) => line.split(" ")).filter(([name]) => !name.endsWith("/HEAD"))
      .map(([name, target]) => { const [, area, ...rest] = name.split("/"); return { name: rest.join("/"), kind: KINDS[area], target, head: area === "heads" && rest.join("/") === current }; });
    return { repository: true, stale: false, head: git("rev-parse", "HEAD"), refsDigest: refsText(), refs, worktrees: [], ...page(rows, params) };
  },
  gitRefs: () => { if (!readable) throw new Error("git log failed"); return { repository: true, refsDigest: refsText(), ...progress }; },
  gitPlan: ({ operation }) => { plans.push(operation); return planned(operation); },
  // 진짜 Gateway 처럼 계획 뒤에 저장소가 바뀌었으면 실행하지 않고 지금 브랜치의 계획을 준다.
  gitExecute: (params) => { executed.push(params); if (params.expectation === refsText()) throw new Error("this test never runs a plan"); return { status: "stale", plan: planned(params.operation) }; },
  gitOperations: () => ({ operations: [] }),
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [{ ...template, id: "one", name: "one", cwd: repository, turns: [] }], nextCursor: null, backwardsCursor: null } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...template, id: "one", name: "one", cwd: repository, turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
    return undefined;
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(base, "user-data") };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("thread-entry").first().click({ timeout: 30_000 });
  await clickTool(page, "git-graph-toggle");

  // 첫 읽기가 실패한다. 누르지 않아도 저장소를 읽을 수 있게 되면 그래프가 보인다.
  const failed = page.getByTestId("git-graph-error");
  await failed.waitFor();
  assert.match(await failed.innerText(), /저절로 다시 읽습니다/);
  assert.equal(await page.getByTestId("git-branch-card").count(), 0, "a repository that was not read has no numbers");
  readable = true;
  await page.getByTestId("git-graph-row").first().waitFor();
  assert.equal(await failed.count(), 0, "the graph comes back without a press");

  const distance = page.getByTestId("git-branch-distance"), says = (text) => distance.filter({ hasText: text }).waitFor();
  const merge = page.getByTestId("git-branch-merge"), move = page.getByTestId("git-branch-move"), plan = page.getByTestId("git-plan");
  await says("이 브랜치의 커밋 3개 (push 전 1개) · origin/main 의 새 커밋 2개");
  assert.equal(await page.getByTestId("git-scope-own").innerText(), "이 브랜치 3");
  assert.equal(await page.getByTestId("git-scope-incoming").innerText(), "main 의 새 커밋 2");
  assert.equal(await page.locator(".git-row-unpushed").count(), 1, "only the commit that was not pushed has the mark");
  await page.getByTestId("git-scope-incoming").click();
  assert.deepEqual((await page.locator(".git-row:not(.git-row-dim) .git-row-subject").allInnerTexts()), ["base 2", "base 1"]);
  await page.getByTestId("git-scope-all").click();

  // 계획만 읽는다. 취소하면 저장소도 그대로이고 실행 요청도 없다.
  const untouched = refsText();
  await merge.click();
  await plan.filter({ hasText: "main 의 새 커밋 2개 합치기 (merge)" }).waitFor();
  assert.deepEqual(plans.at(-1), { kind: "merge", source: git("rev-parse", "origin/main") });
  assert.equal(await merge.count(), 0, "one plan at a time");
  await page.getByTestId("git-plan-cancel").click();
  await move.click();
  await plan.filter({ hasText: "이 브랜치의 커밋 3개를 main 위로 옮기기 (rebase)" }).waitFor();
  assert.deepEqual(plans.at(-1), { kind: "realign", base: git("rev-parse", "origin/main"), commits: git("rev-list", "origin/main..HEAD").split("\n") }, "every commit of the branch is named");
  assert.match(await plan.innerText(), /이미 push 한 커밋 2개의 sha 가 바뀝니다/);
  await page.getByTestId("git-plan-cancel").click();
  assert.equal(refsText(), untouched);
  assert.equal(executed.length, 0);

  // 계획을 연 뒤에 밖에서 브랜치를 바꾸었다. 다른 브랜치의 계획으로 이어 가지 않는다.
  await move.click();
  await plan.waitFor();
  git("checkout", "-q", "-b", "other");
  await page.getByTestId("git-plan-run").click();
  await page.getByTestId("git-plan-error").filter({ hasText: "브랜치가 feat/lock 에서 other 로 바뀌었습니다." }).waitFor();
  assert.deepEqual([await plan.count(), executed.length], [0, 1], "the plan is closed; it is not offered for the other branch");
  git("checkout", "-q", "feat/lock");
  git("branch", "-D", "other");
  await page.getByTestId("git-graph-head").filter({ hasText: "feat/lock" }).waitFor();
  executed.length = 0;

  // 맞지 않는 커밋을 숨기면 갈라진 자리를 정할 수 없다. 수는 그대로 말하고 옮기기만 막는다.
  await page.locator(".git-graph-filters > summary").click();
  await page.getByLabel("작성자", { exact: true }).fill("Tester");
  await page.getByLabel("일치하지 않는 커밋 숨기기").check();
  await page.getByRole("button", { name: "필터 적용" }).click();
  await page.getByTestId("git-branch-move-reason").filter({ hasText: "필터를 지우거나" }).waitFor();
  await says("이 브랜치의 커밋 3개");
  assert.equal(await page.getByTestId("git-scope-own").isDisabled(), true);
  await page.getByRole("button", { name: "필터 지우기" }).click();
  await page.getByTestId("git-branch-move-reason").waitFor({ state: "detached" });
  await page.locator(".git-graph-filters > summary").click();

  // 범위를 고른 채로 아래를 보는 동안 저장소가 바뀌어도 보던 자리에 남는다.
  await page.getByTestId("git-scope-own").click();
  const list = page.getByTestId("git-graph-scroll"), shown = await page.getByTestId("git-graph-count").innerText();
  await list.evaluate((element) => element.scrollTo(0, 20 * 28));
  git("branch", "elsewhere", git("commit-tree", "HEAD^{tree}", "-p", "main", "-m", "elsewhere"));
  await page.getByTestId("git-graph-count").filter({ hasNotText: shown }).waitFor();
  await page.waitForTimeout(300);
  assert.ok(await list.evaluate((element) => element.scrollTop) >= 20 * 28, "reading again does not jump to the first commit of the scope");
  git("branch", "-D", "elsewhere");
  await list.evaluate((element) => element.scrollTo(0, 0));
  await page.getByTestId("git-scope-all").click();

  // 끝나지 않은 작업이 있으면 카드는 그것만 말한다. 커밋의 단추로 물은 계획도 실행할 수 없다.
  progress = { operationInProgress: "rebase", conflictedFiles: 1 };
  blockers = [{ code: "operation_in_progress", message: "a rebase is in progress" }];
  await page.getByTestId("git-status-strip").waitFor();
  assert.equal(await merge.count() + await move.count(), 0, "no new work over an unfinished one");
  await page.getByTestId("git-graph-row").filter({ hasText: "base 2" }).click();
  await page.getByTestId("git-action-merge").click();
  await page.getByTestId("git-plan-blocker").waitFor();
  assert.equal(await page.getByTestId("git-plan-run").isDisabled(), true);
  await page.getByTestId("git-commit-close").click();
  progress = { operationInProgress: null, conflictedFiles: 0 };
  blockers = [];
  await merge.waitFor();

  // 갈라진 자리까지 읽지 못했다. 수는 git 이 셌으므로 알지만, 옮길 커밋은 모른다.
  limit = 3;
  await page.getByTestId("git-graph-refresh").click();
  await page.getByTestId("git-branch-move-reason").waitFor();
  await says("이 브랜치의 커밋 3개 (push 전 1개)");
  assert.deepEqual([await move.isDisabled(), await merge.isEnabled()], [true, true]);
  limit = 200;

  // 병합 커밋은 옮기면 사라지므로 합치기만 된다.
  git("checkout", "-q", "-b", "side", "HEAD~1");
  commit("side work");
  git("checkout", "-q", "feat/lock");
  git("merge", "-q", "--no-ff", "-m", "merge side", "side");
  await page.getByTestId("git-branch-move-reason").filter({ hasText: "병합 커밋" }).waitFor();
  await says("이 브랜치의 커밋 5개 (push 전 3개)");
  assert.deepEqual([await move.isDisabled(), await merge.isEnabled()], [true, true]);

  // 받을 것이 없으면 0 이라고 쓰지 않고 없다고 한다. 단추도 없다.
  git("merge", "-q", "-m", "merge main", "origin/main");
  await says("origin/main 의 새 커밋 없음");
  assert.equal(await merge.count(), 0);
  assert.equal(await page.getByTestId("git-scope-incoming").isDisabled(), true);

  // 첫 쪽보다 긴 브랜치의 범위를 고르고 다른 탭에 갔다 온다. 갈라진 자리까지 다시 읽어야 범위를 그대로 보인다.
  const tab = (name) => page.locator(".panel-tab-items button").filter({ hasText: name }).first().click();
  const own = page.getByTestId("git-scope-own"), count = page.getByTestId("git-graph-count");
  pageRows = 100;
  manyCommits(1, 120);
  await own.filter({ hasText: "126" }).waitFor();
  await page.getByTestId("git-graph-refresh").click();
  await page.waitForFunction(() => document.querySelector('[data-testid="git-scope-own"]')?.disabled);
  await list.evaluate((element) => element.scrollTo(0, element.scrollHeight));
  await page.waitForFunction(() => !document.querySelector('[data-testid="git-scope-own"]')?.disabled);
  await own.click();
  const scoped = await count.innerText();
  const leaveAndReturn = async (between = () => {}) => {
    await tab("변경");
    await page.getByTestId("git-graph-panel").waitFor({ state: "detached" });
    between();
    await tab("그래프");
    await page.getByTestId("git-graph-row").first().waitFor({ state: "attached" });
  };
  await leaveAndReturn();
  await page.waitForFunction(() => !document.querySelector('[data-testid="git-scope-own"]')?.disabled);
  assert.equal(await count.innerText(), scoped, "the scope that the person chose is still in use");

  // 연 커밋이 둘째 쪽에 있고, 갔다 온 사이에 커밋이 늘었다.
  await page.getByTestId("git-scope-all").click();
  await list.evaluate((element) => element.scrollTo(0, 108 * 28));
  await page.getByTestId("git-graph-row").filter({ hasText: "long 10." }).click();
  await page.getByTestId("git-commit-detail").waitFor();
  await leaveAndReturn(() => manyCommits(121, 125));
  await page.locator(".git-row-selected").filter({ hasText: "long 10." }).waitFor({ state: "attached" });
  await page.getByTestId("git-commit-close").click();

  // 기준 브랜치를 모르면 수를 쓰지 않는다.
  git("remote", "set-head", "origin", "--delete");
  git("update-ref", "-d", "refs/remotes/origin/main");
  await says("비교할 기준 브랜치를 찾지 못했습니다");
  assert.equal(await merge.count(), 0);
  assert.equal(await page.getByTestId("git-scope-own").count(), 0, "an unknown number is not shown as a filter");
  assert.equal(executed.length, 0);
  console.log("PASS the branch card tells what it knows, plans before it runs, and stops a move that would lose commits");
} finally {
  await app?.close();
  await gateway.close();
  await rm(base, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
