import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import { FLEET_GROUPS, type FleetDemand } from "./fleetDemands";
import type { FleetRow } from "./fleetFeed";

/** 할 일이 있는 화면이다. 대화가 아닌 할 일(이슈 결정, 작업, PR, 목표)은 현황판에서 연다. */
export type AttentionPlace = { readonly view: "thread"; readonly threadId: string } | { readonly view: "fleet" };

function demandThread(demand: FleetDemand): string | null {
  if (demand.kind === "goal") return null;
  if (demand.kind === "item") return demand.item.subject.kind === "thread" ? demand.item.subject.id : null;
  return demand.thread.id;
}

/** 현황판의 순서로 대화를 돌고, 대화가 아닌 할 일이 남았으면 마지막에 현황판을 연다. 미룬 일은 뺀다. */
export function nextAttentionPlace(rows: readonly FleetRow[], current: AttentionPlace | null): AttentionPlace | null {
  const open = rows.filter((row) => !row.snoozed).sort((a, b) => Number(b.pinned) - Number(a.pinned));
  const threads = FLEET_GROUPS.flatMap((group) => open.filter((row) => row.demand.group === group.id)).map((row) => demandThread(row.demand));
  const places: AttentionPlace[] = [...new Set(threads.filter((id) => id !== null))].map((threadId) => ({ view: "thread", threadId }));
  if (threads.includes(null)) places.push({ view: "fleet" });
  const here = places.findIndex((place) => place.view === "fleet" ? current?.view === "fleet" : current?.view === "thread" && current.threadId === place.threadId);
  return places[(here + 1) % places.length] ?? null;
}

/** Only newly observed IDs/revisions trigger one notification per snapshot. */
export function newAttentionCount(previous: readonly AttentionItem[] | null, current: readonly AttentionItem[] | null): number {
  if (!previous || !current) return 0;
  const seen = new Set(previous.map(item => JSON.stringify([item.id, item.revision])));
  return new Set(current.map(item => JSON.stringify([item.id, item.revision])).filter(key => !seen.has(key))).size;
}
