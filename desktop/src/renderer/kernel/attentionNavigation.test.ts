import { describe, expect, it } from "vitest";
import { newAttentionCount, nextAttentionPlace } from "./attentionNavigation";
import type { FleetRow } from "./fleetFeed";
import type { AttentionItem } from "../../shared/kernel-protocol/generated";
const item = (id: string, subject = id): AttentionItem => ({ id, revision: "1", cause: "approval_pending", subject: { kind: "thread", id: subject }, summary: id, next: [] });
const row = (value: AttentionItem, group: FleetRow["demand"]["group"] = "stopped", flags: Partial<FleetRow> = {}, workspace = "/w"): FleetRow =>
  ({ demand: { kind: "item", key: value.id, group, workspace, kernel: "k", item: value, thread: null }, pinned: false, snoozed: false, ...flags });
const task = (id: string) => ({ ...item(id), subject: { kind: "task", id } }) as AttentionItem;
const thread = (threadId: string) => ({ view: "thread", threadId }) as const;
describe("attention navigation", () => {
  it("현황판의 순서로 대화를 돌고, 대화가 아닌 할 일은 현황판에서 연다", () => {
    const rows = [row(item("late"), "check"), row(item("a")), row(item("a2", "a")), row(task("x")), row(item("b"), "stopped", { pinned: true }), row(item("z"), "stopped", { snoozed: true })];
    const visited = [];
    for (let place = nextAttentionPlace(rows, [], null), count = 0; count < 5; place = nextAttentionPlace(rows, [], place), count++) visited.push(place);
    expect(visited).toEqual([thread("b"), thread("a"), thread("late"), { view: "fleet" }, thread("b")]);
    expect(nextAttentionPlace(rows, [], thread("not-a-demand"))).toEqual(thread("b"));
    expect(nextAttentionPlace([row(task("x"))], [], thread("a"))).toEqual({ view: "fleet" });
    expect(nextAttentionPlace([row(item("z"), "stopped", { snoozed: true })], [], null)).toBeNull();
  });
  it("대화를 열어 연결된 저장소가 바뀌어도 모든 저장소를 돈다", () => {
    const repositories = [row(item("a"), "check", {}, "/a"), row(item("b"), "check", {}, "/b"), row(item("c"), "check", {}, "/c"), row(task("x"), "check", {}, "/c")];
    // 현황판은 연결된 저장소를 앞에 둔다.
    const shown = (attached: string) => [...repositories].sort((a, b) => Number(b.demand.workspace === attached) - Number(a.demand.workspace === attached));
    let place = nextAttentionPlace(shown("/b"), [], null);
    const visited = [place];
    for (let count = 0; count < 4; count++) {
      const open = place;
      place = nextAttentionPlace(shown(open?.view === "thread" ? `/${open.threadId}` : "/c"), [], open);
      visited.push(place);
    }
    expect(visited).toEqual([thread("a"), thread("b"), thread("c"), { view: "fleet" }, thread("a")]);
  });
  it("할 일 다음에 읽지 않은 답을 돌고, 연 답이 목록에서 빠져도 다음 답으로 간다", () => {
    const rows = [row(item("a")), row(task("x"))];
    let unread = ["new", "a", "old"];
    const visited = [];
    let place = nextAttentionPlace(rows, unread, null), reading = false;
    for (let count = 0; count < 5; count++) {
      visited.push(place);
      const open = place?.view === "thread" ? place.threadId : null;
      reading = open !== null && open !== "a" && unread.includes(open);
      unread = unread.filter((id) => id !== open);
      place = nextAttentionPlace(rows, unread, place, reading);
    }
    expect(visited).toEqual([thread("a"), { view: "fleet" }, thread("new"), thread("old"), thread("a")]);
    expect(nextAttentionPlace([], ["new"], thread("other"))).toEqual(thread("new"));
    expect(nextAttentionPlace([], [], thread("read"), true)).toBeNull();
  });
  it("does not toast all items on first attach or failed read, counts unique changed revisions", () => {
    expect(newAttentionCount(null, [item("a")])).toBe(0);
    expect(newAttentionCount([item("a")], null)).toBe(0);
    expect(newAttentionCount([item("a")], [item("a"), item("b"), item("b")])).toBe(1);
    expect(newAttentionCount([item("a")], [{ ...item("a"), revision: "2" }])).toBe(1);
  });
});
