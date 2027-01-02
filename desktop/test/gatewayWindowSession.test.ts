import { describe, expect, it, vi } from "vitest";

import type { GatewayConnectionOptions } from "../src/main/gatewayConnection";
import { gatewayWindowEvents, isGatewayWindowSender, registerGatewayWindowIpc } from "../src/main/gatewayWindowIpc";
import { GatewayWindowSession, type GatewayWindowSessionOptions } from "../src/main/gatewayWindowSession";
import { IPC_CHANNELS, type ConnectionState } from "../src/shared/bridge";

const connected: ConnectionState = { phase: "connected", endpoint: "fixture" };
const disconnected: ConnectionState = { phase: "disconnected", endpoint: "fixture", detail: "closed 1006", retryInMs: 1000 };

function fixture(owner: number, role: GatewayWindowSessionOptions["role"] = { kind: "main" }) {
  const log: string[] = [];
  const publish = vi.fn();
  const localState = vi.fn();
  const launch = vi.fn();
  function fakeConnection(options: GatewayConnectionOptions) {
    return {
      options,
      start: vi.fn(() => log.push("start:" + (options.host ?? "local"))),
      close: vi.fn(() => {
        log.push("close:" + (options.host ?? "local"));
        options.onState(disconnected);
        options.onMessage("during close");
      }),
      send: vi.fn(() => true),
    };
  }
  const connections: ReturnType<typeof fakeConnection>[] = [];
  const connect = (options: GatewayConnectionOptions) => {
    const connection = fakeConnection(options);
    connections.push(connection);
    return connection;
  };
  const resolve = vi.fn(() => ({ endpoint: "fixture", startDaemon: launch }));
  const session = new GatewayWindowSession({
    owner, role, resolve, connect,
    ...gatewayWindowEvents(publish),
    onLocalState: localState,
    closeRendererResources: id => log.push("cleanup:" + id),
  });
  session.documentCommitted();
  return { session, connections, publish, localState, launch, log, resolve };
}

describe("window-owned Gateway generations", () => {
  it("lets go of every transport for a Gateway restart, and attaches the same hosts again", () => {
    const { session, connections, publish, log } = fixture(7);
    session.ready();
    session.openRemote("claude");
    session.openRemote("cloud");
    const resume = session.pause();
    // 창의 터미널과 브라우저는 그대로 둔다: "cleanup" 이 없다.
    expect(log.splice(0)).toEqual(["start:local", "start:claude", "start:cloud", "close:local", "close:claude", "close:cloud"]);
    expect(publish.mock.calls).toEqual([
      [IPC_CHANNELS.connectionState, { phase: "disconnected", endpoint: "" }],
      [IPC_CHANNELS.remoteState, "claude", { phase: "disconnected", endpoint: "" }],
      [IPC_CHANNELS.remoteState, "cloud", { phase: "disconnected", endpoint: "" }],
    ]);
    // 쉬는 동안의 열고 닫기는 다시 붙을 때 따른다.
    session.openRemote("other");
    session.closeRemote("cloud");
    expect(connections).toHaveLength(3);
    resume();
    resume();
    expect(log.splice(0)).toEqual(["start:local", "start:claude", "start:other"]);
  });

  it("does not attach a window that closed during a Gateway restart", () => {
    const { session, connections } = fixture(7);
    session.ready();
    const resume = session.pause();
    session.dispose();
    resume();
    expect(connections).toHaveLength(1);
  });

  it("releases old local and remote transports and native resources before ready attaches a new local", () => {
    const { session, connections, publish, localState, log } = fixture(7);
    session.ready();
    session.openRemote("cloud");
    const oldLocal = connections[0]!;
    const oldRemote = connections[1]!;

    session.ready();
    expect(log).toEqual(["start:local", "start:cloud", "close:local", "close:cloud", "cleanup:7", "start:local"]);
    expect(session.hasLocalConnection()).toBe(true);
    expect(oldLocal.close).toHaveBeenCalledTimes(1);
    expect(oldRemote.close).toHaveBeenCalledTimes(1);

    oldLocal.options.onState(connected);
    oldRemote.options.onMessage("old reply");
    oldLocal.options.onState(disconnected);
    expect(publish).not.toHaveBeenCalled();
    expect(localState).not.toHaveBeenCalled();

    connections[2]!.options.onState(connected);
    connections[2]!.options.onMessage("new reply");
    expect(publish.mock.calls).toEqual([[IPC_CHANNELS.connectionState, connected], [IPC_CHANNELS.message, "new reply"]]);
    expect(localState).toHaveBeenCalledExactlyOnceWith(7, connected, false);
  });

  it("retires only the replaced host and keeps another window and another host working", () => {
    const first = fixture(8);
    const second = fixture(9);
    first.session.openRemote("cloud");
    first.session.openRemote("separate");
    second.session.openRemote("cloud");
    first.session.openRemote("cloud");
    first.connections[0]!.options.onState(connected);
    first.connections[2]!.options.onState(connected);
    first.session.send("first", "cloud");
    first.session.send("neighbor", "separate");
    second.session.send("second", "cloud");

    expect(first.publish.mock.calls).toEqual([[IPC_CHANNELS.remoteState, "cloud", connected]]);
    expect(first.connections[0]!.close).toHaveBeenCalledTimes(1);
    expect(first.connections[0]!.send).not.toHaveBeenCalled();
    expect(first.connections[1]!.send).toHaveBeenCalledExactlyOnceWith("neighbor");
    expect(first.connections[2]!.send).toHaveBeenCalledExactlyOnceWith("first");
    expect(second.connections[0]!.send).toHaveBeenCalledExactlyOnceWith("second");
    expect(second.connections[0]!.close).not.toHaveBeenCalled();
    expect(second.connections[0]!.options.startDaemon).toBeUndefined();
  });

  it("revokes destroyed windows; a crash and subsequent navigation cannot repeat prior cleanup", () => {
    const { session, connections, log, publish } = fixture(10, { kind: "dot", host: "cloud" });
    session.ready(); // detached Dot never owns local
    session.openRemote("unassigned");
    expect(connections).toHaveLength(0);
    session.openRemote("cloud");
    session.retireDocument(); // crash
    session.retireDocument(); // a repeated native event must not clean up the same document twice
    connections[0]!.options.onMessage("late");
    session.openRemote("cloud"); // no new document has committed
    expect(connections).toHaveLength(1);
    session.documentCommitted();
    session.openRemote("cloud"); // renderer is alive again
    session.dispose();
    session.dispose();
    session.ready();
    session.openRemote("cloud");
    expect(log).toEqual(["start:cloud", "close:cloud", "cleanup:10", "start:cloud", "close:cloud", "cleanup:10"]);
    expect(publish).not.toHaveBeenCalled();
  });

  it.each(["crash", "close"] as const)("releases only its own resources on %s before Gateway ready", event => {
    const active = new Set([19]);
    const cleanup = vi.fn((owner: number) => { active.delete(owner); });
    const onDocument = new GatewayWindowSession({
      owner: 18, role: { kind: "main" }, resolve: () => ({ endpoint: "fixture" }),
      connect: () => { throw new Error("Gateway must not be opened before ready"); },
      onState: vi.fn(), onMessage: vi.fn(), onLocalState: vi.fn(), closeRendererResources: cleanup,
    });

    onDocument.documentCommitted();
    active.add(18); // resource initialized before the renderer opens a Gateway connection
    if (event === "crash") onDocument.retireDocument();
    else onDocument.dispose();
    onDocument.ready(); // delayed ready from the retired document
    onDocument.dispose();
    expect(active).toEqual(new Set([19]));
    expect(cleanup).toHaveBeenCalledExactlyOnceWith(18);
  });

  it("preserves launch error text/shape and drops the retired connection on failed replacement", () => {
    const { session, resolve, connections, publish, localState } = fixture(11);
    session.ready();
    resolve.mockImplementation(() => { throw new Error("gateway unavailable"); });
    session.ready();
    const expected = { phase: "disconnected", endpoint: "", detail: "gateway unavailable" };
    expect(connections[0]!.close).toHaveBeenCalledTimes(1);
    expect(session.hasLocalConnection()).toBe(false);
    expect(localState).toHaveBeenCalledExactlyOnceWith(11, expected, true);
    expect(publish.mock.calls).toEqual([[IPC_CHANNELS.connectionState, expected]]);
  });
});

it("registers the five channels once and ignores invalid, unowned and prior-frame events", () => {
  const { session, connections, publish } = fixture(12);
  const rendererUrl = "file:///C:/test/index.html";
  const oldFrame = { url: rendererUrl };
  const newFrame = { url: rendererUrl + "#current" };
  const sender = { mainFrame: newFrame, isDestroyed: () => false };
  type Event = { owned: boolean; frame: typeof oldFrame | null };
  const listeners = new Map<string, (event: Event, ...args: unknown[]) => void>();
  registerGatewayWindowIpc<Event>((channel, listen) => {
    expect(listeners.has(channel)).toBe(false);
    listeners.set(channel, listen);
  }, event => event.owned && isGatewayWindowSender(sender, event.frame, rendererUrl) ? session : undefined);
  const current = { owned: true, frame: newFrame };

  expect([...listeners.keys()].sort()).toEqual([
    IPC_CHANNELS.ready, IPC_CHANNELS.send, IPC_CHANNELS.remoteOpen, IPC_CHANNELS.remoteClose, IPC_CHANNELS.remoteSend,
  ].sort());
  listeners.get(IPC_CHANNELS.ready)?.({ owned: false, frame: newFrame });
  listeners.get(IPC_CHANNELS.ready)?.({ owned: true, frame: null });
  listeners.get(IPC_CHANNELS.ready)?.({ owned: true, frame: oldFrame });
  listeners.get(IPC_CHANNELS.remoteOpen)?.(current, "../local");
  listeners.get(IPC_CHANNELS.remoteOpen)?.(current, 42);
  expect(connections).toHaveLength(0);

  listeners.get(IPC_CHANNELS.ready)?.(current);
  listeners.get(IPC_CHANNELS.remoteOpen)?.(current, "cloud");
  listeners.get(IPC_CHANNELS.send)?.(current, "request");
  listeners.get(IPC_CHANNELS.remoteSend)?.(current, "cloud", 42);
  listeners.get(IPC_CHANNELS.remoteSend)?.(current, "cloud", "remote request");
  expect(connections[0]!.send).toHaveBeenCalledExactlyOnceWith("request");
  expect(connections[1]!.send).toHaveBeenCalledExactlyOnceWith("remote request");

  connections[1]!.options.onMessage("remote event");
  listeners.get(IPC_CHANNELS.remoteClose)?.(current, "cloud");
  connections[1]!.options.onMessage("late");
  expect(publish.mock.calls).toEqual([[IPC_CHANNELS.remoteMessage, "cloud", "remote event"]]);
  expect(connections[1]!.close).toHaveBeenCalledTimes(1);

  // `local` 은 창의 접속과 별개인 둘째 접속이다. 닫아도 창의 접속은 남는다.
  listeners.get(IPC_CHANNELS.remoteOpen)?.(current, "local");
  expect(connections[2]!.options.host).toBe("local");
  expect(connections[2]!.options.startDaemon).toBeUndefined();
  listeners.get(IPC_CHANNELS.remoteClose)?.(current, "local");
  expect(connections[2]!.close).toHaveBeenCalledTimes(1);
  expect(connections[0]!.close).not.toHaveBeenCalled();
});
