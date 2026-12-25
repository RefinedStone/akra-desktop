import { createHash } from "node:crypto";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { expect, test, vi } from "vitest";
import { WebSocketServer, type WebSocket } from "ws";

import { connectDelegatedChat } from "../src/delegation/gateway";
import type { ChatDispatchOptions, ChatReport } from "../src/delegation/messages";

test("a standalone Web Host owner starts a missing Gateway and registers on local control", async () => {
  const temp = await mkdtemp(join(tmpdir(), "akra-owner-"));
  const endpoint = process.platform === "win32" ? "\\\\.\\pipe\\akra-owner-test-" + process.pid : join(temp, "g.sock");
  const server = createServer();
  const gateway = new WebSocketServer({ server });
  const startDaemon = vi.fn(() => { server.listen(endpoint); });
  const dispatch = vi.fn();
  const observed: unknown[] = [];
  gateway.on("connection", (ws, request) => {
    ws.once("message", (data) => {
      const message = JSON.parse(data.toString());
      observed.push({ route: request.url, ...message });
      ws.send(JSON.stringify({ jsonrpc: "2.0", id: message.id, result: { protocolVersion: 1, generation: "fixture" } }));
    });
  });
  const owner = connectDelegatedChat({ endpoint, localControl: true, startDaemon }, dispatch);
  try {
    await vi.waitFor(() => expect(owner.isRegistered()).toBe(true), { timeout: 4_000 });
    expect(startDaemon).toHaveBeenCalledTimes(1);
    expect(observed).toMatchObject([{
      route: "/host/akra-control", method: "akra/delegationDriver/register",
      params: { role: "webHost", protocolVersion: 1, accountBoundSubmit: true },
    }]);
    // Installing a Core that supports scoped Stop is not Web Host authorization to use it.
    expect(observed[0]).not.toHaveProperty("params.boundStop");
    expect(dispatch).not.toHaveBeenCalled();
  } finally {
    owner.close();
    gateway.clients.forEach((ws) => ws.terminate());
    gateway.close();
    server.close();
    await rm(temp, { recursive: true, force: true });
  }
});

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
    expect(dispatch).toHaveBeenCalledExactlyOnceWith("status", "", undefined, undefined, expect.any(Function));
    const chatUrl = "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc";
    const options = { session: { mode: "continue", chatUrl }, expectedAccountId: "fixture-account", maxResumes: 1, model: "legacy:gpt-6", effort: 2 } satisfies ChatDispatchOptions;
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
    expect(await submit("invalid-legacy", { ...options, model: "legacy:gpt-6-sol" })).toMatchObject({ error: { code: -32602 } });
    expect(await submit("invalid-effort", { ...options, effort: 11 })).toMatchObject({ error: { code: -32602 } });
    expect(await submit("fractional-effort", { ...options, effort: 1.5 })).toMatchObject({ error: { code: -32602 } });
    expect(await submit("invalid-connector", { ...options, connector: { name: "Akra Tunnel", appId: "a b" } })).toMatchObject({ error: { code: -32602 } });
    expect(await submit("selected", options)).toMatchObject({ result: { state: "ready" } });
    expect(dispatch).toHaveBeenCalledTimes(2);
    expect(dispatch).toHaveBeenLastCalledWith("submit", "attempt-A", "Fixture", options, expect.any(Function));
    const connector = { name: "Akra Tunnel", appId: "connector_fixture" };
    expect(await submit("connector", { ...options, connector })).toMatchObject({ result: { state: "ready" } });
    expect(dispatch).toHaveBeenLastCalledWith("submit", "attempt-A", "Fixture", { ...options, connector }, expect.any(Function));
    const png = { mimeType: "image/png", data: "iVBORw0KGgo=" };
    expect(await submit("image", { ...options, attachments: [png] })).toMatchObject({ result: { state: "ready" } });
    expect(dispatch).toHaveBeenLastCalledWith("submit", "attempt-A", "Fixture", { ...options, attachments: [png] }, expect.any(Function));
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
    }, expect.any(Function));
    const scope = { version: 1, webHostId: "fixture-host", accountFingerprint: "a".repeat(64),
      threadId: "thread-A", turnId: "attempt-A" };
    const call = (id: string, method: string, params: object) => {
      const response = once(ws, "message");
      ws.send(JSON.stringify({ jsonrpc: "2.0", id, method: "akra/delegationDriver/" + method, params }));
      return response.then(([wire]) => JSON.parse(wire.toString()));
    };
    // A mixed-version Gateway must not turn an account-bound mutation into an
    // old unbound one by dropping unsupported fields.
    expect(await submit("bound-submit", { ...options, boundStopScope: scope }))
      .toMatchObject({ id: "bound-submit", error: { code: -32602 } });
    expect(await submit("scoped-submit", { ...options, scope }))
      .toMatchObject({ id: "scoped-submit", error: { code: -32602 } });
    expect(await choose("scoped-approval", { ...choice, scope }))
      .toMatchObject({ id: "scoped-approval", error: { code: -32602 } });
    expect(await choose("bound-approval", { ...choice, boundStopScope: scope }))
      .toMatchObject({ id: "bound-approval", error: { code: -32602 } });
    expect(await choose("null-approval-scope", { ...choice, scope: null }))
      .toMatchObject({ id: "null-approval-scope", error: { code: -32602 } });
    const stop = { jobId: "attempt-A", scope, expiresAtMs: Date.now() + 5000 };
    expect(await call("scoped-stop", "stopBound", stop))
      .toMatchObject({ id: "scoped-stop", error: { code: -32602 } });
    expect(await call("no-downgrade", "stop", stop))
      .toMatchObject({ id: "no-downgrade", error: { code: -32602 } });
    expect(await call("no-expiry-drop", "stop", { jobId: stop.jobId, expiresAtMs: stop.expiresAtMs }))
      .toMatchObject({ id: "no-expiry-drop", error: { code: -32602 } });
    // Observation can start a queued send, so it must not downgrade scope either.
    expect(await call("scoped-observe", "observe", { jobId: "attempt-A", scope }))
      .toMatchObject({ id: "scoped-observe", error: { code: -32602 } });
    expect(await call("bound-observe", "observe", { jobId: "attempt-A", boundStopScope: scope }))
      .toMatchObject({ id: "bound-observe", error: { code: -32602 } });
    expect(dispatch).toHaveBeenCalledTimes(6);
    // The old wire still targets only the named job. Keep tolerance for
    // non-scope metadata on observation even though the driver uses only jobId.
    expect(await call("legacy-observe", "observe", { jobId: "attempt-B", waitMs: 100, _meta: {} })).toHaveProperty("result");
    expect(dispatch).toHaveBeenLastCalledWith("observe", "attempt-B", undefined, undefined, expect.any(Function));
    expect(await call("legacy-stop", "stop", { jobId: "attempt-A" })).toHaveProperty("result");
    expect(dispatch).toHaveBeenLastCalledWith("stop", "attempt-A", undefined, undefined, expect.any(Function));
    expect(dispatch).toHaveBeenCalledTimes(8);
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

test("a Web Host with an identity takes a scope that names it, this job and the same account", async () => {
  const temp = await mkdtemp(join(tmpdir(), "akra-bound-gateway-"));
  const endpoint = process.platform === "win32" ? "\\\\.\\pipe\\akra-bound-test-" + process.pid : join(temp, "gateway.sock");
  const server = createServer();
  const gateway = new WebSocketServer({ server });
  server.listen(endpoint);
  await once(server, "listening");
  const dispatch = vi.fn().mockResolvedValue({ state: "stopped" });
  const registrations: unknown[] = [];
  const replies = new Map<string, unknown>();
  const established = new Promise<WebSocket>(resolve => gateway.once("connection", ws => ws.on("message", data => {
    const message = JSON.parse(data.toString());
    if (message.method === undefined) { replies.set(message.id, message); return; }
    if (!message.method.endsWith("/register")) return;
    registrations.push(message.params);
    // The first answer is the one of a Gateway that does not know the identity field.
    ws.send(JSON.stringify(registrations.length === 1
      ? { jsonrpc: "2.0", id: message.id, error: { code: -32602, message: "unsupported Web Host registration role or protocol version" } }
      : { jsonrpc: "2.0", id: message.id, result: { protocolVersion: 1, generation: "fixture" } }));
    resolve(ws);
  })));
  const connection = connectDelegatedChat({ endpoint, localControl: true, stopHostId: "fixture-host" }, dispatch);
  try {
    const ws = await established;
    await vi.waitFor(() => expect(connection.isRegistered()).toBe(true));
    expect(registrations).toMatchObject([{ boundStopHostId: "fixture-host" }, { nativeWebApproval: true }]);
    expect(registrations[1]).not.toHaveProperty("boundStopHostId");
    const call = async (id: string, method: string, params: object) => {
      ws.send(JSON.stringify({ jsonrpc: "2.0", id, method: "akra/delegationDriver/" + method, params }));
      return vi.waitFor(() => { expect(replies.has(id)).toBe(true); return replies.get(id); });
    };
    const expectedAccountId = "fixture-account";
    const scope = { version: 1, webHostId: "fixture-host", threadId: "thread-A", turnId: "attempt-A",
      accountFingerprint: createHash("sha256").update(expectedAccountId).digest("hex") };
    const submit = { jobId: "attempt-A", instruction: "Fixture", expectedAccountId, requireAccountMatch: true, boundStopScope: scope };
    const stop = { jobId: "attempt-A", expectedAccountId, scope, expiresAtMs: Date.now() + 5_000 };
    const wrongScopes = [{ webHostId: "other" }, { turnId: "attempt-B" }, { threadId: "a b" }, { version: 2 },
      { accountFingerprint: "a".repeat(64) }].map(change => ({ ...scope, ...change }));
    for (const [index, wrong] of wrongScopes.entries()) {
      expect(await call("submit-" + index, "submit", { ...submit, boundStopScope: wrong })).toHaveProperty("error");
      expect(await call("stop-" + index, "stopBound", { ...stop, scope: wrong })).toHaveProperty("error");
    }
    expect(await call("unmatched", "submit", { ...submit, requireAccountMatch: undefined })).toHaveProperty("error");
    expect(await call("no-expiry", "stopBound", { ...stop, expiresAtMs: undefined })).toHaveProperty("error");
    expect(await call("observe", "observe", { jobId: "attempt-A", boundStopScope: scope })).toHaveProperty("error");
    expect(dispatch).not.toHaveBeenCalled();
    expect(await call("submit", "submit", submit)).toHaveProperty("result");
    expect(dispatch).toHaveBeenLastCalledWith("submit", "attempt-A", "Fixture",
      { expectedAccountId, requireAccountMatch: true, boundStopScope: scope }, expect.any(Function));
    expect(await call("stop", "stopBound", stop)).toMatchObject({ result: { state: "stopped" } });
    expect(dispatch).toHaveBeenLastCalledWith("stopBound", "attempt-A", undefined,
      { expectedAccountId, boundStopScope: scope, stopExpiresAtMs: stop.expiresAtMs }, expect.any(Function));
  } finally {
    connection.close();
    gateway.clients.forEach((ws) => ws.terminate());
    gateway.close();
    server.close();
    await rm(temp, { recursive: true, force: true });
  }
});

test("an independent driver waits for registration and reports only delegated results with a callback", async () => {
  const temp = await mkdtemp(join(tmpdir(), "akra-web-host-gateway-"));
  const endpoint = process.platform === "win32" ? "\\\\.\\pipe\\akra-web-host-test-" + process.pid : join(temp, "gateway.sock");
  const server = createServer();
  const gateway = new WebSocketServer({ server });
  server.listen(endpoint);
  await once(server, "listening");
  const established = once(gateway, "connection") as Promise<[WebSocket]>;
  const dispatch = vi.fn(async (method: string, _id: string, _instruction: string | undefined,
    _options: ChatDispatchOptions | undefined, report?: (value: ChatReport) => void) => {
    if (method === "readResult") {
      report?.({ type: "result", result: "fixture result" });
      return { text: "fixture result" };
    }
    return { delivery: "accepted", phase: "working" };
  });
  const connection = connectDelegatedChat({ endpoint, requireRegistration: true }, dispatch);
  try {
    const [ws] = await established;
    const read = () => once(ws, "message").then(([message]) => JSON.parse(message.toString()));
    const emit = (value: object) => ws.send(JSON.stringify({ jsonrpc: "2.0", ...value }));
    const request = (id: string, method: string, params: object) => {
      const response = read();
      emit({ id, method: "akra/delegationDriver/" + method, params });
      return response;
    };

    const registration = await read();
    expect(registration).toMatchObject({ method: "akra/delegationDriver/register" });
    expect(await request("before-register", "submit", { jobId: "unowned", instruction: "Fixture" }))
      .toMatchObject({ id: "before-register", error: { code: -32000 } });
    expect(dispatch).not.toHaveBeenCalled();
    emit({ id: registration.id, result: {} });
    await vi.waitFor(() => expect(connection.isRegistered()).toBe(true));

    expect(await request("direct", "submit", { jobId: "poc", instruction: "Fixture" })).toHaveProperty("result");
    expect(await request("direct-result", "readResult", { jobId: "poc" }))
      .toMatchObject({ id: "direct-result", result: { text: "fixture result" } });

    const callback = { jobId: "delegation", token: "1".repeat(64), workspace: temp };
    expect(await request("delegated", "submit", { jobId: "delegated", instruction: "Fixture", callback }))
      .toHaveProperty("result");
    const attach = await request("read", "readResult", { jobId: "delegated" });
    expect(attach).toMatchObject({ method: "akra/kernel/attach", params: { workspace: temp } });
    const callbackMessage = read();
    emit({ id: attach.id, result: { kernel: "fixture" } });
    const reported = await callbackMessage;
    expect(reported).toMatchObject({
      method: "akra/kernel/command",
      params: { command: { type: "report_delegation_result", id: "delegation", result: "fixture result" } },
    });
    const directReply = read();
    emit({ id: reported.id, result: { ok: true } });
    expect(await directReply).toMatchObject({ id: "read", result: { text: "fixture result" } });
  } finally {
    connection.close();
    gateway.clients.forEach(ws => ws.terminate());
    gateway.close();
    server.close();
    await rm(temp, { recursive: true, force: true, maxRetries: 6 });
  }
});
