import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import { useDesktopStore } from "../session/desktopStore";
import { FLEET_READ_MS, observeFleet, refreshFleet, useFleetFeed } from "./fleetFeed";

vi.mock("../session/uiStore", () => ({ toast: vi.fn() }));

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

test("연결된 저장소를 읽지 못하면 옛 목록을 남기지 않는다", async () => {
  kernel("/a", "attached", [item("live")]);
  stop = observeFleet(request as never);
  await settle();
  kernel("/a", "attached", null);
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
