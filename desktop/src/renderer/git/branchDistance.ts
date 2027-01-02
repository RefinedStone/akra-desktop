// 지금 브랜치와 다른 커밋의 거리이다 (plan 62). 읽은 줄의 부모만 보고 정한다. 다 알 수 없으면 `null` 이다: 모르는 것을 0 이라고 하지 않는다.
import { t } from "../../shared/i18n";
import type { GitGraphRow } from "./gitGraph";
import { PICK_LIMIT } from "./gitOperations";

type Row = Pick<GitGraphRow, "id" | "parents">;

/**
 * `from` 에서 닿고 `without` 에서 닿지 않는 커밋들이다. 새 것이 앞이다. 줄은 자식이 부모보다 먼저 오므로 한 번 지나가면 된다.
 * 다음 쪽의 커밋에 따라 답이 달라지면 `null` 이다. 중간의 줄을 숨긴 목록은 주지 않는다: 숨은 줄은 읽은 줄의 자식일 수 있어서 여기서 알 수 없다.
 */
export function commitsSince<T extends Row>(rows: readonly T[], from: string, without: string): T[] | null {
  const FROM = 1, WITHOUT = 2;
  const reached = new Map([[without, WITHOUT]]);
  reached.set(from, (reached.get(from) ?? 0) | FROM);
  const own: T[] = [];
  for (const row of rows) {
    const flags = reached.get(row.id);
    if (flags === undefined) continue;
    if (flags === FROM) own.push(row);
    for (const parent of row.parents) reached.set(parent, (reached.get(parent) ?? 0) | flags);
    reached.delete(row.id);
  }
  // 남은 것은 읽지 않은 커밋이다.
  return [...reached.values()].includes(FROM) ? null : own;
}

/** `commit` 이 `head` 의 역사에 있다. 모르면 `false` 이다. */
export function inHistoryOf(rows: readonly Row[], commit: string, head: string | null): boolean {
  return head !== null && commitsSince(rows, commit, head)?.length === 0;
}

/** `step` 만큼 아래(1)나 위(-1)의 줄이다. `within` 이 있으면 그 안에서만 움직인다. 더 없으면 `null` 이다. */
export function neighborRow(rows: readonly Row[], within: ReadonlySet<string> | null, from: string | null, step: 1 | -1): string | null {
  const start = from === null ? (step === 1 ? -1 : rows.length) : rows.findIndex((row) => row.id === from);
  for (let index = start + step; index >= 0 && index < rows.length; index += step) {
    const { id } = rows[index]!;
    if (!within || within.has(id)) return id;
  }
  return null;
}

export type Move = { commits: readonly string[] } | { reason: string };

/**
 * 지금 브랜치를 `base` 위로 옮길 때 다시 적용할 커밋이다. 새 것이 앞이다. 고른 커밋이 없으면 갈라진 뒤의 커밋을 모두 담는다. 빠지는 커밋이 생길 수
 * 있으면 옮기지 않고 까닭을 준다 (Q-62-6).
 */
export function commitsToMove(rows: readonly Row[], head: string, base: string, picks: readonly string[]): Move {
  if (picks.length > PICK_LIMIT) return { reason: t("git.moveLimit", { count: PICK_LIMIT }) };
  if (picks.length > 0) {
    const place = new Map(rows.map((row, index) => [row.id, index]));
    return { commits: picks.toSorted((left, right) => (place.get(left) ?? 0) - (place.get(right) ?? 0)) };
  }
  if (inHistoryOf(rows, base, head)) return { reason: t("git.alreadyIn") };
  const own = commitsSince(rows, head, base);
  if (own === null) return { reason: t("git.forkUnread") };
  if (own.length > PICK_LIMIT) return { reason: t("git.ownTooMany", { count: own.length, limit: PICK_LIMIT }) };
  if (own.some((row) => row.parents.length > 1)) return { reason: t("git.ownHasMerge") };
  return { commits: own.map((row) => row.id) };
}
