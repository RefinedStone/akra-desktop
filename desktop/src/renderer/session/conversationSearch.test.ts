import { afterEach, expect, it, vi } from "vitest";
import type { ConnectionState, RemoteHostBridge } from "../../shared/bridge";
import { openConversationSearch } from "./conversationSearch";

afterEach(() => { vi.useRealTimers(); });

it("gives up when the first request of its connection has no answer", async () => {
  vi.useFakeTimers();
  let state!: (host: string, state: ConnectionState) => void;
  const sent: string[] = [];
  const remote = { open: () => undefined, close: () => undefined, send: (_host: string, text: string) => { sent.push(text); }, onMessage: () => () => undefined,
    onConnectionState: (listener: typeof state) => { state = listener; return () => undefined; } } as unknown as RemoteHostBridge;
  const search = openConversationSearch(remote, "0");
  state("local", { phase: "connected", endpoint: "" } as ConnectionState);
  const answer = expect(search.search("words")).rejects.toThrow("timeout");
  await vi.advanceTimersByTimeAsync(15_000);
  await answer;
  expect(sent.map((text) => JSON.parse(text).method)).toEqual(["initialize"]);
  search.close();
});
