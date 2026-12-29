import raw from "../../../../tests/fixtures/akra_work_contract_v1.json?raw";
import { afterEach, expect, it, vi } from "vitest";
import { AKRA_WORK_CHANGED, AKRA_WORK_METHODS as methods, type ReadResult } from "../../shared/akraWork";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { AkraWriteNotSent, answerQuestion, sendDraft, setDraft, useAkraSurface } from "./akraSurface";
import { connectAkra } from "./gatewaySource";

const { deciding, feature } = JSON.parse(raw).methods.read.results as { deciding: ReadResult; feature: ReadResult };
const empty = { said: [], works: [] };
const disposers: (() => void)[] = [];
const state = useAkraSurface.getState;
afterEach(() => { while (disposers.length) disposers.pop()?.(); });

function setup() {
  let saved: string | null = null;
  const storage = { getItem: () => saved, setItem: (_: string, value: string) => { saved = value; } };
  const calls: string[] = [];
  const reads: number[] = [];
  let notify: (name: string) => void = () => {};
  const open = vi.fn(async () => {});
  const api = {
    read: async (_after: number): Promise<ReadResult> => empty,
    write: async (): Promise<unknown> => ({ number: 1 }),
  };
  function start(connect = connectAkra) {
    const stop = connect({
      requestBounded: async <T>(method: string, params: unknown) => {
        calls.push(method);
        if (method === methods.read) {
          const { after } = params as { after: number };
          reads.push(after);
          return await api.read(after) as T;
        }
        return await api.write() as T;
      },
      onNotification(listener) { notify = name => listener(name, {}); return () => { notify = () => {}; }; },
    }, open, storage);
    disposers.push(stop);
    return stop;
  }
  return { api, start, calls, reads, open, saved: () => saved, change: () => notify(AKRA_WORK_CHANGED) };
}

it("never exposes an unsupported Gateway or accepts a stale connection's read", async () => {
  const g = setup();
  let release!: (r: ReadResult) => void;
  g.api.read = () => new Promise(resolve => { release = resolve; });
  g.start()();
  g.api.read = async () => { throw new JsonRpcError(-32601, "old"); };
  g.start();
  release(feature);
  await new Promise(resolve => setTimeout(resolve, 0));
  g.change();
  expect(g.reads).toEqual([0, 0]);
  expect(state().source).toBeNull();
});

it("subscribes before reading and merges overlapping deltas by number with the latest complete works", async () => {
  const g = setup();
  let release!: (r: ReadResult) => void;
  g.api.read = after => after ? Promise.resolve(feature) : new Promise(resolve => { release = resolve; });
  g.start();
  g.change(); g.change();
  expect(g.reads).toEqual([0]);
  release(deciding);
  await vi.waitFor(() => expect(state().source?.getSnapshot()).toEqual(feature));
  const source = state().source!;
  expect(source.getSnapshot()).toBe(source.getSnapshot());
  expect(g.reads).toEqual([0, 2]);
  await expect(source.openRoom({ dotId: "dot-1", roomId: "other" })).rejects.toThrow();
  await source.openRoom({ dotId: "dot-1", roomId: "room-1" });
  expect(g.open).toHaveBeenCalledExactlyOnceWith({ dotId: "dot-1", roomId: "room-1" });
});

it("only protocol rejections allow another send, and a lost write stays locked until read proves delivery", async () => {
  const g = setup();
  const stop = g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  const source = state().source!;
  g.api.write = async () => { throw new JsonRpcError(-32602, "invalid"); };
  await expect(source.say({ text: "invalid", workspace: null })).rejects.toBeInstanceOf(AkraWriteNotSent);
  g.api.write = async () => { throw new JsonRpcError(-32603, "unknown"); };
  const first = deciding.said[0]!;
  setDraft(first.text);
  await sendDraft(source, first.workspace);
  expect(state().sendFailed).toBe("unknown");
  expect(g.saved()).not.toContain(first.text);
  stop();
  g.start();
  await vi.waitFor(() => expect(state().sendFailed).toBe("unknown"));
  setDraft("other");
  await sendDraft(state().source!, first.workspace);
  g.api.read = async () => ({ ...deciding, said: [{ ...first, workspace: "/another" }] });
  g.change();
  await vi.waitFor(() => expect(state().source?.getSnapshot().said.length).toBe(1));
  expect(state().sendFailed).toBe("unknown");
  g.api.read = async () => ({ ...deciding, said: [{ ...first, number: 2 }] });
  g.change();
  await vi.waitFor(() => expect(state().sendFailed).toBeNull());
  expect(state().draft).toBe("other");
  expect(g.calls.filter(m => m === methods.say)).toHaveLength(2);
});

it("reconciles the original choice after restart and never resends on missing acknowledgement", async () => {
  const g = setup();
  g.api.read = async () => deciding;
  g.api.write = async () => { throw new Error("disconnected"); };
  const stop = g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  const params = { workId: "w-1", questionId: "q-place", optionId: "below" };
  const key = JSON.stringify([params.workId, params.questionId]);
  await answerQuestion(state().source!, key, params);
  stop();
  g.start();
  await vi.waitFor(() => expect(state().answers[key]).toBe("unknown"));
  await answerQuestion(state().source!, key, params);
  g.api.read = async () => ({ works: feature.works, said: [{ ...feature.said[2]!, text: "체험 소개 바로 아래" }] });
  g.change();
  await vi.waitFor(() => expect(state().answers[key]).toBe("sent"));
  expect(g.calls.filter(m => m === methods.answer)).toHaveLength(1);
});

it("does not use the preceding identical ACK as proof when a read is late", async () => {
  const g = setup();
  g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  const source = state().source!;
  const line = deciding.said[0]!;
  let release!: (r: ReadResult) => void;
  g.api.read = () => new Promise(resolve => { release = resolve; });
  setDraft(line.text);
  await sendDraft(source, line.workspace);
  expect(g.reads).toEqual([0, 0]);
  g.api.write = async () => { throw new Error("unknown"); };
  setDraft(line.text);
  await sendDraft(source, line.workspace);
  g.api.read = async () => empty;
  release({ works: [], said: [line] });
  await vi.waitFor(() => expect(g.reads).toEqual([0, 0, 1]));
  expect(state().sendFailed).toBe("unknown");
  expect(state().draft).toBe(line.text);
  g.api.read = async () => ({ works: [], said: [{ ...line, number: 2 }] });
  g.change();
  await vi.waitFor(() => expect(state().sendFailed).toBeNull());
  expect(state().draft).toBe("");
});

it("a second window confirming a pending row cannot strand its owner after a lost ACK", async () => {
  const g = setup();
  g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  const line = deciding.said[0]!;
  let reject!: (error: Error) => void;
  g.api.write = () => new Promise((_, fail) => { reject = fail; });
  setDraft(line.text);
  const sent = sendDraft(state().source!, line.workspace);
  await vi.waitFor(() => expect(g.saved()).toContain("fingerprint"));
  // A different module instance has a distinct window store and shares only the journal.
  vi.resetModules();
  const peer = await import("./gatewaySource");
  g.api.read = async () => deciding;
  const close = g.start(peer.connectAkra);
  await vi.waitFor(() => expect(g.saved()).not.toContain("fingerprint"));
  close();
  reject(new Error("lost"));
  await sent;
  await vi.waitFor(() => expect(state().sendFailed).toBeNull());
  expect(state().draft).toBe("");
  expect(g.calls.filter(m => m === methods.say)).toHaveLength(1);
});

it("bounds recovery to two extra reads and never retries the write", async () => {
  const g = setup();
  g.api.read = async () => {
    if (g.reads.length < 3) throw new Error("temporary");
    return empty;
  };
  g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull(), { timeout: 2000 });
  expect(g.reads).toEqual([0, 0, 0]);
  g.api.write = async () => { throw new Error("unknown"); };
  g.api.read = async () => { throw new Error("temporary"); };
  setDraft("keep");
  await sendDraft(state().source!, null);
  await vi.waitFor(() => expect(g.reads).toHaveLength(6), { timeout: 2000 });
  expect(state().sendFailed).toBe("unknown");
  expect(g.calls.filter(m => m === methods.say)).toHaveLength(1);
});
