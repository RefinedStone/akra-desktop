import raw from "../../../../tests/fixtures/project_context_contract_v1.json?raw";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { t } from "../../shared/i18n";
import { PROJECT_CHANGED, PROJECT_DISABLED, PROJECT_METHODS as methods, type ContextStatus, type ListedProject, type ReadProgress } from "../../shared/projectContext";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { type ContextSettings, linkContextSettings, openContextSettings, phaseOf, stopClaudeTalks, useContextLink } from "./projectContextSettings";

const contract = JSON.parse(raw);
const progress = (state: ReadProgress["state"], readTalks: number, failedTalks = 0, totalTalks = 9): ReadProgress => ({ state, readTalks, failedTalks, totalTalks });
const project = (id: string, locked = false, generation = 0): ListedProject => ({ project: { id, name: id, aliases: [], places: [{ kind: "folder", path: `/fixture/${id}` }], locked, generation }, talks: 3 });
const stale = () => new JsonRpcError(-32000, "project_context_stale");

const opened: ContextSettings[] = [];
function setup(first: ContextStatus = { enabled: false, progress: progress("reading", 0, 0, 0) }, projects = [project("a"), project("b"), project("c", true)],
  /** 답을 바꾸는 시험이 넣는다. 돌려준 것이 없으면 아래의 답이다. */
  answer: (method: string, params: any) => unknown = () => undefined) {
  const server = { status: first, projects };
  const calls: { method: string; params: any }[] = [];
  let notify = (_: string) => {};
  const reply = (method: string, params: any): unknown => {
    if (method === methods.configure) {
      server.projects = server.projects.map((each) => params.lockedProjects.includes(each.project.id) ? project(each.project.id, true) : each);
      server.status = { ...server.status, enabled: params.enabled };
    }
    if (method === methods.setClaude) server.status = { ...server.status, claudeTalks: params.read };
    if (method === methods.setReading) server.status = { ...server.status, progress: { ...server.status.progress, state: params.reading ? "reading" : "stopped" } };
    if (method === methods.clearIndex) server.status = { ...server.status, progress: progress("stopped", 0) };
    if (method === methods.forget) server.projects = server.projects.filter((each) => each.project.id !== params.projectId);
    if (method === methods.lock) {
      server.projects = server.projects.map((each) => each.project.id === params.projectId ? project(params.projectId, params.locked) : each);
      return server.projects.find((each) => each.project.id === params.projectId)!.project;
    }
    return method === methods.list ? { projects: server.projects, pieces: [] } : server.status;
  };
  const unlink = linkContextSettings({
    requestBounded: async <T>(method: string, params: unknown) => { calls.push({ method, params }); return (await answer(method, params) ?? reply(method, params)) as T; },
    onNotification(listener) { notify = (method) => listener(method, {}); return () => { notify = () => {}; }; },
  });
  const source = openContextSettings(useContextLink.getState().link!);
  opened.push(source);
  return { server, calls, source, unlink, link: useContextLink.getState().link, view: () => source.getSnapshot()!, notify: () => notify(PROJECT_CHANGED),
    answer(next: typeof answer) { answer = next; }, sent: (method: string) => calls.filter((call) => call.method === method).map((call) => call.params) };
}
const settle = () => vi.advanceTimersByTimeAsync(0);
const ids = (projects: readonly ListedProject[] | null) => projects?.map((each) => each.project.id);

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { opened.splice(0).forEach((source) => source.dispose()); vi.useRealTimers(); });

it("names every phase of the contract", () => {
  for (const [phase, sample] of Object.entries(contract.progressByPhase)) expect(phaseOf({ enabled: true, progress: sample as ReadProgress })).toBe(phase);
  expect(phaseOf(contract.methods.status.result)).toBe("off");
});

it("has no place while the Gateway does not answer the status, and asks an unknown Gateway only once", async () => {
  const g = setup(undefined, undefined, () => { throw new JsonRpcError(-32601, "unknown"); });
  await settle();
  await g.source.refresh();
  expect([g.source.getSnapshot(), g.calls.length]).toEqual([null, 1]);

  for (const wrong of [{ enabled: "yes", progress: progress("done", 1) }, { enabled: true }, "on"]) {
    const other = setup(undefined, undefined, () => wrong);
    await settle();
    expect(other.source.getSnapshot()).toBeNull();
    other.answer(() => undefined);
    await other.source.refresh();
    expect(other.view().status.enabled).toBe(false);
  }
});

it("reads only the status while off, shows the projects first, and turns on once with the chosen locks", async () => {
  const g = setup();
  await settle();
  expect(g.calls.map((call) => call.method)).toEqual([methods.status]);
  g.source.begin();
  await settle();
  expect([ids(g.view().projects), g.sent(methods.configure)]).toEqual([["a", "b", "c"], []]);
  g.source.pick(["a", "b"], true);
  g.source.pick(["b"], false);
  let done = () => {};
  g.answer((method) => method === methods.configure ? new Promise((resolve) => { done = () => resolve(undefined); }) : undefined);
  void g.source.turnOn();
  void g.source.turnOn();
  g.source.pick(["b"], true);
  g.source.cancel();
  await settle();
  expect([g.view().status.enabled, g.view().doing, [...g.view().picks!]]).toEqual([false, "turnOn", ["a"]]);
  done();
  await settle();
  expect(g.sent(methods.configure)).toEqual([{ enabled: true, lockedProjects: ["a"] }]);
  expect(g.view()).toMatchObject({ status: { enabled: true }, picks: null, doing: null, note: null });
  expect(g.view().projects!.map((each) => each.project.locked)).toEqual([true, false, true]);
});

it("says that the list could not be read when the Gateway refuses to turn on, also when the next list fails", async () => {
  const g = setup();
  await settle();
  g.source.begin();
  await settle();
  g.source.pick(["a"], true);
  const { code, message } = contract.listUnavailable.error;
  g.answer((method) => { if (method === methods.configure || method === methods.list) throw new JsonRpcError(code, message); });
  await g.source.turnOn();
  expect(g.view()).toMatchObject({ status: { enabled: false }, doing: null, note: { failed: true, text: t("projectContext.failed.noList") } });
  expect([...g.view().picks!]).toEqual(["a"]);
});

it("asks for Claude Code conversations while choosing, reads the list again, and takes the answer back on cancel", async () => {
  const g = setup({ ...contract.methods.status.result });
  await settle();
  g.source.begin();
  await settle();
  g.source.pick(["a"], true);
  g.server.projects = [...g.server.projects, project("claude-only")];
  let done = () => {};
  g.answer((method) => method === methods.setClaude ? new Promise((resolve) => { done = () => resolve(undefined); }) : undefined);
  void g.source.readClaude(true);
  void g.source.turnOn();
  g.source.cancel();
  await settle();
  expect([g.view().status.claudeTalks, g.view().doing, g.sent(methods.configure)]).toEqual([false, "claude", []]);
  done();
  await settle();
  expect(g.view()).toMatchObject({ status: { enabled: false, claudeTalks: true }, doing: null, note: null });
  expect([ids(g.view().projects), [...g.view().picks!]]).toEqual([["a", "b", "c", "claude-only"], ["a"]]);

  g.answer(() => undefined);
  g.source.cancel();
  await settle();
  expect([g.sent(methods.setClaude), g.sent(methods.configure)]).toEqual([[{ read: true }, { read: false }], []]);
  expect(g.view()).toMatchObject({ status: { enabled: false, claudeTalks: false }, picks: null, projects: null });
  // 답한 것이 없으면 거둘 것도 없다.
  g.source.begin();
  await settle();
  g.source.cancel();
  await settle();
  expect(g.sent(methods.setClaude)).toHaveLength(2);
});

it("does not turn on before the person can see the Claude Code projects", async () => {
  const g = setup({ ...contract.methods.status.result });
  await settle();
  g.source.begin();
  await settle();
  g.source.pick(["a"], true);
  // 새 목록이 늦다.
  let done = () => {};
  g.answer((method) => method === methods.list ? new Promise((resolve) => { done = () => resolve(undefined); }) : undefined);
  await g.source.readClaude(true);
  await settle();
  await g.source.turnOn();
  expect([g.view().projects, g.view().doing, g.sent(methods.configure)]).toEqual([null, null, []]);
  // 새 목록을 읽지 못했다.
  g.answer((method) => { if (method === methods.list) throw new JsonRpcError(-32603, "project storage error"); });
  done();
  await g.source.readClaude(false);
  await g.source.readClaude(true);
  await settle();
  await g.source.turnOn();
  expect([g.view().projects, g.view().unread, g.sent(methods.configure)]).toEqual([null, true, []]);
  // 답이 Gateway 에 갔는지 모르고, 다시 읽지도 못했다.
  const lost = setup({ ...contract.methods.status.result });
  await settle();
  lost.source.begin();
  await settle();
  lost.answer((method, params) => { if (method === methods.setClaude) lost.server.status = { ...lost.server.status, claudeTalks: params.read }; throw new Error("lost"); });
  await lost.source.readClaude(true);
  lost.answer(() => undefined);
  await lost.source.turnOn();
  expect([lost.server.status.claudeTalks, lost.sent(methods.configure)]).toEqual([true, []]);
  useContextLink.setState({ link: g.link });
  // 읽은 뒤에는 고른 것이 그대로이고 켤 수 있다.
  g.answer(() => undefined);
  g.server.projects = [...g.server.projects, project("claude-only")];
  await g.source.refresh();
  g.source.pick(["claude-only"], true);
  await g.source.turnOn();
  expect(g.sent(methods.configure)).toEqual([{ enabled: true, lockedProjects: ["a", "claude-only"] }]);
});

it("takes back an answer that was left without turning context on, before it reads the list", async () => {
  // 닫으면 거둔다.
  const g = setup({ ...contract.methods.status.result });
  await settle();
  g.source.begin();
  await settle();
  await g.source.readClaude(true);
  g.source.dispose();
  await settle();
  expect([g.sent(methods.setClaude), g.server.status.claudeTalks]).toEqual([[{ read: true }, { read: false }], false]);

  // 답을 기다리는 동안 닫아도 거둔다.
  const slow = setup({ ...contract.methods.status.result });
  await settle();
  slow.source.begin();
  await settle();
  let done = () => {};
  slow.answer((method, params) => method === methods.setClaude && params.read ? new Promise((resolve) => { done = () => resolve(undefined); }) : undefined);
  void slow.source.readClaude(true);
  slow.source.dispose();
  done();
  await settle();
  expect(slow.server.status.claudeTalks).toBe(false);

  // 창이 죽으면 답이 남는다. 다음에 고를 때 목록보다 먼저 거둔다.
  const left = setup({ ...contract.methods.status.result, claudeTalks: true });
  await settle();
  left.calls.length = 0;
  left.source.begin();
  await settle();
  expect(left.calls.slice(0, 3).map((call) => call.method)).toEqual([methods.setClaude, methods.status, methods.list]);
  expect(left.view()).toMatchObject({ status: { enabled: false, claudeTalks: false }, note: null });
  expect(left.view().picks!.size).toBe(0);
  // 거두지 못했으면 목록을 읽지 않는다.
  const stuck = setup({ ...contract.methods.status.result, claudeTalks: true }, undefined, (method) => { if (method === methods.setClaude) throw new JsonRpcError(-32603, "project storage error"); });
  await settle();
  stuck.source.begin();
  await settle();
  expect([stuck.sent(methods.list), stuck.view().picks, stuck.view().note?.failed]).toEqual([[], null, true]);
});

it("keeps the answer when the settings close while context turns on", async () => {
  const g = setup({ ...contract.methods.status.result });
  await settle();
  g.source.begin();
  await settle();
  await g.source.readClaude(true);
  await settle();
  let done = () => {};
  g.answer((method) => method === methods.configure ? new Promise((resolve) => { done = () => resolve(undefined); }) : undefined);
  void g.source.turnOn();
  g.source.dispose();
  done();
  await settle();
  expect(g.sent(methods.setClaude)).toEqual([{ read: true }]);
});

it("shows the answer about Claude Code only after the Gateway took it, and says what stays when it stops", async () => {
  const g = setup({ ...contract.methods.configure.result });
  await settle();
  g.answer((method) => { if (method === methods.setClaude) throw new JsonRpcError(-32603, "project storage error"); });
  await g.source.readClaude(true);
  expect(g.view()).toMatchObject({ status: { claudeTalks: false }, note: { failed: true } });
  g.answer(() => undefined);
  await g.source.readClaude(true);
  expect(g.view()).toMatchObject({ status: { enabled: true, claudeTalks: true }, note: null });
  await g.source.readClaude(false);
  expect(g.view().status.claudeTalks).toBe(false);
  expect(g.view().note).toMatchObject({ failed: false, text: expect.stringContaining("이미 읽은 말은 계속 찾을 수 있습니다") });
});

it("takes back an answer when Claude Code is off, and never turns context on or asks twice", async () => {
  for (const [status, sent] of [
    [contract.methods.setClaude.result, [{ read: false }]],
    [{ ...contract.methods.status.result, claudeTalks: true }, [{ read: false }]],
    [contract.methods.configure.result, []],
    // Claude 를 모르는 Gateway 이다.
    [{ enabled: true, progress: progress("done", 9) }, []],
  ] as const) {
    const g = setup(status);
    await stopClaudeTalks(useContextLink.getState().link!, () => false);
    expect([g.sent(methods.setClaude), g.sent(methods.configure)]).toEqual([sent, []]);
    expect(g.server.status.enabled).toBe(status.enabled);
  }
  const unknown = setup(undefined, undefined, () => { throw new JsonRpcError(-32601, "unknown"); });
  await stopClaudeTalks(useContextLink.getState().link!, () => false);
  expect(unknown.sent(methods.setClaude)).toEqual([]);

  // 한 번 실패해도 같은 접속에서 다시 거둔다. "Claude Code 대화" 를 다시 켰거나 접속이 바뀌면 그만둔다.
  const refused = () => { throw new JsonRpcError(-32603, "project storage error"); };
  for (const again of [true, false]) {
    let ended = false;
    const g = setup(contract.methods.setClaude.result, undefined, (method) => method === methods.setClaude ? refused() : undefined);
    void stopClaudeTalks(useContextLink.getState().link!, () => ended);
    await settle();
    expect(g.sent(methods.setClaude)).toHaveLength(1);
    g.answer(() => undefined);
    ended = !again;
    await vi.advanceTimersByTimeAsync(60_000);
    expect([g.sent(methods.setClaude).length, g.server.status.claudeTalks]).toEqual(again ? [2, false] : [1, true]);
  }

  // 상태의 답이 늦는 동안 다시 켰다. 그 사이에 새로 한 동의를 거두지 않는다.
  let ended = false;
  let reply = () => {};
  const late = setup(contract.methods.setClaude.result);
  await settle();
  late.answer((method) => method === methods.status ? new Promise((done) => { reply = () => done(contract.methods.setClaude.result); }) : undefined);
  const stopping = stopClaudeTalks(late.link!, () => ended);
  ended = true;
  reply();
  await stopping;
  expect(late.sent(methods.setClaude)).toEqual([]);
});

it("keeps the choices that still exist when the list changed, and is still off", async () => {
  const g = setup();
  await settle();
  g.source.begin();
  await settle();
  g.source.pick(["a", "b"], true);
  g.server.projects = [project("b"), project("d")];
  g.answer((method) => { if (method === methods.configure) throw stale(); });
  await g.source.turnOn();
  expect([g.view().status.enabled, ids(g.view().projects), [...g.view().picks!], g.view().note?.failed]).toEqual([false, ["b", "d"], ["b"], true]);
  expect(g.view().note!.text).toContain("아직 켜지 않았습니다");
  g.answer(() => undefined);
  await g.source.turnOn();
  expect(g.sent(methods.configure).at(-1)).toEqual({ enabled: true, lockedProjects: ["b"] });
  expect(g.view()).toMatchObject({ status: { enabled: true }, note: null });
});

it("says off, on or not confirmed after a lost answer, by what it reads again", async () => {
  const lost = async (reads: (g: ReturnType<typeof setup>) => void) => {
    const g = setup();
    await settle();
    g.source.begin();
    await settle();
    g.source.pick(["a"], true);
    g.answer((method) => { if (method === methods.configure) { reads(g); throw new Error("timeout"); } });
    await g.source.turnOn();
    return g;
  };
  const off = await lost(() => {});
  expect([off.view().status.enabled, [...off.view().picks!], off.view().note!.text]).toEqual([false, ["a"], "맥락을 켜지 못했습니다. 아직 꺼져 있습니다. 고른 프로젝트는 그대로입니다."]);
  const on = await lost((g) => { g.server.status = { ...g.server.status, enabled: true }; g.server.projects = [project("a", true)]; });
  expect(on.view()).toMatchObject({ status: { enabled: true }, picks: null, note: null });
  const elsewhere = await lost((g) => { g.server.status = { ...g.server.status, enabled: true }; });
  expect([elsewhere.view().status.enabled, elsewhere.view().note?.text]).toEqual([true, expect.stringContaining("아직 잠그지 않았습니다")]);
  const unknown = await lost((g) => g.answer(() => { throw new Error("timeout"); }));
  expect([unknown.view().status.enabled, unknown.view().unread, unknown.view().note?.text]).toEqual([false, true, expect.stringContaining("확인하지 못했습니다")]);
});

it("changes a lock only after the answer, and a read that started before it does not undo it", async () => {
  const g = setup({ enabled: true, progress: progress("done", 9) });
  await settle();
  let release = () => {};
  g.answer((method) => {
    const old = { projects: g.server.projects, pieces: [] };
    return method === methods.list ? new Promise((resolve) => { release = () => resolve(old); }) : undefined;
  });
  void g.source.refresh();
  await settle();
  const late = release;
  await g.source.lock(g.view().projects![0]!.project, true);
  expect(g.view().projects![0]!.project.locked).toBe(true);
  late();
  await settle();
  expect(g.view().projects![0]!.project.locked).toBe(true);
  g.answer((method) => { if (method === methods.lock) throw stale(); });
  release();
  await g.source.lock(g.view().projects![0]!.project, false);
  expect([g.view().projects![0]!.project.locked, g.view().note?.failed]).toEqual([true, true]);
  expect(g.sent(methods.lock)).toEqual([{ projectId: "a", locked: true, expectedGeneration: 0 }, { projectId: "a", locked: false, expectedGeneration: 0 }]);
});

it("forgets, clears, pauses and turns off with one request each", async () => {
  const g = setup({ enabled: true, progress: progress("reading", 4) }, [project("a", false, 2), project("b")]);
  await settle();
  await Promise.all([g.source.forget(g.view().projects![0]!.project), g.source.forget(g.view().projects![0]!.project), g.source.turnOff()]);
  expect([g.sent(methods.forget), ids(g.view().projects), g.view().note]).toEqual([[{ projectId: "a", expectedGeneration: 2 }], ["b"], { failed: false, text: expect.stringContaining("‘a’") }]);
  await g.source.setReading(false);
  expect(phaseOf(g.view().status)).toBe("paused");
  await g.source.clear();
  expect([phaseOf(g.view().status), g.sent(methods.clearIndex)]).toEqual(["cleared", [{ projectId: null }]]);
  await g.source.turnOff();
  expect([g.view().status.enabled, g.view().projects, g.sent(methods.configure)]).toEqual([false, null, [{ enabled: false, lockedProjects: [] }]]);
  g.answer((method) => { if (method === methods.lock) throw new JsonRpcError(-32000, PROJECT_DISABLED); });
  await g.source.lock(project("b").project, true);
  expect(g.view().note!.text).toBe("맥락이 꺼져 있어서 바꾸지 않았습니다.");
});

it("reads the folders of forgotten projects with the list, and an old Gateway has none", async () => {
  let forgottenFolders: string[] | undefined;
  const g = setup({ enabled: true, progress: progress("done", 9) }, [project("a")], (method) => method === methods.list ? { projects: g.server.projects, pieces: [], forgottenFolders } : undefined);
  await settle();
  expect(g.view().forgotten).toEqual([]);
  forgottenFolders = ["/fixture/b"];
  g.notify();
  await vi.advanceTimersByTimeAsync(5_000);
  expect(g.view().forgotten).toEqual(["/fixture/b"]);
});

it("asks only for the count while reading, and works with or without a notification", async () => {
  const g = setup({ enabled: true, progress: progress("reading", 4) });
  await settle();
  const before = g.calls.length;
  g.server.status = { enabled: true, progress: progress("reading", 6) };
  await vi.advanceTimersByTimeAsync(4_900);
  expect(g.calls.length).toBe(before);
  await vi.advanceTimersByTimeAsync(200);
  expect([g.calls.length, g.calls.at(-1)!.method, g.view().status.progress.readTalks]).toEqual([before + 1, methods.status, 6]);
  g.server.status = { enabled: true, progress: progress("done", 9) };
  g.notify(); g.notify(); g.notify();
  await vi.advanceTimersByTimeAsync(1_000);
  expect([g.sent(methods.list).length, phaseOf(g.view().status)]).toEqual([2, "done"]);
  await vi.advanceTimersByTimeAsync(5_000);
  const quiet = g.calls.length;
  await vi.advanceTimersByTimeAsync(60_000);
  expect(g.calls.length).toBe(quiet);
});

it("keeps the last state after a failed read and says so", async () => {
  const g = setup({ enabled: true, progress: progress("done", 9) });
  await settle();
  g.answer(() => { throw new Error("timeout"); });
  await g.source.refresh();
  expect(g.view()).toMatchObject({ unread: true, status: { enabled: true } });
  g.answer(() => undefined);
  await g.source.refresh();
  expect(g.view().unread).toBe(false);
});

it.each(["dispose", "unlink"] as const)("asks nothing more when the list arrives after %s", async (end) => {
  const g = setup({ enabled: true, progress: progress("done", 9) });
  await settle();
  let arrive = () => {};
  g.answer((method) => method === methods.list ? new Promise((resolve) => { arrive = () => resolve(undefined); }) : undefined);
  void g.source.refresh();
  await settle();
  const before = g.view(), count = g.calls.length;
  expect(g.calls.at(-1)!.method).toBe(methods.list);
  if (end === "dispose") g.source.dispose(); else g.unlink();
  arrive();
  await vi.advanceTimersByTimeAsync(60_000);
  expect([g.view(), g.calls.length]).toEqual([before, count]);
});

it.each(["dispose", "unlink"] as const)("sends nothing and changes nothing after %s", async (end) => {
  const g = setup();
  await settle();
  g.source.begin();
  await settle();
  let done = () => {};
  g.answer((method) => method === methods.configure ? new Promise((resolve) => { done = () => resolve(undefined); }) : undefined);
  void g.source.turnOn();
  await settle();
  const before = g.view(), count = g.calls.length;
  if (end === "dispose") g.source.dispose(); else g.unlink();
  done();
  g.notify();
  await vi.advanceTimersByTimeAsync(60_000);
  await g.source.turnOff();
  expect([g.view(), g.calls.length]).toEqual([before, count]);
});
