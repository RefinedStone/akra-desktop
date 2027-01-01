import raw from "../../../../tests/fixtures/project_context_contract_v1.json?raw";
import { expect, it, vi } from "vitest";

import type { Work } from "../../shared/akraWork";
import { PROJECT_CHANGED, PROJECT_METHODS as methods, type ListContextResult } from "../../shared/projectContext";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { installAkraSurface, pieceKey, saveEdit, shownEdits, startEdit, typeEdit, useAkraSurface, type AkraSurfaceSource } from "./akraSurface";
import { connectContext } from "./contextSource";
import { workProjectName } from "./contextView";

const contract = JSON.parse(raw).methods;
const listed = contract.list.result as ListContextResult;
const piece = listed.pieces[0]!.piece;

function setup() {
  const calls: { method: string; params: unknown }[] = [];
  const replies: Record<string, () => unknown> = {
    [methods.status]: () => ({ ...contract.status.result, enabled: true }), [methods.list]: () => listed,
    [methods.editPiece]: () => contract.editPiece.result, [methods.lends]: () => contract.lends.result,
  };
  let notify = (_method: string, _params: object) => {};
  const source = connectContext({
    requestBounded: async <T>(method: string, params: unknown) => { calls.push({ method, params }); return replies[method]!() as T; },
    onNotification(listener) { notify = listener; return () => { notify = () => {}; }; },
  }, async () => true);
  return { calls, replies, source, notify: (method: string, params: object = {}) => notify(method, params), methods: () => calls.map((call) => call.method) };
}

it("asks nothing before the screen asks, and shows nothing while it is off or unsupported", async () => {
  const g = setup();
  g.notify(PROJECT_CHANGED);
  expect([g.source.getSnapshot(), g.calls]).toEqual([undefined, []]);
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
  // 알림은 무엇이 바뀌었는지 말하지 않는다. 다시 읽을 때까지 앞의 목록을 믿지 않는다.
  expect(g.source.getSnapshot()).toEqual({ ...listed, stale: true });
  await vi.waitFor(() => expect(g.source.getSnapshot()).toBeNull());
  expect(changed).toHaveBeenCalledTimes(3);
  g.replies[methods.list] = () => { throw new Error("timeout"); };
  g.source.dispose();
});

it("keeps the list after a failed read but says that a lock could have changed, until the next read", async () => {
  const g = setup();
  const changed = vi.fn();
  g.source.subscribe(changed);
  await g.source.refresh();
  for (const method of [methods.status, methods.list]) {
    const reply = g.replies[method]!;
    g.replies[method] = () => { throw new Error("timeout"); };
    await g.source.refresh();
    await g.source.refresh();
    expect(g.source.getSnapshot()).toEqual({ ...listed, stale: true });
    g.replies[method] = reply;
    await g.source.refresh();
    expect(g.source.getSnapshot()).toBe(listed);
  }
  expect(changed).toHaveBeenCalledTimes(5);
});

it.each([0, 7])("hides a new repository after the first lock on a connection that saw %i earlier changes", async (prior) => {
  const folder = listed.newFolders![0]!, project = listed.projects[0]!;
  const work = { project: "sample/new", repository: { id: "R_1", workspace: folder, baseBranch: "main" } } as Work;
  // 첫 대화가 생겨 목록에 들어온 뒤에 잠그거나 잊는다. 그 사이에 화면이 목록을 다시 읽지 못했을 수도 있다.
  const known = { ...project, project: { ...project.project, id: "p-new", places: [{ kind: "folder" as const, path: folder }] } };
  const locked: ListContextResult = { projects: [{ ...known, project: { ...known.project, locked: true } }], pieces: [] };
  for (const [after, name] of [[locked, "잠긴 프로젝트"], [{ projects: [], pieces: [] }, "알 수 없는 프로젝트"]] as const) {
    const g = setup();
    g.source.observeLocks(prior);
    const seen: string[] = [];
    g.source.subscribe(() => seen.push(workProjectName(g.source.getSnapshot(), work)));
    await g.source.refresh();
    const answers: ((answer: unknown) => void)[] = [];
    g.replies[methods.list] = () => new Promise((done) => answers.push(done));
    // 잠그기 전에 시작한 읽기의 답이 늦게 와도 그 답의 `newFolders` 로 이름이 돌아오지 않는다.
    void g.source.refresh();
    await vi.waitFor(() => expect(answers).toHaveLength(1));
    g.notify(PROJECT_CHANGED, { lockChanges: 1 });
    expect(seen).toEqual(["sample/new", "프로젝트 확인 중"]);
    answers[0]!(listed);
    await vi.waitFor(() => expect(answers).toHaveLength(2));
    expect(seen).toEqual(["sample/new", "프로젝트 확인 중"]);
    answers[1]!(after);
    await vi.waitFor(() => expect(seen).toEqual(["sample/new", "프로젝트 확인 중", name]));
  }
});

it("rejects an older list when work/read sees the lock before the notification", async () => {
  const g = setup();
  g.source.subscribe(() => {});
  await g.source.refresh();
  const replies: ((result: ListContextResult) => void)[] = [];
  g.replies[methods.list] = () => new Promise(done => replies.push(done));
  const read = g.source.refresh();
  await vi.waitFor(() => expect(replies).toHaveLength(1));
  g.source.observeLocks(2);
  expect(g.source.getSnapshot()?.stale).toBe(true);
  replies[0]!(listed);
  await vi.waitFor(() => expect(replies).toHaveLength(2));
  expect(g.source.getSnapshot()?.stale).toBe(true);
  g.source.observeLocks(1);
  g.source.observeLocks(2);
  replies[1]!({ projects: [], pieces: [] });
  await read;
  expect(g.source.getSnapshot()?.projects).toEqual([]);
  expect(replies).toHaveLength(2);
  g.source.dispose();
});

it("knows that it is off only after an answer, and asks again by itself after a failure", async () => {
  vi.useFakeTimers();
  try {
    const g = setup();
    g.source.subscribe(() => {});
    const fail = () => { throw new Error("timeout"); };
    g.replies[methods.status] = fail;
    await g.source.refresh();
    expect(g.source.getSnapshot()).toBeUndefined();
    g.replies[methods.status] = () => contract.status.result;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(g.source.getSnapshot()).toBeNull();
    // 그 사이에 켜고 잠갔을 수 있다.
    g.replies[methods.status] = fail;
    await Promise.all([g.source.refresh(), g.source.refresh()]);
    expect(g.source.getSnapshot()).toBeUndefined();
    // 이어서 실패해도 한 번만 다시 읽는다.
    let asked = g.calls.length;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(g.calls).toHaveLength(asked + 1);
    g.source.dispose();
    asked = g.calls.length;
    await vi.advanceTimersByTimeAsync(60_000);
    expect(g.calls).toHaveLength(asked);
  } finally { vi.useRealTimers(); }
});

it("does not trust what it read before a change that came while no screen listened", async () => {
  const g = setup();
  await g.source.refresh();
  g.notify(PROJECT_CHANGED);
  expect([g.source.getSnapshot(), g.calls.length]).toEqual([{ ...listed, stale: true }, 2]);
  g.replies[methods.status] = () => contract.status.result;
  await g.source.refresh();
  expect(g.source.getSnapshot()).toBeNull();
  g.notify(PROJECT_CHANGED);
  expect(g.source.getSnapshot()).toBeUndefined();
  // 읽는 중에 바뀌었다. 끝난 읽기는 바뀌기 전의 것일 수 있어서 한 번 더 읽는다.
  const before = g.calls.length, reading = g.source.refresh();
  g.notify(PROJECT_CHANGED);
  await reading;
  expect(g.calls).toHaveLength(before + 2);
});

it("never shows the answer of a read that a change overtook, with the screen open or closed", async () => {
  const locked = { ...listed, projects: listed.projects.map((each) => ({ ...each, project: { ...each.project, locked: true } })) };
  for (const [open, before] of [[true, false], [true, true], [false, false], [false, true]]) {
    const g = setup();
    const seen: unknown[] = [];
    if (before) await g.source.refresh();
    if (open) g.source.subscribe(() => seen.push(g.source.getSnapshot()));
    const answers: ((answer: unknown) => void)[] = [];
    g.replies[methods.list] = () => new Promise((done) => answers.push(done));
    const reading = g.source.refresh();
    await vi.waitFor(() => expect(answers).toHaveLength(1));
    // 잠갔다. 잠그기 전에 시작한 읽기의 답이 늦게 온다.
    g.notify(PROJECT_CHANGED);
    const unknown = before ? { ...listed, stale: true } : undefined;
    expect(g.source.getSnapshot()).toEqual(unknown);
    answers[0]!(listed);
    await vi.waitFor(() => expect(answers).toHaveLength(2));
    expect(g.source.getSnapshot()).toEqual(unknown);
    answers[1]!(locked);
    await reading;
    expect(g.source.getSnapshot()).toBe(locked);
    expect(seen).toEqual([...(open && before ? [unknown] : []), ...(open ? [locked] : [])]);
  }
});

it("keeps what it shows while conversations are read, and stops at once when a lock changes", async () => {
  const g = setup();
  const seen: unknown[] = [];
  g.source.subscribe(() => seen.push(g.source.getSnapshot()));
  await g.source.refresh();
  const answers: ((answer: unknown) => void)[] = [];
  g.replies[methods.list] = () => new Promise((done) => answers.push(done));
  // 읽는 데 알림의 간격보다 오래 걸려도 새 목록은 나온다.
  for (let notice = 0; notice < 10; notice += 1) {
    g.notify(PROJECT_CHANGED, { lockChanges: 0 });
    if (notice % 2) answers.at(-1)!({ ...listed });
    await vi.waitFor(() => expect(answers).toHaveLength(1 + Math.floor((notice + 1) / 2)));
  }
  expect(seen).toEqual(Array.from({ length: 6 }, () => listed));
  // 잠갔다. 잠그기 전에 시작한 읽기의 답이 늦게 온다. 그 뒤에 모으기의 알림이 와도 이름은 가려져 있다.
  g.notify(PROJECT_CHANGED, { lockChanges: 1 });
  g.notify(PROJECT_CHANGED, { lockChanges: 1 });
  answers.at(-1)!(listed);
  await vi.waitFor(() => expect(answers).toHaveLength(7));
  expect(seen.slice(6)).toEqual([{ ...listed, stale: true }]);
  const locked = { ...listed, projects: [] };
  answers.at(-1)!(locked);
  await vi.waitFor(() => expect(g.source.getSnapshot()).toBe(locked));
  expect(seen).toHaveLength(8);
  g.source.dispose();
});

it("does not take off for an answer when it was turned on while that was read", async () => {
  const g = setup();
  const answers: ((answer: unknown) => void)[] = [];
  g.replies[methods.status] = () => new Promise((done) => answers.push(done));
  const reading = g.source.refresh();
  g.notify(PROJECT_CHANGED);
  answers[0]!(contract.status.result);
  await vi.waitFor(() => expect(answers).toHaveLength(2));
  expect(g.source.getSnapshot()).toBeUndefined();
  answers[1]!(contract.status.result);
  await reading;
  expect(g.source.getSnapshot()).toBeNull();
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

it("hides an edit while its project is locked, saves nothing, and shows the same text again", async () => {
  const g = setup();
  const lock = (locked: boolean) => {
    g.replies[methods.list] = () => ({ ...listed, projects: listed.projects.map((each) => ({ ...each, project: { ...each.project, locked } })) });
    return g.source.refresh();
  };
  const shown = () => shownEdits(useAkraSurface.getState().edits, g.source.getSnapshot()).map((edit) => edit.text);
  await lock(false);
  startEdit(piece);
  typeEdit(pieceKey(piece), { text: "쓰던 글" });
  expect(shown()).toEqual(["쓰던 글"]);
  g.notify(PROJECT_CHANGED, { lockChanges: 1 });
  expect(g.source.getSnapshot()?.stale).toBe(true);
  await saveEdit(g.source, pieceKey(piece));
  expect([shown(), g.methods().includes(methods.editPiece)]).toEqual([[], false]);
  g.replies[methods.list] = () => ({ projects: [], pieces: [] });
  await g.source.refresh();
  expect(shown()).toEqual([]);
  await lock(true);
  await saveEdit(g.source, pieceKey(piece));
  expect([shown(), g.methods().includes(methods.editPiece)]).toEqual([[], false]);
  await lock(false);
  expect(shown()).toEqual(["쓰던 글"]);
  // 꺼진 화면에는 보이지 않는다. 꺼져서 저장하지 못했을 때만 까닭과 함께 보인다.
  g.replies[methods.status] = () => contract.status.result;
  await g.source.refresh();
  expect(shown()).toEqual([]);
  await saveEdit(g.source, pieceKey(piece));
  expect(shown()).toEqual(["쓰던 글"]);
  useAkraSurface.setState({ edits: {} });
});

it("keeps an edit for the same owner only, also when its save ends after the owner changed", async () => {
  const g = setup();
  await g.source.refresh();
  const install = (owner: object) => installAkraSurface({} as AkraSurfaceSource, undefined, owner);
  const texts = () => Object.values(useAkraSurface.getState().edits).map((edit) => edit.text);
  const [first, second] = [{}, {}];
  install(first);
  startEdit(piece);
  typeEdit(pieceKey(piece), { text: "첫 계정의 글" });
  install(first)();
  expect(texts()).toEqual(["첫 계정의 글"]);
  for (const end of [() => contract.editPiece.result, () => { throw new Error("timeout"); }]) {
    install(first);
    startEdit(piece);
    let release = () => {};
    const wait = new Promise<void>((resolve) => { release = resolve; });
    g.replies[methods.editPiece] = async () => { await wait; return end(); };
    const saving = saveEdit(g.source, pieceKey(piece));
    install(second);
    expect(texts()).toEqual([]);
    startEdit(piece);
    typeEdit(pieceKey(piece), { text: "둘째 계정의 글" });
    release();
    await saving;
    expect(Object.values(useAkraSurface.getState().edits)).toMatchObject([{ text: "둘째 계정의 글", saving: false, failure: null }]);
  }
  install(second)();
  useAkraSurface.setState({ edits: {} });
});
