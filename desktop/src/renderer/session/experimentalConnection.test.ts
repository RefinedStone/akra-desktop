import { afterEach, expect, it, vi } from "vitest";
import type { ConnectionState, RemoteHostBridge } from "../../shared/bridge";
import { openExperimentalConnection } from "./experimentalConnection";

afterEach(() => { vi.useRealTimers(); });

function open() {
  let state!: (host: string, state: ConnectionState) => void;
  let message!: (host: string, text: string) => void;
  const sent: { id: number; method: string; params: { capabilities?: { experimentalApi: boolean } } }[] = [];
  const remote = { open: () => undefined, send: (_host: string, text: string) => { sent.push(JSON.parse(text)); },
    onMessage: (listener: typeof message) => { message = listener; return () => undefined; },
    onConnectionState: (listener: typeof state) => { state = listener; return () => undefined; } } as unknown as RemoteHostBridge;
  const connection = openExperimentalConnection(remote, "0");
  return { connection, sent, phase: (phase: ConnectionState["phase"]) => state("local", { phase, endpoint: "" } as ConnectionState),
    answer: () => message("local", JSON.stringify({ id: sent.at(-1)!.id, result: {} })) };
}

it("gives up when the first request of its connection has no answer", async () => {
  vi.useFakeTimers();
  const { connection, sent, phase } = open();
  phase("connected");
  const answer = expect(connection.search("words")).rejects.toThrow("timeout");
  const ready = connection.ready();
  await vi.advanceTimersByTimeAsync(3_000);
  expect(await ready).toBe(false);
  await vi.advanceTimersByTimeAsync(12_000);
  await answer;
  expect(sent.map(({ method }) => method)).toEqual(["initialize"]);
  expect(sent[0]!.params.capabilities?.experimentalApi).toBe(true);
});

it("is ready again after the Gateway came back", async () => {
  const { connection, phase, answer } = open();
  phase("connected");
  answer();
  expect(await connection.ready()).toBe(true);
  phase("disconnected");
  const ready = connection.ready();
  phase("connected");
  answer();
  expect(await ready).toBe(true);
});
