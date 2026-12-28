// 화면 시험: 다음 턴 예약은 화면에 있는 대화에서만 저절로 이어진다. 다른 호스트의 대화를 열면 떠난 대화의 예약을 보류하고,
// 돌아와서 "예약 계속"을 눌러야 보낸다 (#4374). 두 호스트의 대화는 ID 가 같다. 모델은 부르지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import { closeApp } from "./fixtures/closeApp.mjs";
import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const desktopDir = resolve(fileURLToPath(new URL("../../", import.meta.url)));
const root = await mkdtemp(join(tmpdir(), "akra-queue-host-"));
const template = (await readFile(new URL("../fake-gateway/fixtures/thread-start.jsonl", import.meta.url), "utf8"))
  .trim().split(/\r?\n/).map((line) => JSON.parse(JSON.parse(line).text)).find((frame) => frame.result?.thread).result;
const known = (host) => ({ ...template.thread, id: "same", name: `${host} thread`, cwd: root, gitInfo: null, turns: [], status: { type: "active", activeFlags: [] } });
const running = (id) => ({ id, status: "inProgress", items: [{ type: "userMessage", id: `ask-${id}`, clientId: null, content: [{ type: "text", text: `work of ${id}`, text_elements: [] }] }],
  error: null, startedAt: 1, completedAt: null, durationMs: null });
const starts = [];
const gateway = await startFakeGateway(uniqueTestEndpoint(), [BASIC_RECORDING], {
  hosts: ["claude"],
  appServer(method, params, _id, host) {
    if (method === "thread/list") return { result: { data: params.archived ? [] : [known(host)], nextCursor: null } };
    if (method === "thread/resume") return { result: { ...template, cwd: root, thread: known(host) } };
    if (method === "thread/read") return { result: { thread: known(host) } };
    if (method === "thread/turns/list") return { result: { data: [running(`${host}-1`)], nextCursor: null, backwardsCursor: null } };
    if (method === "turn/start") {
      starts.push(`${host}: ${params.input[0].text}`);
      const turn = running(`${host}-${starts.length + 1}`);
      setTimeout(() => gateway.sendAppServerNotification("turn/started", { threadId: params.threadId, turn }, host), 50);
      return { result: { turn } };
    }
    return undefined;
  },
});
const finish = (host, id) => gateway.sendAppServerNotification("turn/completed", { threadId: "same", turn: { ...running(id), status: "completed", completedAt: 2, durationMs: 1 } }, host);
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
    await page.getByText(`work of ${host}-1`).waitFor();
  };
  // Claude 는 일하는 동안 글을 더 받지 않는다. 그래서 보내기 단추가 예약한다.
  const reserve = async (text, button = "composer-queue") => {
    await input.fill(text);
    await page.getByTestId(button).click();
    await queued.getByText(text).waitFor();
  };
  // 떠난 호스트의 예약은 완료 알림이 두 번 와도 가지 않는다. 화면에 있는 대화의 예약은 간다.
  const settle = () => new Promise((done) => setTimeout(done, 2_000));

  await open("local");
  await reserve("after local");
  await open("claude");
  finish("local", "local-1");
  finish("local", "local-1");
  await settle();
  assert.deepEqual(starts, [], "a reservation of a conversation that is not on the screen was sent");
  await reserve("after claude", "composer-send");
  await open("local");
  finish("claude", "claude-1");
  await settle();
  assert.deepEqual(starts, [], "the same holds for the other host");
  await queued.getByText("예약을 멈췄습니다").waitFor();
  await queued.getByRole("button", { name: "예약 계속", exact: true }).click();
  await queued.waitFor({ state: "detached" });
  assert.deepEqual(starts, ["local: after local"]);
  console.log("PASS a reservation waits when a conversation of another host opens, and goes once after the person continues");

  // 머무른 대화의 예약과, 대화가 아닌 화면을 보는 동안의 예약은 저절로 이어진다.
  await reserve("next local");
  await page.getByTestId("new-folder-thread").click();
  finish("local", "local-2");
  await assert.doesNotReject(async () => { for (let i = 0; starts.length < 2; i++) { if (i > 50) throw new Error("not sent"); await new Promise((done) => setTimeout(done, 200)); } });
  assert.deepEqual(starts.slice(1), ["local: next local"]);
  console.log("PASS a reservation still goes by itself while no other conversation is open");
} finally {
  await closeApp(app);
  await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }).catch(() => undefined);
}
