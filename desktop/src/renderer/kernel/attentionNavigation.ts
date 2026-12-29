import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import { FLEET_GROUPS, type FleetDemand } from "./fleetDemands";
import type { FleetRow } from "./fleetFeed";

/** 할 일이나 읽지 않은 답이 있는 화면이다. 대화가 아닌 할 일(이슈 결정, 작업, PR, 목표)은 현황판에서 연다. */
export type AttentionPlace = { readonly view: "thread"; readonly threadId: string } | { readonly view: "fleet" };

function demandThread(demand: FleetDemand): string | null {
  if (demand.kind === "goal") return null;
  if (demand.kind === "item") return demand.item.subject.kind === "thread" ? demand.item.subject.id : null;
  return demand.thread.id;
}

/**
 * 현황판의 묶음 순서로 대화를 돌고, 대화가 아닌 할 일이 남았으면 현황판을 연다. 그 다음은 끝났지만 읽지 않은 대화이다. 미룬 일은 뺀다.
 * 묶음 안에서는 저장소를 경로 순서로 돈다. 현황판의 저장소 순서는 대화를 열 때마다 바뀌어서, 그 순서로 돌면 두 저장소를 오간다.
 * 연 답은 읽음이 되어 `unread` 에서 빠진다. `reading` 은 지금 화면이 그렇게 연 답이라는 뜻이다: 앞의 할 일로 돌아가지 않고 다음 답으로 간다.
 */
export function nextAttentionPlace(rows: readonly FleetRow[], unread: readonly string[], current: AttentionPlace | null, reading = false): AttentionPlace | null {
  const path = (row: FleetRow) => row.demand.workspace ?? "";
  const open = rows.filter((row) => !row.snoozed)
    .sort((a, b) => Number(b.pinned) - Number(a.pinned) || (path(a) < path(b) ? -1 : Number(path(a) > path(b))));
  const threads = FLEET_GROUPS.flatMap((group) => open.filter((row) => row.demand.group === group.id)).map((row) => demandThread(row.demand));
  const places: AttentionPlace[] = [...new Set(threads.filter((id) => id !== null))].map((threadId) => ({ view: "thread", threadId }));
  if (threads.includes(null)) places.push({ view: "fleet" });
  const demands = places.length;
  places.push(...unread.filter((id) => !threads.includes(id)).map((threadId) => ({ view: "thread", threadId }) as const));
  const here = places.findIndex((place) => place.view === "fleet" ? current?.view === "fleet" : current?.view === "thread" && current.threadId === place.threadId);
  return places[((here < 0 && reading ? demands - 1 : here) + 1) % places.length] ?? null;
}

/** Only newly observed IDs/revisions trigger one notification per snapshot. */
export function newAttentionCount(previous: readonly AttentionItem[] | null, current: readonly AttentionItem[] | null): number {
  if (!previous || !current) return 0;
  const seen = new Set(previous.map(item => JSON.stringify([item.id, item.revision])));
  return new Set(current.map(item => JSON.stringify([item.id, item.revision])).filter(key => !seen.has(key))).size;
}
