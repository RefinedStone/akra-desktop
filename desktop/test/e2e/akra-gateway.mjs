// Product window, local WebSocket fixture, disposable profile. No real turn.
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { _electron as electron } from "playwright-core";
import { APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";
import { clickTool } from "./fixtures/toolMenu.mjs";
import { closeApp } from "./fixtures/closeApp.mjs";

const root = resolve(import.meta.dirname, "../..");
const { deciding, feature } = JSON.parse(await readFile(join(root, "../tests/fixtures/akra_work_contract_v1.json"), "utf8")).methods.read.results;
const profile = await mkdtemp(join(tmpdir(), "akra-work-"));
let concealAnswer = true;
const rejected = [];
let state = { works: [], said: [] }, answering, listening, oldCodex, listens = 0;
const reads = [], writes = [], dropped = [], rooms = [], watches = [];
const messages = [{ id: "one", createdAt: "2026-11-14T02:10:00Z", author: "Fixture", fromDot: true, text: "방에서만 읽는 말" }];
let starts = 0;
const kernel = {
  kernel: "sample-repo-0123abcd",
  queries: {
    thread_activity: { type: "thread_activity", threads: [] },
    auto_follow: { type: "auto_follow", max_turns: 0, paused: false },
    parallel: { type: "parallel", enabled: false },
    planning: { type: "planning", status: "ready_without_task", active_tasks: [], proposed_tasks: [], skipped_tasks: [] },
  },
  onRequest(method, params) {
    if (method === "akra/kernel/command" && params.command?.type === "enable_parallel") {
      starts++;
      kernel.queries.parallel.status = "public repository requires parent opt-in";
      return { result: { processed: true } };
    }
  },
};
const gateway = await startFakeGateway(uniqueTestEndpoint(), [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING], {
  kernel,
  dots: [{ id: "dot-1", displayName: "Fixture", status: "active", kind: "orbit", paused: false, rootThreadId: null, messagingRoomId: "room-1" }],
  dotMessages: messages,
  onRequest(method, params) {
    if (method === "akra/dots/watch") watches.push(params.roomId);
    if (method === "akra/dots/messages") rooms.push(params.roomId);
    if (["akra/dots/send", "akra/dots/throw", "turn/start", "turn/steer"].includes(method)) throw new Error(method);
  },
  work(method, params) {
    if (method === "akra/work/read") {
      reads.push(params.after);
      if (concealAnswer && writes.length === 2) return { result: { works: deciding.works, said: state.said.slice(0, 2).filter(item => item.number > params.after) } };
      return { result: { ...(answering && { answering }), ...(listening && { listening }), ...(oldCodex && { oldCodex }), works: state.works, said: state.said.filter(item => item.number > params.after) } };
    }
    if (method === "akra/work/listen") {
      listens += 1;
      listening = "now";
      oldCodex = undefined;
      setTimeout(() => gateway.sendAppServerNotification("akra/work/changed", {}), 0);
      return { result: {} };
    }
    if (!dropped.some(request => request.method === method)) {
      dropped.push({ method, params });
      gateway.disconnectClients(); // No journal entry and no acknowledgement.
      return {};
    }
    if (method === "akra/work/say" && params.text === "거절된 원문") {
      rejected.push(params);
      return { error: { code: rejected.length === 1 ? -32603 : -32602, message: "fixture" } };
    }
    writes.push({ method, params });
    if (method === "akra/work/say") {
      if (state.said.length) {
        state.said.push({ ...deciding.said[0], ...params, number: 5 });
        gateway.disconnectClients(); // Only the acknowledgement was lost this time.
        return {};
      }
      state = structuredClone(deciding);
      state.said[0].workspace = params.workspace;
      return { result: { number: 1 } };
    }
    assert.equal(method, "akra/work/answer");
    assert.deepEqual(params, { workId: "w-1", questionId: "q-place", optionId: "below" });
    state = { works: feature.works, said: [...state.said, { ...feature.said[2], text: "체험 소개 바로 아래" }] };
    return { error: { code: -32603, message: "ack lost" } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: profile, AKRA_HOME: profile };
delete env.ELECTRON_RUN_AS_NODE;
let app;
async function open() {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("akra-open").click();
  return page;
}
// Hold the same browser lock used by the journal so both renderers see
// the same pending row until their clicks have been handled.
async function holdJournal(page) {
  await page.evaluate(() => new Promise(ready => {
    void navigator.locks.request("akra.work.outstanding.v1", () => new Promise(release => {
      window.addEventListener("release-test-journal", () => release(), { once: true });
      ready();
    }));
  }));
  return () => page.evaluate(() => window.dispatchEvent(new Event("release-test-journal")));
}

function resendButton(view) {
  return view.getByTestId("akra-workspace").getByRole("button", { name: "다시 보내기", exact: true });
}

async function resendFromBothWindows(page) {
  const opening = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu().getMenuItemById("new-window").click());
  const peer = await opening;
  await peer.getByTestId("akra-open").click();
  await peer.getByTestId("akra-input").fill(deciding.said[0].text);
  const release = await holdJournal(page);
  try {
    await Promise.all([resendButton(page).click(), resendButton(peer).click()]);
    await page.waitForFunction(async () => (await navigator.locks.query()).pending.some(lock => lock.name === "akra.work.outstanding.v1"));
    assert.equal(writes.length, 0);
  } finally {
    await release();
  }
  await Promise.all([page, peer].map(view => view.getByTestId("akra-pick-below").waitFor()));
  assert.deepEqual(writes, [dropped[0]]);
  await (await app.browserWindow(peer)).evaluate(win => win.destroy());
}

async function changeOptionsDuringResend(page) {
  const choice = page.getByTestId("akra-choice");
  const question = state.works[0].work.questions[0];
  const options = question.options;
  const change = (next) => {
    question.options = next;
    gateway.sendAppServerNotification("akra/work/changed", {});
  };
  // Two matching labels need an explicit choice. Never guess between them.
  change(options.map(option => ({ ...option, label: options[0].label })));
  await choice.getByText(/다시 보낼 답을 골라 주세요/).waitFor();
  assert.ok(await resendButton(page).isDisabled());
  await page.getByTestId("akra-pick-page").click();
  const release = await holdJournal(page);
  try {
    await resendButton(page).click();
    await page.waitForFunction(async () => (await navigator.locks.query()).pending.some(lock => lock.name === "akra.work.outstanding.v1"));
    change([{ id: "replacement", label: "바뀐 선택지" }]);
    await choice.getByText("바뀐 선택지").waitFor();
  } finally {
    await release();
  }
  // The chosen option disappeared while the journal was busy. No match remains.
  await choice.getByText(/다시 보낼 답을 골라 주세요/).waitFor();
  assert.ok(await resendButton(page).isDisabled());
  assert.equal(writes.length, 1);
  await page.getByTestId("akra-pick-replacement").click();
  assert.ok(await resendButton(page).isEnabled());
  change([{ id: "replacement", label: "한 번 더 바뀐 선택지" }]);
  await choice.getByText("한 번 더 바뀐 선택지").waitFor();
  await resendButton(page).waitFor();
  assert.ok(await resendButton(page).isDisabled(), "new wording needs a fresh choice");
  change(options);
  await page.waitForFunction(() => document.querySelector('[data-testid="akra-pick-below"]')?.getAttribute("aria-pressed") === "true");
}

try {
  let page = await open();
  const pendingCount = () => page.evaluate(() => JSON.parse(localStorage.getItem("akra.work.outstanding.v1")).rows.length);
  const reconnect = async () => {
    await page.getByTestId("akra-open").waitFor({ state: "hidden" });
    await page.getByTestId("akra-open").click();
  };
  const resend = () => resendButton(page);
  // A work is written for the folder that this screen shows. Without a folder Akra refuses the work.
  const project = page.getByTestId("akra-project");
  await project.getByRole("button", { name: "폴더 고르기…" }).click();
  await app.evaluate(({ dialog }, folder) => { dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [folder] }); }, profile);
  await project.locator(".menu > button").click();
  await project.locator(".picker-path").getByText(profile, { exact: true }).waitFor();
  await page.getByTestId("akra-input").fill(deciding.said[0].text);
  await page.getByTestId("akra-send").click();
  await reconnect();
  await page.getByText("전달되지 않은 것 같습니다.", { exact: true }).waitFor();
  assert.equal(await pendingCount(), 1);
  assert.equal(await page.getByTestId("akra-input").inputValue(), deciding.said[0].text);
  await page.getByTestId("akra-input").press("Enter");
  assert.equal(writes.length, 0);
  assert.equal(dropped[0].params.workspace, profile);
  await resendFromBothWindows(page);
  assert.equal(await pendingCount(), 0);
  await page.getByTestId("akra-pick-below").click();
  await reconnect();
  await resend().waitFor();
  assert.equal(await page.getByTestId("akra-pick-below").getAttribute("aria-pressed"), "true");
  assert.equal(writes.length, 1);
  await changeOptionsDuringResend(page);
  await resend().click();
  await resend().waitFor();
  assert.deepEqual(writes, dropped);
  assert.equal(await pendingCount(), 1);
  assert.equal(writes.length, 2);
  assert.ok(reads.includes(2));
  const talk = await page.getByTestId("akra-talk").innerText();
  assert.ok(await closeApp(app));
  app = undefined;
  page = await open();
  assert.equal(await page.getByTestId("akra-talk").innerText(), talk);
  assert.equal(await pendingCount(), 1);
  assert.ok(await page.getByTestId("akra-pick-below").isDisabled());
  concealAnswer = false;
  gateway.sendAppServerNotification("akra/work/changed", {});
  await page.getByTestId("akra-open-room").waitFor();
  assert.equal(await pendingCount(), 0);
  // Keep the issues panel open while a Codex build arrives. Only the person's click may start it.
  await clickTool(page, "issues-toggle");
  await page.getByTestId("issues-panel").waitFor();
  const view = structuredClone(feature.works[0]);
  view.work.repository.workspace = profile.replaceAll("\\", "/");
  const chunk = view.work.chunks[0];
  Object.assign(chunk, { state: "building", attemptId: "build1", pull: null });
  view.bots = [{ engine: "codex", role: "build", state: "thrown", attemptId: "build1", chunkId: chunk.id }];
  state.works = [view];
  gateway.sendAppServerNotification("akra/work/changed", {});
  const wait = page.getByTestId("akra-parallel-wait");
  await wait.waitFor();
  assert.equal(starts, 0);
  await wait.getByRole("button", { name: "병렬 실행 켜기" }).click();
  await wait.getByText("커널이 알린 이유").click();
  await wait.getByText("public repository requires parent opt-in").waitFor();
  gateway.sendKernelEvent({ type: "parallel", enabled: false, supervisor: {
    state: "prepare", agents: [], merge_head: "", merge_queue: [], notice: "push: blocked / cause: no remote",
    pool: { configured: 3, idle: 0, leased: 0, running: 0, awaiting_cleanup: 0, blocked: 0, missing: 0, unavailable: 0, exhausted: false },
  } });
  await wait.getByText(/브랜치를 push 할 GitHub 원격/).waitFor();
  kernel.queries.parallel = { type: "parallel", enabled: true };
  gateway.sendKernelEvent(kernel.queries.parallel);
  await wait.waitFor({ state: "hidden" });
  assert.equal(starts, 1);
  await clickTool(page, "issues-toggle");
  state.works = feature.works;
  gateway.sendAppServerNotification("akra/work/changed", {});

  await page.getByTestId("akra-open-room").click();
  await page.getByTestId("dot-message").filter({ hasText: "방에서만 읽는 말" }).waitFor();
  assert.deepEqual([...new Set(rooms)], ["room-1"]);
  state.said.push({ ...feature.said[4], number: 4, text: "알림 뒤에 보이는 말" });
  gateway.sendAppServerNotification("akra/work/changed", {});
  await page.getByTestId("akra-talk").getByText("알림 뒤에 보이는 말").waitFor();
  assert.ok(reads.includes(3));
  // The note under the input follows the Gateway. An older Gateway does not send the field.
  await page.getByTestId("akra-note").getByText("Akra는 아직 답할 수 없습니다.").waitFor();
  answering = true;
  gateway.sendAppServerNotification("akra/work/changed", {});
  await page.getByTestId("akra-note").getByText("하는 중에도 말할 수 있습니다.").waitFor();
  // A failed reply offers a retry, which shows that Akra listens again.
  listening = "failed";
  gateway.sendAppServerNotification("akra/work/changed", {});
  await page.getByTestId("akra-note").getByText("Akra가 답하지 못했습니다.").waitFor();
  await page.getByTestId("akra-listen").click();
  await page.getByTestId("akra-note").getByText("Akra가 듣는 중입니다…").waitFor();
  assert.equal(await page.getByTestId("akra-listen").count(), 0);
  assert.equal(listens, 1);
  // A Codex that is too old names its version. The same retry goes on after the update.
  listening = "failed";
  oldCodex = "0.144.0";
  gateway.sendAppServerNotification("akra/work/changed", {});
  await page.getByTestId("akra-note").getByText("Codex 0.145.0 이상이 필요합니다. 지금은 0.144.0입니다. Codex를 업데이트해 주세요.").waitFor();
  await page.getByTestId("akra-listen").click();
  await page.getByTestId("akra-note").getByText("Akra가 듣는 중입니다…").waitFor();
  assert.equal(listens, 2);
  listening = undefined;
  gateway.sendAppServerNotification("akra/work/changed", {});
  await page.getByTestId("akra-note").getByText("하는 중에도 말할 수 있습니다.").waitFor();
  await page.getByTestId("akra-input").fill("아직 보내지 않은 초안");
  const initialReads = reads.filter(n => n === 0).length;
  gateway.disconnectClients();
  await page.getByTestId("akra-open").waitFor({ state: "hidden" });
  await page.getByTestId("akra-open").click();
  await page.getByTestId("akra-talk").getByText("알림 뒤에 보이는 말").waitFor();
  assert.equal(await page.getByTestId("akra-talk").locator("p").count(), 4);
  assert.equal(await page.getByTestId("akra-input").inputValue(), "아직 보내지 않은 초안");
  await page.getByTestId("dot-message").first().waitFor();
  for (let i = 0; watches.length < 2 && i < 100; i++) await new Promise(resolve => setTimeout(resolve, 25));
  assert.deepEqual(watches, ["room-1", "room-1"]);
  gateway.setDotLiveState(true, true);
  messages.push({ ...messages[0], id: "two", text: "다시 붙은 방의 답" });
  gateway.setDotLiveState(true, false);
  await page.getByTestId("dot-message").filter({ hasText: "다시 붙은 방의 답" }).waitFor();
  assert.equal(writes.length, 2);
  assert.equal(reads.filter(n => n === 0).length, initialReads + 1);
  await page.getByTestId("akra-send").click();
  await reconnect();
  await page.getByTestId("akra-talk").getByText("아직 보내지 않은 초안").waitFor();
  assert.equal(await pendingCount(), 0);
  assert.equal(await resend().count(), 0);
  assert.equal(await page.getByTestId("akra-input").inputValue(), "");
  assert.equal(writes.length, 3);

  await page.getByTestId("akra-input").fill("거절된 원문");
  await page.getByTestId("akra-send").click();
  await resend().waitFor();
  await page.getByTestId("akra-input").fill("다음 초안");
  await resend().click();
  const swap = page.getByRole("button", { name: "입력창 글과 바꾸기" });
  await swap.waitFor();
  assert.equal(await page.getByTestId("akra-input").inputValue(), "다음 초안");
  await swap.click();
  assert.equal(await page.getByTestId("akra-input").inputValue(), "거절된 원문");
  await swap.click();
  assert.equal(await page.getByTestId("akra-input").inputValue(), "다음 초안");
  assert.equal(rejected.length, 2);
  assert.deepEqual(rejected[0], rejected[1]);
  assert.equal(await pendingCount(), 0);
} finally {
  if (app) await closeApp(app);
  await gateway.close();
  await rm(profile, { force: true, recursive: true });
}
