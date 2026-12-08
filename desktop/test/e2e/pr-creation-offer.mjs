// PR 생성 제안 카드 (#2819): 고정 키로 한 번만 보내고, 재전송된 기록은 카드를 늘리지 않으며, 만료된 제안은 버튼이 없다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import electronPath from "electron";
import { _electron } from "playwright-core";
import { startFakeGateway, uniqueTestEndpoint, APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING } from "../fake-gateway/fakeGateway.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const profile = await mkdtemp(join(tmpdir(), "akra-pr-offer-"));
const endpoint = uniqueTestEndpoint();
const offer = (number, expiresAt) => ({
  id: `pull_request:acme/project#${number}:1`, cause: "pr_creation_offered", revision: "1",
  subject: { kind: "pull_request", id: `acme/project#${number}` },
  summary: `PR #${number} 이 만들어졌습니다. Akra PR 흐름에 등록할까요?`, expires_at: expiresAt,
  next: [{ step: "ask_user" }, { step: "command", name: "decide_pr_creation_offer" }],
});
const later = new Date(Date.now() + 10 * 60_000).toISOString();
const register = offer(42, later);
const ignore = offer(43, later);
const expired = offer(44, new Date(Date.now() - 60_000).toISOString());
const answer = { result: { type: "attention", items: [register, ignore, expired] } };
const commands = [];
let attentionReads = 0;
let release = () => {};
const kernel = { kernel: "offer-repo", queries: {}, onRequest(method, params) {
  if (method === "akra/kernel/query" && params.query.type === "attention") { attentionReads++; return answer; }
  if (method !== "akra/kernel/command" || params.command.type !== "decide_pr_creation_offer") return undefined;
  commands.push(params);
  const { number, decision } = params.command;
  const result = { processed: true, result: { type: "pr_creation_offer_decided", repository: "acme/project", number,
    resolution: decision === "register" ? "registered" : "ignored", ...(decision === "register" ? { review: "started" } : {}) } };
  // 등록의 답은 시험이 풀 때까지 잡는다. 그동안 두 번째 누름이 보내지지 않아야 한다.
  return decision === "register" ? { result, replyAfter: new Promise(resolve => { release = resolve; }) } : { result };
} };
const gateway = await startFakeGateway(endpoint, [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING], { kernel });
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_USER_DATA: profile, AKRA_DESKTOP_HIDDEN: "1" };
delete env.ELECTRON_RUN_AS_NODE;
const app = await _electron.launch({ executablePath: electronPath, args: [desktop], env, timeout: 30_000 });
try {
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("thread-entry").first().click();
  await page.getByRole("button", { name: /현황판/ }).click();
  const list = page.getByTestId("kernel-attention");
  const card = item => list.locator("div.fleet-card").filter({ hasText: item.summary });
  await card(register).waitFor();

  // 같은 제안 기록이 두 번 와도 다시 읽은 목록의 카드는 하나이다.
  const before = attentionReads;
  for (let sequence = 1; sequence <= 2; sequence++) {
    gateway.sendKernelEvent({ type: "recorded", event: { sequence, recorded_at: new Date().toISOString(), kind: "pr_creation_offered",
      thread_id: "thread-1", repository: "acme/project", number: 42, head_sha: "a".repeat(40), revision: 1, expires_at: later } });
  }
  for (let wait = 0; attentionReads === before && wait < 100; wait++) await new Promise(resolve => setTimeout(resolve, 50));
  assert.ok(attentionReads > before, "a recorded pr_creation_ event must refresh attention");
  assert.equal(await card(register).count(), 1);
  console.log("PASS replayed pr_creation_offered keeps one card");

  const registerButton = card(register).getByRole("button", { name: "등록", exact: true });
  await registerButton.dblclick();
  assert.equal(await card(register).getByRole("button", { name: "등록", exact: true }).isDisabled(), true);
  assert.equal(await card(register).getByRole("button", { name: "이번만 무시" }).isDisabled(), true);
  release();
  await card(register).getByText("등록했습니다. 방어 리뷰를 한 번 시작했습니다.").waitFor();
  assert.equal(await card(register).getByRole("button").filter({ hasText: /^(등록|이번만 무시)$/ }).count(), 0);
  const registered = commands.filter(request => request.command.decision === "register");
  assert.equal(registered.length, 1, JSON.stringify(commands));
  assert.deepEqual(registered[0].command, { type: "decide_pr_creation_offer", repository: "acme/project", number: 42, revision: 1, decision: "register" });
  assert.equal(registered[0].idempotency_key, `pr-offer:${register.id}:register`);
  console.log("PASS double-click 등록 sends one decide_pr_creation_offer with the fixed key");

  await card(ignore).getByRole("button", { name: "이번만 무시" }).click();
  await card(ignore).getByText("이번 PR 은 무시했습니다.").waitFor();
  const ignored = commands.filter(request => request.command.decision === "ignore_once");
  assert.equal(ignored.length, 1);
  assert.equal(ignored[0].command.number, 43);
  assert.equal(ignored[0].idempotency_key, `pr-offer:${ignore.id}:ignore_once`);
  console.log("PASS 이번만 무시 sends ignore_once");

  await card(expired).getByText("만료됨").waitFor();
  assert.equal(await card(expired).getByRole("button", { name: "등록", exact: true }).count(), 0);
  assert.equal(await card(expired).getByRole("button", { name: "이번만 무시" }).count(), 0);
  assert.equal(commands.length, 2);
  console.log("PASS expired offer shows 만료됨 without buttons");
} finally {
  await app.close();
  await gateway.close();
  await rm(profile, { recursive: true, force: true, maxRetries: 5 });
}
