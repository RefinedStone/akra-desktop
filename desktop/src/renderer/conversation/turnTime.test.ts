import { expect, it } from "vitest";

import { dayBefore, endedAt } from "./turnTime";

const at = (year: number, month: number, day: number, hour = 12, minute = 0) => new Date(year, month - 1, day, hour, minute).getTime() / 1000;
const turn = (startedAt: number | null, completedAt: number | null = startedAt) => ({ startedAt, completedAt });
const now = new Date(2026, 11, 29, 9);

it("날이 바뀌는 턴 앞에만 날짜를 둔다", () => {
  const turns = [turn(at(2025, 12, 31, 23, 50)), turn(at(2026, 12, 27, 1)), turn(at(2026, 12, 27, 23)), turn(at(2026, 12, 29, 8)), turn(null)];
  expect(turns.map((_, index) => dayBefore(turns, index, now))).toEqual(["2025년 12월 31일 수요일", "12월 27일 일요일", null, "12월 29일 화요일", null]);
  expect(dayBefore([turn(at(2026, 12, 29, 1))], 0, now)).toBeNull();
});

it("답이 끝난 시각을 적고, 다른 날에 끝났으면 날짜도 적는다", () => {
  expect(endedAt(turn(at(2026, 12, 27, 14, 3), at(2026, 12, 27, 14, 5)))!.label).toBe("오후 2:05");
  expect(endedAt(turn(at(2026, 12, 27, 23, 59), at(2026, 12, 28, 0, 0)))!.label).toBe("12월 28일 오전 12:00");
  expect(endedAt(turn(at(2026, 12, 27), null))).toBeNull();
  expect(endedAt(turn(null))).toBeNull();
});
