// PR 생성 제안 결정 (#2819): 실패 뒤의 재시도는 새 키로 실행하고, 결과 없는 재전송 답은 지금 상태로 바꾼다.
import { describe, expect, it } from "vitest";
import { EMPTY_KERNEL_VIEW, KernelConnection, type KernelView } from "../src/renderer/kernel/kernelConnection";
import { JsonRpcClient } from "../src/renderer/rpc/jsonRpcClient";
import type { AttentionItem, CommandResponse } from "../src/renderer/kernel/protocol";

interface Sent {
  id: number;
  method: string;
  params: { command?: { type: string; [key: string]: unknown }; idempotency_key?: string };
}

const item = {
  id: "pull_request:acme/project#42:1", cause: "pr_creation_offered", revision: "1",
  subject: { kind: "pull_request", id: "acme/project#42" },
  summary: "PR #42 이 만들어졌습니다.", next: [],
} as unknown as AttentionItem;

function decided(resolution: string, changed: boolean, review?: string): CommandResponse {
  return { processed: true, result: { type: "pr_creation_offer_decided", repository: "acme/project", number: 42, changed,
    revision: 2, resolution, ...(review ? { review } : {}) } } as unknown as CommandResponse;
}

const replayed = { processed: true, operation: { op_id: 7, replayed: true, state: "accepted", next: { after: 7, query: "operation" } } } as CommandResponse;

/** 결정 명령마다 `answers` 의 다음 답을 돌려준다. 다른 요청은 빈 답이다. */
function harness(answers: CommandResponse[]) {
  const sent: Sent[] = [];
  const client = new JsonRpcClient((text) => {
    const request = JSON.parse(text) as Sent;
    const isDecision = request.params.command?.type === "decide_pr_creation_offer";
    if (isDecision) sent.push(request);
    const result = isDecision ? answers.shift() : { type: "attention", items: [] };
    queueMicrotask(() => client.handleText(JSON.stringify({ jsonrpc: "2.0", id: request.id, result })));
  });
  let view: KernelView = EMPTY_KERNEL_VIEW;
  const connection = new KernelConnection(client, { getKernel: () => view, setKernel: (next: KernelView) => { view = next; } });
  return { connection, keys: () => sent.map((request) => request.params.idempotency_key) };
}

describe("PR creation offer decision", () => {
  it("retries a failed register with a new key so the retry executes", async () => {
    const { connection, keys } = harness([{ processed: true, failure: "GitHub read timed out" } as CommandResponse, decided("registered", true, "started")]);
    await expect(connection.decidePrCreationOffer(item, "register")).rejects.toThrow("GitHub read timed out");
    await expect(connection.decidePrCreationOffer(item, "register")).resolves.toEqual({ state: "registered", review: "started" });
    expect(keys()).toEqual([`pr-offer:${item.id}:1:register:0`, `pr-offer:${item.id}:1:register:1`]);
  });

  // 커널은 128자를 넘는 키를 거절한다. GitHub 의 저장소 이름은 100자, 소유자는 39자까지이다.
  it("keeps the key of a long repository name inside the kernel limit and still separates every decision", async () => {
    const long = (name: string) => ({ ...item, id: `pull_request:${name}#42:1`, subject: { kind: "pull_request", id: `${name}#42` } }) as unknown as AttentionItem;
    const offer = long(`acme/${"p".repeat(100)}`);
    const failed = { processed: true, failure: "GitHub read timed out" } as CommandResponse;
    const { connection, keys } = harness([failed, decided("registered", true), decided("ignored", true), decided("registered", true)]);
    await expect(connection.decidePrCreationOffer(offer, "register")).rejects.toThrow("GitHub read timed out");
    await connection.decidePrCreationOffer(offer, "register");
    await connection.decidePrCreationOffer(offer, "ignore_once");
    await connection.decidePrCreationOffer(long(`acme/${"p".repeat(99)}q`), "register");
    expect(new Set(keys()).size).toBe(4);
    for (const key of keys()) expect(key!.length).toBeLessThanOrEqual(128);
    // 다른 창도 같은 결정에 같은 키를 보내야 커널이 한 번만 실행한다.
    const other = harness([decided("registered", true)]);
    await other.connection.decidePrCreationOffer(offer, "register");
    expect(other.keys()).toEqual([keys()[0]]);
  });

  it("turns a replay without a result into the real state and never into registered", async () => {
    const { connection, keys } = harness([replayed, decided("evidence_changed", false)]);
    await expect(connection.decidePrCreationOffer(item, "register")).resolves.toEqual({ state: "evidence_changed" });
    expect(keys()).toEqual([`pr-offer:${item.id}:1:register:0`, `pr-offer:${item.id}:1:register:1`]);
  });

  it("reports an error instead of a state when the kernel keeps answering without a result", async () => {
    const { connection } = harness([replayed, replayed]);
    await expect(connection.decidePrCreationOffer(item, "register")).rejects.toThrow("지금 상태");
  });

  it("shows what another window decided and a stale revision as superseded", async () => {
    const stale = { processed: true, rejection: { reason: "decision_superseded", message: "changed", next: [] } } as unknown as CommandResponse;
    const { connection } = harness([decided("ignored", false), stale]);
    await expect(connection.decidePrCreationOffer(item, "register")).resolves.toEqual({ state: "ignored" });
    await expect(connection.decidePrCreationOffer(item, "register")).resolves.toEqual({ state: "superseded" });
  });
});
