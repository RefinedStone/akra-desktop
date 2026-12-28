import { beforeEach, expect, it, vi } from "vitest";

import { useDesktopStore } from "./desktopStore";
import { keepUnread } from "./unreadMarks";

const saved = new Map<string, string>();
const KEY = "akra.desktop.unread.codex";
let listen: (event: Partial<StorageEvent>) => void;
/** 다른 창이 적었다. */
const otherWrites = (unread: string[], receipts: string[] = []) => {
  const oldValue = saved.get(KEY) ?? null, newValue = JSON.stringify({ unread, receipts });
  saved.set(KEY, newValue);
  listen({ key: KEY, oldValue, newValue });
};
beforeEach(() => {
  saved.clear();
  vi.stubGlobal("window", { addEventListener: (_: string, listener: typeof listen) => { listen = listener; }, removeEventListener: () => undefined });
  vi.stubGlobal("localStorage", { getItem: (key: string) => saved.get(key) ?? null, setItem: (key: string, value: string) => void saved.set(key, value) });
  useDesktopStore.setState({ unreadThreadIds: [], receiptUnreadIds: [], openThreadId: null });
});
/** 앱을 껐다 켠다. */
const restart = (stop: () => void) => {
  stop();
  useDesktopStore.setState({ unreadThreadIds: [], receiptUnreadIds: [] });
  return keepUnread(useDesktopStore, "codex");
};

it("brings the marks back after a restart, and still knows which ones the person made", () => {
  let stop = keepUnread(useDesktopStore, "codex");
  useDesktopStore.getState().markThreadUnread("mine");
  useDesktopStore.getState().syncUnread(["theirs"], []);
  stop = restart(stop);
  expect(useDesktopStore.getState().unreadThreadIds).toEqual(["mine", "theirs"]);
  useDesktopStore.getState().syncUnread([], ["mine", "theirs"]);
  expect(useDesktopStore.getState().unreadThreadIds).toEqual(["mine"]);
  useDesktopStore.getState().setOpenThread("mine");
  stop = restart(stop);
  expect(useDesktopStore.getState().unreadThreadIds).toEqual([]);
  stop();
});

it("takes the marks of another window and never writes over them", () => {
  const store = useDesktopStore;
  const stop = keepUnread(store, "codex");
  store.getState().markThreadUnread("mine");
  otherWrites(["mine", "theirs"]);
  expect(store.getState().unreadThreadIds).toEqual(["mine", "theirs"]);
  otherWrites(["theirs"]);
  expect(store.getState().unreadThreadIds).toEqual(["theirs"]);
  // 다른 창이 적은 것을 아직 듣지 못했다.
  saved.set(KEY, JSON.stringify({ unread: ["theirs", "unheard"], receipts: ["unheard"] }));
  store.getState().markThreadUnread("again");
  expect(JSON.parse(saved.get(KEY)!)).toEqual({ unread: ["unheard", "theirs", "again"], receipts: ["unheard"] });
  stop();
});

it("does not mark the conversation on this screen, except when the person did", () => {
  const stop = keepUnread(useDesktopStore, "codex");
  useDesktopStore.setState({ openThreadId: "open", threadVisible: true });
  otherWrites(["open"], ["open"]);
  expect(useDesktopStore.getState().unreadThreadIds).toEqual([]);
  // 다른 대화로 옮긴 뒤에 온 이벤트가 그 표시를 되살리지 않는다.
  useDesktopStore.setState({ openThreadId: "next" });
  otherWrites(["open", "more"], ["open", "more"]);
  expect(useDesktopStore.getState().unreadThreadIds).toEqual(["more"]);
  otherWrites(["open"], ["open"]);
  useDesktopStore.setState({ openThreadId: "open" });
  // 자동 표시를 사람의 것으로 바꾸었다.
  otherWrites(["open"]);
  expect(useDesktopStore.getState().unreadThreadIds).toEqual(["open"]);
  stop();
});

it("does not bring back a mark that the person cleared here before a late event arrived", () => {
  const stop = keepUnread(useDesktopStore, "codex");
  useDesktopStore.getState().markThreadUnread("x");
  useDesktopStore.getState().readThread("x");
  listen({ key: KEY, oldValue: null, newValue: JSON.stringify({ unread: ["x"], receipts: [] }) });
  expect(useDesktopStore.getState().unreadThreadIds).toEqual([]);
  stop();
});

it("keeps a mark that the person made here before a late event of another window arrived", () => {
  const stop = keepUnread(useDesktopStore, "codex");
  otherWrites(["x"], ["x"]);
  const oldValue = saved.get(KEY)!;
  // 다른 창이 읽어서 지웠고, 그 이벤트가 오기 전에 여기서 표시했다.
  saved.set(KEY, JSON.stringify({ unread: [], receipts: [] }));
  useDesktopStore.getState().markThreadUnread("x");
  listen({ key: KEY, oldValue, newValue: JSON.stringify({ unread: [], receipts: [] }) });
  expect(useDesktopStore.getState().unreadThreadIds).toEqual(["x"]);
  expect(JSON.parse(saved.get(KEY)!)).toEqual({ unread: ["x"], receipts: [] });
  stop();
});

it("keeps who made the oldest mark when more than 500 threads had one", () => {
  const all = Array.from({ length: 501 }, (_, index) => `t${index}`);
  let stop = keepUnread(useDesktopStore, "codex");
  useDesktopStore.getState().syncUnread(all, []);
  useDesktopStore.getState().setOpenThread("t500");
  stop = restart(stop);
  expect(useDesktopStore.getState().unreadThreadIds).toHaveLength(500);
  useDesktopStore.getState().syncUnread([], ["t0"]);
  expect(useDesktopStore.getState().unreadThreadIds).not.toContain("t0");
  stop();
});

it("starts without marks when the saved text is broken", () => {
  for (const text of ["{", "null", '{"unread":"a"}', '{"unread":[1,"a"]}']) {
    saved.set("akra.desktop.unread.codex", text);
    keepUnread(useDesktopStore, "codex")();
    expect(useDesktopStore.getState().unreadThreadIds).toEqual(text.includes("[") ? ["a"] : []);
  }
});
