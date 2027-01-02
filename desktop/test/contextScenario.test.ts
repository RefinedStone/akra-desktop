// plan 65 시안의 규칙이다: 맥락은 봇보다 오래 산다, 다른 프로젝트의 봇도 빌린다, 말은 봇을 기다리지 않는다.
import { expect, it } from "vitest";

import { choose, find, nextLine, pieceOf, say, STAGES, tick, worldAt } from "../scenarios/65-context/core";

it("다섯 마디를 쏟아내도 기다리지 않고, 말마다 프로젝트를 찾아간다", () => {
  let world = worldAt("start");
  const focus: (string | null)[] = [];
  for (let count = 0; count < 5; count += 1) { world = say(world, nextLine(world)!); focus.push(world.focus); }
  expect(world.clock).toBe(0);
  expect(focus).toEqual(["keycap", "mallang", "mallang", "mallang", "keycap"]);
  expect(world.bots.map((each) => each.id)).toEqual(["look", "paydev", "market"]);
});

it("봇은 다른 프로젝트의 맥락을 빌리고, 빌린 맥락은 제자리에 남는다", () => {
  const world = worldAt("borrow");
  const lent = world.bots.find((each) => each.id === "paydev")!.borrowed.map((each) => each.project);
  expect(new Set(lent)).toEqual(new Set(["keycap", "mallang"]));
  expect(pieceOf(world, "k-pay")?.project).toBe("keycap");
});

it("개발 봇의 일은 Akra 가 확인한 뒤에만 확인됨이고, 끝나면 봇은 없고 맥락만 남는다", () => {
  let world = worldAt("settle");
  for (let second = 0; second < 20; second += 1) {
    for (const bot of world.bots.filter((each) => each.state !== "returned" && each.role === "개발")) expect(world.wants.filter((each) => each.project === bot.project).some((each) => each.state === "working")).toBe(true);
    world = tick(world);
  }
  expect(world.bots).toEqual([]);
  expect(world.gone).toBe(4);
  expect(world.wants.every((each) => each.state === "true")).toBe(true);
  expect(pieceOf(world, "m-won")?.text).toBe("체험비는 1인 3만 원");
});

it("맥락이 바뀌어도 앞의 답은 그때 읽은 조각을 보인다", () => {
  const world = worldAt("rest");
  expect(pieceOf(world, "m-now")?.text).toBe("예약과 결제가 됨");
  expect(world.said.flatMap((each) => each.used ?? []).find((each) => each.id === "m-now")?.text).toBe("예약 페이지까지 됨. 결제는 없음");
});

it("준비되지 않은 말은 맥락에서 찾고, 없으면 없다고 한다", () => {
  expect(find(worldAt("rest"), "결제가 끊기면 어떻게 돼?")[0]?.id).toBe("k-cut");
  expect(say(worldAt("rest"), "zzz").said.at(-1)?.text).toContain("맥락에 없습니다");
  for (const stage of STAGES) expect(worldAt(stage).pieces.every((each) => each.from.length > 0)).toBe(true);
});

it("잠긴 프로젝트의 맥락은 사람이 허락하기 전에 아무 봇도 빌리지 못한다", () => {
  const world = worldAt("locked");
  expect(world.bots).toEqual([]);
  expect(choose(world, "keep").bots).toEqual([]);
  expect(choose(world, "lend").bots[0]?.borrowed.map((each) => each.project)).toContain("lunch");
});

it("그만두라고 한 dot 의 결과는 맥락에 들어가지 않는다", () => {
  let world = worldAt("stopped");
  const before = world.pieces.length;
  for (let second = 0; second < 20; second += 1) world = tick(world);
  expect(world.bots).toEqual([]);
  expect(world.said.some((each) => each.tag === "먼저 알림" && each.text.includes("제주"))).toBe(false);
  expect(world.pieces.length).toBe(before + 1); // 알림 방식 하나만 늘었다
});

it("멈추지 않고 기다려도 모든 봇이 돌아온다", () => {
  let world = choose(worldAt("unsure"), "toKeycap");
  const line = nextLine(world);
  expect(line).toContain("제주");
  world = say(world, line!);
  for (let second = 0; second < 20; second += 1) world = tick(world);
  expect(world.bots).toEqual([]);
  expect(world.pieces.some((each) => each.text.includes("제주"))).toBe(true);
});

it("허락하지 않은 잠긴 프로젝트는 찾기에도 답의 인용에도 나오지 않는다", () => {
  const rest = worldAt("rest");
  for (const text of ["하루 전 저녁 7시", ...rest.pieces.map((each) => each.text)]) {
    expect(find(rest, text).some((each) => each.project === "lunch")).toBe(false);
    const after = say(rest, text);
    expect(after.focus).not.toBe("lunch");
    expect((after.said.at(-1)?.used ?? []).some((each) => each.project === "lunch")).toBe(false);
  }
});
