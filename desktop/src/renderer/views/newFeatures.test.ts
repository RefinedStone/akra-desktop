import { expect, it } from "vitest";

import { newerThan } from "./newFeatures";

it("finds what came after the newest feature seen so far", () => {
  const build = (...days: number[]) => days.map((day) => ({ id: `${day}`, at: `2026-12-0${day}T00:00:00.000Z`, title: "" }));
  const open = (seen: string | null, features: ReturnType<typeof build>) => {
    const next = newerThan(seen, features);
    return { fresh: next.fresh.map(({ id }) => id), seen: next.seen.slice(9, 10) };
  };
  const at = (day: number) => build(day)[0]!.at;
  expect(open(null, build(3, 2, 1))).toEqual({ fresh: [], seen: "3" });
  expect(open(at(1), build(3, 2, 1))).toEqual({ fresh: ["3", "2"], seen: "3" });
  expect(open(at(1), build(5, 4))).toEqual({ fresh: ["5", "4"], seen: "5" });
  // 옛 빌드로 갔다가 돌아와도 본 것을 다시 알리지 않는다.
  expect(open(at(3), build(2, 1))).toEqual({ fresh: [], seen: "3" });
  expect(open(at(3), build(3, 2, 1))).toEqual({ fresh: [], seen: "3" });
  expect(open(at(3), [])).toEqual({ fresh: [], seen: "3" });
});
