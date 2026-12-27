import { beforeEach, expect, it, vi } from "vitest";

import { useDesktopStore } from "./desktopStore";
import { keepUnread } from "./unreadMarks";

const saved = new Map<string, string>();
beforeEach(() => {
  saved.clear();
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
