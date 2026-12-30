import raw from "../../../../tests/fixtures/project_context_contract_v1.json?raw";
import { expect, it, vi } from "vitest";

import { PROJECT_CHANGED, PROJECT_METHODS as methods, type ListContextResult } from "../../shared/projectContext";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { saveEdit, startEdit, typeEdit, pieceKey, useAkraSurface } from "./akraSurface";
import { connectContext } from "./contextSource";

const contract = JSON.parse(raw).methods;
const listed = contract.list.result as ListContextResult;
const piece = listed.pieces[0]!.piece;

function setup() {
  const calls: { method: string; params: unknown }[] = [];
  const replies: Record<string, () => unknown> = {
    [methods.status]: () => ({ ...contract.status.result, enabled: true }), [methods.list]: () => listed,
    [methods.editPiece]: () => contract.editPiece.result, [methods.lends]: () => contract.lends.result,
  };
  let notify = (_: string) => {};
  const source = connectContext({
    requestBounded: async <T>(method: string, params: unknown) => { calls.push({ method, params }); return replies[method]!() as T; },
    onNotification(listener) { notify = (method) => listener(method, {}); return () => { notify = () => {}; }; },
  }, async () => true);
  return { calls, replies, source, notify: (method: string) => notify(method), methods: () => calls.map((call) => call.method) };
}

it("asks nothing before the screen asks, and shows nothing while it is off or unsupported", async () => {
  const g = setup();
  g.notify(PROJECT_CHANGED);
  expect(g.calls).toEqual([]);
  g.replies[methods.status] = () => contract.status.result;
  await g.source.refresh();
  expect([g.source.getSnapshot(), g.methods()]).toEqual([null, [methods.status]]);
  g.replies[methods.status] = () => { throw new JsonRpcError(-32601, "old"); };
  await g.source.refresh();
  await g.source.refresh();
  expect([g.source.getSnapshot(), g.calls.length]).toEqual([null, 2]);
});

it("reads the list again after a notification, and turning it off removes the list", async () => {
  const g = setup();
  const changed = vi.fn();
  g.source.subscribe(changed);
  await g.source.refresh();
  expect(g.source.getSnapshot()).toBe(listed);
  g.replies[methods.status] = () => contract.status.result;
  g.notify(PROJECT_CHANGED);
  await vi.waitFor(() => expect(g.source.getSnapshot()).toBeNull());
  expect(changed).toHaveBeenCalledTimes(2);
  g.replies[methods.list] = () => { throw new Error("timeout"); };
  g.source.dispose();
});

it("keeps the written text when a save fails, and saves it with the generation of the new list", async () => {
  const g = setup();
  const key = pieceKey(piece);
  await g.source.refresh();
  startEdit(piece);
  typeEdit(key, { text: " 고친 글 " });
  const edits = () => useAkraSurface.getState().edits[key];
  g.replies[methods.editPiece] = () => {
    g.replies[methods.list] = () => ({ ...listed, projects: listed.projects.map((each) => ({ ...each, project: { ...each.project, generation: 7 } })) });
    throw new JsonRpcError(-32000, "project_context_stale");
  };
  await saveEdit(g.source, key);
  expect(edits()).toMatchObject({ text: " 고친 글 ", saving: false, failure: "akra.context.failed.changed" });
  g.replies[methods.editPiece] = () => contract.editPiece.result;
  await saveEdit(g.source, key);
  expect(edits()).toBeUndefined();
  expect(g.calls.filter((call) => call.method === methods.editPiece).map((call) => call.params)).toEqual([0, 7].map((expectedGeneration) =>
    ({ piece: { pieceId: piece.id, projectId: piece.projectId }, ask: piece.ask, text: "고친 글", expectedGeneration })));

  // 답을 잃었지만 다시 읽은 목록에 쓴 글이 있으면 저장된 것이다. 없으면 쓴 글을 남긴다.
  for (const saved of [true, false]) {
    startEdit(piece);
    typeEdit(key, { text: "다시 고친 글" });
    g.replies[methods.editPiece] = () => {
      if (saved) g.replies[methods.list] = () => ({ ...listed, pieces: [{ piece: { ...piece, text: "다시 고친 글" }, status: "current" }] });
      else g.replies[methods.list] = () => listed;
      throw new Error("timeout");
    };
    await saveEdit(g.source, key);
    expect(edits()?.failure).toBe(saved ? undefined : "akra.context.failed.unknown");
  }

  // 그 사이 꺼졌다. 보내지 않고 쓴 글을 남긴다.
  g.replies[methods.status] = () => contract.status.result;
  await g.source.refresh();
  const before = g.calls.length;
  await saveEdit(g.source, key);
  expect([edits()?.text, edits()?.failure, g.calls.length]).toEqual(["다시 고친 글", "akra.context.failed.off", before]);
  useAkraSurface.setState({ edits: {} });
});
