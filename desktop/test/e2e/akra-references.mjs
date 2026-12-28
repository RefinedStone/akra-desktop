// #3164 (plan 36 §5.8): an answer's akra: links become buttons that open a panel, a changed file, a commit, a
// planning task and another thread. Unknown or malformed references stay plain text. Fake Gateway, hidden window,
// no model turn.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import * as fake from "../fake-gateway/fakeGateway.ts";
import { isolatedGitEnvironment } from "./fixtures/isolatedGit.ts";
import { graphFixture } from "./fixtures/gitGraphGateway.mjs";
import { FIRST_PAGE_ROWS, SECOND_PAGE_ROWS, sha } from "./fixtures/gitGraphPages.mjs";

const root = await mkdtemp(join(tmpdir(), "akra-references-"));
const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const repo = join(root, "repo");
const cwd = repo.replaceAll("\\", "/");
const threadA = "01a1abfb-8f0a-7581-a8e4-c2953347f470", threadB = "01a1abfb-8f0a-7581-a8e4-c2953347f471";
const git = (...args) => execFileSync("git", ["-c", "core.autocrlf=false", "-c", "user.name=Fixture",
  "-c", "user.email=fixture@localhost.invalid", "-c", "commit.gpgsign=false", ...args], { cwd: repo, encoding: "utf8", windowsHide: true, env: isolatedGitEnvironment() });
const target = sha(FIRST_PAGE_ROWS + SECOND_PAGE_ROWS - 20);
const answer = [
  "[문서](akra:panel/docs)",
  "[review.txt](akra:review?path=review.txt&line=2)",
  `[커밋](akra:commit/${target})`,
  "[e2e 작성](akra:task/task-2)",
  `[다른 대화](akra:thread/${threadB})`,
  "[없는 패널](akra:panel/no-such-panel)",
  "[틀린 경로](akra:review?path=../outside)",
].join(" ");
const task = (rank, id, title) => ({ rank, task_id: id, direction_title: "Desktop", title, status: "ready", priority: 10 });
const kernel = {
  kernel: "sample-repo-0123abcd",
  queries: {
    thread_activity: { type: "thread_activity", threads: [] },
    auto_follow: { type: "auto_follow", max_turns: 3, paused: false },
    parallel: { type: "parallel", enabled: false },
    planning: { type: "planning", status: "ready_with_task", queue_summary: "2 tasks",
      active_tasks: [task(1, "task-1", "Show kernel events"), task(2, "task-2", "Write the e2e")], proposed_tasks: [], skipped_tasks: [] },
  },
};

try {
  await mkdir(repo);
  git("init", "-q");
  await writeFile(join(repo, "review.txt"), "one\nbase\nend\n");
  git("add", "--", "review.txt");
  git("commit", "-qm", "base");
  await writeFile(join(repo, "review.txt"), "one\ncandidate\nend\n");

  const recordings = [];
  for (const [i, source] of [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING].entries()) {
    const recording = join(root, `gateway-${i}.jsonl`);
    await writeFile(recording, (await readFile(source, "utf8")).replaceAll("/work/example-app", cwd));
    recordings.push(recording);
  }
  const resumeA = structuredClone(fake.loadReplayTable(recordings[1]).get("thread/resume").result);
  resumeA.thread.turns = [{ id: "reference-answer", status: "completed", itemsView: "full", startedAt: 1, completedAt: 2, durationMs: 1, error: null, items: [
    { type: "agentMessage", id: "reference-answer-item", text: answer, phase: "final_answer", memoryCitation: null, delivery: null, questions: null },
  ] }];
  const resumeB = JSON.parse(JSON.stringify(resumeA).replaceAll(threadA, threadB));
  resumeB.thread.turns[0].items[0].text = "Second conversation loaded";
  const resumed = [];
  const { handlers, commitRequests } = graphFixture();
  const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), recordings, {
    ...handlers,
    kernel,
    readThread: (params) => { resumed.push(params.threadId); return structuredClone(params.threadId === threadB ? resumeB : resumeA); },
    appServer(method) {
      if (method === "thread/list") return { result: { data: [
        { id: threadA, name: "Links A", preview: "Links A", cwd, updatedAt: 1762350899 },
        { id: threadB, name: "Links B", preview: "Links B", cwd, updatedAt: 1762350898 },
      ], nextCursor: null, backwardsCursor: null } };
      if (method === "akra/context/manifest") return { result: { manifest: { id: "a".repeat(64), entries: [] }, changed: false, unverifiedCount: 0 } };
    },
  });
  const env = { ...isolatedGitEnvironment(), AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile") };
  delete env.ELECTRON_RUN_AS_NODE;
  const app = await electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
    args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  try {
    const page = await app.firstWindow();
    await page.setViewportSize({ width: 1600, height: 900 });
    await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
    await page.getByTestId("thread-entry").filter({ hasText: "Links A" }).click();
    const buttons = page.getByTestId("akra-reference-link");
    await buttons.first().waitFor({ timeout: 15_000 });
    const message = page.locator(".markdown").filter({ hasText: "없는 패널" });
    assert.equal(await buttons.count(), 5, "only the five valid references become buttons");
    assert.equal(await message.locator('a[href^="akra:"]').count(), 0, "no akra: reference stays a navigable link");
    assert.match(await message.innerText(), /없는 패널/);
    assert.match(await message.innerText(), /틀린 경로/);
    const button = (label) => buttons.filter({ hasText: label });
    const pressed = (testId) => page.getByTestId(testId).getAttribute("aria-pressed");

    await button("문서").click();
    await page.getByTestId("documents-panel").waitFor();
    assert.equal(await pressed("documents-toggle"), "true");

    await button("review.txt").click();
    const file = page.getByTestId("git-file").filter({ has: page.locator('summary > code[title="review.txt"]') });
    await file.waitFor({ timeout: 15_000 });
    await page.waitForFunction(() => document.querySelector('[data-git-path="review.txt"] details')?.open === true, null, { timeout: 10_000 });
    assert.equal(await pressed("review-toggle"), "true");
    await file.locator('[data-context-line="2"][data-selected="true"]').waitFor({ timeout: 10_000 });

    await file.locator("summary").first().click();
    await file.getByTestId("snapshot-diff").waitFor({ state: "detached" });
    await page.getByTestId("review-back").click();
    await button("review.txt").click();
    await file.locator('[data-context-line="2"][data-selected="true"]').waitFor({ timeout: 10_000 });
    await page.getByTestId("review-back").click();
    await button("커밋").click();
    const row = page.locator(`[data-testid="git-graph-row"][data-commit="${target}"]`);
    // 연 커밋이 좁은 패널의 목록을 덮는다. 줄은 그 뒤에 있다.
    await row.waitFor({ state: "attached", timeout: 15_000 });
    await page.waitForFunction((id) => document.querySelector(`[data-commit="${id}"]`)?.getAttribute("aria-selected") === "true", target, { timeout: 10_000 });
    await page.getByTestId("git-commit-message").waitFor({ timeout: 10_000 });
    assert.ok(commitRequests.includes(target), "the commit row is selected and its detail is read");

    await button("e2e 작성").click();
    await page.getByTestId("kernel-panel").waitFor();
    await page.waitForFunction(() => document.activeElement?.getAttribute("data-task-id") === "task-2", null, { timeout: 15_000 });

    await button("review.txt").click();
    await file.locator('[data-context-line="2"][data-selected="true"]').waitFor({ timeout: 10_000 });
    await file.getByRole("button", { name: "AI에게 피드백" }).click();
    await file.getByLabel("AI에게 보낼 의견").waitFor();
    await page.getByTestId("review-back").click();
    await button("다른 대화").click();
    await page.getByText("Second conversation loaded", { exact: true }).waitFor({ timeout: 10_000 });
    assert.equal(await buttons.count(), 0);
    assert.ok(resumed.includes(threadB), "pressing the thread reference opens the other conversation");
    await page.setViewportSize({ width: 1024, height: 720 });
    await page.getByTestId("review-toggle").click();
    await file.waitFor({ timeout: 15_000 });
    assert.equal(await page.getByLabel("AI에게 보낼 의견").count(), 0);
    assert.equal(await page.getByTestId("right-panel").getAttribute("data-maximized"), "true",
      "feedback for A does not constrain review in B");
    console.log("PASS Electron akra: reference buttons open panel, review file, commit, task and thread; unknown references stay text");
  } finally {
    await app.close();
    await gateway.close();
  }
} finally {
  await rm(root, { recursive: true, force: true });
}
