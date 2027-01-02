// 화면 시험: 다음 턴 예약은 다른 호스트의 대화를 봐도 자기 대화로 한 번만 간다. 첨부가 있으면 떠날 때 멈추고 알린다.
// 두 호스트의 대화는 ID 가 같다. 모델은 부르지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { closeApp } from "./fixtures/closeApp.mjs";
import { attachRange } from "./fixtures/composerBar.mjs";
import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const root = await mkdtemp(join(tmpdir(), "akra-queue-host-"));
const template = (await readFile(new URL("../fake-gateway/fixtures/thread-start.jsonl", import.meta.url), "utf8"))
  .trim().split(/\r?\n/).map((line) => JSON.parse(JSON.parse(line).text)).find((frame) => frame.result?.thread).result;
const known = (host) => ({ ...template.thread, id: "same", name: `${host} thread`, cwd: root, gitInfo: null, turns: [], status: { type: "active", activeFlags: [] } });
const running = (id) => ({ id, status: "inProgress", items: [{ type: "userMessage", id: `ask-${id}`, clientId: null, content: [{ type: "text", text: `work of ${id}`, text_elements: [] }] }],
  error: null, startedAt: 1, completedAt: null, durationMs: null });
const starts = [];
/** 호스트마다 대화의 턴이다. 새것이 앞에 온다. */
const turns = { local: [running("local-1")], claude: [running("claude-1")] };
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING], {
  hosts: ["claude"],
  appServer(method, params, _id, host) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [known(host)], nextCursor: null } };
    if (method === "thread/resume") return { result: { ...template, cwd: root, thread: known(host) } };
    if (method === "thread/read") return { result: { thread: known(host) } };
    if (method === "thread/turns/list") return { result: { data: turns[host], nextCursor: null, backwardsCursor: null } };
    if (method === "akra/context/manifest") return { result: { manifest: { id: "a".repeat(64), entries: [] }, changed: false, unverifiedCount: 0 } };
    if (method === "turn/start") {
      starts.push(`${host}: ${params.input[0].text}`);
      const turn = running(`${host}-${starts.length + 1}`);
      turns[host].unshift(turn);
      setTimeout(() => gateway.sendAppServerNotification("turn/started", { threadId: params.threadId, turn }, host), 50);
      return { result: { turn } };
    }
    return undefined;
  },
});
const finish = (host, id) => {
  const turn = { ...running(id), status: "completed", completedAt: 2, durationMs: 1 };
  turns[host] = turns[host].map((each) => each.id === id ? turn : each);
  gateway.sendAppServerNotification("turn/completed", { threadId: "same", turn }, host);
};
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "user-data"), AKRA_HOME: root };
delete env.ELECTRON_RUN_AS_NODE;

const app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("claude-offer-open").click();
  await page.getByTestId("confirm").getByRole("button", { name: "켜기" }).click();
  const queued = page.getByTestId("queued-inputs"), input = page.getByTestId("composer-input");
  const open = async (host) => {
    await page.getByTestId(host === "local" ? "thread-entry" : "remote-thread-entry").filter({ hasText: `${host} thread` }).click();
    await page.getByTestId("conversation").getByText(`work of ${host}-1`).waitFor();
  };
  // Claude 는 일하는 동안 글을 더 받지 않는다. 그래서 보내기 단추가 예약한다.
  const reserve = async (text, button = "composer-queue") => {
    await input.fill(text);
    await page.getByTestId(button).click();
    await queued.getByText(text).waitFor();
  };
  const settle = () => new Promise((done) => setTimeout(done, 2_000));

  await open("local");
  await reserve("after local");
  await open("claude");
  finish("local", "local-1");
  finish("local", "local-1");
  await settle();
  assert.deepEqual(starts, ["local: after local"], "it goes one time to its own host, also after two end notices");
  await reserve("after claude", "composer-send");
  await open("local");
  finish("claude", "claude-1");
  await settle();
  assert.deepEqual(starts, ["local: after local", "claude: after claude"], "the same holds for the other host");
  assert.equal(await queued.count(), 0);
  assert.equal(await page.locator(".toast").count(), 0);
  console.log("PASS a reservation goes to its own host while a conversation of another host is open");

  // 대화가 아닌 화면을 보는 동안에도 이어진다.
  await reserve("next local");
  await page.getByTestId("new-folder-thread").click();
  finish("local", "local-2");
  await assert.doesNotReject(async () => { for (let i = 0; starts.length < 3; i++) { if (i > 50) throw new Error("not sent"); await new Promise((done) => setTimeout(done, 200)); } });
  assert.deepEqual(starts.slice(2), ["local: next local"]);
  console.log("PASS a reservation goes while no conversation is on the screen");

  execFileSync("git", ["init", "-q"], { cwd: root, windowsHide: true }); // 첨부는 저장소의 파일만 받는다.
  await writeFile(join(root, "sample.txt"), "one\ntwo\n");
  await open("local");
  await attachRange(page, "sample.txt", 1, 1);
  await reserve("with a file");
  await open("claude");
  await page.locator(".toast").filter({ hasText: "'local thread' 대화의 예약이 기다립니다. 다른 대화로 옮겨서" }).waitFor();
  finish("local", "local-4");
  await settle();
  assert.equal(starts.length, 3, "attached files wait for the person");
  await open("local");
  await queued.getByRole("button", { name: "예약 계속", exact: true }).waitFor();
  console.log("PASS a reservation with an attached file waits and says so");
} finally {
  await closeApp(app);
  await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }).catch(() => undefined);
}
