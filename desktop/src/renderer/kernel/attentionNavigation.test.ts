import { describe, expect, it } from "vitest";
import { newAttentionCount, nextAttentionPlace } from "./attentionNavigation";
import type { FleetRow } from "./fleetFeed";
import type { AttentionItem } from "../../shared/kernel-protocol/generated";
const item = (id: string, subject = id): AttentionItem => ({ id, revision: "1", cause: "approval_pending", subject: { kind: "thread", id: subject }, summary: id, next: [] });
const row = (value: AttentionItem, group: FleetRow["demand"]["group"] = "stopped", flags: Partial<FleetRow> = {}): FleetRow =>
  ({ demand: { kind: "item", key: value.id, group, workspace: "/w", kernel: "k", item: value, thread: null }, pinned: false, snoozed: false, ...flags });
const task = (id: string) => ({ ...item(id), subject: { kind: "task", id } }) as AttentionItem;
const thread = (threadId: string) => ({ view: "thread", threadId }) as const;
describe("attention navigation", () => {
  it("현황판의 순서로 대화를 돌고, 대화가 아닌 할 일은 현황판에서 연다", () => {
    const rows = [row(item("late"), "check"), row(item("a")), row(item("a2", "a")), row(task("x")), row(item("b"), "stopped", { pinned: true }), row(item("z"), "stopped", { snoozed: true })];
    const visited = [];
    for (let place = nextAttentionPlace(rows, null), count = 0; count < 5; place = nextAttentionPlace(rows, place), count++) visited.push(place);
    expect(visited).toEqual([thread("b"), thread("a"), thread("late"), { view: "fleet" }, thread("b")]);
    expect(nextAttentionPlace(rows, thread("not-a-demand"))).toEqual(thread("b"));
    expect(nextAttentionPlace([row(task("x"))], thread("a"))).toEqual({ view: "fleet" });
    expect(nextAttentionPlace([row(item("z"), "stopped", { snoozed: true })], null)).toBeNull();
  });
  it("does not toast all items on first attach or failed read, counts unique changed revisions", () => {
    expect(newAttentionCount(null, [item("a")])).toBe(0);
    expect(newAttentionCount([item("a")], null)).toBe(0);
    expect(newAttentionCount([item("a")], [item("a"), item("b"), item("b")])).toBe(1);
    expect(newAttentionCount([item("a")], [{ ...item("a"), revision: "2" }])).toBe(1);
  });
});
