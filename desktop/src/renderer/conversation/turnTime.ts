// 턴이 있었던 날과 답이 끝난 때이다 (plan 26 R8). 대화 하나를 며칠에 걸쳐 잇는 일이 많다.
import { locale } from "../../shared/i18n";
import type { TurnView } from "./transcript";

type Timed = Pick<TurnView, "startedAt" | "durationMs">;

const sameDay = (a: Date, b: Date) => a.toDateString() === b.toDateString();

/** 턴 앞에 둘 날짜이다. 앞의 턴과 같은 날이면 null 이다. 읽은 첫 턴은 오늘이 아닐 때만 둔다. "오늘" 이라고 쓰지 않는다: 자정이 지나면 틀린다. */
export function dayBefore(turns: readonly Timed[], index: number, now = new Date()): string | null {
  const startedAt = turns[index]?.startedAt ?? null;
  if (startedAt === null) return null;
  const at = new Date(startedAt * 1000);
  const before = index === 0 ? now : new Date((turns[index - 1]!.startedAt ?? 0) * 1000);
  if (sameDay(at, before)) return null;
  return at.toLocaleDateString(locale(), { ...(at.getFullYear() !== now.getFullYear() && { year: "numeric" }), month: "long", day: "numeric", weekday: "long" });
}

/** 답이 끝난 때이다. 시작한 날에 끝났으면 시각만 적는다: 날짜는 위의 줄에 있다. */
export function endedAt({ startedAt, durationMs }: Timed): { iso: string; label: string; full: string } | null {
  if (startedAt === null || durationMs === null) return null;
  const at = new Date(startedAt * 1000 + durationMs);
  const time = { hour: "numeric", minute: "2-digit" } as const;
  return {
    iso: at.toISOString(),
    label: at.toLocaleString(locale(), sameDay(at, new Date(startedAt * 1000)) ? time : { month: "long", day: "numeric", ...time }),
    full: at.toLocaleString(locale(), { dateStyle: "full", timeStyle: "short" }),
  };
}
