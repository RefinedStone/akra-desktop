import raw from "../../../../tests/fixtures/akra_work_contract_v1.json?raw";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { AkraWorkspace } from "./AkraWorkspace";
import { afterEach, expect, it, vi } from "vitest";
import { AKRA_WORK_CHANGED, AKRA_WORK_METHODS as methods, type ReadResult } from "../../shared/akraWork";
import { PROJECT_CHANGED, type Piece } from "../../shared/projectContext";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { AkraWriteNotSent, answerQuestion, pickProject, restoreDraft, sendDraft, setDraft, startEdit, useAkraSurface } from "./akraSurface";
import { connectAkra, type AkraSessionDraft } from "./gatewaySource";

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
  const writes: unknown[] = [];
  let notify: (name: string, params?: unknown) => void = () => {};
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
        writes.push(params);
        return await api.write() as T;
      },
      onNotification(listener) { notify = (name, params = {}) => listener(name, params); return () => { notify = () => {}; }; },
    }, open, storage);
    disposers.push(stop);
    return stop;
  }
  return { api, start, calls, reads, writes, storage, open, saved: () => saved, change: () => notify(AKRA_WORK_CHANGED),
    lockChanged: (lockChanges?: number) => notify(PROJECT_CHANGED, { lockChanges }) };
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

it("passes on what the listener does, and a retry writes no speech", async () => {
  const g = setup();
  g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  expect(state().source?.getSnapshot().listening).toBeUndefined();
  for (const listening of ["now", "failed"] as const) {
    g.api.read = async () => ({ ...empty, answering: true, listening });
    g.change();
    await vi.waitFor(() => expect(state().source?.getSnapshot().listening).toBe(listening));
  }
  g.api.read = async () => ({ ...empty, answering: true, listening: "failed", oldCodex: "0.144.0" });
  g.change();
  await vi.waitFor(() => expect(state().source?.getSnapshot().oldCodex).toBe("0.144.0"));
  await state().source?.listen();
  expect(g.calls.at(-1)).toBe(methods.listen);
  expect(g.writes).toEqual([{}]);
  expect(g.saved()).toBeNull();
});

it("forwards only the current failure and refreshes without writing speech", async () => {
  const g = setup();
  const sourceFailure = { stage: "review", kind: "unknown", reason: "interrupted" } as const;
  g.api.read = async () => ({ ...empty, answering: true, listening: "failed", listenFailure: sourceFailure });
  g.start();
  await vi.waitFor(() => expect(state().source?.getSnapshot().listenFailure).toEqual(sourceFailure));
  g.api.read = async () => ({ ...empty, answering: true });
  g.change();
  await vi.waitFor(() => expect(state().source?.getSnapshot().listenFailure).toBeUndefined());
  expect(g.writes).toEqual([]);
});

it("follows whether the Gateway answers, and an older Gateway does not", async () => {
  const g = setup();
  g.start();
  await vi.waitFor(() => expect(state().source?.getSnapshot().answering).toBe(false));
  for (const answering of [true, false]) {
    g.api.read = async () => ({ ...empty, answering });
    g.change();
    await vi.waitFor(() => expect(state().source?.getSnapshot().answering).toBe(answering));
  }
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
  const reply = { ...feature.said[2]!, text: "체험 소개 바로 아래", workspace: null };
  g.api.read = async () => ({ ...multiple(1), works: feature.works, said: [reply], deliveryProofs: { [reply.number]: "different" } });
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

it("offers a missing line only after reconnect has drained its reads, then replaces that row once", async () => {
  const g = setup();
  const session = { text: "", revision: 0 };
  const connect: typeof connectAkra = (client, open, storage) => connectAkra(client, open, storage, session);
  const stop = g.start(connect);
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  const line = deciding.said[0]!;
  g.api.write = async () => { throw new Error("disconnected before commit"); };
  g.api.read = async () => { throw new Error("disconnected"); };
  setDraft(line.text);
  await sendDraft(state().source!, line.workspace);
  const old = JSON.parse(g.saved()!).rows[0].id;
  expect(g.saved()).not.toContain(line.text);
  expect(state().resends.say).toBeUndefined();
  setDraft("next draft");
  stop();
  let finish!: (result: ReadResult) => void;
  g.api.read = () => new Promise(resolve => { finish = resolve; });
  g.start(connect);
  g.change();
  const firstRead = finish;
  firstRead(empty);
  await vi.waitFor(() => expect(finish).not.toBe(firstRead));
  expect(state().resends.say).toBeUndefined();
  finish(empty);
  await vi.waitFor(() => expect(state().resends.say?.id).toBe(old));
  const source = state().source!;
  await sendDraft(source, null);
  expect(g.calls.filter(m => m === methods.say)).toHaveLength(1);
  g.api.read = async () => deciding;
  g.api.write = async () => {
    const rows = JSON.parse(g.saved()!).rows;
    expect(rows).toHaveLength(1);
    expect(rows[0].id).not.toBe(old);
    return { number: 1 };
  };
  await Promise.all([sendDraft(source, null, old), sendDraft(source, null, old)]);
  expect(g.writes).toEqual([{ text: line.text, workspace: line.workspace }, { text: line.text, workspace: line.workspace }]);
  expect(state().draft).toBe("next draft");
  expect(JSON.parse(g.saved()!).rows).toEqual([]);
  await sendDraft(source, null, old);
  expect(g.writes).toHaveLength(2);
  g.api.write = async () => ({ number: 3 });
  await sendDraft(source, null);
  expect(g.writes.at(-1)).toEqual({ text: "next draft", workspace: null });
});

it("allows a re-entered draft after app restart but never replaces a different window's row", async () => {
  const g = setup();
  const stop = g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  g.api.write = async () => { throw new Error("unknown"); };
  setDraft("not persisted");
  await sendDraft(state().source!, null);
  stop();
  g.start();
  await vi.waitFor(() => expect(state().resends.say).toBeDefined());
  const retry = state().resends.say!;
  expect(state().draft).toBe("");
  await sendDraft(state().source!, null, retry.id);
  expect(g.writes).toHaveLength(1);
  setDraft("typed again");
  const journal = JSON.parse(g.saved()!);
  journal.rows[0].id = "another-window";
  g.storage.setItem("", JSON.stringify(journal));
  await sendDraft(state().source!, null, retry.id);
  expect(JSON.parse(g.saved()!).rows[0].id).toBe("another-window");
  expect(g.writes).toHaveLength(1);
});

it("resends only the open question's missing choice, even after an app restart", async () => {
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
  await vi.waitFor(() => expect(state().resends[key]?.optionId).toBe("below"));
  const id = state().resends[key]!.id;
  await answerQuestion(state().source!, key, params);
  expect(g.writes).toHaveLength(1);
  g.api.write = async () => ({ number: 3 });
  await answerQuestion(state().source!, key, params, id);
  expect(g.writes).toEqual([params, params]);
  expect(state().answers[key]).toBe("sent");
  expect(JSON.parse(g.saved()!).rows).toEqual([]);
});

it("does not offer the old answer after the question closes without a matching line", async () => {
  const g = setup();
  g.api.read = async () => deciding;
  g.api.write = async () => { throw new Error("unknown"); };
  g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  const params = { workId: "w-1", questionId: "q-place", optionId: "below" };
  const key = JSON.stringify([params.workId, params.questionId]);
  await answerQuestion(state().source!, key, params);
  await vi.waitFor(() => expect(state().resends[key]).toBeDefined());
  const old = state().resends[key]!.id;
  g.api.read = async () => ({ works: feature.works, said: [] });
  g.change();
  await vi.waitFor(() => expect(state().source!.getSnapshot().works).toBe(feature.works));
  expect(state().resends[key]).toBeUndefined();
  await answerQuestion(state().source!, key, params, old);
  expect(g.writes).toHaveLength(1);
});

it.skipIf(!globalThis.navigator?.locks)("waits for an older connection's in-flight RPC before offering a missing write", async () => {
  const g = setup();
  let reject!: (cause: Error) => void;
  g.api.write = () => new Promise((_, fail) => { reject = fail; });
  const stop = g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  setDraft("before disconnect");
  const sending = sendDraft(state().source!, null);
  await vi.waitFor(() => expect(g.writes).toHaveLength(1));
  stop();
  g.start();
  await vi.waitFor(() => expect(state().sendFailed).toBe("unknown"));
  expect(state().resends.say).toBeUndefined();
  reject(new Error("ack lost"));
  await sending;
  await vi.waitFor(() => expect(state().resends.say).toBeDefined());
  expect(g.writes).toHaveLength(1);
});

it("keeps both the rejected resend and the newer draft without sending either automatically", async () => {
  const g = setup();
  g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  const source = state().source!;
  g.api.write = async () => { throw new Error("unknown"); };
  setDraft("A");
  await sendDraft(source, "/original");
  setDraft("B");
  await vi.waitFor(() => expect(state().resends.say).toBeDefined());
  g.api.write = async () => { throw new JsonRpcError(-32602, "invalid"); };
  await sendDraft(source, "/changed", state().resends.say!.id);
  expect(state().sendFailed).toBe("rejected");
  expect(state().draft).toBe("B");
  expect(state().savedDraft).toBe("A");
  expect(JSON.parse(g.saved()!).rows).toEqual([]);
  expect(g.saved()).not.toContain('"A"');
  restoreDraft();
  expect(state().draft).toBe("A");
  expect(state().savedDraft).toBe("B");
  expect(g.writes).toEqual([{ text: "A", workspace: "/original" }, { text: "A", workspace: "/original" }]);
});

it("stops only the displayed revision, refreshes after a lost reply and never replays it", async () => {
  const g = setup();
  const work = deciding.works[0]!.work;
  const target = { workId: work.id, revision: work.revision };
  g.api.read = async () => deciding;
  g.start();
  await vi.waitFor(() => expect(state().source?.getSnapshot().works).toHaveLength(1));
  const source = state().source!;
  await expect(source.stop({ ...target, revision: work.revision + 1 })).rejects.toThrow();
  expect(g.writes).toHaveLength(0);
  g.api.write = async () => {
    g.api.read = async () => ({ said: [], works: [{ ...deciding.works[0]!, work: { ...work, stage: "stopped", questions: [] } }] });
    throw new Error("ack lost");
  };
  await expect(source.stop(target)).rejects.toThrow();
  await vi.waitFor(() => expect(source.getSnapshot().works[0]?.work.stage).toBe("stopped"));
  await expect(source.stop(target)).rejects.toThrow();
  expect(g.writes).toEqual([target]);
  expect(g.calls.filter(m => m === methods.stop)).toHaveLength(1);
});

it("a picked project keeps the text in the input, also when it is sent again", async () => {
  const g = setup();
  g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  setDraft("쓰던 글");
  const pick = { text: "샘플 프로젝트", workspace: "/fixture", projectId: "p-example", questionNumber: 6 };
  await pickProject(state().source!, pick);
  expect([g.writes, state().draft, state().sending]).toEqual([[pick], "쓰던 글", false]);

  // 결과를 모르면 단추로는 다시 보내지 않는다. "다시 보내기" 가 고른 프로젝트까지 그대로 보낸다.
  g.api.write = async () => { throw new Error("lost"); };
  await pickProject(state().source!, pick);
  await vi.waitFor(() => expect(state().resends.say?.submitted?.params).toEqual(pick));
  await pickProject(state().source!, pick);
  expect(g.writes).toHaveLength(2);
  g.api.write = async () => ({ number: 2 });
  await sendDraft(state().source!, null, state().resends.say!.id);
  expect([g.writes[2], state().draft, state().savedDraft, state().sendFailed]).toEqual([pick, "쓰던 글", "", null]);

  g.api.write = async () => { throw new JsonRpcError(-32602, "refused"); };
  await pickProject(state().source!, pick);
  expect([state().draft, state().savedDraft, state().sendFailed]).toEqual(["쓰던 글", "", "rejected"]);
});

it("keeps an unsaved context edit over a reconnection, and drops it for another Gateway or account", async () => {
  const g = setup();
  const connect = async (draft: AkraSessionDraft) => {
    const stop = g.start((client, open, storage) => connectAkra(client, open, storage, draft));
    await vi.waitFor(() => expect(state().source).not.toBeNull());
    return stop;
  };
  const same: AkraSessionDraft = { text: "", revision: 0 };
  let stop = await connect(same);
  startEdit({ id: "piece-1", projectId: "p-example", ask: null, text: "쓰던 글" } as Piece);
  stop();
  stop = await connect(same);
  expect(Object.values(state().edits).map((edit) => edit.text)).toEqual(["쓰던 글"]);
  stop();
  await connect({ text: "", revision: 0 });
  expect(state().edits).toEqual({});
});

it("reads every line again when a lock changes, because the Gateway then hides other names", async () => {
  const g = setup();
  const line = (text: string) => ({ ...feature.said[0]!, number: 7, text });
  g.api.read = async () => ({ ...empty, said: [line("샘플 가게처럼 합니다")] });
  g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  g.api.read = async () => { throw new Error("lost"); };
  g.lockChanged(1);
  await vi.waitFor(() => expect(g.reads).toEqual([0, 0]));
  // 읽지 못했으면 다음에도 처음부터 읽는다.
  g.api.read = async () => ({ ...empty, said: [line("(잠긴 프로젝트)처럼 합니다")] });
  g.change();
  await vi.waitFor(() => expect(state().source?.getSnapshot().said[0]?.text).toBe("(잠긴 프로젝트)처럼 합니다"));
  g.change();
  await vi.waitFor(() => expect(g.reads.at(-1)).toBe(7));
  const reads = g.reads.length;
  // 모으기가 나아간 알림과, 수를 말하지 않는 옛 Gateway 의 알림이다.
  g.lockChanged(1);
  g.lockChanged();
  await new Promise(resolve => setTimeout(resolve, 20));
  expect(g.reads).toHaveLength(reads);
});

it("drops a V2 quote and its source immediately, including while an older read is still pending", async () => {
  const g = setup();
  const text = "좌석은 여덟 개로 합니다";
  const visible: ReadResult = { ...empty, answering: false, said: [
    { ...feature.said[0]!, number: 1, who: "me", text: "좌석은?" },
    { ...feature.said[0]!, number: 2, who: "akra", text, readPieces: [{
      pieceId: "one", projectId: "booking", status: "current", kind: "decision", ask: "좌석은?",
      text, sourceKind: "talk", sourceRef: "talk-1", sourceVersion: null, seenAt: 1,
    }] },
    { ...feature.said[0]!, number: 3, who: "akra", text: "다른 대화" },
  ] };
  g.api.read = async () => visible;
  g.start();
  await vi.waitFor(() => expect(state().source?.getSnapshot()).toEqual(visible));
  const source = state().source!;
  const seen: ReadResult[] = [];
  source.subscribe(() => seen.push(source.getSnapshot()));
  let release!: (value: ReadResult) => void;
  g.api.read = () => new Promise(resolve => { release = resolve; });
  g.change();
  g.lockChanged(1);
  expect(source.getSnapshot().said.map(s => s.text)).toEqual(["좌석은?", "다른 대화"]);
  g.api.read = async () => { throw new Error("lost"); };
  release(visible);
  await vi.waitFor(() => expect(g.reads).toEqual([0, 3, 0]));
  expect(JSON.stringify(source.getSnapshot())).not.toContain(text);
  expect(JSON.stringify(seen)).not.toContain(text);
});

function multiple(lockChanges: number): ReadResult {
  const project = { id: "first", generation: 3 };
  const name = lockChanges ? null : "민트 서점";
  const view = feature.works[0]!;
  return {
    ...feature, lockChanges, others: { count: 298, working: 2 },
    projects: [{ ...project, name, state: "working", reason: "place", workIds: [view.work.id] }],
    parts: [{ id: { number: 1, order: 0 }, version: 3, text: "여기도.", occurrence: 0, project: null, workId: null,
      state: "asking", candidates: [{ project, name }] }],
    works: [{ ...view, work: { ...view.work, projectId: project, project: name ?? "(잠긴 프로젝트)" } }],
    said: [
      { ...feature.said[0]!, number: 1, who: "me", text: "사람이 한 말" },
      { ...feature.said[0]!, number: 2, who: "akra", text: name ?? "숨김" },
    ],
  };
}

it("keeps the four complete V3 fields through connectAkra and distinguishes empty tabs from a legacy Gateway", async () => {
  const g = setup();
  let result = multiple(0);
  g.api.read = async () => result;
  g.start();
  await vi.waitFor(() => expect(state().source?.getSnapshot()).toEqual(result));
  const source = state().source!;
  result = { ...result, projects: [], parts: [], said: [], works: [] };
  g.change();
  await vi.waitFor(() => expect(source.getSnapshot()).toEqual({ ...result, said: multiple(0).said }));
  result = empty;
  g.change();
  await vi.waitFor(() => expect(source.getSnapshot().projects).toBeUndefined());
  expect(source.getSnapshot().parts).toBeUndefined();
  expect(g.reads).toEqual([0, 2, 2, 0]);
});

it("invalidates names immediately, ignores a late read, and never rolls back the lock number", async () => {
  const g = setup();
  g.api.read = async () => multiple(0);
  g.start();
  await vi.waitFor(() => expect(state().source?.getSnapshot().lockChanges).toBe(0));
  const source = state().source!;
  const seen: ReadResult[] = [];
  source.subscribe(() => seen.push(source.getSnapshot()));
  let release!: (value: ReadResult) => void;
  g.api.read = () => new Promise(resolve => { release = resolve; });
  g.change();
  g.lockChanged(2);
  expect(source.getSnapshot().said.map(s => s.text)).toEqual(["사람이 한 말"]);
  g.api.read = async () => multiple(2);
  release(multiple(0));
  await vi.waitFor(() => expect(source.getSnapshot()).toEqual(multiple(2)));
  g.lockChanged(1);
  g.api.read = async () => multiple(0);
  g.change();
  await vi.waitFor(() => expect(g.reads).toEqual([0, 2, 0, 2]));
  g.api.read = async () => multiple(2);
  g.change();
  await vi.waitFor(() => expect(g.reads.at(-1)).toBe(0));
  expect(JSON.stringify(seen)).not.toContain("민트 서점");
});

it("hides a late window's tabs and rejects an older reply on its first local lock notification", async () => {
  const g = setup();
  const visible = { ...multiple(0), lockChanges: 7 };
  g.api.read = async () => visible;
  g.start();
  await vi.waitFor(() => expect(state().source?.getSnapshot()).toEqual(visible));
  const source = state().source!;
  const seen: ReadResult[] = [];
  source.subscribe(() => seen.push(source.getSnapshot()));
  let release!: (value: ReadResult) => void;
  g.api.read = () => new Promise(resolve => { release = resolve; });
  g.change();
  g.lockChanged(1);
  expect(source.getSnapshot().projects).toEqual([]);
  expect(source.getSnapshot().said.map(s => s.text)).toEqual(["사람이 한 말"]);
  g.api.read = async () => multiple(8);
  release(visible);
  await vi.waitFor(() => expect(source.getSnapshot()).toEqual(multiple(8)));
  g.lockChanged(1);
  expect(g.reads).toEqual([0, 2, 0]);
  expect(JSON.stringify(seen)).not.toContain("민트 서점");
});

it("replaces old lines if a newer lock arrives in a delta before its notification", async () => {
  const g = setup();
  g.api.read = async () => multiple(0);
  g.start();
  await vi.waitFor(() => expect(state().source?.getSnapshot().lockChanges).toBe(0));
  g.api.read = async after => after ? { ...multiple(1), said: [] } : multiple(1);
  g.change();
  await vi.waitFor(() => expect(state().source?.getSnapshot()).toEqual(multiple(1)));
  expect(g.reads).toEqual([0, 2, 0]);
});

it("assigns by part and version independently of a draft, accepts an acknowledgement of the original number, and rejects stale picks", async () => {
  const g = setup();
  const result = multiple(0);
  g.api.read = async () => result;
  g.start();
  await vi.waitFor(() => expect(state().source?.getSnapshot()).toEqual(result));
  const source = state().source!;
  setDraft("쓰던 말");
  const assignment = { partId: { number: 1, order: 0 }, version: 3, project: { id: "first", generation: 3 }, previous: null };
  const params = { text: "민트 서점", workspace: null, assignment };
  await source.say(params);
  await expect(source.say({ ...params, assignment: { ...assignment, version: 2 } })).rejects.toBeInstanceOf(AkraWriteNotSent);
  await expect(source.say({ ...params, assignment: { ...assignment, project: { ...assignment.project, generation: 4 } } })).rejects.toBeInstanceOf(AkraWriteNotSent);
  expect(g.writes).toEqual([params]);
  expect(g.saved()).toBeNull();
  expect(state().draft).toBe("쓰던 말");
});

it("renders live project fields on the sheet, in links and in accessible names, then retires them on a lock", async () => {
  const g = setup();
  function response(locks: number) {
    const data = multiple(locks);
    const view = data.works[0]!;
    const work = { ...view.work, project: "old repository name", questions: deciding.works[0]!.work.questions };
    return { ...data, works: [{ ...view, work }] };
  }
  g.api.read = async () => response(0);
  g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  const source = state().source!;
  const markup = () => renderToStaticMarkup(createElement(AkraWorkspace, { source, workspace: null }));
  const initial = markup();
  expect(initial).toContain('role="tab"');
  expect(initial).toContain("그 밖 298개");
  expect(initial).toContain("정할 것 2개");
  expect(initial).toContain('aria-label="민트 서점 · ');
  expect(initial).toContain("민트 서점 · ");
  expect(initial).not.toContain('title="민트 서점 · ');
  expect(initial).not.toContain("old repository name");
  g.api.read = async () => response(1);
  g.lockChanged(1);
  expect(markup()).not.toContain("민트 서점");
  await vi.waitFor(() => expect(source.getSnapshot().projects?.[0]?.name).toBeNull());
  expect(markup()).not.toMatch(/민트 서점|old repository name/);
  expect(markup()).toContain("잠긴 프로젝트");
  expect(markup()).toContain("사람이 한 말");
});

it("requires both the work revision and the exact generation for a correction", async () => {
  const g = setup();
  const data = multiple(0);
  const first = data.projects![0]!, second = { ...first, id: "other", name: "봄날", workIds: [] };
  const work = data.works[0]!.work;
  const part = { ...data.parts![0]!, state: "assigned" as const, workId: work.id, project: work.projectId!, candidates: [] };
  g.api.read = async () => ({ ...data, projects: [first, second], parts: [part] });
  g.start();
  await vi.waitFor(() => expect(state().source).not.toBeNull());
  const source = state().source!;
  const assignment = { partId: part.id, version: part.version, project: { id: second.id, generation: second.generation },
    previous: { workId: work.id, revision: work.revision } };
  const params = { text: second.name, workspace: null, assignment };
  for (const bad of [
    { previous: { ...assignment.previous, revision: work.revision - 1 } },
    { previous: { ...assignment.previous, workId: "wrong" } },
    { project: { ...assignment.project, generation: 7 } },
    { project: work.projectId! },
    { version: part.version + 1 },
  ]) await expect(source.say({ ...params, assignment: { ...assignment, ...bad } })).rejects.toBeInstanceOf(AkraWriteNotSent);
  await source.say(params);
  expect(g.writes).toEqual([params]);
});

it.each([["/sample/달빛", true], ["/sample/blue", false], [null, false]] as const)(
  "reconciles a lost ACK for %s across restart using only the masked line's original proof", async (path, matched) => {
    const g = setup();
    const data: ReadResult = JSON.parse(raw).manyProjects.read;
    const first = data.said[0]!;
    g.api.write = async () => { throw new Error("disconnected"); };
    const stop = g.start();
    await vi.waitFor(() => expect(state().source).not.toBeNull());
    setDraft(first.text);
    await sendDraft(state().source!, path);
    expect(state().sendFailed).toBe("unknown");
    stop();
    g.api.read = async () => data;
    g.start();
    await vi.waitFor(() => expect(state().source?.getSnapshot().deliveryProofs).toEqual(data.deliveryProofs));
    expect(state().sendFailed).toBe(matched ? null : "unknown");
    expect(g.writes).toHaveLength(1);
  });

it("keeps delivery evidence by speech number across deltas, replaces it with the line and resets it on lock", async () => {
  const g = setup();
  const data: ReadResult = JSON.parse(raw).manyProjects.read;
  g.api.read = async () => data;
  g.start();
  await vi.waitFor(() => expect(state().source?.getSnapshot().deliveryProofs).toEqual(data.deliveryProofs));
  const source = state().source!;
  const line = { ...data.said[0]!, number: 3 };
  g.api.read = async () => ({ ...data, said: [line], deliveryProofs: { 3: "new", 4: "absent" } });
  g.change();
  await vi.waitFor(() => expect(source.getSnapshot().deliveryProofs).toEqual({ ...data.deliveryProofs, 3: "new" }));
  g.api.read = async () => ({ ...data, said: [{ ...line, workspace: "/other" }], deliveryProofs: undefined });
  g.change();
  await vi.waitFor(() => expect(source.getSnapshot().deliveryProofs).toEqual(data.deliveryProofs));
  g.lockChanged(data.lockChanges! + 1);
  expect(source.getSnapshot().deliveryProofs).toBeUndefined();
});

it("replaces the transcript on a catalog failure and restores it on a fresh complete read", async () => {
  const g = setup();
  const data = multiple(0);
  g.api.read = async () => data;
  g.start();
  await vi.waitFor(() => expect(state().source?.getSnapshot()).toEqual(data));
  const source = state().source!;
  const hidden = { ...multiple(1), lockChanges: 0 };
  g.api.read = async after => ({ ...hidden, projects: [{ ...hidden.projects![0]!, reason: "unreadable" }], said: after ? [] : hidden.said });
  g.change();
  await vi.waitFor(() => expect(source.getSnapshot().projects?.[0]?.reason).toBe("unreadable"));
  expect(JSON.stringify(source.getSnapshot())).not.toContain("민트 서점");
  g.api.read = async () => data;
  await vi.waitFor(() => expect(source.getSnapshot()).toEqual(data));
  expect(g.reads).toEqual([0, 2, 0, 0]);
});

it("a lost explicit retry response checks the snapshot instead of automatically resending", async () => {
  const g = setup();
  const failure = { stage: "read", kind: "failed", reason: "quota" } as const;
  g.api.read = async () => ({ ...empty, answering: true, listening: "failed", listenFailure: failure, listenFailureVersion: 4 });
  g.start();
  await vi.waitFor(() => expect(state().source?.getSnapshot().listenFailureVersion).toBe(4));
  g.api.write = async () => {
    g.api.read = async () => ({ ...empty, answering: true, listening: "failed", listenFailure: { ...failure, kind: "unknown" }, listenFailureVersion: 5 });
    throw new Error("lost response");
  };
  await expect(state().source!.listen()).rejects.toThrow("lost response");
  expect(g.writes).toEqual([{ failureVersion: 4 }]);
  expect(state().source?.getSnapshot().listenFailureVersion).toBe(5);
  await state().source!.listen();
  expect(g.writes).toHaveLength(1);
});
