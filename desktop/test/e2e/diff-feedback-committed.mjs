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
  const sent = page.getByTestId("sent-comments"), summary = sent.locator(":scope > summary");
  await summary.filter({ hasText: "보낸 의견 · 확인할 것 2개" }).click();
  const history = sent.getByTestId("feedback-history").filter({ hasText: "review the first line" });
  const review = history.getByTestId("feedback-review-status");
  const open = "지금 코드 보기";
  const fresh = history.getByTestId("feedback-review-diff");
  await history.getByRole("button", { name: open }).click();
  await fresh.getByTestId("snapshot-diff").waitFor();
  await fresh.getByText("의견을 보낸 뒤에 이 파일이 바뀌지 않았습니다.").waitFor();
  assert.equal(await review.textContent(), "review.txt 1번째 줄");

  await writeFile(join(root, file), current);
  git("add", "--", file);
  git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "-qm", "promote to tracked");
  await history.getByRole("button", { name: "코드 접기" }).click();
  await history.getByRole("button", { name: open }).click();
  await fresh.getByText("의견을 보낸 뒤에 이 파일이 바뀌었습니다.").waitFor({ timeout: 5_000 });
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

  // 다시 부탁하면 그 의견이 초안에 들어간다. 보내지 않는다.
  await history.getByRole("button", { name: "다시 부탁하기" }).click();
  await review.filter({ hasText: "다시 부탁함" }).waitFor();
  assert.equal(await page.getByTestId("composer-input").inputValue(), "앞에 보낸 의견을 다시 확인해 주세요. review.txt 1번째 줄:\n> review the first line\n\n");
  await fresh.getByText("다시 부탁한 뒤에 이 파일이 바뀌지 않았습니다.").waitFor();
  // 확인한 의견은 목록에서 빠지고, 되돌릴 수 있다. 목록은 열린 채로 있다.
  await history.getByRole("button", { name: "확인함" }).click();
  await summary.filter({ hasText: "확인할 것 1개" }).waitFor();
  assert.equal(await history.count(), 0);
  // 다른 대화에 다녀온 뒤에 되돌려도 목록에 다시 나타난다.
  await page.getByTestId("new-thread").first().click();
  await sent.waitFor({ state: "detached" });
  await page.getByTestId("thread-entry").first().click();
  await summary.filter({ hasText: "확인할 것 1개" }).click();
  await page.locator(".toast").filter({ hasText: "의견 1개를 확인했습니다." }).getByRole("button", { name: "되돌리기" }).click();
  await summary.filter({ hasText: "확인할 것 2개" }).waitFor();
  await review.filter({ hasText: "다시 부탁함" }).waitFor();
  await history.getByRole("button", { name: open }).click();
  await fresh.getByRole("button", { name: "원문 범위 보기" }).click();
  await fresh.getByRole("button", { name: "AI에게 피드백" }).click();
  await fresh.getByLabel("AI에게 보낼 의견", { exact: true }).fill("follow-up note");
  // 지시를 쓰다가 다른 화면에 다녀와도 쓰던 글이 남는다.
  await page.getByTestId("new-thread").first().click();
  await page.getByLabel("AI에게 보낼 의견").waitFor({ state: "detached" });
  await page.getByTestId("thread-entry").first().click();
  // 그 줄이 화면에 없으면 폼은 입력창 위에 있고, 어느 코드인지 보인다.
  await page.getByTestId("feedback-selection").waitFor();
  assert.equal(await page.getByTestId("feedback-selection").textContent(), current);
  assert.equal(await page.getByLabel("AI에게 보낼 의견").inputValue(), "follow-up note");
  await page.getByRole("button", { name: "초안에 담기" }).click();
  assert.equal(await page.getByLabel("담은 의견").inputValue(), "follow-up note");
  await summary.click();
  const mismatched = sent.getByTestId("feedback-history").filter({ hasText: "other worktree note" });
  await mismatched.getByRole("button", { name: open }).click();
  await mismatched.getByRole("alert").filter({ hasText: "다른 작업 폴더의 파일" }).waitFor();
  assert.equal(await mismatched.getByTestId("feedback-review-diff").count(), 0);
  assert.equal(await page.evaluate(key => localStorage.getItem(key), scoped.key), scoped.value);
  // 모두 확인하면 입력창 위에 아무것도 남지 않는다.
  await sent.getByRole("button", { name: "모두 확인함" }).click();
  await sent.waitFor({ state: "detached" });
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
