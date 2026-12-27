import { beforeEach, expect, it, vi } from "vitest";

import { ReadReceipts } from "./readReceipts";

const turn = (revision: string) => ({ firstUnread: { type: "turn", turnId: "t" }, revision });
const read = (revision: string) => ({ firstUnread: null, revision });

beforeEach(() => {
  const saved = new Map<string, string>();
  vi.stubGlobal("localStorage", { getItem: (key: string) => saved.get(key) ?? null, setItem: (key: string, value: string) => void saved.set(key, value) });
});

it("follows what the Codex app read", () => {
  const receipts = new ReadReceipts();
  expect(receipts.changes(undefined)).toEqual({ unread: [], read: [] });
  expect(receipts.known).toBe(false);
  expect(receipts.changes({ a: turn("1"), b: read("1") })).toEqual({ unread: ["a"], read: ["b"] });
  expect(receipts.known).toBe(true);
});

it("shows a result again when the person marks it unread", () => {
  const receipts = new ReadReceipts(), states = { a: { firstUnread: { type: "turn" }, revision: "r1" } };
  receipts.seen("a", "r1");
  expect(receipts.changes(states)).toEqual({ unread: [], read: ["a"] });
  receipts.forget("a");
  expect(receipts.changes(states)).toEqual({ unread: ["a"], read: [] });
});

it("remembers after a restart what the person saw here, until a new result comes", () => {
  const before = new ReadReceipts();
  before.changes({ a: turn("1") });
  before.seen("a", "1");
  const after = new ReadReceipts();
  expect(after.changes({ a: turn("1") })).toEqual({ unread: [], read: ["a"] });
  expect(after.changes({ a: turn("2") })).toEqual({ unread: ["a"], read: [] });
});

it("keeps the newest 500 and survives a broken file", () => {
  localStorage.setItem("akra.desktop.readRevisions", "{");
  const receipts = new ReadReceipts();
  for (let index = 0; index <= 500; index += 1) receipts.seen(`t${index}`, "1");
  expect(receipts.changes({ t0: turn("1"), t1: turn("1"), t500: turn("1") }).unread).toEqual(["t0"]);
});
