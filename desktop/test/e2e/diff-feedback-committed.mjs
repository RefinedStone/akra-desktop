import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { APPROVAL_THREAD_LIST_RECORDING, APPROVAL_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const root = await mkdtemp(join(tmpdir(), "akra-feedback-committed-"));
const cwd = root.replaceAll("\\", "/");
const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const git = (...args) => execFileSync("git", ["-c", "core.autocrlf=false", ...args], { cwd: root, encoding: "utf8", windowsHide: true,
  env: { ...Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_"))), GIT_MASTER: "1" } });
const file = "review.txt";
const original = "original untracked selection\n";
const current = "current committed content\n";
const other = join(root, "other-worktree");
const threadId = "01a1abfb-8f0a-7581-a8e4-c2953347f470";
const turns = [];
let gateway;
let app;

try {
  git("init", "-q");
  git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "--allow-empty", "-qm", "base");
  git("worktree", "add", "--detach", other, "HEAD");
  await writeFile(join(root, file), original);
  await writeFile(join(other, file), "other worktree content\n");
  const recordings = await Promise.all([APPROVAL_THREAD_LIST_RECORDING, APPROVAL_TURN_RECORDING].map(async (source, i) => {
    const recording = join(root, `gateway-${i}.jsonl`);
    await writeFile(recording, (await readFile(source, "utf8")).replaceAll("/work/example-app", cwd));
    return recording;
  }));
  gateway = await startFakeGateway(uniqueTestEndpoint(), recordings, { appServer(method) {
    if (method === "akra/context/manifest") {
      return { result: { manifest: { id: "b".repeat(64), entries: [] }, changed: false, unverifiedCount: 0 } };
    }
    if (method === "turn/start" || method === "turn/steer") {
      turns.push(method);
      return { error: { code: -32602, message: "No turns in feedback review" } };
    }
    return undefined;
  } });
  const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile") };
  delete env.ELECTRON_RUN_AS_NODE;
  app = await electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
    args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow({ timeout: 15_000 });
  page.setDefaultTimeout(8_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor();
  const scoped = await page.evaluate(async ({ cwd, other, file, endpoint, threadId }) => {
    const { snapshot } = await window.akra.gitFileDiff(cwd, file, true, "untracked");
    const { snapshot: foreign } = await window.akra.gitFileDiff(other, file, true, "untracked");
    if (foreign.repositoryId !== snapshot.repositoryId || foreign.worktreeId === snapshot.worktreeId) {
      throw new Error("Expected another worktree belonging to the same repository.");
    }
    const scope = JSON.stringify(["file-draft-v1", endpoint, cwd, threadId]);
    const key = "akra.attachment-receipt.v1:fixture-untracked";
    const reference = { attachmentId: "untracked-note", filePath: file, oldPath: null, side: "new", startLine: 1, endLine: 1,
      sourceKind: snapshot.source, snapshotId: snapshot.snapshotId, repositoryId: snapshot.repositoryId,
      worktreeId: snapshot.worktreeId, feedback: "review the first line" };
    const feedback = [reference, { ...reference, attachmentId: "other-worktree", worktreeId: foreign.worktreeId,
      snapshotId: foreign.snapshotId, feedback: "other worktree note" }];
    const value = JSON.stringify({ scope, requestId: 1, manifestIds: ["a".repeat(64)], turnId: "fixture-turn", feedback });
    localStorage.setItem(key, value);
    window.dispatchEvent(new StorageEvent("storage", { key, newValue: value }));
    return { snapshotId: snapshot.snapshotId, key, value };
  }, { cwd, other, file, endpoint: gateway.endpoint, threadId });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("approval").waitFor();
  const receipt = page.getByTestId("attachment-receipt");
  await receipt.locator("summary").click();
  const history = receipt.getByTestId("feedback-history").filter({ hasText: "review the first line" });
  const review = history.getByTestId("feedback-review-status");
  const open = "같은 작업 트리의 새 diff 열기";
  const fresh = history.getByTestId("feedback-review-diff");
  await history.getByRole("button", { name: open }).click();
  await fresh.getByTestId("snapshot-diff").waitFor();
  assert.match(await review.textContent(), /미확인/);

  await writeFile(join(root, file), current);
  git("add", "--", file);
  git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "-qm", "promote to tracked");
  await history.getByRole("button", { name: open }).click();
  await review.filter({ hasText: "새 변경으로 재검토 필요" }).waitFor({ timeout: 5_000 });
  await fresh.getByTestId("snapshot-diff").getByRole("button", { name: "원문 범위 보기" }).click();
  await fresh.getByTestId("snapshot-context").getByText(current.trimEnd(), { exact: true }).waitFor();
  const preserved = await page.evaluate(async ({ cwd, scoped }) => ({
    receipt: localStorage.getItem(scoped.key),
    original: await window.akra.gitDiffContext(cwd, { source: "untracked", snapshotId: scoped.snapshotId, side: "new", startLine: 1, endLine: 1 }),
  }), { cwd, scoped });
  assert.equal(preserved.receipt, scoped.value);
  assert.equal(preserved.original.status, "available");
  assert.equal(preserved.original.text, original);
  assert.equal(preserved.original.current, false);
  await assert.rejects(page.evaluate(({ cwd, file }) => window.akra.gitFileDiff(cwd, file, true, "untracked"),
    { cwd, file }), /파일 상태가 변경되었거나/);

  for (const [choice, status] of [["재요청", "재요청하기로 기록"], ["반영 확인", "사용자 확인 완료"], ["보관", "보관함"]]) {
    await history.getByRole("button", { name: choice, exact: true }).click();
    await review.filter({ hasText: status }).waitFor();
  }
  await fresh.getByRole("button", { name: "AI에게 피드백" }).click();
  assert.equal(await page.getByTestId("feedback-selection").textContent(), current);
  await page.getByLabel("수정 지시", { exact: true }).fill("follow-up note");
  // 지시를 쓰다가 다른 화면에 다녀와도 쓰던 글이 남는다.
  await page.getByTestId("new-thread").first().click();
  await page.getByTestId("feedback-selection").waitFor({ state: "detached" });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("feedback-selection").waitFor();
  assert.equal(await page.getByLabel("수정 지시").inputValue(), "follow-up note");
  await page.getByRole("button", { name: "지시에 담기" }).click();
  assert.equal(await page.getByLabel("피드백 수정").inputValue(), "follow-up note");
  await receipt.locator("summary").click();
  const mismatched = receipt.getByTestId("feedback-history").filter({ hasText: "other worktree note" });
  await mismatched.getByRole("button", { name: open }).click();
  await mismatched.getByRole("alert").waitFor();
  assert.equal(await mismatched.getByTestId("feedback-review-diff").count(), 0);
  assert.equal(await page.evaluate(key => localStorage.getItem(key), scoped.key), scoped.value);
  assert.deepEqual(turns, []);
  assert.equal(git("diff", "HEAD", "--", file), "");
  assert.equal(await readFile(join(root, file), "utf8"), current);
} finally {
  try {
    if (app) {
      const child = app.process();
      await app.close();
      assert.ok(child.exitCode !== null || child.signalCode !== null, "fixture must quit Electron");
    }
  } finally {
    await gateway?.close();
    await rm(root, { recursive: true, force: true });
  }
}
