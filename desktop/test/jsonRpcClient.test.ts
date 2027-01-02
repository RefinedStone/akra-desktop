import { describe, expect, it, vi } from "vitest";

import { JsonRpcClient, JsonRpcError } from "../src/renderer/rpc/jsonRpcClient";

function createClient() {
  const sent: Array<Record<string, unknown>> = [];
  const client = new JsonRpcClient((text) => sent.push(JSON.parse(text) as Record<string, unknown>));
  return { client, sent };
}

describe("JsonRpcClient", () => {
  it("bounds read waits, removes pending entries, and ignores late responses without touching ordinary turns", async () => {
    vi.useFakeTimers();
    try {
      const { client, sent } = createClient();
      const turn = client.request("turn/start");
      const first = client.requestBounded("akra/auxiliary/usage", {}, 5000);
      const rejected = expect(first).rejects.toThrow("Gateway 가 제때 답하지 않았습니다. (akra/auxiliary/usage: timed out)");
      expect(client.pendingCount).toBe(2);
      await vi.advanceTimersByTimeAsync(5000);
      await rejected;
      expect(client.pendingCount).toBe(1);
      const second = client.requestBounded("akra/auxiliary/usage", {}, 5000);
      client.handleText(JSON.stringify({id:sent[1]?.id,result:"late"}));
      expect(client.pendingCount).toBe(2);
      client.handleText(JSON.stringify({id:sent[2]?.id,result:"new"}));
      await expect(second).resolves.toBe("new");
      client.handleText(JSON.stringify({id:sent[0]?.id,result:"turn"}));
      await expect(turn).resolves.toBe("turn");
      expect(client.pendingCount).toBe(0);
      expect(vi.getTimerCount()).toBe(0);
    } finally { vi.useRealTimers(); }
  });

  it("cancels on abort, reset, and send failure with no pending timer", async () => {
    vi.useFakeTimers();
    try {
      const { client, sent } = createClient();
      const controller = new AbortController();
      const pending = client.requestBounded("read", {}, 5000, controller.signal);
      const rejected = expect(pending).rejects.toThrow("cancelled");
      controller.abort();
      await rejected;
      expect(client.pendingCount).toBe(0);
      client.handleText(JSON.stringify({id:sent[0]?.id,result:"late"}));
      await expect(client.requestBounded("read", {}, 5000, controller.signal)).rejects.toThrow("cancelled");
      expect(sent).toHaveLength(1);
      const next = client.requestBounded("read", {}, 5000);
      const reset = expect(next).rejects.toThrow("disconnected");
      client.reset("disconnected");
      await reset;
      expect(client.pendingCount).toBe(0);
      const broken = new JsonRpcClient(() => { throw new Error("send failed"); });
      await expect(broken.requestBounded("read", {}, 5000)).rejects.toThrow("send failed");
      expect(broken.pendingCount).toBe(0);
      expect(vi.getTimerCount()).toBe(0);
    } finally { vi.useRealTimers(); }
  });

  it("matches responses to requests by id", async () => {
    const { client, sent } = createClient();
    const first = client.request<string>("a");
    const second = client.request<string>("b");
    client.handleText(JSON.stringify({ jsonrpc: "2.0", id: sent[1]?.id, result: "B" }));
    client.handleText(JSON.stringify({ jsonrpc: "2.0", id: sent[0]?.id, result: "A" }));
    await expect(first).resolves.toBe("A");
    await expect(second).resolves.toBe("B");
    expect(client.pendingCount).toBe(0);
  });

  it("rejects with JsonRpcError when the server returns an error", async () => {
    const { client, sent } = createClient();
    const pending = client.request("missing");
    client.handleText(
      JSON.stringify({ jsonrpc: "2.0", id: sent[0]?.id, error: { code: -32601, message: "nope" } }),
    );
    await expect(pending).rejects.toBeInstanceOf(JsonRpcError);
  });

  it("delivers notifications to listeners", () => {
    const { client } = createClient();
    const seen: string[] = [];
    const off = client.onNotification((method) => seen.push(method));
    client.handleText(JSON.stringify({ jsonrpc: "2.0", method: "turn/started", params: {} }));
    off();
    client.handleText(JSON.stringify({ jsonrpc: "2.0", method: "turn/completed", params: {} }));
    expect(seen).toEqual(["turn/started"]);
  });

  it("reset fails every pending request", async () => {
    const { client } = createClient();
    const pending = client.request("thread/list");
    client.reset("disconnected");
    await expect(pending).rejects.toThrow("Gateway 와의 연결이 끊겨 답을 받지 못했습니다. (thread/list: disconnected)");
    expect(client.pendingCount).toBe(0);
  });

  it("answers server requests with the handler result or method not found", async () => {
    const { client, sent } = createClient();
    client.handleText(JSON.stringify({ jsonrpc: "2.0", id: 9, method: "item/commandExecution/requestApproval" }));
    await Promise.resolve();
    expect(sent.at(-1)).toMatchObject({ id: 9, error: { code: -32601 } });

    client.setServerRequestHandler(async () => ({ decision: "decline" }));
    client.handleText(JSON.stringify({ jsonrpc: "2.0", id: 10, method: "item/commandExecution/requestApproval" }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(sent.at(-1)).toMatchObject({ id: 10, result: { decision: "decline" } });
  });

  it("ignores text that is not JSON", () => {
    const { client } = createClient();
    expect(() => client.handleText("not json")).not.toThrow();
  });
});
