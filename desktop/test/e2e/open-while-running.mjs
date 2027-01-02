// 화면 시험: 진행 중인 턴의 맨 아래에서 명령의 출력을 펴면, 새 글이 와도 편 자리에 머문다. 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-open-while-running-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const script = ["npm test", ...Array.from({ length: 40 }, (_, line) => `echo step-${line}`)].join("\n");
const shell = "'C:\\Program Files\\WindowsApps\\Example.Runtime.v26-1218-836-0_26.1218.836.0_x64__abcdefghijklm\\native\\powershell\\pwsh.exe' -NoProfile -Command '" + script + "'";
const command = { type: "commandExecution", id: "run", command: shell, cwd: "/work", processId: null, source: "agent", status: "inProgress",
  commandActions: [{ type: "unknown", command: script }], aggregatedOutput: Array.from({ length: 200 }, (_, line) => `output ${line}`).join("\n"), exitCode: null, durationMs: null };
const ended = (id, status, exitCode) => ({ ...command, id, command: `echo ${id}`, commandActions: [], status, exitCode, aggregatedOutput: Array.from({ length: 200 }, (_, line) => `${id} ${line}`).join("\n") + "\n" });
const wideCommand = `echo wide ${"word ".repeat(200)}end`;
const turn = { id: "turn-1", status: "inProgress", error: null, startedAt: 1, completedAt: null, durationMs: null, items: [
  { type: "userMessage", id: "ask", content: [{ type: "text", text: "시험을 돌려 줘", text_elements: [] }] },
  { type: "agentMessage", id: "say", phase: "commentary", text: Array.from({ length: 30 }, (_, line) => `앞의 글 ${line}`).join("\n\n") }, command, ended("broken", "failed", 1), ended("good", "completed", 0),
  { ...ended("wide", "completed", 0), command: wideCommand, aggregatedOutput: "ok" }] };
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  appServer(method) {
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, status: { type: "active", activeFlags: [] }, turns: [] } } };
    if (method === "thread/turns/list") return { result: { data: [turn], nextCursor: null, backwardsCursor: null } };
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(10_000);
  await page.getByTestId("thread-entry").first().click({ timeout: 30_000 });
  const line = page.getByTestId("item-command").getByRole("button").first();
  await line.waitFor();
  // 숨긴 창은 1초에 한 번만 그릴 수 있다. 그래서 시간이 아니라 프레임을 기다린다.
  const frames = (count) => page.evaluate(async (wanted) => { for (let frame = 0; frame < wanted; frame += 1) await new Promise(requestAnimationFrame); }, count);
  await frames(6);
  const top = () => line.evaluate((element) => element.getBoundingClientRect().top);
  let writing = "next";
  const delta = (text) => gateway.sendAppServerNotification("item/agentMessage/delta", { threadId: listed.id, turnId: "turn-1", itemId: writing, delta: `${text}\n\n` });
  const write = async (name) => {
    for (let part = 0; part < 3; part += 1) delta(`${name} ${part}`);
    await page.getByText(`${name} 2`).waitFor();
    await frames(3);
  };
  const startWriting = (id) => {
    writing = id;
    gateway.sendAppServerNotification("item/started", { threadId: listed.id, turnId: "turn-1", startedAtMs: 1, item: { type: "agentMessage", id, text: "", phase: "commentary" } });
  };
  startWriting("next");
  await write("처음 글");
  const before = await top();

  // 새 글을 그릴 프레임이 이미 예약된 때에 편다. 글이 계속 오는 턴에서는 늘 이렇다.
  await page.evaluate(() => {
    const draw = window.requestAnimationFrame.bind(window), held = [];
    window.requestAnimationFrame = (callback) => held.push(callback);
    window.heldFrames = () => held.length;
    window.releaseFrames = () => { window.requestAnimationFrame = draw; for (const callback of held) draw(callback); };
  });
  delta("먼저 온 글");
  await page.waitForFunction(() => window.heldFrames() > 0, undefined, { polling: 50 });
  await line.evaluate((element) => element.click());
  await page.evaluate(() => window.releaseFrames());
  await page.getByText("output 0").waitFor();
  await page.getByText("먼저 온 글").waitFor();
  await frames(3);
  await write("이어지는 글");
  assert.ok(Math.abs(await top() - before) <= 2, `the opened command stays in place: moved ${await top() - before}px`);
  console.log("PASS an opened item stays in place while the turn goes on");

  await page.getByTitle("맨 아래로").click();
  await frames(4);
  await write("마지막 글");
  const left = await page.getByTestId("conversation").evaluate((element) => element.scrollHeight - element.scrollTop - element.clientHeight);
  assert.ok(left <= 10, `at the bottom the conversation follows the new text again: ${left}px left`);
  console.log("PASS the bottom follows new text again");

  assert.equal(await line.locator("code").innerText(), "npm test");
  const full = page.getByTestId("item-command").getByTestId("full-command");
  await full.locator("summary").click();
  assert.equal(await full.locator("pre").innerText(), shell);
  console.log("PASS an opened command shows the shell and its options on demand");

  // 명령과 출력은 따로 있다. 긴 명령이 출력을 가리지 않는다.
  const card = (text) => page.getByTestId("item-command").filter({ hasText: text });
  const running = card("npm test"), output = running.locator(".step-output:not(.step-command)");
  const place = (box) => box.evaluate((element) => ({ top: element.scrollTop, left: element.scrollHeight - element.scrollTop - element.clientHeight, height: element.clientHeight }));
  const print = (text) => gateway.sendAppServerNotification("item/commandExecution/outputDelta", { threadId: listed.id, turnId: "turn-1", itemId: "run", delta: `\n${text}` });
  assert.ok((await place(running.locator(".step-command").first())).height <= 110, "a long command keeps room for its output");
  assert.ok((await place(output)).left <= 2, "the output of a running command shows its end");
  print("new line 1");
  await output.getByText("new line 1").waitFor();
  await frames(3);
  assert.ok((await place(output)).left <= 2, "the output follows new lines");
  await output.evaluate((element) => { element.scrollTop = 40; });
  await frames(3);
  print("new line 2");
  await output.getByText("new line 2").waitFor();
  await frames(3);
  assert.equal((await place(output)).top, 40, "the output stays where the person reads");
  await output.evaluate((element) => { element.scrollTop = element.scrollHeight; });
  await frames(3);
  gateway.sendAppServerNotification("item/completed", { threadId: listed.id, turnId: "turn-1", completedAtMs: 2, item: { ...command, status: "completed", exitCode: 0, aggregatedOutput: `${command.aggregatedOutput}\nlast line` } });
  await output.getByText("last line").waitFor();
  await frames(3);
  assert.ok((await place(output)).left <= 2, "the last lines are on the screen when the command ends");
  console.log("PASS the output of a running command follows its end");

  assert.equal(await card("echo good").count(), 0, "a group that ended keeps only what failed or was opened");
  await page.getByTestId("item-activity").first().locator(".activity-summary").click();
  for (const [name, side] of [["broken", "left"], ["good", "top"]]) {
    await card(`echo ${name}`).getByRole("button").first().click();
    const box = card(`echo ${name}`).locator(".step-output:not(.step-command)");
    await box.waitFor();
    assert.ok((await place(box))[side] <= 2, `${name}: ${JSON.stringify(await place(box))}`);
  }
  console.log("PASS a failed command opens at the end of its output, and a good one at the start");

  // 긴 출력은 모두 펼 수 있다. 상자에서 보던 줄은 제자리에 있다. 접으면 상자가 화면에 보인다.
  const failed = card("echo broken"), box = failed.locator(".step-output:not(.step-command)"), more = failed.getByTestId("step-more");
  /** 출력의 `words` 가 있는 줄의 자리이다. */
  const lineAt = (words) => box.evaluate((element, words) => {
    const range = document.createRange(), text = element.lastChild, at = text.data.indexOf(words);
    range.setStart(text, at); range.setEnd(text, at + words.length);
    return range.getBoundingClientRect().top;
  }, words);
  assert.equal(await more.innerText(), "모두 보기 · 200줄");
  await more.scrollIntoViewIfNeeded();
  await frames(3);
  for (const [words, scroll] of [["broken 60", 60 / 200], ["broken 199", 1]]) {
    await box.evaluate((element, part) => { element.scrollTop = element.scrollHeight * part; }, scroll);
    await frames(3);
    const reading = await lineAt(words);
    await more.click();
    await frames(6);
    const { top, left } = await place(box);
    assert.ok(top + left <= 2, "the box shows all of its text");
    assert.ok(Math.abs(await lineAt(words) - reading) <= 2, `the line that the person reads stays: ${reading} -> ${await lineAt(words)}`);
    await more.filter({ hasText: "접기" }).click();
    await frames(6);
  }
  assert.ok((await place(box)).height <= 240);
  assert.ok((await place(box)).left <= 2, "a folded box shows the end again");
  const seen = await box.evaluate((element) => { const view = document.querySelector("[data-testid=conversation]").getBoundingClientRect(), at = element.getBoundingClientRect(); return at.top >= view.top - 1 && at.bottom <= view.bottom + 1; });
  assert.ok(seen, "the folded box is on the screen");
  console.log("PASS a long output opens to its full length and folds again");

  // 한 줄이 긴 명령은 터미널처럼 줄을 바꾼다. 그래도 상자보다 길면 모두 펼 수 있다.
  const wide = card("echo wide");
  await wide.getByRole("button").first().click();
  const written = wide.locator(".step-command").first(), all = wide.getByTestId("step-more");
  assert.ok(await written.evaluate((element) => element.scrollWidth <= element.clientWidth), "no part of the command is cut at the side");
  assert.equal(await all.innerText(), `모두 보기 · ${wideCommand.length.toLocaleString("ko")}자`);
  await all.click();
  await frames(3);
  assert.ok(await written.evaluate((element) => element.scrollHeight <= element.clientHeight));
  assert.equal(await card("echo good").locator(".step-command").first().evaluate((element) => element.nextElementSibling.dataset.testid), undefined, "a short command has no button");
  console.log("PASS a long line wraps");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
