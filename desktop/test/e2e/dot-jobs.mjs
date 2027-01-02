// 옆 패널 "dot 일" 의 결과 읽기이다 (plan 45). 읽지 못한 결과는 까닭과 다시 읽을 길을 보인다. 가짜 Gateway 를 쓰고 모델 턴은 없다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import * as fake from "../fake-gateway/fakeGateway.ts";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const userData = await mkdtemp(join(tmpdir(), "akra-dot-jobs-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result;
const job = (id, created_at) => ({
  id, state: "succeeded", instruction_preview: `Task of ${id}`, caller: "akra-desktop", delivery: "observed", phase: "complete", reason: null,
  conversation_url: null, outcome_unknown: false, created_at, updated_at: created_at, source_thread_id: listed.data[0].id, dot_usage: { points: null },
});
let resultError = "fixture result unavailable";
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  kernel: {
    kernel: "fixture-repo",
    queries: {},
    onRequest(method, params) {
      if (method !== "akra/kernel/query") return undefined;
      switch (params.query?.type) {
        case "dot_backend":
          return { result: { type: "dot_backend", dot_room: { state: "ready", reason: null, name: "worker", circuit: "closed" } } };
        case "delegations":
          return { result: { type: "delegations", delegations: params.query.source_thread_id ? [job("fixture-unread", 2), job("fixture-empty", 1)] : [] } };
        case "delegation_result":
          if (params.query.id === "fixture-empty") return { result: { type: "delegation_result", text: null } };
          return resultError ? { error: { code: -32000, message: resultError } } : { result: { type: "delegation_result", text: "dot **answer**" } };
      }
      return undefined;
    },
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
let app;
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("dot-jobs-open").click();
  const card = (id) => page.getByTestId("dot-job").filter({ hasText: `Task of ${id}` });
  await card("fixture-empty").getByText("결과 글이 없습니다.").waitFor();
  const unread = card("fixture-unread");
  await unread.getByRole("alert").filter({ hasText: resultError }).waitFor();
  assert.equal(await unread.getByTestId("dot-handoff").count(), 0);
  resultError = null;
  await unread.getByRole("button", { name: "다시 시도" }).click();
  await unread.getByTestId("dot-job-result").filter({ hasText: "dot answer" }).waitFor();
  assert.equal(await unread.getByTestId("dot-job-result").locator("strong").innerText(), "answer", "the result shows its Markdown");
  assert.equal(await unread.getByRole("alert").count(), 0);
  await unread.getByTestId("dot-handoff").waitFor();
  assert.ok(!gateway.receivedMethods.some((method) => method === "turn/start" || method === "turn/steer"));
  console.log("PASS a dot result that could not be read shows the reason and reads again");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
