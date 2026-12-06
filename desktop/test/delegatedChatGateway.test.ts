import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { expect, test, vi } from "vitest";
import { WebSocketServer, type WebSocket } from "ws";

import { connectDelegatedChat } from "../src/delegation/gateway";
import type { ChatDispatchOptions } from "../src/delegation/messages";

test("the dedicated local socket registers, handles only chat callbacks, and unregisters", async () => {
  const temp = await mkdtemp(join(tmpdir(), "akra-chat-gateway-"));
  const endpoint = process.platform === "win32" ? `\\\\.\\pipe\\akra-chat-test-${process.pid}-${Date.now()}` : join(temp, "gateway.sock");
  const server = createServer();
  const gateway = new WebSocketServer({ server });
  server.listen(endpoint);
  await once(server, "listening");
  const dispatch = vi.fn().mockResolvedValue({ state: "ready" });
  const established = new Promise<WebSocket>((resolve) => gateway.once("connection", (ws) => {
    ws.once("message", (message) => {
      expect(JSON.parse(message.toString())).toMatchObject({ method: "akra/delegationDriver/register", params: {} });
      resolve(ws);
    });
  }));
  const connection = connectDelegatedChat({ endpoint }, dispatch);
  try {
    const ws = await established;
    const reply = once(ws, "message");
    ws.send(JSON.stringify({ jsonrpc: "2.0", id: "fixture-1", method: "akra/delegationDriver/status", params: {} }));
    expect(JSON.parse((await reply)[0].toString())).toEqual({ jsonrpc: "2.0", id: "fixture-1", result: { state: "ready" } });
    const denied = once(ws, "message");
    ws.send(JSON.stringify({ jsonrpc: "2.0", id: "fixture-2", method: "akra/delegationDriver/evaluate", params: {} }));
    expect(JSON.parse((await denied)[0].toString())).toMatchObject({ id: "fixture-2", error: { code: -32602 } });
    expect(dispatch).toHaveBeenCalledExactlyOnceWith("status", "", undefined, undefined);
    const chatUrl = "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc";
    const options = { session: { mode: "continue", chatUrl }, expectedAccountId: "fixture-account", maxResumes: 1, model: "model-switcher-gpt-6-thinking", effort: 2 } satisfies ChatDispatchOptions;
    const submit = (id: string, extra: object) => {
      const response = once(ws, "message");
      ws.send(JSON.stringify({
        jsonrpc: "2.0", id, method: "akra/delegationDriver/submit",
        params: { jobId: "attempt-A", instruction: "Fixture", ...extra },
      }));
      return response.then(([wire]) => JSON.parse(wire.toString()));
    };
    expect(await submit("unsafe", { ...options, session: { mode: "continue", chatUrl: "file:///etc/passwd" } }))
      .toMatchObject({ error: { code: -32602 } });
    expect(await submit("unbounded", { ...options, maxResumes: 3 })).toMatchObject({ error: { code: -32602 } });
    expect(await submit("invalid-model", { ...options, model: "bad selector" })).toMatchObject({ error: { code: -32602 } });
    expect(await submit("invalid-effort", { ...options, effort: 11 })).toMatchObject({ error: { code: -32602 } });
    expect(await submit("fractional-effort", { ...options, effort: 1.5 })).toMatchObject({ error: { code: -32602 } });
    expect(await submit("invalid-connector", { ...options, connector: { name: "Akra Tunnel", appId: "a b" } })).toMatchObject({ error: { code: -32602 } });
    expect(await submit("selected", options)).toMatchObject({ result: { state: "ready" } });
    expect(dispatch).toHaveBeenCalledTimes(2);
    expect(dispatch).toHaveBeenLastCalledWith("submit", "attempt-A", "Fixture", options);
    const connector = { name: "Akra Tunnel", appId: "connector_fixture" };
    expect(await submit("connector", { ...options, connector })).toMatchObject({ result: { state: "ready" } });
    expect(dispatch).toHaveBeenLastCalledWith("submit", "attempt-A", "Fixture", { ...options, connector });
    const png = { mimeType: "image/png", data: "iVBORw0KGgo=" };
    expect(await submit("image", { ...options, attachments: [png] })).toMatchObject({ result: { state: "ready" } });
    expect(dispatch).toHaveBeenLastCalledWith("submit", "attempt-A", "Fixture", { ...options, attachments: [png] });
    // The bytes must start with the type's signature; a renamed file is refused before any dispatch.
    for (const attachments of [[], [{ mimeType: "image/png", data: "R0lGODlh" }], [{ ...png, mimeType: "image/svg+xml" }]]) {
      expect(await submit("bad-image", { ...options, attachments })).toMatchObject({ error: { code: -32602 } });
    }
    // A 20 MiB image is far over the text-only message size; it still reaches the driver.
    const large = { mimeType: "image/png", data: Buffer.concat([Buffer.from("89504e470d0a1a0a", "hex"), Buffer.alloc(20 * 1024 * 1024 - 8)]).toString("base64") };
    expect(await submit("large-image", { ...options, attachments: [large] })).toMatchObject({ result: { state: "ready" } });
    expect(dispatch).toHaveBeenCalledTimes(5);
    const choose = (id: string, params: object) => {
      const response = once(ws, "message");
      ws.send(JSON.stringify({ jsonrpc: "2.0", id, method: "akra/delegationDriver/resolveApproval", params }));
      return response.then(([wire]) => JSON.parse(wire.toString()));
    };
    const choice = { jobId: "attempt-A", cardId: "card-1", decision: "allow_once", expectedAccountId: "fixture-account" };
    // Only allow_once and deny exist; "Always allow" cannot be requested. The account binding is required.
    expect(await choose("always", { ...choice, decision: "always_allow" })).toMatchObject({ error: { code: -32602 } });
    expect(await choose("unbound", { ...choice, expectedAccountId: undefined })).toMatchObject({ error: { code: -32602 } });
    expect(await choose("chosen", choice)).toMatchObject({ result: { state: "ready" } });
    expect(dispatch).toHaveBeenCalledTimes(6);
    expect(dispatch).toHaveBeenLastCalledWith("resolveApproval", "attempt-A", undefined, {
      expectedAccountId: "fixture-account", approval: { cardId: "card-1", decision: "allow_once" },
    });
    const unregister = once(ws, "message");
    connection.close();
    expect(JSON.parse((await unregister)[0].toString())).toMatchObject({ method: "akra/delegationDriver/unregister", params: {} });
  } finally {
    connection.close();
    gateway.clients.forEach((ws) => ws.terminate());
    gateway.close();
    server.close();
    await rm(temp, { recursive: true, force: true });
  }
});
