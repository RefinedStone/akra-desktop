import { EventEmitter } from "node:events";
import WebSocket from "ws";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { GatewayConnection } from "../src/main/gatewayConnection";

class FakeSocket extends EventEmitter {
  readyState: WebSocket["readyState"] = WebSocket.CONNECTING;
  send = vi.fn();
  close = vi.fn(() => this.end(1000));
  open(): void {
    this.readyState = WebSocket.OPEN;
    this.emit("open");
  }
  end(code: number): void {
    this.readyState = WebSocket.CLOSED;
    this.emit("close", code, Buffer.alloc(0));
  }
}

function transport() {
  const sockets: FakeSocket[] = [];
  const open = vi.fn(() => {
    const socket = new FakeSocket();
    sockets.push(socket);
    return socket;
  });
  const onState = vi.fn();
  const onMessage = vi.fn();
  const startDaemon = vi.fn();
  const connection = new GatewayConnection({ endpoint: "fake", onState, onMessage, startDaemon }, open);
  return { connection, sockets, open, onState, onMessage, startDaemon };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

it("keeps real reconnect behavior while ignoring stale open, message, and close callbacks", async () => {
  const { connection, sockets, open, onState, onMessage, startDaemon } = transport();
  connection.start();
  connection.start();
  expect(open).toHaveBeenCalledTimes(1);
  sockets[0]!.open();
  sockets[0]!.emit("message", Buffer.from("first"), false);
  sockets[0]!.end(1006);
  await vi.advanceTimersByTimeAsync(999);
  expect(open).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(1);
  sockets[1]!.open();

  sockets[0]!.open();
  sockets[0]!.emit("message", Buffer.from("stale"), false);
  sockets[0]!.end(1006);
  sockets[1]!.emit("message", Buffer.from("fresh"), false);
  sockets[1]!.emit("message", Buffer.from("binary"), true);
  expect(connection.send("request")).toBe(true);
  await vi.advanceTimersByTimeAsync(30_000);
  expect(open).toHaveBeenCalledTimes(2);
  expect(startDaemon).not.toHaveBeenCalled();
  expect(onState.mock.calls.map(([state]) => state.phase)).toEqual(["connecting", "connected", "disconnected", "connecting", "connected"]);
  expect(onMessage.mock.calls).toEqual([["first"], ["fresh"]]);
  expect(sockets[1]!.send).toHaveBeenCalledExactlyOnceWith("request");
});

it("drops intentionally retired handshakes and cancels a queued timer on close", async () => {
  const quick = transport();
  quick.connection.start();
  quick.connection.close();
  quick.connection.close();
  quick.connection.start();
  quick.sockets[0]!.open();
  quick.sockets[0]!.emit("message", Buffer.from("late"), false);
  quick.sockets[0]!.end(1006);

  const waiting = transport();
  waiting.connection.start();
  waiting.sockets[0]!.open();
  waiting.sockets[0]!.end(1006);
  waiting.connection.close();
  await vi.advanceTimersByTimeAsync(30_000);
  expect(quick.onState.mock.calls.map(([state]) => state.phase)).toEqual(["connecting"]);
  expect(quick.onMessage).not.toHaveBeenCalled();
  expect(quick.startDaemon).not.toHaveBeenCalled();
  expect(quick.sockets[0]!.close).toHaveBeenCalledTimes(1);
  expect(quick.open).toHaveBeenCalledTimes(1);
  expect(waiting.open).toHaveBeenCalledTimes(1);
  expect(waiting.connection.send("late")).toBe(false);
});
