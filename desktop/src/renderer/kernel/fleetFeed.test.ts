import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { KERNEL_PROTOCOL_VERSION, type AttentionItem } from "../../shared/kernel-protocol/generated";
import { JsonRpcClient } from "../rpc/jsonRpcClient";
import { CLAUDE_HOST } from "../session/desktopSession";
import { remoteHostStore, useDesktopStore } from "../session/desktopStore";
import { currentFleet, FLEET_READ_MS, observeFleet, refreshFleet, useFleetFeed } from "./fleetFeed";
import { KernelConnection } from "./kernelConnection";

const ui = vi.hoisted(() => ({ shown: [] as string[] }));
vi.mock("../session/uiStore", () => ({ toast: vi.fn(), useUiStore: { getState: () => ({}) }, shownRemoteHosts: () => ui.shown }));

const page = { hidden: false, listeners: new Set<() => void>(), addEventListener: (_: string, run: () => void) => page.listeners.add(run), removeEventListener: (_: string, run: () => void) => page.listeners.delete(run) };
const item = (id: string) => ({ id, revision: "1", cause: "task_proposed", subject: { kind: "task", id }, summary: id, next: [] }) as unknown as AttentionItem;
const folders = (...paths: string[]) => paths.map((cwd) => ({ cwd, threads: [] })) as never;
const first = useDesktopStore.getState();
const kernel = (workspace: string, phase: string, items: AttentionItem[] | null) =>
  useDesktopStore.setState({ kernel: { ...first.kernel, workspace, kernel: `kernel-${workspace}`, phase, attentionItems: items } as never });
const connection = (phase: string) => useDesktopStore.setState({ connection: { phase } as never });
const known = () => Object.fromEntries([...useFleetFeed.getState().reads].map(([path, read]) => [path, read?.items.map((each) => each.id) ?? null]));

let stop: () => void = () => undefined;
const request = vi.fn(async (_: string, params: unknown) => ({ kernel: "k", items: [item(`read-${(params as { workspace: string }).workspace}`)] }));
const reads = () => request.mock.calls.map(([, params]) => (params as { workspace: string }).workspace);
const settle = () => vi.advanceTimersByTimeAsync(0);

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("document", page);
  page.hidden = false;
  request.mockClear();
  useDesktopStore.setState({ ...first, folders: folders("/a", "/b") });
  connection("connected");
});
afterEach(() => { stop(); vi.useRealTimers(); vi.unstubAllGlobals(); });

test("모든 폴더를 읽고, 보이는 동안 정해진 간격으로 다시 읽는다", async () => {
  stop = observeFleet(request as never);
  expect(useFleetFeed.getState().reading).toBe(true);
  await settle();
  expect(known()).toEqual({ "/a": ["read-/a"], "/b": ["read-/b"] });
  expect(useFleetFeed.getState().reading).toBe(false);
  await vi.advanceTimersByTimeAsync(FLEET_READ_MS);
  expect(reads()).toEqual(["/a", "/b", "/a", "/b"]);
  page.hidden = true;
  await vi.advanceTimersByTimeAsync(FLEET_READ_MS * 3);
  expect(reads()).toHaveLength(4);
  page.hidden = false;
  page.listeners.forEach((run) => run());
  await settle();
  expect(reads()).toHaveLength(6);
});

test("커널이 있었던 적이 없는 폴더는 모르는 것이 아니라 할 일이 없는 것이고, 간격마다 묻지 않는다", async () => {
  const asked: string[] = [];
  let started = false;
  stop = observeFleet((async (_: string, { workspace }: { workspace: string }) => {
    asked.push(workspace);
    if (workspace === "/a") return started ? { kernel: "new", items: [item("first")] } : { kernel: null, items: [] };
    return { kernel: "k", items: [] };
  }) as never);
  await settle();
  expect(known()).toEqual({ "/a": [], "/b": [] });
  await vi.advanceTimersByTimeAsync(FLEET_READ_MS);
  expect(asked).toEqual(["/a", "/b", "/b"]);
  // 다른 창이 그 저장소의 첫 커널을 켰다. 다시 읽으면 할 일이 보이고, 그 뒤로는 간격마다 묻는다.
  started = true;
  refreshFleet();
  await settle();
  expect(known()).toEqual({ "/a": ["first"], "/b": [] });
  await vi.advanceTimersByTimeAsync(FLEET_READ_MS);
  expect(asked).toEqual(["/a", "/b", "/b", "/a", "/b", "/a", "/b"]);
});

test("연결된 저장소는 커널이 알린 값을 쓰고, 연결을 옮겨도 그 값이 남는다", async () => {
  kernel("/a", "attached", [item("live")]);
  stop = observeFleet(request as never);
  await settle();
  expect(reads()).toEqual(["/b"]);
  kernel("/a", "attached", [item("live-2")]);
  expect(known()["/a"]).toEqual(["live-2"]);
  kernel("/b", "attaching", [item("live-2")]);
  expect(known()).toEqual({ "/a": ["live-2"], "/b": ["read-/b"] });
  kernel("/b", "attached", null);
  expect(known()["/b"]).toEqual(["read-/b"]);
});

/** 실제 연결 코드이다. 저장소를 옮길 때의 중간 상태까지 저장소에 그대로 나온다. */
function kernelHarness(attention: (workspace: string) => AttentionItem[] | null) {
  let workspace = "";
  const client = new JsonRpcClient((text) => {
    const { id, method, params } = JSON.parse(text) as { id: number; method: string; params: { workspace?: string } };
    if (method === "akra/kernel/attach") workspace = params.workspace!;
    const items = attention(workspace);
    const answer = method === "akra/kernel/attach" ? { result: { client_id: "c", kernel: `kernel-${workspace}`, protocol_version: KERNEL_PROTOCOL_VERSION } }
      : method === "akra/kernel/query" && !items ? { error: { code: -32013, message: "unavailable" } } : { result: { type: "attention", items } };
    queueMicrotask(() => client.handleText(JSON.stringify({ jsonrpc: "2.0", id, ...answer })));
  });
  const connected = new KernelConnection(client, { getKernel: () => useDesktopStore.getState().kernel, setKernel: (next) => useDesktopStore.setState({ kernel: next }) });
  connected.connectionChanged(true);
  return connected;
}

test("저장소를 옮기면 떠난 저장소의 목록이 남고, 새 저장소의 빈 목록이 그것을 지우지 않는다", async () => {
  const kernels = kernelHarness((workspace) => (workspace === "/a" ? [item("live")] : []));
  stop = observeFleet(request as never);
  await kernels.show("/a", ["issue_attention"]);
  await settle();
  expect(known()["/a"]).toEqual(["live"]);
  const states: unknown[] = [];
  const unsubscribe = useFleetFeed.subscribe(() => states.push(known()["/a"]));
  await kernels.show("/b", ["issue_attention"]);
  await settle();
  unsubscribe();
  expect(states.every((each) => JSON.stringify(each) === '["live"]')).toBe(true);
  expect(known()).toEqual({ "/a": ["live"], "/b": [] });
});

test("옮긴 저장소의 첫 조회가 실패하면 그 저장소만 거두고, 떠나면 다시 읽는다", async () => {
  const kernels = kernelHarness((workspace) => (workspace === "/a" ? [item("live")] : null));
  stop = observeFleet(request as never);
  await kernels.show("/a", ["issue_attention"]);
  await settle();
  expect(known()).toEqual({ "/a": ["live"], "/b": ["read-/b"] });
  await kernels.show("/b", ["issue_attention"]);
  await settle();
  expect(known()).toEqual({ "/a": ["live"] });
  await vi.advanceTimersByTimeAsync(FLEET_READ_MS);
  expect(known()).not.toHaveProperty("/b");
  await kernels.show("/a", ["issue_attention"]);
  await settle();
  expect(known()).toEqual({ "/a": ["live"], "/b": ["read-/b"] });
});

test("연결된 저장소를 읽지 못하게 되면 옛 목록을 남기지 않는다", async () => {
  let answers = true;
  const kernels = kernelHarness(() => (answers ? [item("live")] : null));
  stop = observeFleet(request as never);
  await kernels.show("/a", ["issue_attention"]);
  await settle();
  answers = false;
  kernels.refreshAttention();
  await settle();
  expect(known()).toEqual({ "/b": ["read-/b"] });
});

test("답하지 않는 저장소는 null 이고, 새로 고침이 다시 읽는다", async () => {
  request.mockRejectedValueOnce(new Error("unavailable"));
  stop = observeFleet(request as never);
  await settle();
  expect(known()).toEqual({ "/a": null, "/b": ["read-/b"] });
  refreshFleet();
  await settle();
  expect(known()["/a"]).toEqual(["read-/a"]);
});

test("화면 밖에서도 모든 저장소의 할 일을 주고, 모두 읽기 전에는 끝났다고 하지 않는다", async () => {
  vi.stubGlobal("localStorage", { getItem: () => null });
  const now = () => { const { rows, complete } = currentFleet(); return { items: rows.map((row) => row.demand.workspace), complete }; };
  request.mockRejectedValueOnce(new Error("unavailable"));
  stop = observeFleet(request as never);
  expect(now()).toEqual({ items: [], complete: false });
  await settle();
  expect(now()).toEqual({ items: ["/b"], complete: false });
  request.mockResolvedValueOnce({ kernel: "k-a", items: [item("task-a")] });
  refreshFleet();
  await settle();
  expect(now()).toEqual({ items: ["/a", "/b"], complete: true });
});

test("켠 Claude Code 의 대화도 할 일이고, 끄면 세지 않는다", async () => {
  vi.stubGlobal("localStorage", { getItem: () => null });
  const thread = (id: string) => ({ id, title: id, updatedAt: 1, branch: null, failed: false });
  const approval = { requestId: 1, kind: "command", threadId: "claude-c", turnId: "t", itemId: "i" };
  useDesktopStore.setState({ folders: [{ cwd: "/a", threads: [thread("codex")] }] as never, questionIds: { codex: ["q"] } });
  remoteHostStore(CLAUDE_HOST).setState({ folders: [{ cwd: "/a", threads: ["claude-a", "claude-b", "claude-c", "claude-d"].map(thread) }] as never,
    terminals: { "claude-a": "approval", "claude-b": "running" }, pendingApprovals: [approval] as never });
  const now = () => currentFleet().rows.flatMap(({ demand }) => demand.kind === "approval" || demand.kind === "question" ? [[demand.kind, demand.thread.id]] : []);
  expect(now()).toEqual([["question", "codex"]]);
  ui.shown = [CLAUDE_HOST];
  expect(now()).toEqual([["approval", "claude-c"], ["question", "codex"], ["question", "claude-a"]]);
  ui.shown = [];
});

test("켠 Claude Code 를 읽지 못했으면 할 일이 없다고 하지 않는다", async () => {
  vi.stubGlobal("localStorage", { getItem: () => null });
  stop = observeFleet(request as never);
  await settle();
  const claude = remoteHostStore(CLAUDE_HOST);
  claude.setState({ folders: [], pendingApprovals: [], terminals: null });
  expect(currentFleet().complete).toBe(true);
  ui.shown = [CLAUDE_HOST];
  expect(currentFleet().complete).toBe(false);
  claude.setState({ terminals: {} });
  expect(currentFleet().complete).toBe(true);
  ui.shown = [];
});

test("새 폴더만 더 읽고, 연결이 끊기면 늦은 답을 버린다", async () => {
  stop = observeFleet(request as never);
  await settle();
  useDesktopStore.setState({ folders: folders("/c", "/a", "/b") });
  await settle();
  expect(reads()).toEqual(["/a", "/b", "/c"]);
  refreshFleet();
  connection("reconnecting");
  await settle();
  expect(useFleetFeed.getState()).toMatchObject({ reading: false });
  expect(known()).toEqual({});
  connection("connected");
  await settle();
  expect(Object.keys(known())).toEqual(["/c", "/a", "/b"]);
});
