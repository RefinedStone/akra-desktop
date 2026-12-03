import { PassThrough } from "node:stream";
import { describe, expect, it, vi } from "vitest";
import { BrowserMcpServer, type BrowserMcpOptions } from "../src/browser-mcp/server";
import { MAX_FRAME_BYTES, readFrames } from "../src/browser-mcp/frames";
import { BROWSER_TOOLS, UI_TOOLS, toolsFor, validArguments, validField } from "../src/browser-mcp/tools";
import type { ToolBundle } from "../src/shared/browserAgent";
import { BROWSER_TOOL_NAMES } from "../src/shared/browserAgent";

function harness(call: BrowserMcpOptions["call"] = vi.fn(async () => ({ content: [{ type: "text" as const, text: "ok" }] })), bundles?: readonly ToolBundle[]) {
  const input = new PassThrough();
  const output = new PassThrough();
  const messages: Record<string, unknown>[] = [];
  const listeners = new Map<number, (value: Record<string, unknown>) => void>();
  readFrames(output, (frame) => {
    const message = frame as Record<string, unknown>;
    messages.push(message);
    listeners.get(message.id as number)?.(message);
  }, () => { throw new Error("Invalid test response"); });
  const closed = vi.fn();
  const server = new BrowserMcpServer({ input, output, call, onClosed: closed, ...(bundles ? { bundles } : {}) });
  const send = (frame: unknown) => input.write(`${JSON.stringify(frame)}\n`);
  const response = (id: number) => new Promise<Record<string, unknown>>((resolve) => listeners.set(id, resolve));
  const request = (id: number, method: string, params?: unknown) => {
    const next = response(id);
    send({ jsonrpc: "2.0", id, method, params });
    return next;
  };
  return { input, output, messages, closed, server, send, response, request, call };
}

describe("browser MCP stdio", () => {
  it("initializes, lists exactly the closed browser schemas, and pings", async () => {
    const h = harness();
    const initialized = await h.request(1, "initialize", { protocolVersion: "2025-06-18" });
    expect(initialized.result).toMatchObject({ protocolVersion: "2025-06-18", capabilities: { tools: {} } });
    expect((await h.request(2, "tools/list")).result).toEqual({ tools: BROWSER_TOOLS });
    expect(BROWSER_TOOLS.map((tool) => tool.name)).toEqual(BROWSER_TOOL_NAMES);
    expect(BROWSER_TOOLS.every((tool) => tool.inputSchema.additionalProperties === false)).toBe(true);
    expect((await h.request(3, "ping")).result).toEqual({});
    h.server.close();
  });

  it("requires thread metadata and rejects extra fields and unsafe navigation", async () => {
    const h = harness();
    await h.request(1, "initialize", { protocolVersion: "2025-06-18" });
    expect(await h.request(2, "tools/call", { name: "browser_status", arguments: {} }))
      .toMatchObject({ error: { code: -32602 } });
    expect(validArguments("browser_status", { owner: 3 })).toBe(false);
    expect(validArguments("browser_navigate", { url: "file:///private" })).toBe(false);
    expect(validArguments("browser_navigate", { url: "about:blank" })).toBe(true);
    expect(validArguments("browser_handoff", {})).toBe(false);
    expect(validArguments("browser_handoff", { reason: "x".repeat(241) })).toBe(false);
    expect(validArguments("browser_snapshot", { diff: true, maxChars: 1000 })).toBe(true);
    expect(validArguments("ui_snapshot", { surface: "task-editor", field: "detail", offset: 40_000 })).toBe(true);
    expect(validArguments("ui_snapshot", { surface: "task-editor", field: "detail", offset: -1 })).toBe(false);
    expect(validArguments("browser_wait", { event: "load" })).toBe(true);
    expect(validArguments("browser_wait", { event: "load", text: "ready" })).toBe(false);
    expect(h.call).not.toHaveBeenCalled();
    h.server.close();
  });

  it("propagates cancellation, serializes calls, and keeps private errors fixed", async () => {
    let abort: (() => void) | undefined;
    let resolveStarted!: (signal: AbortSignal) => void;
    const started = new Promise<AbortSignal>((resolve) => { resolveStarted = resolve; });
    const call = vi.fn((_thread: string, _tool: string, _args: unknown, signal: AbortSignal) => {
      resolveStarted(signal);
      return new Promise<{ content: { type: "text"; text: string }[] }>((_resolve, reject) => {
        abort = () => reject(new Error("private-token /private/socket"));
        signal.addEventListener("abort", abort, { once: true });
      });
    });
    const h = harness(call);
    await h.request(1, "initialize", { protocolVersion: "2025-06-18" });
    const next = h.request(2, "tools/call", { name: "browser_status", _meta: { threadId: "t1" } });
    const signal = await started;
    expect(await h.request(3, "tools/call", { name: "browser_status", _meta: { threadId: "t1" } }))
      .toMatchObject({ error: { code: -32000 } });
    h.send({ jsonrpc: "2.0", method: "notifications/cancelled", params: { requestId: 2 } });
    expect(signal.aborted).toBe(true);
    expect(await next).toMatchObject({ error: { code: -32800, message: "Browser call was cancelled." } });
    expect(JSON.stringify(h.messages)).not.toContain("private-token");
    h.server.close();
  });

  it("aborts pending work on EOF and closes on oversized input", async () => {
    let resolveStarted!: (signal: AbortSignal) => void;
    const started = new Promise<AbortSignal>((resolve) => { resolveStarted = resolve; });
    const h = harness(vi.fn(async (_t: string, _n: string, _a: unknown, signal: AbortSignal) => {
      resolveStarted(signal);
      return await new Promise<{ content: { type: "text"; text: string }[] }>((_resolve, reject) =>
        signal.addEventListener("abort", () => reject(new Error("closed")), { once: true }));
    }));
    await h.request(1, "initialize", { protocolVersion: "2025-06-18" });
    h.send({ jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: "browser_status", _meta: { threadId: "t" } } });
    const signal = await started;
    const ended = new Promise<void>((resolve) => h.input.once("end", resolve));
    h.input.end();
    await ended;
    expect(signal.aborted).toBe(true);
    expect(h.closed).toHaveBeenCalledOnce();
    const oversized = harness();
    oversized.input.write(Buffer.alloc(MAX_FRAME_BYTES + 1, 32));
    expect(oversized.closed).toHaveBeenCalledOnce();
  });

  it("completes cancellation even if the tool does not settle", async () => {
    let resolveStarted!: () => void;
    const started = new Promise<void>((resolve) => { resolveStarted = resolve; });
    const h = harness(async () => {
      resolveStarted();
      return await new Promise(() => {});
    });
    await h.request(1, "initialize", { protocolVersion: "2025-06-18" });
    const pending = h.request(2, "tools/call", { name: "browser_status", _meta: { threadId: "t" } });
    await started;
    h.send({ jsonrpc: "2.0", method: "notifications/cancelled", params: { requestId: 2 } });
    expect(await pending).toMatchObject({ error: { code: -32800 } });
    h.server.close();
  });

  it("lists and admits only the tools of the registration bundles (plan 36 §5.1)", async () => {
    const ui = harness(undefined, ["ui"]);
    await ui.request(1, "initialize", { protocolVersion: "2025-06-18" });
    expect((await ui.request(2, "tools/list")).result).toEqual({ tools: UI_TOOLS });
    expect(await ui.request(3, "tools/call", { name: "browser_status", arguments: {}, _meta: { threadId: "t" } }))
      .toMatchObject({ error: { code: -32602 } });
    expect(await ui.request(4, "tools/call", { name: "ui_fill", arguments: {}, _meta: { threadId: "t" } }))
      .toMatchObject({ error: { code: -32602 } });
    expect((await ui.request(5, "tools/call", { name: "ui_open", arguments: { target: "akra:panel/review" }, _meta: { threadId: "t" } })).result)
      .toEqual({ content: [{ type: "text", text: "ok" }] });
    expect(ui.call).toHaveBeenCalledWith("t", "ui_open", { target: "akra:panel/review" }, expect.any(AbortSignal));
    ui.server.close();
    const browserOnly = harness();
    await browserOnly.request(1, "initialize", { protocolVersion: "2025-06-18" });
    expect(await browserOnly.request(2, "tools/call", { name: "ui_snapshot", arguments: {}, _meta: { threadId: "t" } }))
      .toMatchObject({ error: { code: -32602 } });
    browserOnly.server.close();
    expect(toolsFor(["browser", "ui"]).map((tool) => tool.name)).toEqual([...BROWSER_TOOL_NAMES, "ui_snapshot", "ui_open", "ui_ask", "ui_present", "ui_fill", "ui_invoke", "ui_wait"]);
    expect(UI_TOOLS.every((tool) => tool.inputSchema.additionalProperties === false)).toBe(true);
    expect(validArguments("ui_open", {})).toBe(false);
    expect(validArguments("ui_open", { target: "x".repeat(2_049) })).toBe(false);
    expect(validArguments("ui_snapshot", { surface: "task-editor" })).toBe(true);
    expect(validArguments("ui_fill", { field: "task-editor/title", value: "" })).toBe(true);
    expect(validArguments("ui_fill", { field: "task-editor/detail", value: "x".repeat(32_768), expected: "y", mode: "append" })).toBe(true);
    expect(validArguments("ui_fill", { field: "task-editor/detail", value: "x".repeat(32_769) })).toBe(false);
    expect(validArguments("ui_fill", { field: "task-editor/title", value: "x", mode: "prepend" })).toBe(false);
    expect(validArguments("ui_fill", { field: "task-editor/title" })).toBe(false);
    expect(validArguments("ui_invoke", { action: "task-editor/save" })).toBe(true);
    expect(validArguments("ui_invoke", {})).toBe(false);
    expect(validArguments("ui_invoke", { action: "a".repeat(257) })).toBe(false);
    expect(validArguments("ui_fill", { field: "task-editor/detail", value: "x", mode: "append", expected_revision: "1k-3f9a" })).toBe(true);
    expect(validArguments("ui_fill", { field: "task-editor/detail", value: "x", expected_revision: "r".repeat(65) })).toBe(false);
    expect(validArguments("ui_wait", {})).toBe(true);
    expect(validArguments("ui_wait", { after: 12, timeout_ms: 10_000 })).toBe(true);
    expect(validArguments("ui_wait", { timeout_ms: 10_001 })).toBe(false);
    expect(validArguments("ui_wait", { after: -1 })).toBe(false);
  });

  it("admits ui_ask only with a form schema the card can draw (plan 36 §5.7)", () => {
    const schema = { type: "object", properties: { pick: { type: "string", enum: ["a", "b"] }, ok: { type: "boolean" } }, required: ["pick"] };
    expect(validArguments("ui_ask", { message: "어느 쪽?", schema })).toBe(true);
    expect(validArguments("ui_ask", { message: "어느 쪽?" })).toBe(false);
    expect(validArguments("ui_ask", { message: "x", schema: { type: "object", properties: { file: { type: "object" } } } })).toBe(false);
    expect(validArguments("ui_ask", { message: "x", schema: { ...schema, required: ["missing"] } })).toBe(false);
    expect(validArguments("ui_ask", { message: "x", schema: { type: "object", properties: { s: { type: "string", description: "x".repeat(17_000) } } } })).toBe(false);
    expect(validArguments("ui_ask", { message: "x".repeat(4_001), schema })).toBe(false);
  });

  it("admits ui_present only with a view the conversation can draw, within the size limit (plan 36 §5.7)", () => {
    const view = { parts: [{ type: "text", markdown: "ok" }, { type: "actions", items: [{ type: "reply", id: "go", label: "진행" }] }] };
    expect(validArguments("ui_present", { view })).toBe(true);
    expect(validArguments("ui_present", {})).toBe(false);
    expect(validArguments("ui_present", { view: { parts: [{ type: "html", html: "<b>x</b>" }] } })).toBe(false);
    expect(validArguments("ui_present", { view: { parts: Array.from({ length: 30 }, () => ({ type: "text", markdown: "x".repeat(1_200) })) } })).toBe(false);
  });

  it("checks object arguments by shape and JSON size", () => {
    const field = { type: "object" as const, maxBytes: 32 };
    expect(validField({ a: 1 }, field)).toBe(true);
    expect(validField({ text: "한".repeat(20) }, field)).toBe(false);
    expect(validField([], field)).toBe(false);
    expect(validField(null, field)).toBe(false);
    expect(validField("{}", field)).toBe(false);
  });

  it("decodes split UTF-8 without corruption", () => {
    const stream = new PassThrough();
    const receive = vi.fn();
    readFrames(stream, receive, vi.fn());
    const frame = Buffer.from('{"text":"한"}\n');
    stream.write(frame.subarray(0, 11));
    stream.write(frame.subarray(11));
    expect(receive).toHaveBeenCalledWith({ text: "한" });
  });
});
