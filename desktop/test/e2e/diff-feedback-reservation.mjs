import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, writeFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { APPROVAL_THREAD_LIST_RECORDING, APPROVAL_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";
import { compare, openDiffTools } from "./fixtures/reviewMenu.mjs";

const root = await mkdtemp(join(tmpdir(), "akra-feedback-reservation-"));
const cwd = root.replaceAll("\\", "/");
const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const git = (...args) => execFileSync("git", ["-c", "core.autocrlf=false", ...args], { cwd: root, encoding: "utf8", windowsHide: true,
  env: { ...Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_"))), GIT_MASTER: "1" } });
const filepath = join(root, "review.txt");
const manifestId = "a".repeat(64);
const starts = [];
const threadId = "01a1abfb-8f0a-7581-a8e4-c2953347f470";
const activeTurn = { id: "01a1abfb-98d2-7ce1-ae1a-703e023db1e0", status: "completed", items: [], error: null };
let outcome = "accepted";
let holdManifest, holdStart;
let activeChild;

async function openThread(page) {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor();
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("approval").waitFor();
}

async function scenario(gateway, action, { quitWithReservation = false } = {}) {
  const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile") };
  delete env.ELECTRON_RUN_AS_NODE;
  const app = await electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
    args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const child = app.process();
  activeChild = child;
  try {
    const page = await app.firstWindow();
    await openThread(page);
    await action(page, app);
    if (quitWithReservation) {
      // The restart case deliberately leaves one reservation. Check the native warning before choosing Quit.
      const warning = await app.evaluate(({ app, dialog }) => {
        let prompt;
        dialog.showMessageBoxSync = (...args) => {
          prompt = args.at(-1);
          return prompt.cancelId;
        };
        app.quit();
        return prompt;
      });
      assert.equal(warning.defaultId, warning.cancelId);
      assert.match(warning.detail, /예약 입력 1건/);
      assert.equal(warning.buttons.at(-1), "종료");
      await app.evaluate(({ dialog }, expected) => {
        dialog.showMessageBoxSync = (...args) => {
          const prompt = args.at(-1);
          if (prompt.message === expected.message && prompt.detail === expected.detail) return prompt.buttons.indexOf("종료");
          return prompt.cancelId;
        };
      }, warning);
    }
    const exit = once(child, "exit", { signal: AbortSignal.timeout(15_000) });
    await Promise.all([app.close(), exit]);
    assert.equal(child.exitCode, 0, "fixture must quit Electron cleanly");
  } finally {
    if (child.exitCode === null && child.signalCode === null) {
      // Playwright can disconnect on a cancelled quit. Only stop this fixture's Electron process.
      const stopped = once(child, "exit", { signal: AbortSignal.timeout(5_000) });
      if (process.platform === "win32") {
        // Electron may run under a launcher. Stopping only the launcher leaves the profile locked.
        const taskkill = join(process.env.SystemRoot ?? "C:\\Windows", "System32", "taskkill.exe");
        spawnSync(taskkill, ["/PID", String(child.pid), "/T", "/F"], { windowsHide: true, timeout: 3_000 });
      } else {
        child.kill("SIGKILL");
      }
      await stopped;
    }
    activeChild = undefined;
  }
}

async function addNote(page, note, first = true) {
  if (first) {
    await page.getByTestId("review-toggle").click();
    await compare(page, "index_worktree");
    const file = page.getByTestId("git-file").filter({ has: page.locator('summary > code[title="review.txt"]') });
    await file.locator("summary").first().click();
    await openDiffTools(page, file);
    await file.getByLabel("고를 첫 줄").fill("2");
    await file.getByLabel("고를 끝 줄").fill("2");
    await file.getByRole("button", { name: "이 줄 보기" }).click();
  }
  await page.getByTestId("git-file").getByRole("button", { name: "AI에게 피드백" }).click();
  await page.getByLabel("AI에게 보낼 의견", { exact: true }).fill(note);
  await page.getByRole("button", { name: "초안에 담기" }).click();
}

const queueBox = page => page.getByTestId("queued-inputs");
const composer = page => page.getByTestId("composer-input");
const reserve = async page => {
  await page.getByTestId("composer-queue").click();
  await queueBox(page).getByText("검토한 첨부 포함").waitFor();
};
const receipt = (page, status) => page.getByTestId("attachment-receipt").and(page.locator(`[data-status="${status}"]`));
const sentComments = page => page.getByTestId("sent-comments");
/** 저장한 접수 기록의 요청 ID 와 턴 ID 이다. 새 것부터이다. */
const storedIds = page => page.evaluate(() => Object.keys(localStorage).filter(key => key.startsWith("akra.attachment-receipt.v1:")).sort().reverse()
  .map(key => JSON.parse(localStorage.getItem(key))).map(({ requestId, turnId }) => [requestId, turnId]));

try {
  git("init", "-q");
  await writeFile(filepath, "one\nbase\nend\n");
  git("add", "--", "review.txt");
  git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "-qm", "base");
  const index = git("diff", "--cached");
  await writeFile(filepath, "one\ncandidate\nend\n");
  const recordings = [];
  for (const [i, source] of [APPROVAL_THREAD_LIST_RECORDING, APPROVAL_TURN_RECORDING].entries()) {
    const recording = join(root, `gateway-${i}.jsonl`);
    await writeFile(recording, (await readFile(source, "utf8")).replaceAll("/work/example-app", cwd));
    recordings.push(recording);
  }
  const gateway = await startFakeGateway(uniqueTestEndpoint(), recordings, { appServer(method, params, id) {
    if (method === "akra/context/manifest") {
      const result = { manifest: { id: manifestId, entries: [] }, changed: false, unverifiedCount: 0 };
      const held = holdManifest;
      if (held) {
        holdManifest = undefined;
        held.entered.resolve();
        return { result: { ...result, changed: true }, replyAfter: held.reply.promise };
      }
      return { result };
    }
    assert.notEqual(method, "turn/steer", "reservation must not steer an active turn");
    if (method !== "turn/start") return;
    starts.push({ id, params });
    if (outcome === "drop") return null;
    if (outcome === "rejected") return { error: { code: -32602, message: "fixture rejected" } };
    return { result: { turn: { id: `feedback-turn-${starts.length}` } }, ...(holdStart && { replyAfter: holdStart.promise }) };
  } });
  const complete = () => gateway.sendAppServerNotification("turn/completed", { threadId, turn: activeTurn });
  try {
    await scenario(gateway, async page => {
      await composer(page).fill("original draft");
      await addNote(page, "original note");
      await reserve(page);
      await queueBox(page).getByRole("button", { name: "예약 취소 (초안 유지)" }).click();
      await queueBox(page).waitFor({ state: "detached" });
      assert.equal(await composer(page).inputValue(), "original draft");
      await reserve(page);
      assert.equal(starts.length, 0);
    }, { quitWithReservation: true });
    await scenario(gateway, async page => {
      assert.equal(await composer(page).inputValue(), "original draft");
      assert.equal(await page.getByLabel("담은 의견").inputValue(), "original note");
      assert.equal(await queueBox(page).count(), 0);
      await reserve(page);
      await writeFile(filepath, "one\nchanged while queued\nend\n");
      complete();
      await queueBox(page).getByRole("status").filter({ hasText: "초안을 보존했습니다" }).waitFor();
      await page.getByLabel("고를 때의 코드로 보내기").waitFor();
      assert.equal(starts.length, 0);
      assert.equal(await page.getByLabel("담은 의견").inputValue(), "original note");
      assert.equal(await composer(page).inputValue(), "original draft");
      await page.getByRole("button", { name: "첨부 삭제" }).click();
    });
    await scenario(gateway, async page => {
      await composer(page).fill("frozen body");
      await addNote(page, "frozen note");
      await page.getByText("보낼 내용 그대로 보기").click();
      const preview = await page.getByTestId("file-message-preview").innerText();
      await reserve(page);
      assert.ok(await page.getByTestId("composer-queue").isDisabled());
      await addNote(page, "later note", false);
      await composer(page).fill("later body");
      assert.equal(starts.length, 0);
      // 앞의 턴이 다른 것을 커밋했다. 고른 줄은 그대로이므로 예약한 의견이 간다.
      git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "-qm", "another change", "--allow-empty");
      complete();
      const accepted = sentComments(page);
      await accepted.waitFor();
      await page.getByTestId("file-attachment-card").getByLabel("담은 의견").waitFor();
      assert.equal(await page.getByLabel("담은 의견").inputValue(), "later note");
      assert.equal(await composer(page).inputValue(), "later body");
      assert.equal(starts.length, 1);
      assert.equal(starts[0].params.threadId, threadId);
      assert.equal(starts[0].params.input[0].text, preview);
      await accepted.locator("summary").click();
      assert.deepEqual(await storedIds(page), [[starts[0].id, "feedback-turn-1"]]);
      const history = accepted.getByTestId("feedback-history");
      await writeFile(filepath, "one\nmeasured replacement\nend\n");
      await history.getByRole("button", { name: "지금 코드 보기" }).click();
      const fresh = history.getByTestId("feedback-review-diff");
      await fresh.getByText("바뀌었습니다. 의견대로 고쳤는지 확인하세요.", { exact: false }).waitFor();
      await history.getByRole("button", { name: "다시 부탁하기" }).click();
      await history.getByTestId("feedback-review-status").filter({ hasText: "다시 부탁함" }).waitFor();
      assert.match(await composer(page).inputValue(), /^later body\n\n앞에 보낸 의견을 다시 확인해 주세요\./);
      await composer(page).fill("later body");
      assert.equal(starts.length, 1);
      if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT });
      await page.getByRole("button", { name: "첨부 삭제" }).click();
    });
    await scenario(gateway, async page => {
      const accepted = sentComments(page);
      await accepted.locator("summary").click();
      const history = accepted.getByTestId("feedback-history");
      await history.getByTestId("feedback-review-status").filter({ hasText: "다시 부탁함" }).waitFor();
      const originalReceipt = await page.evaluate(() => Object.entries(localStorage)
        .find(([key]) => key.startsWith("akra.attachment-receipt.v1:"))?.[1]);
      assert.ok(originalReceipt);
      git("add", "--", "review.txt");
      git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "-qm", "feedback revision");
      const openLatest = history.getByRole("button", { name: "지금 코드 보기" });
      const nothingLeft = "커밋했거나 되돌려서, 지금은 비교할 변경이 없습니다.";
      const fresh = history.getByTestId("feedback-review-diff");
      await openLatest.click();
      await fresh.getByText(nothingLeft).waitFor({ timeout: 5_000 });
      await history.getByRole("button", { name: "코드 접기" }).click();
      git("rm", "--", "review.txt");
      git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "-qm", "removed file");
      await openLatest.click();
      await fresh.getByText(nothingLeft).waitFor({ timeout: 5_000 });
      await history.getByRole("button", { name: "확인함" }).click();
      await accepted.waitFor({ state: "detached" });
      assert.ok(await page.evaluate(original => Object.values(localStorage).includes(original), originalReceipt));
      assert.equal(starts.length, 1, "reviewing a clean or deleted file must not send another turn");
      git("restore", "--source=HEAD^", "--staged", "--worktree", "--", "review.txt");
      git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "-qm", "restore tracked fixture");
      await writeFile(filepath, "one\nanother version\nend\n");
      outcome = "rejected";
      await addNote(page, "rejected note");
      await reserve(page);
      complete();
      await receipt(page, "rejected").waitFor();
      assert.equal(await page.getByLabel("담은 의견").inputValue(), "rejected note");
      assert.equal(starts.length, 2);
    });
    await scenario(gateway, async page => {
      outcome = "drop";
      await reserve(page);
      complete();
      await queueBox(page).getByText("접수 확인 중", { exact: true }).waitFor();
      await addNote(page, "added in flight");
      // 답을 기다리는 동안에는 결과를 모른다고 하지 않고, 기록을 지우게 하지 않는다. 다시 보냈으므로 거절된 기록도 없다.
      assert.equal(starts.length, 3);
      assert.equal(await page.getByTestId("attachment-receipt").count(), 0);
      await composer(page).fill("draft edited in flight");
      gateway.disconnectClients();
      await queueBox(page).getByText("결과 불명", { exact: true }).waitFor();
      await receipt(page, "unknown").waitFor();
      assert.equal(starts.length, 3);
    });
    await scenario(gateway, async page => {
      await receipt(page, "unknown").getByText("첨부가 갔는지 확인하지 못했습니다.", { exact: false }).waitFor();
      assert.deepEqual((await storedIds(page))[0], [starts[2].id, null]);
      assert.equal(await queueBox(page).count(), 0);
      assert.equal(await composer(page).inputValue(), "draft edited in flight");
      assert.deepEqual(await page.getByLabel("담은 의견").evaluateAll(list => list.map(note => note.value)), ["rejected note", "added in flight"]);
      complete();
      await page.locator('[data-testid="turn"][data-status="completed"]').last().waitFor();
      assert.equal(starts.length, 3, "unknown request must not replay after restart");
      assert.equal(git("diff", "--cached"), index);
    });
    await scenario(gateway, async page => {
      const originalFiles = await page.getByLabel("담은 의견").evaluateAll(list => list.map(note => note.value));
      await reserve(page);
      const held = { entered: Promise.withResolvers(), reply: Promise.withResolvers() };
      holdManifest = held;
      try {
        complete();
        await held.entered.promise;
        await queueBox(page).getByRole("button", { name: "예약 취소 (초안 유지)" }).click();
        await queueBox(page).waitFor({ state: "detached" });
        assert.equal(starts.length, 3, "cancellation alone does not send");
        await composer(page).fill("edited while preflight was pending");
        outcome = "rejected";
        const rejections = receipt(page, "rejected");
        const priorRejections = await rejections.count();
        await page.getByTestId("composer-send").click();
        await rejections.nth(priorRejections).waitFor({ timeout: 5_000 });
        assert.equal(starts.length, 4);
        assert.equal(starts[3].params.threadId, threadId);
        assert.equal(JSON.parse(starts[3].params.input[0].text).instruction, "edited while preflight was pending");
      } finally {
        held.reply.resolve();
      }
      const later = { ...activeTurn, id: "later-turn", items: [] };
      gateway.sendAppServerNotification("turn/started", { threadId, turn: { ...later, status: "inProgress" } });
      await page.getByTestId("composer-queue").click();
      gateway.sendAppServerNotification("turn/completed", { threadId, turn: { ...later, status: "completed" } });
      await queueBox(page).getByText("초안을 보존했습니다", { exact: false }).waitFor();
      assert.equal(starts.length, 5, "only explicit send and the new reservation reach the Gateway");
      assert.equal(await composer(page).inputValue(), "edited while preflight was pending");
      assert.deepEqual(await page.getByLabel("담은 의견").evaluateAll(list => list.map(note => note.value)), originalFiles);
    });
    // 한 창의 전송이 접수되어도, 그사이에 다른 창이 저장한 글과 첨부는 남는다 (#4373).
    await scenario(gateway, async (page, app) => {
      outcome = "accepted";
      holdStart = Promise.withResolvers();
      const opened = app.waitForEvent("window");
      await app.evaluate(({ Menu }) => Menu.getApplicationMenu().getMenuItemById("new-window").click());
      const other = await opened;
      await openThread(other);
      await composer(page).fill("sent from the first window");
      await reserve(page);
      complete();
      await composer(other).fill("written in the other window");
      const notes = await other.getByLabel("담은 의견").evaluateAll(list => list.map(note => note.value));
      assert.equal(notes.length, 2);
      const sent = async count => {
        for (let i = 0; starts.length < count; i++) {
          assert.ok(i < 100, "the window did not send");
          await new Promise(done => setTimeout(done, 100));
        }
      };
      await sent(6);
      holdStart.resolve();
      await queueBox(page).waitFor({ state: "detached" });
      assert.equal(await composer(page).inputValue(), "");
      assert.equal(await page.getByLabel("담은 의견").count(), 0);
      await other.reload();
      await openThread(other);
      assert.equal(await composer(other).inputValue(), "written in the other window");
      assert.deepEqual(await other.getByLabel("담은 의견").evaluateAll(list => list.map(note => note.value)), notes);
      // 의견을 빼 두고 글만 보낼 때에도 같다.
      gateway.sendAppServerNotification("turn/completed", { threadId, turn: { ...activeTurn, id: "feedback-turn-6" } });
      await other.getByTestId("composer-interrupt").waitFor({ state: "detached" });
      holdStart = Promise.withResolvers();
      for (const box of await other.getByRole("checkbox", { name: "포함", exact: true }).all()) await box.uncheck();
      await composer(other).fill("only text");
      await other.getByTestId("composer-send").click();
      await sent(7);
      await composer(page).fill("written in the first window");
      holdStart.resolve();
      await other.waitForFunction(() => document.querySelector('[data-testid="composer-input"]').value === "");
      await page.reload();
      await openThread(page);
      assert.equal(await composer(page).inputValue(), "written in the first window");
    });
    console.log("PASS Electron reservation cancellation/restart/stale gate, exact batch and request ID, rejection/unknown without replay, and separate persisted user review");
  } finally { await gateway.close(); }
} finally {
  if (!activeChild) await rm(root, { recursive: true, force: true, maxRetries: 5 });
}
