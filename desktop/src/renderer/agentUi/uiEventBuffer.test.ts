import { afterEach, describe, expect, it, vi } from "vitest";
import { UI_EVENT_LIMIT, UiEventBuffer } from "./uiEventBuffer";

const focus = (name: string) => ({ type: "focus" as const, actor: "user" as const, name });

afterEach(() => vi.useRealTimers());

describe("screen event buffer (plan 36 §5.6)", () => {
  it("reads events after a cursor and returns the new cursor", () => {
    const buffer = new UiEventBuffer(0);
    buffer.push(focus("a"));
    buffer.push(focus("b"));
    expect(buffer.read(0)).toEqual({ events: [{ ...focus("a"), seq: 1 }, { ...focus("b"), seq: 2 }], cursor: 2, resync: false });
    expect(buffer.read(1)).toEqual({ events: [{ ...focus("b"), seq: 2 }], cursor: 2, resync: false });
    expect(buffer.read(2)).toEqual({ events: [], cursor: 2, resync: false });
  });

  it("keeps 256 events per window and asks for resync after dropping older ones", () => {
    const buffer = new UiEventBuffer(0);
    for (let index = 0; index < UI_EVENT_LIMIT + 1; index += 1) buffer.push(focus(`f${index}`));
    const read = buffer.read(0);
    expect(read.events).toHaveLength(UI_EVENT_LIMIT);
    expect(read.events[0]!.seq).toBe(2);
    expect(read.resync).toBe(true);
    expect(buffer.read(1).resync).toBe(false);
  });

  it("drops the events when the turn ends and keeps counting, so an old cursor resyncs", () => {
    const buffer = new UiEventBuffer(0);
    buffer.push(focus("a"));
    buffer.clear();
    expect(buffer.read(0)).toEqual({ events: [], cursor: 1, resync: true });
    expect(buffer.read(1)).toEqual({ events: [], cursor: 1, resync: false });
    buffer.push(focus("b"));
    expect(buffer.read(1).events.map((event) => event.seq)).toEqual([2]);
  });

  it("tells a cursor from another buffer (reloaded or other window) to resync, in both directions", () => {
    const older = new UiEventBuffer(0);
    for (let index = 0; index < 3; index += 1) older.push(focus(`a${index}`));
    const newer = new UiEventBuffer(2 ** 20);
    for (let index = 0; index < 4; index += 1) newer.push(focus(`b${index}`));
    expect(newer.read(older.read(0).cursor)).toMatchObject({ resync: true });
    expect(older.read(newer.read(0).cursor)).toMatchObject({ resync: true, events: [] });
    // 0 은 그 버퍼의 처음이다. 처음 읽는 모델은 resync 없이 모든 사건을 받는다.
    const fresh = new UiEventBuffer();
    fresh.push(focus("c"));
    expect(fresh.read(0)).toMatchObject({ resync: false, events: [expect.objectContaining({ name: "c" })] });
  });

  it("waits for the next event, answers at the timeout, and wakes when the turn ends", async () => {
    vi.useFakeTimers();
    const buffer = new UiEventBuffer(0);
    const waiting = buffer.wait(0, 10_000);
    await vi.advanceTimersByTimeAsync(200);
    buffer.push(focus("a"));
    expect((await waiting).events.map((event) => event.name)).toEqual(["a"]);
    const timedOut = buffer.wait(1, 500);
    await vi.advanceTimersByTimeAsync(500);
    expect(await timedOut).toEqual({ events: [], cursor: 1, resync: false });
    const ended = buffer.wait(1, 10_000);
    buffer.clear();
    expect((await ended).events).toEqual([]);
    expect(await buffer.wait(0, 10_000)).toMatchObject({ resync: true });
  });

  it("never returns the next turn's events to a waiter woken by clear", async () => {
    const buffer = new UiEventBuffer(0);
    const previous = buffer.wait(0, 10_000);
    buffer.clear();
    buffer.push(focus("new-turn"));
    expect(await previous).toMatchObject({ events: [], resync: true });
    expect(buffer.read(0).events).toEqual([{ ...focus("new-turn"), seq: 1 }]);
  });

  it("splits a read that would not fit in one answer", () => {
    const buffer = new UiEventBuffer(0);
    for (let index = 0; index < 40; index += 1) buffer.push({ type: "selection", actor: "user", name: "browser", value: "x".repeat(2_000) });
    const first = buffer.read(0);
    expect(first.events.length).toBeLessThan(40);
    expect(JSON.stringify(first).length).toBeLessThan(65_536);
    expect(first.cursor).toBe(first.events.at(-1)!.seq);
    expect(buffer.read(first.cursor).events[0]!.seq).toBe(first.cursor + 1);
  });
});
